using System.Net;
using System.Text.Json;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

public sealed class InboxViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private InboxViewModel Create() => new(_vm.Api, _vm.Active, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Messenger, _vm.I18n);

    [Fact]
    public async Task Lists_letters_and_sent_replies_and_mirrors_own_letters_into_the_vault()
    {
        var inbox = M.Inbox(M.InboxLetter("l1", "첫 편지예요"), M.InboxLetter("l2", "두 번째 편지", LetterStatus.Pending)) with
        {
            SentReplies = [M.SentReply("r1", "x9")],
        };
        _vm.OnJson("GET", "/api/v1/letters/inbox", inbox, HzJsonContext.Default.InboxResponse);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.Equal(["l1", "l2"], vm.Letters.Select(l => l.Id));
        Assert.Equal(_vm.I18n[LocaleKeys.StatusPending], vm.Letters[1].StatusText);
        Assert.True(vm.HasSentReplies);
        Assert.Contains(_vm.I18n[LocaleKeys.ReplyTypeComfort], vm.SentReplies[0].ContextText, StringComparison.Ordinal);
        Assert.False(vm.IsOffline);
        Assert.Equal(2, (await _vm.Vault.GetLettersAsync(VmWorld.Origin)).Count);

        await vm.OpenLetterCommand.ExecuteAsync(vm.Letters[0]);
        Assert.Equal((AppRoutes.Letter, "l1"), (_vm.Navigator.Last.Route, (string)_vm.Navigator.Last.Parameters![NavParams.LetterId]));
        await vm.OpenSentReplyCommand.ExecuteAsync(vm.SentReplies[0]);
        Assert.Equal("x9", _vm.Navigator.Last.Parameters![NavParams.LetterId]);
    }

    [Fact]
    public async Task A_sent_reply_is_deleted_after_asking_and_the_list_is_read_again()
    {
        var both = M.Inbox() with { SentReplies = [M.SentReply("r1", "x9"), M.SentReply("r2", "x8")] };
        _vm.OnJson("GET", "/api/v1/letters/inbox", both, HzJsonContext.Default.InboxResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        // Something the user kept from that letter: it goes from this device too.
        await _vm.Vault.SaveReplyAsync(new Core.Vault.VaultReply
        {
            Server = VmWorld.Origin.Value, Id = "k1", LetterId = "x9", Text = "t", CreatedAt = M.Now,
        });

        _vm.Dialogs.ConfirmAnswer = false;
        await vm.DeleteSentReplyCommand.ExecuteAsync(vm.SentReplies[0]);
        Assert.Equal(_vm.I18n[LocaleKeys.ReplyDeleteConfirmTitle], _vm.Dialogs.LastConfirm!.Value.Title);
        Assert.Empty(_vm.Requests("DELETE", "/api/v1/replies/r1"));

        _vm.Dialogs.ConfirmAnswer = true;
        _vm.On("DELETE", "/api/v1/replies/r1", _ =>
        {
            _vm.OnJson("GET", "/api/v1/letters/inbox", both with { SentReplies = [both.SentReplies[1]] }, HzJsonContext.Default.InboxResponse);
            return Responses.NoContent();
        });
        await vm.DeleteSentReplyCommand.ExecuteAsync(vm.SentReplies[0]);

        Assert.Equal("r2", Assert.Single(vm.SentReplies).Reply.Id);
        Assert.Equal(LocaleKeys.ReplyDeleted, vm.NoticeKey);
        Assert.Null(vm.ErrorKey);
        Assert.False(await _vm.Vault.ContainsReplyAsync(VmWorld.Origin, "k1"));
    }

    /// <summary>A server from before the route answers "not found", as for a reply that is already gone: only the list
    /// tells the two apart, and nothing is called deleted that is still there.</summary>
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task Not_found_is_a_deletion_only_when_the_reply_is_gone_from_the_list(bool gone)
    {
        var inbox = M.Inbox() with { SentReplies = [M.SentReply("r1", "x9")] };
        _vm.OnJson("GET", "/api/v1/letters/inbox", inbox, HzJsonContext.Default.InboxResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        if (gone)
        {
            _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(), HzJsonContext.Default.InboxResponse);
        }

        await vm.DeleteSentReplyCommand.ExecuteAsync(vm.SentReplies[0]);

        Assert.Single(_vm.Requests("DELETE", "/api/v1/replies/r1"));
        Assert.Equal(gone ? 0 : 1, vm.SentReplies.Count);
        Assert.Equal(gone ? LocaleKeys.ReplyDeleted : null, vm.NoticeKey);
        Assert.Null(vm.ErrorKey);
        Assert.Equal(gone ? null : _vm.I18n[LocaleKeys.ErrorNotFound], _vm.Dialogs.LastAlert?.Message);
    }

    /// <summary>The replies are far below the page's error line, so a failure is said in a dialog; the buttons that stay
    /// from before the connection dropped are never silent.</summary>
    [Fact]
    public async Task A_failed_deletion_is_said_in_a_dialog_also_when_offline()
    {
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox() with { SentReplies = [M.SentReply("r1", "x9")] }, HzJsonContext.Default.InboxResponse);
        _vm.OnError("DELETE", "/api/v1/replies/r1", HttpStatusCode.InternalServerError, "INTERNAL");
        var vm = Create();
        await vm.OnAppearingAsync();

        await vm.DeleteSentReplyCommand.ExecuteAsync(vm.SentReplies[0]);
        Assert.Equal((_vm.I18n[LocaleKeys.ReplyDeleteFailedTitle], _vm.I18n[LocaleKeys.ErrorInternal]), _vm.Dialogs.LastAlert);
        Assert.Null(vm.ErrorKey);
        Assert.Single(vm.SentReplies);

        _vm.Unreachable = true;
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.True(vm.IsOffline);
        await vm.DeleteSentReplyCommand.ExecuteAsync(vm.SentReplies[0]);
        Assert.Equal(_vm.I18n[LocaleKeys.CommonOffline], _vm.Dialogs.LastAlert!.Value.Message);
    }

    [Fact]
    public async Task Older_sent_replies_follow_step_by_step()
    {
        static SentReplyDto[] Many(int count) => [.. Enumerable.Range(0, count).Select(n => M.SentReply($"r{n}", $"x{n}"))];
        void Answer(int count) =>
            _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox() with { SentReplies = Many(count) }, HzJsonContext.Default.InboxResponse);
        Answer(50);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.HasOlderReplies);
        Assert.Contains("sentLimit=50", _vm.Requests("GET", "/api/v1/letters/inbox")[^1].Uri.Query, StringComparison.Ordinal);

        Answer(70);
        await vm.ShowOlderRepliesCommand.ExecuteAsync(null);
        Assert.Contains("sentLimit=100", _vm.Requests("GET", "/api/v1/letters/inbox")[^1].Uri.Query, StringComparison.Ordinal);
        Assert.Equal(70, vm.SentReplies.Count);
        Assert.False(vm.HasOlderReplies);
    }

    /// <summary>A server from before the longer list refuses more than 50: the first step stays, and is not offered again.</summary>
    [Fact]
    public async Task An_older_server_keeps_the_newest_sent_replies()
    {
        var fifty = M.Inbox() with { SentReplies = [.. Enumerable.Range(0, 50).Select(n => M.SentReply($"r{n}", $"x{n}"))] };
        _vm.On("GET", "/api/v1/letters/inbox", request => request.RequestUri!.Query.Contains("sentLimit=50", StringComparison.Ordinal)
            ? Responses.Json(HttpStatusCode.OK, JsonSerializer.Serialize(fifty, HzJsonContext.Default.InboxResponse))
            : Responses.Error(HttpStatusCode.UnprocessableEntity, "VALIDATION_FAILED"));
        var vm = Create();
        await vm.OnAppearingAsync();

        await vm.ShowOlderRepliesCommand.ExecuteAsync(null);

        Assert.Equal(50, vm.SentReplies.Count);
        Assert.False(vm.HasOlderReplies);
        Assert.Null(vm.ErrorKey);
    }

    [Fact]
    public async Task Offline_shows_the_vault_copy()
    {
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "보관될 편지")), HzJsonContext.Default.InboxResponse);
        var vm = Create();
        await vm.OnAppearingAsync();

        _vm.Unreachable = true;
        await vm.RefreshCommand.ExecuteAsync(null);

        Assert.True(vm.IsOffline);
        Assert.Equal(LocaleKeys.VaultOfflineNotice, vm.NoticeKey);
        Assert.Null(vm.ErrorKey);
        var letter = Assert.Single(vm.Letters);
        Assert.True(letter.IsFromVault);
        Assert.Equal("보관될 편지", letter.Text);

        // Back online (a refresh, or the resync the session router sends): the keepsake notice goes with the copy.
        _vm.Unreachable = false;
        _vm.Publish(new HzResync(Synthetic: true));
        await Task.Delay(20);
        Assert.False(vm.IsOffline);
        Assert.Null(vm.NoticeKey);
        Assert.False(Assert.Single(vm.Letters).IsFromVault);
    }

    [Fact]
    public async Task A_letter_the_server_hides_leaves_the_vault_until_it_is_shown_again()
    {
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "보관될 편지")), HzJsonContext.Default.InboxResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        await _vm.Vault.SaveReplyAsync(new Core.Vault.VaultReply
        {
            Server = VmWorld.Origin.Value, Id = "r1", LetterId = "l1", Text = "간직한 답장", CreatedAt = M.Now,
        });

        // A moderator raises its risk: the server hides it, so the vault drops its text and the offline inbox and
        // the export no longer show it.
        _vm.OnJson("GET", "/api/v1/letters/inbox",
            M.Inbox(M.InboxLetter("l1", "보관될 편지") with { Masked = true, ProcessedText = null, RiskLevel = RiskLevel.Sensitive }),
            HzJsonContext.Default.InboxResponse);
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Null(await _vm.Vault.GetLetterAsync(VmWorld.Origin, "l1"));
        Assert.DoesNotContain("보관될 편지", await _vm.Vault.ExportMarkdownAsync("ko_KR"), StringComparison.Ordinal);
        _vm.Unreachable = true;
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.True(vm.IsOffline);
        Assert.Empty(vm.Letters);

        // Cleared again: the letter is kept anew, with the reply kept for it.
        _vm.Unreachable = false;
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "보관될 편지")), HzJsonContext.Default.InboxResponse);
        await vm.RefreshCommand.ExecuteAsync(null);
        var entry = await _vm.Vault.GetLetterAsync(VmWorld.Origin, "l1");
        Assert.Equal("보관될 편지", entry!.Letter.ProcessedText);
        Assert.Single(entry.Replies);
    }

    [Fact]
    public async Task Reply_delivered_refreshes_and_shows_the_notice_anew_for_each_reply()
    {
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(), HzJsonContext.Default.InboxResponse);
        var vm = Create();
        var notices = new List<string?>();
        vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(InboxViewModel.NoticeText))
            {
                notices.Add(vm.NoticeKey);
            }
        };
        HzReplyDelivered Delivered(string reply) => new(new ReplyDelivered { DeliveredAt = M.Now, LetterId = "l1", ReplyId = reply });
        await vm.OnAppearingAsync();

        _vm.Publish(Delivered("r1"));
        _vm.Publish(Delivered("r2"));
        await Task.Delay(20);

        Assert.Equal(3, _vm.Requests("GET", "/api/v1/letters/inbox").Count);
        // The screen announces its notice whenever the text changes to one, so the second reply's notice is a change
        // too; the view model says nothing itself (the notice would be heard twice).
        Assert.Equal([LocaleKeys.LetterNewReplyArrived, null, LocaleKeys.LetterNewReplyArrived], notices);
        Assert.Empty(_vm.Accessibility.Announced);
        Assert.Equal(LocaleKeys.LetterNewReplyArrived, vm.NoticeKey);
    }

    [Fact]
    public async Task Notice_parameter_and_errors()
    {
        _vm.OnError("GET", "/api/v1/letters/inbox", HttpStatusCode.InternalServerError, "INTERNAL");
        var vm = Create();
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.Notice] = LocaleKeys.InboxReplySubmittedSuccess });

        await vm.OnAppearingAsync();

        Assert.Equal(LocaleKeys.InboxReplySubmittedSuccess, vm.NoticeKey);
        Assert.Equal(LocaleKeys.ErrorInternal, vm.ErrorKey);
        Assert.False(vm.IsOffline);
    }

    [Fact]
    public async Task Each_visit_reloads_and_a_notice_lasts_one_visit()
    {
        // A moderator's decision on the author's own letter arrives through no live event: the next visit shows it.
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "편지", LetterStatus.Pending)), HzJsonContext.Default.InboxResponse);
        var vm = Create();
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.Notice] = LocaleKeys.LetterSubmitSuccess });
        await vm.OnAppearingAsync();
        Assert.Equal(LocaleKeys.LetterSubmitSuccess, vm.NoticeKey);
        vm.OnDisappearing();

        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "편지", LetterStatus.Approved)), HzJsonContext.Default.InboxResponse);
        await vm.OnAppearingAsync();

        Assert.Equal(2, _vm.Requests("GET", "/api/v1/letters/inbox").Count);
        Assert.Equal(_vm.I18n[LocaleKeys.StatusApproved], vm.Letters[0].StatusText);
        Assert.Null(vm.NoticeKey);
    }

    [Fact]
    public async Task A_refresh_keeps_unchanged_rows_and_replaces_a_changed_one()
    {
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "편지"), M.InboxLetter("l2", "두 번째 편지", LetterStatus.Pending)), HzJsonContext.Default.InboxResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        var (l1, l2) = (vm.Letters[0], vm.Letters[1]);

        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "편지"), M.InboxLetter("l2", "두 번째 편지", LetterStatus.Approved)), HzJsonContext.Default.InboxResponse);
        await vm.RefreshCommand.ExecuteAsync(null);

        Assert.Same(l1, vm.Letters[0]);
        Assert.NotSame(l2, vm.Letters[1]);
        Assert.Equal(_vm.I18n[LocaleKeys.StatusApproved], vm.Letters[1].StatusText);
    }

    [Fact]
    public async Task A_masked_letter_says_it_waits_for_review_only_while_pending()
    {
        // Under the AI fail-safe every letter is held SENSITIVE and PENDING: it waits, it was not routed away.
        var inbox = M.Inbox(
            M.InboxLetter("l1", "편지", LetterStatus.Pending) with { Masked = true, ProcessedText = null, RiskLevel = RiskLevel.Sensitive },
            M.InboxLetter("l2", "편지", LetterStatus.RoutedToSupport) with { Masked = true, ProcessedText = null, RiskLevel = RiskLevel.High });
        _vm.OnJson("GET", "/api/v1/letters/inbox", inbox, HzJsonContext.Default.InboxResponse);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.Equal(_vm.I18n[LocaleKeys.LetterMaskedPending], vm.Letters[0].Excerpt);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterMasked], vm.Letters[1].Excerpt);
    }

    [Fact]
    public async Task A_masked_counselor_pool_letter_says_a_counselor_reads_it_never_the_peer_wording()
    {
        // Someone aged 14 to 17: the letter waits for a counselor, not for moderation, and once answered its card never
        // says it was routed away from peers.
        var inbox = M.Inbox(
            M.InboxLetter("l1", "편지", LetterStatus.Pending) with
            {
                Masked = true, ProcessedText = null, RiskLevel = RiskLevel.Sensitive, Pool = LetterPool.Counselor,
            },
            M.InboxLetter("l2", "편지", LetterStatus.Approved) with
            {
                Masked = true, ProcessedText = null, RiskLevel = RiskLevel.Sensitive, Pool = LetterPool.Counselor,
            },
            M.InboxLetter("l3", "편지", LetterStatus.RoutedToSupport) with
            {
                Masked = true, ProcessedText = null, RiskLevel = RiskLevel.High, Pool = LetterPool.Counselor,
            });
        _vm.OnJson("GET", "/api/v1/letters/inbox", inbox, HzJsonContext.Default.InboxResponse);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.Equal(_vm.I18n[LocaleKeys.LetterMaskedCounselorPending], vm.Letters[0].Excerpt);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterMaskedCounselor], vm.Letters[1].Excerpt);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterMaskedCounselor], vm.Letters[2].Excerpt);
        string[] peerWording = [_vm.I18n[LocaleKeys.LetterMaskedPending], _vm.I18n[LocaleKeys.LetterMasked]];
        Assert.All(vm.Letters, letter => Assert.DoesNotContain(letter.Excerpt, peerWording));
    }

    [Theory]
    [InlineData(LetterStatus.Pending, null, LocaleKeys.LetterMaskedPending)]
    [InlineData(LetterStatus.Approved, null, LocaleKeys.LetterMasked)]
    [InlineData(LetterStatus.Pending, LetterPool.Peer, LocaleKeys.LetterMaskedPending)]
    [InlineData(LetterStatus.Pending, LetterPool.Unrecognized, LocaleKeys.LetterMaskedPending)]
    [InlineData(LetterStatus.Pending, LetterPool.Counselor, LocaleKeys.LetterMaskedCounselorPending)]
    [InlineData(LetterStatus.Approved, LetterPool.Counselor, LocaleKeys.LetterMaskedCounselor)]
    [InlineData(LetterStatus.RoutedToSupport, LetterPool.Counselor, LocaleKeys.LetterMaskedCounselor)]
    [InlineData(LetterStatus.Rejected, LetterPool.Counselor, LocaleKeys.LetterMaskedCounselor)]
    public void The_masked_notice_follows_the_pool_and_the_status(LetterStatus status, LetterPool? pool, string expected) =>
        Assert.Equal(expected, LabelKeys.MaskedNotice(status, pool));

    [Fact]
    public async Task A_masked_letters_card_shows_no_reply_count()
    {
        // As on the web. The server sends the real count even for a masked letter (one masked after replies arrived).
        var inbox = M.Inbox(
            M.InboxLetter("l1", "편지", LetterStatus.Approved, replies: 2) with { Masked = true, ProcessedText = null, RiskLevel = RiskLevel.Sensitive },
            M.InboxLetter("l2", "보이는 편지", LetterStatus.Approved, replies: 2));
        _vm.OnJson("GET", "/api/v1/letters/inbox", inbox, HzJsonContext.Default.InboxResponse);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.False(vm.Letters[0].ShowsReplyCount);
        Assert.True(vm.Letters[1].ShowsReplyCount);
    }

    [Fact]
    public async Task A_counselor_pool_letters_card_counts_replies_without_a_resonance_meter()
    {
        // Counselors answer it: "2" replies, never "2 / 7". A peer letter (and any letter from an older server, which
        // sends no pool) keeps its meter.
        var inbox = M.Inbox(
            M.InboxLetter("l1", "상담가가 답할 편지", LetterStatus.Approved, replies: 2) with { Pool = LetterPool.Counselor },
            M.InboxLetter("l2", "동료가 답할 편지", LetterStatus.Approved, replies: 2) with { Pool = LetterPool.Peer },
            M.InboxLetter("l3", "예전 서버의 편지", LetterStatus.Approved, replies: 2));
        _vm.OnJson("GET", "/api/v1/letters/inbox", inbox, HzJsonContext.Default.InboxResponse);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.True(vm.Letters[0].IsCounselorPool);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.CommentBadge, ("count", 2L)), vm.Letters[0].ReplyCountText);
        Assert.False(vm.Letters[1].IsCounselorPool);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ResonanceMeterLabel, ("current", 2L), ("max", 7)), vm.Letters[1].ReplyCountText);
        Assert.False(vm.Letters[2].IsCounselorPool);
        Assert.Equal(vm.Letters[1].ReplyCountText, vm.Letters[2].ReplyCountText);
    }

    [Fact]
    public async Task A_letter_moved_to_the_counselor_pool_gets_a_new_card()
    {
        // The upgrade moves a minor's letters to the counselor pool: the card is replaced, not kept with its meter.
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "편지", replies: 1)), HzJsonContext.Default.InboxResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        var first = vm.Letters[0];

        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "편지", replies: 1) with { Pool = LetterPool.Counselor }),
            HzJsonContext.Default.InboxResponse);
        await vm.RefreshCommand.ExecuteAsync(null);

        Assert.NotSame(first, vm.Letters[0]);
        Assert.True(vm.Letters[0].IsCounselorPool);
    }
}

public sealed class LetterDetailViewModelTests : IDisposable
{
    private const string LetterId = "l1";

    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    [Fact]
    public async Task Received_reply_starts_translated_but_keeps_the_original_for_saving()
    {
        var reply = M.Reply("r1") with { AutoTranslation = new ContentTranslationView { TranslatedText = "번역" } };
        var vm = await OpenAsync(M.Detail(LetterId, replies: [reply]));
        var item = Assert.Single(vm.Replies);
        Assert.Equal("번역", item.Translation.DisplayText);
        Assert.Equal(reply.CoachedText, item.Text);
        await item.Translation.ToggleCommand.ExecuteAsync(null);
        Assert.Equal(reply.CoachedText, item.Translation.DisplayText);
        Assert.Empty(_vm.Requests("POST", "/api/v1/translations"));
    }

    private async Task<LetterDetailViewModel> OpenAsync(LetterDetailResponse? detail = null)
    {
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", detail ?? M.Detail(LetterId), HzJsonContext.Default.LetterDetailResponse);
        var vm = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await vm.OnAppearingAsync();
        return vm;
    }

    [Fact]
    public async Task Only_the_users_own_reply_can_be_deleted_and_the_inbox_opens_then()
    {
        var mine = M.Reply("r1") with { IsMine = true };
        var vm = await OpenAsync(M.Detail(LetterId, author: false, replies: [mine, M.Reply("r2")]));
        Assert.True(vm.Replies[0].CanDelete);
        Assert.False(vm.Replies[1].CanDelete);
        await vm.DeleteReplyCommand.ExecuteAsync(vm.Replies[1]);
        Assert.Null(_vm.Dialogs.LastConfirm);

        // A failure keeps the page, and is said in a dialog.
        _vm.OnError("DELETE", "/api/v1/replies/r1", HttpStatusCode.InternalServerError, "INTERNAL");
        await vm.DeleteReplyCommand.ExecuteAsync(vm.Replies[0]);
        Assert.Equal((_vm.I18n[LocaleKeys.ReplyDeleteFailedTitle], _vm.I18n[LocaleKeys.ErrorInternal]), _vm.Dialogs.LastAlert);
        Assert.Null(vm.ErrorKey);
        Assert.Empty(_vm.Navigator.Calls);

        _vm.OnNoContent("DELETE", "/api/v1/replies/r1");
        await vm.DeleteReplyCommand.ExecuteAsync(vm.Replies[0]);
        Assert.Equal((AppRoutes.Inbox, true), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.Equal(LocaleKeys.ReplyDeleted, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    [Fact]
    public async Task Feedback_on_a_reply_its_writer_deleted_reads_the_letter_again()
    {
        var vm = await OpenAsync(M.Detail(LetterId, replies: [M.Reply("r1")]));
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", M.Detail(LetterId), HzJsonContext.Default.LetterDetailResponse);

        await vm.SendFeedbackCommand.ExecuteAsync(vm.Replies[0]);

        Assert.Single(_vm.Requests("POST", "/api/v1/replies/r1/feedback"));
        Assert.Empty(vm.Replies);
        Assert.Null(vm.ErrorKey);
        Assert.Null(vm.NoticeKey);
    }

    [Theory]
    [InlineData(LetterStatus.Pending, RiskLevel.Sensitive, LocaleKeys.LetterMaskedPending, false)]
    [InlineData(LetterStatus.Approved, RiskLevel.Sensitive, LocaleKeys.LetterMasked, true)]
    [InlineData(LetterStatus.RoutedToSupport, RiskLevel.High, LocaleKeys.LetterMasked, true)]
    [InlineData(LetterStatus.Rejected, RiskLevel.Blocked, LocaleKeys.LetterMasked, true)]
    public async Task A_masked_letter_shows_only_the_notice_for_its_status(LetterStatus status, RiskLevel risk, string noticeKey,
        bool peerRepliesClosed)
    {
        // As on the web: no letter card, view modes, resonance meter (the server still reports canExpand) or passage
        // comments. Only a letter still waiting for review says so, and only its replies are not closed to peers.
        // The raw text proves the view modes stay hidden even if a server sent one.
        var vm = await OpenAsync(M.Detail(LetterId, resonance: M.Resonance(0, 7)) with
        {
            Masked = true, ProcessedText = null, RawText = "원래 편지예요.", Replies = [], Comments = [], Status = status, RiskLevel = risk,
        });

        Assert.True(vm.IsMasked);
        Assert.Equal(_vm.I18n[noticeKey], vm.MaskedText);
        Assert.False(vm.IsProcessedMode);
        Assert.False(vm.IsRawMode);
        Assert.False(vm.IsCompareMode);
        Assert.False(vm.ShowsViewModes);
        Assert.True(vm.CanExpand);
        Assert.False(vm.ShowsResonance);
        Assert.False(vm.ShowsComments);
        Assert.Equal(peerRepliesClosed, vm.ArePeerRepliesClosed);
        Assert.Equal(!peerRepliesClosed, vm.ShowsNoRepliesYet);
    }

    [Theory]
    [InlineData(LetterStatus.Pending, LocaleKeys.LetterMaskedCounselorPending)]
    [InlineData(LetterStatus.Approved, LocaleKeys.LetterMaskedCounselor)]
    [InlineData(LetterStatus.RoutedToSupport, LocaleKeys.LetterMaskedCounselor)]
    public async Task A_masked_counselor_pool_letter_never_shows_the_peer_wording_above_a_counselor_reply(LetterStatus status,
        string noticeKey)
    {
        var vm = await OpenAsync(M.Detail(LetterId, replies: [M.Reply("r1") with { FromCounselor = true }]) with
        {
            Masked = true, ProcessedText = null, RawText = null, Comments = [], Status = status, RiskLevel = RiskLevel.Sensitive,
            Pool = LetterPool.Counselor,
        });

        Assert.True(vm.IsMasked);
        Assert.True(vm.IsCounselorPool);
        Assert.Equal(_vm.I18n[noticeKey], vm.MaskedText);
        Assert.NotEqual(_vm.I18n[LocaleKeys.LetterMaskedPending], vm.MaskedText);
        Assert.NotEqual(_vm.I18n[LocaleKeys.LetterMasked], vm.MaskedText);
    }

    [Fact]
    public async Task An_unmasked_letter_shows_its_meter_and_comments_and_says_when_no_reply_arrived_yet()
    {
        var vm = await OpenAsync();

        Assert.False(vm.IsMasked);
        Assert.True(vm.ShowsViewModes);
        Assert.True(vm.ShowsResonance);
        Assert.True(vm.ShowsComments);
        Assert.False(vm.ArePeerRepliesClosed);
        Assert.True(vm.ShowsNoRepliesYet);

        // Only the replies change (same status, still unmasked).
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", M.Detail(LetterId, replies: [M.Reply("r1")]), HzJsonContext.Default.LetterDetailResponse);
        await vm.LoadCommand.ExecuteAsync(null);

        Assert.True(vm.HasReplies);
        Assert.False(vm.ShowsNoRepliesYet);
        Assert.Contains(nameof(vm.ShowsNoRepliesYet), raised);
    }

    [Fact]
    public async Task A_pending_letter_routed_to_support_closes_peer_replies_on_the_next_load()
    {
        var vm = await OpenAsync(M.Detail(LetterId) with
        {
            Masked = true, ProcessedText = null, RawText = null, Status = LetterStatus.Pending, RiskLevel = RiskLevel.Sensitive,
        });
        Assert.False(vm.ArePeerRepliesClosed);
        Assert.True(vm.ShowsNoRepliesYet);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        // Still masked, so only the status changes.
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", M.Detail(LetterId) with
        {
            Masked = true, ProcessedText = null, RawText = null, Status = LetterStatus.RoutedToSupport, RiskLevel = RiskLevel.Sensitive,
        }, HzJsonContext.Default.LetterDetailResponse);
        await vm.LoadCommand.ExecuteAsync(null);

        Assert.Equal(_vm.I18n[LocaleKeys.LetterMasked], vm.MaskedText);
        Assert.True(vm.ArePeerRepliesClosed);
        Assert.False(vm.ShowsNoRepliesYet);
        string[] dependents = [nameof(vm.MaskedText), nameof(vm.ArePeerRepliesClosed), nameof(vm.ShowsNoRepliesYet)];
        Assert.All(dependents, name => Assert.Contains(name, raised));
    }

    [Fact]
    public async Task Falling_back_to_the_vault_copy_hides_the_meter_and_the_view_modes()
    {
        var vm = await OpenAsync();
        Assert.True(vm.ShowsResonance);
        Assert.True(vm.ShowsViewModes);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        _vm.Unreachable = true;
        await vm.LoadCommand.ExecuteAsync(null);

        Assert.True(vm.IsOffline);
        Assert.False(vm.ShowsResonance);
        Assert.False(vm.ShowsViewModes);
        Assert.Contains(nameof(vm.ShowsResonance), raised);
        Assert.Contains(nameof(vm.ShowsViewModes), raised);
    }

    [Fact]
    public async Task A_letter_a_moderator_unmasks_shows_everything_again_on_the_next_load()
    {
        // Approved without lowering its risk: still masked and closed to peers.
        var vm = await OpenAsync(M.Detail(LetterId) with
        {
            Masked = true, ProcessedText = null, RawText = null, Status = LetterStatus.Approved, RiskLevel = RiskLevel.Sensitive,
        });
        Assert.True(vm.ArePeerRepliesClosed);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        // The moderator lowers the risk to NORMAL. Only the masking changes, and the page reloads in place, so the
        // bindings need every change notification.
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", M.Detail(LetterId), HzJsonContext.Default.LetterDetailResponse);
        await vm.LoadCommand.ExecuteAsync(null);

        Assert.False(vm.IsMasked);
        Assert.True(vm.ShowsViewModes);
        Assert.True(vm.ShowsResonance);
        Assert.True(vm.ShowsComments);
        Assert.False(vm.ArePeerRepliesClosed);
        Assert.True(vm.ShowsNoRepliesYet);
        string[] dependents =
        [
            nameof(vm.ShowsViewModes), nameof(vm.ShowsResonance), nameof(vm.ShowsComments), nameof(vm.ArePeerRepliesClosed),
            nameof(vm.ShowsNoRepliesYet),
        ];
        Assert.All(dependents, name => Assert.Contains(name, raised));
    }

    // ---- the counselor pool (a letter of someone aged 14 to 17) ----

    [Fact]
    public async Task A_counselor_pool_letter_has_no_resonance_meter_or_expansion_and_says_a_counselor_answers()
    {
        // Even a server answer that offered the expansion is not believed for it.
        var vm = await OpenAsync(M.Detail(LetterId, resonance: M.Resonance(0, 7, canExpand: true)) with { Pool = LetterPool.Counselor });

        Assert.True(vm.IsCounselorPool);
        Assert.False(vm.IsMasked);
        Assert.False(vm.ShowsResonance);
        Assert.False(vm.CanExpand);
        Assert.True(vm.ShowsComments);
        Assert.False(vm.ShowsNoRepliesYet);
        Assert.False(vm.ArePeerRepliesClosed);
        Assert.True(vm.ShowsCounselorPoolNote);

        await vm.ExpandCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Requests("POST", $"/api/v1/letters/{LetterId}/expand"));
    }

    [Theory]
    [InlineData(LetterStatus.Pending, RiskLevel.Sensitive)]
    [InlineData(LetterStatus.Approved, RiskLevel.Sensitive)]
    [InlineData(LetterStatus.RoutedToSupport, RiskLevel.High)]
    public async Task A_masked_counselor_pool_letter_never_talks_about_peers(LetterStatus status, RiskLevel risk)
    {
        var vm = await OpenAsync(M.Detail(LetterId) with
        {
            Masked = true, ProcessedText = null, RawText = null, Status = status, RiskLevel = risk, Pool = LetterPool.Counselor,
        });

        Assert.True(vm.IsMasked);
        Assert.False(vm.ArePeerRepliesClosed);
        Assert.False(vm.ShowsNoRepliesYet);
        Assert.True(vm.ShowsCounselorPoolNote);
        Assert.False(vm.ShowsResonance);
    }

    [Fact]
    public async Task A_counselors_reply_carries_the_counselor_badge_and_ends_the_waiting_note()
    {
        var vm = await OpenAsync(M.Detail(LetterId) with { Pool = LetterPool.Counselor });
        Assert.True(vm.ShowsCounselorPoolNote);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", M.Detail(LetterId, replies: [M.Reply("r1") with { FromCounselor = true }]) with
        {
            Pool = LetterPool.Counselor,
        }, HzJsonContext.Default.LetterDetailResponse);
        await vm.LoadCommand.ExecuteAsync(null);

        var reply = Assert.Single(vm.Replies);
        Assert.True(reply.IsFromCounselor);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterCounselorReplyTitle], reply.BadgeText);
        Assert.True(reply.CanGiveFeedback);
        Assert.False(vm.ShowsCounselorPoolNote);
        Assert.Contains(nameof(vm.ShowsCounselorPoolNote), raised);
    }

    [Theory]
    [InlineData(LetterStatus.Pending, LetterStatus.Approved, RiskLevel.Sensitive)]
    [InlineData(LetterStatus.RoutedToSupport, LetterStatus.RoutedToSupport, RiskLevel.High)]
    public async Task A_masked_counselor_pool_letter_shows_the_counselors_reply_and_keeps_its_text_hidden(LetterStatus before,
        LetterStatus after, RiskLevel risk)
    {
        // The server gives the writer a counselor's delivered reply even while the letter is masked (every letter is
        // SENSITIVE while no AI is set up; a HIGH one is routed to support): the reply is listed with the counselor badge
        // and ends the waiting note, while the letter's own text, meter and passage comments stay hidden.
        LetterDetailResponse Masked(LetterStatus status, IReadOnlyList<ReplyView> replies) =>
            M.Detail(LetterId, replies: replies, resonance: M.Resonance(replies.Count, 7)) with
            {
                Masked = true, ProcessedText = null, RawText = null, Status = status, RiskLevel = risk, Pool = LetterPool.Counselor,
            };
        var vm = await OpenAsync(Masked(before, []));
        Assert.True(vm.ShowsCounselorPoolNote);
        Assert.Empty(vm.Replies);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", Masked(after, [M.Reply("r1") with { FromCounselor = true }]),
            HzJsonContext.Default.LetterDetailResponse);
        await vm.LoadCommand.ExecuteAsync(null);

        Assert.True(vm.IsMasked);
        var reply = Assert.Single(vm.Replies);
        Assert.True(reply.IsFromCounselor);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterCounselorReplyTitle], reply.BadgeText);
        Assert.Equal(M.Reply("r1").CoachedText, reply.Text);
        Assert.True(reply.CanGiveFeedback);
        Assert.True(vm.HasReplies);
        Assert.False(vm.ShowsCounselorPoolNote);
        Assert.Contains(nameof(vm.ShowsCounselorPoolNote), raised);
        Assert.False(vm.ShowsNoRepliesYet);
        Assert.False(vm.ArePeerRepliesClosed);
        Assert.False(vm.IsProcessedMode);
        Assert.False(vm.ShowsViewModes);
        Assert.False(vm.ShowsResonance);
        Assert.False(vm.ShowsComments);
        Assert.Equal(string.Empty, vm.ProcessedText);
    }

    [Fact]
    public async Task A_letter_from_an_older_server_or_of_a_pool_this_build_does_not_know_is_a_peer_letter()
    {
        // No pool and no fromCounselor (an older server), or a pool a newer server added: today's peer page.
        var older = JsonSerializer.Serialize(M.Detail(LetterId, replies: [M.Reply("r1")]), HzJsonContext.Default.LetterDetailResponse);
        Assert.DoesNotContain("\"pool\"", older, StringComparison.Ordinal);
        Assert.DoesNotContain("fromCounselor", older, StringComparison.Ordinal);
        _vm.On("GET", $"/api/v1/letters/{LetterId}", _ => Responses.Json(HttpStatusCode.OK, older));
        var vm = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await vm.OnAppearingAsync();

        Assert.True(vm.IsLoaded);
        Assert.False(vm.IsCounselorPool);
        Assert.True(vm.ShowsResonance);
        Assert.True(vm.CanExpand);
        Assert.False(vm.ShowsCounselorPoolNote);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterPeerReplyTitle], Assert.Single(vm.Replies).BadgeText);

        var peer = JsonSerializer.Serialize(M.Detail(LetterId) with { Pool = LetterPool.Peer }, HzJsonContext.Default.LetterDetailResponse);
        Assert.Contains("\"pool\":\"PEER\"", peer, StringComparison.Ordinal);
        var newer = peer.Replace("\"pool\":\"PEER\"", "\"pool\":\"MENTOR\"", StringComparison.Ordinal);
        _vm.On("GET", $"/api/v1/letters/{LetterId}", _ => Responses.Json(HttpStatusCode.OK, newer));
        await vm.LoadCommand.ExecuteAsync(null);
        Assert.Null(vm.ErrorKey);
        Assert.False(vm.IsCounselorPool);
        Assert.True(vm.ShowsResonance);
    }

    [Fact]
    public async Task Opening_another_letter_forgets_the_counselor_pool_of_the_last_one()
    {
        var vm = await OpenAsync(M.Detail(LetterId) with { Pool = LetterPool.Counselor });
        Assert.True(vm.IsCounselorPool);

        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = "l2" });

        Assert.False(vm.IsCounselorPool);
    }

    [Fact]
    public async Task Shows_text_status_and_the_resonance_meter_and_expands_7_to_15()
    {
        var vm = await OpenAsync();

        Assert.True(vm.IsAuthor);
        Assert.True(vm.HasRawText);
        Assert.Equal(7, vm.ResonanceNodes.Count);
        Assert.Equal(2, vm.ResonanceNodes.Count(n => n.IsFilled));
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ResonanceMeterLabel, ("current", 2), ("max", 7)), vm.MeterText);
        Assert.Contains("7.83Hz", vm.ResonanceNodes[0].Title, StringComparison.Ordinal);
        Assert.True(vm.CanExpand);

        _vm.OnJson("POST", $"/api/v1/letters/{LetterId}/expand", new ExpandResponse { Changed = true, LetterId = LetterId, MaxReplies = 15 },
            HzJsonContext.Default.ExpandResponse);
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", M.Detail(LetterId, resonance: M.Resonance(2, 15, canExpand: false, expanded: true)),
            HzJsonContext.Default.LetterDetailResponse);
        await vm.ExpandCommand.ExecuteAsync(null);

        Assert.Equal(15, vm.ResonanceNodes.Count);
        Assert.True(vm.IsExpanded);
        Assert.False(vm.CanExpand);
    }

    [Fact]
    public async Task Resonance_copy_states_the_letters_cap_and_the_live_expanded_cap()
    {
        // Caps unlike the factory 7 → 15, as an administrator may set them.
        var vm = await OpenAsync(M.Detail(LetterId, resonance: M.Resonance(2, 5) with { DefaultMaxReplies = 5, ExpandedMaxReplies = 9 }));

        Assert.Equal(_vm.I18n.Format(LocaleKeys.ResonanceDefaultDesc, ("max", 5), ("expandedMaxReplies", 9)), vm.DefaultDescText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ResonanceExpandButton, ("expandedMaxReplies", 9)), vm.ExpandButtonText);
        Assert.Contains("9", vm.ExpandButtonText, StringComparison.Ordinal);

        _vm.OnJson("POST", $"/api/v1/letters/{LetterId}/expand", new ExpandResponse { Changed = true, LetterId = LetterId, MaxReplies = 9 },
            HzJsonContext.Default.ExpandResponse);
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}",
            M.Detail(LetterId, resonance: M.Resonance(2, 9, canExpand: false, expanded: true) with { DefaultMaxReplies = 5, ExpandedMaxReplies = 9 }),
            HzJsonContext.Default.LetterDetailResponse);
        await vm.ExpandCommand.ExecuteAsync(null);

        Assert.Equal(_vm.I18n.Format(LocaleKeys.ResonanceExpandedDesc, ("max", 9)), vm.ExpandedDescText);
        _vm.I18n.SetLocale("en_US");
        Assert.Equal("The writer chose to receive up to 9 replies.", vm.ExpandedDescText);
        string[] texts = [vm.DefaultDescText, vm.ExpandedDescText, vm.ExpandButtonText];
        Assert.All(texts, text => Assert.DoesNotContain("{", text, StringComparison.Ordinal));
    }

    [Fact]
    public async Task Own_letter_is_kept_and_reply_or_comment_keep_is_opt_in()
    {
        var vm = await OpenAsync(M.Detail(LetterId, replies: [M.Reply("r1")], comments: [M.Comment("c1")]));
        var entry = await _vm.Vault.GetLetterAsync(VmWorld.Origin, LetterId);
        Assert.NotNull(entry);
        Assert.Empty(entry!.Replies);
        Assert.False(vm.Replies[0].IsKept);

        await vm.ToggleKeepReplyCommand.ExecuteAsync(vm.Replies[0]);
        await vm.ToggleKeepCommentCommand.ExecuteAsync(vm.Comments[0]);

        entry = await _vm.Vault.GetLetterAsync(VmWorld.Origin, LetterId);
        Assert.Single(entry!.Replies);
        Assert.Single(entry.Comments);
        Assert.True(vm.Replies[0].IsKept);
        Assert.Equal(LocaleKeys.VaultKept, vm.NoticeKey);

        await vm.ToggleKeepReplyCommand.ExecuteAsync(vm.Replies[0]);
        Assert.Empty((await _vm.Vault.GetLetterAsync(VmWorld.Origin, LetterId))!.Replies);
    }

    [Fact]
    public async Task Opening_an_own_letter_the_server_hides_drops_its_vault_copy()
    {
        await OpenAsync();
        Assert.NotNull(await _vm.Vault.GetLetterAsync(VmWorld.Origin, LetterId));

        var masked = await OpenAsync(M.Detail(LetterId) with
        {
            Masked = true, ProcessedText = null, RawText = null, Status = LetterStatus.Approved, RiskLevel = RiskLevel.Sensitive,
        });

        Assert.True(masked.IsMasked);
        Assert.Null(await _vm.Vault.GetLetterAsync(VmWorld.Origin, LetterId));
        _vm.Unreachable = true;
        var offline = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        offline.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await offline.OnAppearingAsync();
        Assert.Equal(LocaleKeys.CommonOffline, offline.ErrorKey);
        Assert.Equal(string.Empty, offline.ProcessedText);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task A_page_that_comes_back_while_its_letter_loads_shows_only_the_newest_answer(bool firstFails)
    {
        var detail = M.Detail(LetterId, replies: [M.Reply("r1"), M.Reply("r2")]);
        // A copy in the vault, which a late failure would show.
        await OpenAsync(detail);
        var vm = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        Task? second = null;
        _vm.On("GET", $"/api/v1/letters/{LetterId}", _ =>
        {
            if (second is null)
            {
                // The first request is on its way when the page comes back and asks again; its answer is the later one.
                second = Task.CompletedTask;
                second = vm.OnAppearingAsync();
                second.Wait(TimeSpan.FromSeconds(10));
                if (firstFails)
                {
                    throw new HttpRequestException("connection refused");
                }
            }
            return Responses.Json(HttpStatusCode.OK, JsonSerializer.Serialize(detail, HzJsonContext.Default.LetterDetailResponse));
        });

        await vm.OnAppearingAsync();
        await second!;

        Assert.True(vm.IsLoaded);
        Assert.False(vm.IsOffline);
        Assert.Null(vm.ErrorKey);
        Assert.Null(vm.NoticeKey);
        Assert.Equal(["r1", "r2"], vm.Replies.Select(r => r.Id));
    }

    [Fact]
    public async Task Offline_reads_the_vault_copy()
    {
        var vm = await OpenAsync(M.Detail(LetterId, replies: [M.Reply("r1")]));
        await vm.ToggleKeepReplyCommand.ExecuteAsync(vm.Replies[0]);

        _vm.Unreachable = true;
        var offline = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        offline.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await offline.OnAppearingAsync();

        Assert.True(offline.IsOffline);
        Assert.Equal("정돈된 편지예요.", offline.ProcessedText);
        Assert.Single(offline.Replies);
        Assert.Null(offline.ErrorKey);
        Assert.False(offline.ShowsResonance);
        Assert.True(offline.ShowsComments);
        Assert.False(offline.ShowsNoRepliesYet);
        Assert.Equal(LocaleKeys.VaultOfflineNotice, offline.NoticeKey);

        // Back online, the session router's resync brings the server's letter (and its actions) back; a letter already
        // shown from the server is not loaded again.
        _vm.Unreachable = false;
        var loads = _vm.Requests("GET", $"/api/v1/letters/{LetterId}").Count;
        _vm.Publish(new HzResync(Synthetic: true));
        await Task.Delay(20);
        Assert.False(offline.IsOffline);
        Assert.Null(offline.NoticeKey);
        Assert.True(offline.ShowsResonance);
        Assert.Equal(loads + 1, _vm.Requests("GET", $"/api/v1/letters/{LetterId}").Count);
    }

    [Fact]
    public async Task Feedback_reply_type_comments_and_not_found()
    {
        var vm = await OpenAsync(M.Detail(LetterId, replies: [M.Reply("r1")]));
        Assert.True(vm.Replies[0].CanGiveFeedback);

        vm.Replies[0].FeltUnderstood = true;
        _vm.OnJson("POST", "/api/v1/replies/r1/feedback", new FeedbackResponse { FeedbackId = "f1", ReplyId = "r1", Reported = false },
            HzJsonContext.Default.FeedbackResponse, HttpStatusCode.Created);
        await vm.SendFeedbackCommand.ExecuteAsync(vm.Replies[0]);
        Assert.True(vm.Replies[0].FeedbackGiven);
        Assert.Contains("\"feltUnderstood\":true", _vm.Requests("POST", "/api/v1/replies/r1/feedback").Single().Body, StringComparison.Ordinal);

        _vm.OnJson("PATCH", $"/api/v1/letters/{LetterId}/reply-type", new ReplyTypeResponse { DesiredReplyType = ReplyType.Advice, LetterId = LetterId },
            HzJsonContext.Default.ReplyTypeResponse);
        vm.SelectReplyTypeCommand.Execute(vm.ReplyTypeOptions[1]);
        await Task.Delay(20);
        Assert.Contains("\"desiredReplyType\":\"ADVICE\"", _vm.Requests("PATCH", $"/api/v1/letters/{LetterId}/reply-type").Single().Body, StringComparison.Ordinal);
        Assert.Equal(LocaleKeys.LetterDesiredReplyTypeUpdated, vm.NoticeKey);

        // Refused (the per-person cap): said under the comment form, not in the page banner, and the text is kept.
        _vm.OnError("POST", $"/api/v1/letters/{LetterId}/comments", HttpStatusCode.Conflict, "COMMENT_LIMIT_REACHED");
        vm.NewCommentQuote = "천천히";
        vm.NewCommentText = "좋았어요";
        await vm.AddCommentCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.ErrorCommentLimitReached, vm.CommentErrorKey);
        Assert.True(vm.HasCommentError);
        Assert.False(vm.CommentNeedsSupport);
        Assert.Equal(_vm.I18n[LocaleKeys.ErrorCommentLimitReached], vm.CommentErrorText);
        Assert.Null(vm.ErrorKey);
        Assert.Equal("좋았어요", vm.NewCommentText);
        Assert.Equal("천천히", vm.NewCommentQuote);

        // Kept back by the server's offline crisis screen: said under the form the same way (the copy names the EXIT
        // screen), and the text is kept.
        foreach (var (code, key) in new[]
                 {
                     ("COMMENT_CRISIS_SIGNAL", LocaleKeys.ErrorCommentCrisisSignal),
                     ("COMMENT_BLOCKED", LocaleKeys.ErrorCommentBlocked),
                 })
        {
            _vm.OnError("POST", $"/api/v1/letters/{LetterId}/comments", HttpStatusCode.UnprocessableEntity, code);
            await vm.AddCommentCommand.ExecuteAsync(null);
            Assert.Equal(key, vm.CommentErrorKey);
            Assert.Equal(_vm.I18n[key], vm.CommentErrorText);
            Assert.True(vm.CommentNeedsSupport);
            Assert.Equal("좋았어요", vm.NewCommentText);
        }
        await vm.OpenExitCommand.ExecuteAsync(null);
        Assert.Equal(AppRoutes.Exit, _vm.Navigator.Last.Route);

        _vm.OnJson("POST", $"/api/v1/letters/{LetterId}/comments", M.Comment("c2"), HzJsonContext.Default.CommentView, HttpStatusCode.Created);
        await vm.AddCommentCommand.ExecuteAsync(null);
        Assert.Equal("c2", vm.Comments[0].Id);
        Assert.Equal(string.Empty, vm.NewCommentText);
        Assert.False(vm.HasCommentError);

        // Refused again, then deleting one of theirs frees room: the refusal no longer holds.
        _vm.OnError("POST", $"/api/v1/letters/{LetterId}/comments", HttpStatusCode.Conflict, "COMMENT_LIMIT_REACHED");
        vm.NewCommentText = "하나 더";
        await vm.AddCommentCommand.ExecuteAsync(null);
        Assert.True(vm.HasCommentError);
        _vm.OnNoContent("DELETE", "/api/v1/comments/c2");
        await vm.DeleteCommentCommand.ExecuteAsync(vm.Comments[0]);
        Assert.False(vm.HasCommentError);
        Assert.DoesNotContain(vm.Comments, c => c.Id == "c2");

        _vm.OnError("GET", "/api/v1/letters/missing", HttpStatusCode.NotFound, "NOT_FOUND");
        var missing = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        missing.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = "missing" });
        await missing.OnAppearingAsync();
        Assert.True(missing.IsNotFound);
    }

    [Fact]
    public async Task Comment_form_states_the_servers_retention_months_in_the_shown_language()
    {
        var months = BuildDefaults.OriginRetentionMonths + 4;
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = months } },
            HzJsonContext.Default.PublicConfig);
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}", M.Detail(LetterId), HzJsonContext.Default.LetterDetailResponse);
        var vm = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        Assert.Equal(_vm.I18n.Format(LocaleKeys.PrivacyOriginNotice, ("months", BuildDefaults.OriginRetentionMonths)), vm.OriginNoticeText);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        await vm.OnAppearingAsync();

        Assert.True(vm.IsLoaded);
        Assert.Contains(nameof(vm.OriginNoticeText), raised);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.PrivacyOriginNotice, ("months", months)), vm.OriginNoticeText);
        Assert.Contains($"{months}개월", vm.OriginNoticeText, StringComparison.Ordinal);

        _vm.I18n.SetLocale("en_US");
        Assert.Contains($"{months} months", vm.OriginNoticeText, StringComparison.Ordinal);
        _vm.I18n.SetLocale("zh_CN");
        Assert.Contains($"{months} 个月", vm.OriginNoticeText, StringComparison.Ordinal);
        Assert.DoesNotContain("{", vm.OriginNoticeText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task An_unreachable_server_still_shows_the_vault_copy_and_the_build_default_months()
    {
        var vm = await OpenAsync();
        Assert.True(vm.IsLoaded);

        // Neither the config nor the letter answers: the vault copy shows, and the notice keeps the build default.
        _vm.Unreachable = true;
        var offline = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        offline.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await offline.OnAppearingAsync();

        Assert.True(offline.IsOffline);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.PrivacyOriginNotice, ("months", BuildDefaults.OriginRetentionMonths)), offline.OriginNoticeText);
    }

    [Fact]
    public async Task Delete_asks_first_then_removes_the_vault_copy()
    {
        var vm = await OpenAsync();
        _vm.OnNoContent("DELETE", $"/api/v1/letters/{LetterId}");
        _vm.Dialogs.ConfirmAnswer = false;
        await vm.DeleteLetterCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Requests("DELETE", $"/api/v1/letters/{LetterId}"));

        _vm.Dialogs.ConfirmAnswer = true;
        await vm.DeleteLetterCommand.ExecuteAsync(null);

        Assert.Single(_vm.Requests("DELETE", $"/api/v1/letters/{LetterId}"));
        Assert.Null(await _vm.Vault.GetLetterAsync(VmWorld.Origin, LetterId));
        Assert.Equal(LocaleKeys.LetterDeleteSuccess, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    [Fact]
    public async Task Others_letters_show_no_raw_text_no_expand_and_no_feedback()
    {
        var vm = await OpenAsync(M.Detail(LetterId, author: false, replies: [M.Reply("r1", mine: true)]));

        Assert.False(vm.IsAuthor);
        Assert.False(vm.HasRawText);
        Assert.False(vm.CanExpand);
        Assert.False(vm.Replies[0].CanGiveFeedback);
        Assert.Null(await _vm.Vault.GetLetterAsync(VmWorld.Origin, LetterId));
        Assert.False(vm.ShowsDeleteLetterButton);
        Assert.False(vm.IsRetainedOnDelete);
    }

    [Fact]
    public async Task Deleting_a_troubling_letter_prompts_and_confirms_with_sealed_copy_details()
    {
        var retainedUntil = new DateTimeOffset(2027, 11, 15, 9, 30, 0, TimeSpan.Zero);
        var troubling = M.Detail(LetterId, replies: [], comments: []) with
        {
            Masked = true,
            ProcessedText = null,
            RawText = null,
            Status = LetterStatus.RoutedToSupport,
            RiskLevel = RiskLevel.High,
            RetainedOnDelete = true,
            RetainedReason = "LETTER_CONFIRMED_HIGH_RISK",
            RetainedUntil = retainedUntil,
            AppealContact = "privacy@46hz.kr",
        };
        var vm = await OpenAsync(troubling);

        Assert.True(vm.IsMasked);
        Assert.True(vm.ShowsDeleteLetterButton);
        Assert.True(vm.IsRetainedOnDelete);
        Assert.True(vm.HasRetainedUntil);
        Assert.Equal(
            _vm.I18n.Format(LocaleKeys.LetterDeleteRetainedReason, ("reason", _vm.I18n[LocaleKeys.AdminOriginTroublingReasonLetterConfirmedHighRisk])),
            vm.RetainedReasonText);
        Assert.Equal(
            _vm.I18n.Format(LocaleKeys.LetterDeleteRetainedUntil, ("date", DisplayFormat.Date(retainedUntil, _vm.I18n.Culture))),
            vm.RetainedUntilText);
        Assert.Equal(
            _vm.I18n.Format(LocaleKeys.LetterDeleteRetainedAppeal, ("contact", "privacy@46hz.kr")),
            vm.RetainedAppealText);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteRetainedTitle], vm.DeleteConfirmTitle);
        Assert.Contains(_vm.I18n[LocaleKeys.LetterDeleteRetainedDesc], vm.DeleteConfirmMessage, StringComparison.Ordinal);
        Assert.Contains(vm.RetainedReasonText!, vm.DeleteConfirmMessage, StringComparison.Ordinal);
        Assert.Contains(vm.RetainedUntilText!, vm.DeleteConfirmMessage, StringComparison.Ordinal);
        Assert.Contains(vm.RetainedAppealText!, vm.DeleteConfirmMessage, StringComparison.Ordinal);

        // Dialog path (WinUI / ViewModel tests): declining leaves the letter untouched.
        _vm.OnNoContent("DELETE", $"/api/v1/letters/{LetterId}");
        _vm.Dialogs.ConfirmAnswer = false;
        await vm.DeleteLetterCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Requests("DELETE", $"/api/v1/letters/{LetterId}"));
        Assert.NotNull(_vm.Dialogs.LastConfirm);
        Assert.Equal(vm.DeleteConfirmTitle, _vm.Dialogs.LastConfirm!.Value.Title);
        Assert.Equal(vm.DeleteConfirmMessage, _vm.Dialogs.LastConfirm!.Value.Message);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteConfirmButton], _vm.Dialogs.LastConfirm!.Value.Accept);
        Assert.Equal(_vm.I18n[LocaleKeys.CommonCancel], _vm.Dialogs.LastConfirm!.Value.Cancel);

        // Switching language updates all notice fields without placeholders.
        _vm.I18n.SetLocale("en_US");
        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteRetainedTitle], vm.DeleteConfirmTitle);
        Assert.Contains(_vm.I18n[LocaleKeys.AdminOriginTroublingReasonLetterConfirmedHighRisk], vm.RetainedReasonText!, StringComparison.Ordinal);
        Assert.Contains(DisplayFormat.Date(retainedUntil, _vm.I18n.Culture), vm.RetainedUntilText!, StringComparison.Ordinal);
        Assert.DoesNotContain("{", vm.DeleteConfirmMessage, StringComparison.Ordinal);

        // Inline MAUI confirmation card path: request opens warning card, cancel returns to normal, confirm deletes.
        await vm.RequestDeleteCommand.ExecuteAsync(null);
        Assert.True(vm.IsConfirmingRetainedDelete);
        Assert.False(vm.ShowsDeleteLetterButton);
        Assert.Empty(_vm.Requests("DELETE", $"/api/v1/letters/{LetterId}"));

        vm.CancelRetainedDeleteCommand.Execute(null);
        Assert.False(vm.IsConfirmingRetainedDelete);
        Assert.True(vm.ShowsDeleteLetterButton);
        Assert.Empty(_vm.Requests("DELETE", $"/api/v1/letters/{LetterId}"));

        await vm.RequestDeleteCommand.ExecuteAsync(null);
        Assert.True(vm.IsConfirmingRetainedDelete);
        await vm.ConfirmRetainedDeleteCommand.ExecuteAsync(null);

        Assert.False(vm.IsConfirmingRetainedDelete);
        Assert.Single(_vm.Requests("DELETE", $"/api/v1/letters/{LetterId}"));
        Assert.Equal((AppRoutes.Inbox, LocaleKeys.LetterDeleteSuccess),
            (_vm.Navigator.Last.Route, _vm.Navigator.Last.Parameters![NavParams.Notice]));
    }

    [Fact]
    public async Task Retained_delete_appeal_falls_back_to_public_config_then_privacy_notice()
    {
        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with
            {
                Privacy = new ConfigPrivacy
                {
                    OriginRetentionMonths = 3,
                    TroublingRetentionMonths = 24,
                    RetentionAppealContact = "  appeal@46hz.kr  ",
                },
            },
            HzJsonContext.Default.PublicConfig);
        var vm = await OpenAsync(M.Detail(LetterId) with
        {
            RetainedOnDelete = true,
            RetainedReason = "REPLY_REPORTED",
            RetainedUntil = M.Now.AddMonths(24),
            AppealContact = null,
        });

        Assert.Equal(_vm.I18n.Format(LocaleKeys.LetterDeleteRetainedAppeal, ("contact", "appeal@46hz.kr")), vm.RetainedAppealText);

        // When both detail appealContact and config.Privacy.retentionAppealContact are blank or absent, point to privacy policy.
        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = 3, RetentionAppealContact = "   " } },
            HzJsonContext.Default.PublicConfig);
        await _vm.Config.GetAsync(refresh: true);
        await vm.PrepareRetainedDeleteNoticeAsync();
        await vm.OnAppearingAsync();

        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteRetainedAppealFallback], vm.RetainedAppealText);
    }

    [Fact]
    public async Task Retained_delete_handles_missing_optional_fields_unknown_reason_older_server_and_offline_reset()
    {
        // Forward-compat partial troubling response (retainedUntil & appealContact omitted, unknown future reason code).
        var forwardJson = JsonSerializer.SerializeToNode(
            M.Detail(LetterId) with { RetainedOnDelete = true, RetainedReason = "FUTURE_POLICY_V2" },
            HzJsonContext.Default.LetterDetailResponse)!.AsObject();
        forwardJson.Remove("retainedUntil");
        forwardJson.Remove("appealContact");
        _vm.On("GET", $"/api/v1/letters/{LetterId}", _ => Responses.Json(HttpStatusCode.OK, forwardJson.ToJsonString()));
        var vm = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await vm.OnAppearingAsync();

        Assert.True(vm.IsRetainedOnDelete);
        Assert.False(vm.HasRetainedUntil);
        Assert.Null(vm.RetainedUntilText);
        Assert.Equal(
            _vm.I18n.Format(LocaleKeys.LetterDeleteRetainedReason, ("reason", _vm.I18n[LocaleKeys.AdminOriginTroublingReasonUnknown])),
            vm.RetainedReasonText);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteRetainedAppealFallback], vm.RetainedAppealText);
        Assert.DoesNotContain("{", vm.DeleteConfirmMessage, StringComparison.Ordinal);

        // Opening inline confirmation then reloading offline from the vault clears all retention & confirmation state.
        await vm.RequestDeleteCommand.ExecuteAsync(null);
        Assert.True(vm.IsConfirmingRetainedDelete);

        _vm.Unreachable = true;
        await vm.LoadCommand.ExecuteAsync(null);

        Assert.True(vm.IsOffline);
        Assert.False(vm.IsRetainedOnDelete);
        Assert.False(vm.IsConfirmingRetainedDelete);
        Assert.False(vm.ShowsDeleteLetterButton);
        Assert.Null(vm.RetainedReasonText);
        Assert.Null(vm.RetainedUntilText);
        Assert.Null(vm.RetainedAppealText);

        // Older server JSON omitting all Build B properties (retainedOnDelete / privacy) behaves like ordinary delete.
        _vm.Unreachable = false;
        var olderConfig = JsonSerializer.SerializeToNode(M.Config(), HzJsonContext.Default.PublicConfig)!.AsObject();
        olderConfig.Remove("privacy");
        _vm.On("GET", "/api/v1/config/public", _ => Responses.Json(HttpStatusCode.OK, olderConfig.ToJsonString()));
        await _vm.Config.GetAsync(refresh: true);

        var olderDetail = JsonSerializer.SerializeToNode(M.Detail(LetterId), HzJsonContext.Default.LetterDetailResponse)!.AsObject();
        foreach (var field in new[] { "retainedOnDelete", "retainedReason", "retainedUntil", "appealContact" })
        {
            olderDetail.Remove(field);
        }
        _vm.On("GET", $"/api/v1/letters/{LetterId}", _ => Responses.Json(HttpStatusCode.OK, olderDetail.ToJsonString()));
        var ordinaryVm = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        ordinaryVm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await ordinaryVm.OnAppearingAsync();

        Assert.False(ordinaryVm.IsRetainedOnDelete);
        Assert.Null(ordinaryVm.RetainedReasonText);
        Assert.Null(ordinaryVm.RetainedUntilText);
        Assert.Null(ordinaryVm.RetainedAppealText);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteConfirmTitle], ordinaryVm.DeleteConfirmTitle);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteConfirmDesc], ordinaryVm.DeleteConfirmMessage);

        _vm.Dialogs.ConfirmAnswer = false;
        await ordinaryVm.RequestDeleteCommand.ExecuteAsync(null);
        Assert.False(ordinaryVm.IsConfirmingRetainedDelete);
        Assert.NotNull(_vm.Dialogs.LastConfirm);
        Assert.Equal(_vm.I18n[LocaleKeys.LetterDeleteConfirmTitle], _vm.Dialogs.LastConfirm!.Value.Title);
    }
}
