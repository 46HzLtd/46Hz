using System.Net;
using System.Text.Json;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

public sealed class ReplyPoolViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task Trust_restriction_is_distinct_from_a_minor_or_empty_pool(bool refusal)
    {
        if (refusal)
            _vm.OnError("GET", "/api/v1/reply-pool", HttpStatusCode.Forbidden, "TRUST_RESTRICTED");
        else
            _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool() with { TrustRestricted = true }, HzJsonContext.Default.PoolResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.IsTrustRestricted);
        Assert.False(vm.IsCounselorOnly || vm.IsEmpty || vm.ShowsPool);
    }

    [Fact]
    public async Task Translations_toggle_without_repeating_the_request()
    {
        var cached = new ContentTranslationView { TranslatedText = "번역" };
        var reply = new TranslationViewModel(_vm.I18n, "source", cached: cached);
        Assert.Equal("번역", reply.DisplayText);
        await reply.ToggleCommand.ExecuteAsync(null);
        Assert.Equal("source", reply.DisplayText);
        _vm.OnJson("POST", "/api/v1/translations", new TranslateContentResponse { Translation = cached },
            HzJsonContext.Default.TranslateContentResponse);
        var letter = new TranslationViewModel(_vm.I18n, "letter", _vm.Api, "id");
        await letter.ToggleCommand.ExecuteAsync(null);
        Assert.Equal("번역", letter.DisplayText);
        await letter.ToggleCommand.ExecuteAsync(null);
        Assert.Equal("letter", letter.DisplayText);
        Assert.Single(_vm.Requests("POST", "/api/v1/translations"));
    }

    private ReplyPoolViewModel Create() => new(_vm.Api, _vm.Config, _vm.Navigator, _vm.MainThread, _vm.Messenger, _vm.I18n, _vm.Clock);

    [Fact]
    public async Task Loads_the_pool_and_opens_the_composer()
    {
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool(M.PoolLetter("l1"), M.PoolLetter("l2")), HzJsonContext.Default.PoolResponse);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.Equal(["l1", "l2"], vm.Letters.Select(l => l.Id));
        Assert.Equal(_vm.I18n[LocaleKeys.ReplyTypeJustBeingHeard], vm.Letters[0].ReplyTypeText);
        await vm.OpenCommand.ExecuteAsync(vm.Letters[1]);
        Assert.Equal((AppRoutes.Composer, "l2"), (_vm.Navigator.Last.Route, (string)_vm.Navigator.Last.Parameters![NavParams.LetterId]));
    }

    [Fact]
    public async Task A_refresh_keeps_the_items_of_letters_still_offered_so_a_screen_keeps_their_cards()
    {
        var responses = new Queue<PoolResponse>([
            M.Pool(M.PoolLetter("l1"), M.PoolLetter("l2"), M.PoolLetter("l3")),
            M.Pool(M.PoolLetter("l3"), M.PoolLetter("l1"), M.PoolLetter("l2") with { ReplyCount = 3, MaxReplies = 15 }, M.PoolLetter("l4")),
        ]);
        _vm.On("GET", "/api/v1/reply-pool", _ => Responses.Json(HttpStatusCode.OK, JsonSerializer.Serialize(responses.Dequeue(), HzJsonContext.Default.PoolResponse)));
        var vm = Create();
        await vm.OnAppearingAsync();
        var first = vm.Letters.ToDictionary(l => l.Id);
        var changes = new List<System.Collections.Specialized.NotifyCollectionChangedAction>();
        vm.Letters.CollectionChanged += (_, e) => changes.Add(e.Action);

        await vm.RefreshCommand.ExecuteAsync(null);

        Assert.Equal(["l3", "l1", "l2", "l4"], vm.Letters.Select(l => l.Id));
        Assert.Same(first["l3"], vm.Letters[0]);
        Assert.Same(first["l1"], vm.Letters[1]);
        // l2 gained replies and a deeper resonance while offered: its card is replaced, so it shows 3/15.
        Assert.NotSame(first["l2"], vm.Letters[2]);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ResonanceMeterLabel, ("current", 3L), ("max", 15)), vm.Letters[2].ReplyCountText);
        Assert.DoesNotContain(System.Collections.Specialized.NotifyCollectionChangedAction.Reset, changes);
        Assert.False(vm.IsEmpty);
    }

    [Fact]
    public void ListSync_drops_the_extra_item_a_key_listed_twice_left_behind()
    {
        var items = new System.Collections.ObjectModel.ObservableCollection<SyncItem>();
        SyncItem Create(SyncSource source) => new(source.Id, source.Version);

        ListSync.Sync(items, [new SyncSource("a", 1), new SyncSource("a", 1)], item => item.Id, source => source.Id, Create);
        ListSync.Sync(items, [new SyncSource("a", 1)], item => item.Id, source => source.Id, Create);

        Assert.Equal([new SyncItem("a", 1)], items);
    }

    [Fact]
    public void ListSync_keeps_current_items_replaces_changed_ones_and_follows_the_order()
    {
        var c = new SyncItem("c", 1);
        var items = new System.Collections.ObjectModel.ObservableCollection<SyncItem>([new("a", 1), new("b", 1), c]);
        var resets = 0;
        items.CollectionChanged += (_, e) => resets += e.Action == System.Collections.Specialized.NotifyCollectionChangedAction.Reset ? 1 : 0;
        SyncSource[] sources = [new("c", 1), new("a", 2), new("d", 1)];

        ListSync.Sync(items, sources, item => item.Id, source => source.Id, source => new SyncItem(source.Id, source.Version),
            (item, source) => item.Version == source.Version);

        Assert.Equal([new SyncItem("c", 1), new SyncItem("a", 2), new SyncItem("d", 1)], items);
        Assert.Same(c, items[0]);
        Assert.Equal(0, resets);
    }

    private sealed record SyncItem(string Id, int Version);

    private sealed record SyncSource(string Id, int Version);

    [Fact]
    public async Task Stream_events_refresh_debounced_while_visible_and_mark_stale_otherwise()
    {
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool(M.PoolLetter("l1")), HzJsonContext.Default.PoolResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.Single(_vm.Requests("GET", "/api/v1/reply-pool"));

        _vm.Publish(new HzLetterAvailable(new LetterAvailable { AvailableAt = M.Now, LetterId = "l9" }));
        _vm.Publish(new HzResync(true));
        Assert.Single(_vm.Requests("GET", "/api/v1/reply-pool"));
        _vm.Clock.Advance(ReplyPoolViewModel.RefreshDebounce);
        Assert.Equal(2, _vm.Requests("GET", "/api/v1/reply-pool").Count);

        vm.OnDisappearing();
        _vm.Publish(new HzLetterAvailable(new LetterAvailable { AvailableAt = M.Now, LetterId = "l10" }));
        _vm.Clock.Advance(ReplyPoolViewModel.RefreshDebounce);
        Assert.Equal(2, _vm.Requests("GET", "/api/v1/reply-pool").Count);
        await vm.OnAppearingAsync();
        Assert.Equal(3, _vm.Requests("GET", "/api/v1/reply-pool").Count);
    }

    [Fact]
    public async Task Empty_pool_and_errors()
    {
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool(), HzJsonContext.Default.PoolResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.IsEmpty);

        _vm.OnError("GET", "/api/v1/reply-pool", HttpStatusCode.Forbidden, "SUSPENDED");
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.ErrorSuspended, vm.ErrorKey);
    }

    // ---- 14 to 17 on a server with the counselor pool ----

    [Fact]
    public async Task Counselor_only_shows_the_counselor_card_instead_of_the_list()
    {
        // The server says the peer pool is not this person's (and sends no letters): no list, no "nothing to reply to"
        // card, nothing to open, and none of the pool's own notes.
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool() with { CounselorOnly = true }, HzJsonContext.Default.PoolResponse);
        var vm = Create();
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        await vm.OnAppearingAsync();

        Assert.True(vm.IsCounselorOnly);
        Assert.False(vm.ShowsPool);
        Assert.False(vm.IsEmpty);
        Assert.Empty(vm.Letters);
        Assert.Null(vm.ErrorKey);
        Assert.Contains(nameof(vm.IsCounselorOnly), raised);
        Assert.Contains(nameof(vm.ShowsPool), raised);
        await vm.OpenCommand.ExecuteAsync(new PoolLetterItemViewModel(_vm.I18n, M.PoolLetter("l1")));
        Assert.Empty(_vm.Navigator.Calls);
    }

    [Fact]
    public async Task A_letter_listed_beside_the_counselor_only_flag_is_never_shown()
    {
        // The flag decides, whatever else the answer carries.
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool(M.PoolLetter("l1")) with { CounselorOnly = true }, HzJsonContext.Default.PoolResponse);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.True(vm.IsCounselorOnly);
        Assert.Empty(vm.Letters);
        Assert.False(vm.IsEmpty);
    }

    [Fact]
    public async Task A_minor_peer_reply_refusal_is_the_counselor_card_not_an_error()
    {
        _vm.OnError("GET", "/api/v1/reply-pool", HttpStatusCode.Forbidden, "MINOR_PEER_REPLY");
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.True(vm.IsCounselorOnly);
        Assert.Null(vm.ErrorKey);
        Assert.False(vm.IsEmpty);
        Assert.Empty(vm.Letters);
    }

    [Theory]
    [InlineData(null, false)]
    [InlineData(null, true)]
    [InlineData(false, false)]
    [InlineData(false, true)]
    public async Task Without_the_flag_or_with_false_the_pool_works_as_before(bool? counselorOnly, bool withLetter)
    {
        // A server from before the counselor pool sends no flag (an older server keeps minors in the pool): nothing
        // changes, whatever the age band.
        var pool = (withLetter ? M.Pool(M.PoolLetter("l1")) : M.Pool()) with { CounselorOnly = counselorOnly };
        var answer = JsonSerializer.Serialize(pool, HzJsonContext.Default.PoolResponse);
        Assert.Equal(counselorOnly is not null, answer.Contains("counselorOnly", StringComparison.Ordinal));
        _vm.On("GET", "/api/v1/reply-pool", _ => Responses.Json(HttpStatusCode.OK, answer));
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.False(vm.IsCounselorOnly);
        Assert.True(vm.ShowsPool);
        Assert.Equal(!withLetter, vm.IsEmpty);
        Assert.Equal(withLetter ? 1 : 0, vm.Letters.Count);
    }

    [Fact]
    public async Task Counselor_only_ignores_peer_letter_events_but_refreshes_on_a_resync_and_on_each_visit()
    {
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool() with { CounselorOnly = true }, HzJsonContext.Default.PoolResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.Single(_vm.Requests("GET", "/api/v1/reply-pool"));

        _vm.Publish(new HzLetterAvailable(new LetterAvailable { AvailableAt = M.Now, LetterId = "l9" }));
        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = "l9", Mine = false, Status = MatchStatus.Offered, ExpiresAt = null }));
        _vm.Clock.Advance(ReplyPoolViewModel.RefreshDebounce);
        Assert.Single(_vm.Requests("GET", "/api/v1/reply-pool"));

        _vm.Publish(new HzResync(true));
        _vm.Clock.Advance(ReplyPoolViewModel.RefreshDebounce);
        Assert.Equal(2, _vm.Requests("GET", "/api/v1/reply-pool").Count);

        vm.OnDisappearing();
        await vm.OnAppearingAsync();
        Assert.Equal(3, _vm.Requests("GET", "/api/v1/reply-pool").Count);
    }

    [Fact]
    public async Task A_failed_refresh_keeps_the_counselor_card_and_a_later_answer_without_the_flag_lists_again()
    {
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool() with { CounselorOnly = true }, HzJsonContext.Default.PoolResponse);
        var vm = Create();
        await vm.OnAppearingAsync();

        _vm.Unreachable = true;
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.True(vm.IsCounselorOnly);
        Assert.False(vm.IsEmpty);
        Assert.Equal(LocaleKeys.CommonOffline, vm.ErrorKey);

        // Another letterbox signed in on this app (an adult's): the server lists letters again.
        _vm.Unreachable = false;
        _vm.OnJson("GET", "/api/v1/reply-pool", M.Pool(M.PoolLetter("l1")), HzJsonContext.Default.PoolResponse);
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.False(vm.IsCounselorOnly);
        Assert.True(vm.ShowsPool);
        Assert.Equal(["l1"], vm.Letters.Select(l => l.Id));
    }
}

public sealed class ReplyComposerViewModelTests : IDisposable
{
    private const string LetterId = "l1";
    private const string Reply = "천천히 해도 정말 괜찮아요. 오늘도 충분히 잘 버텼어요.";

    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private async Task<ReplyComposerViewModel> OpenAsync(long remaining = 900)
    {
        _vm.OnJson("POST", $"/api/v1/letters/{LetterId}/claim", M.Claim(LetterId, remaining), HzJsonContext.Default.ClaimResponse);
        var vm = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        await vm.OnAppearingAsync();
        return vm;
    }

    [Fact]
    public async Task Claim_starts_the_countdown_from_remaining_seconds_with_announcements_at_5_and_1_minutes()
    {
        var vm = await OpenAsync(remaining: 6 * 60 + 2);

        Assert.True(vm.IsWriting);
        Assert.Equal("06:02", vm.RemainingTime);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ReplyLeaseRemaining, ("time", "06:02")), vm.RemainingText);

        _vm.Clock.Advance(TimeSpan.FromSeconds(61));
        Assert.Equal("05:01", vm.RemainingTime);
        Assert.Empty(_vm.Accessibility.Announced);

        _vm.Clock.Advance(TimeSpan.FromSeconds(1));
        Assert.Equal([_vm.I18n.Format(LocaleKeys.ReplyLeaseEndingSoon, ("minutes", 5))], _vm.Accessibility.Announced);

        _vm.Clock.Advance(TimeSpan.FromSeconds(4 * 60));
        Assert.Equal("01:00", vm.RemainingTime);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ReplyLeaseEndingSoon, ("minutes", 1)), _vm.Accessibility.Announced[^1]);
        Assert.Equal(2, _vm.Accessibility.Announced.Count);

        _vm.Clock.Advance(TimeSpan.FromSeconds(60));
        Assert.True(vm.IsLeaseEnded);
        Assert.Equal(0, vm.RemainingSeconds);
        Assert.False(vm.SubmitCommand.CanExecute(null));
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task Out_of_sight_the_reservation_goes_on_silently_and_how_it_stands_is_said_on_the_way_back()
    {
        var vm = await OpenAsync(remaining: 6 * 60);
        vm.ReplyText = Reply;

        // Under the helplines nothing of this page is read out.
        vm.OnDisappearing();
        _vm.Clock.Advance(TimeSpan.FromSeconds(2 * 60 + 30));
        Assert.Equal("03:30", vm.RemainingTime);
        Assert.Empty(_vm.Accessibility.Announced);
        Assert.Empty(_vm.Haptics.Performed);
        await vm.OnAppearingAsync();
        Assert.Equal([_vm.I18n.Format(LocaleKeys.ReplyLeaseEndingSoon, ("minutes", 4))], _vm.Accessibility.Announced);
        Assert.Equal(Reply, vm.ReplyText);

        // Nothing new: nothing is said again.
        vm.OnDisappearing();
        await vm.OnAppearingAsync();
        Assert.Single(_vm.Accessibility.Announced);

        vm.OnDisappearing();
        _vm.Clock.Advance(TimeSpan.FromSeconds(4 * 60));
        Assert.True(vm.IsLeaseEnded);
        Assert.Single(_vm.Accessibility.Announced);
        await vm.OnAppearingAsync();
        Assert.Equal(_vm.I18n[LocaleKeys.ReplyLeaseExpiredTitle], _vm.Accessibility.Announced[^1]);
        Assert.Equal(2, _vm.Accessibility.Announced.Count);
        Assert.Equal(Reply, vm.ReplyText);
    }

    [Fact]
    public async Task Lease_updated_for_our_lease_with_a_non_offered_status_ends_it_and_reclaim_keeps_the_drafts()
    {
        var vm = await OpenAsync();
        vm.ReplyText = Reply;

        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = "other", Mine = true, Status = MatchStatus.Expired, ExpiresAt = null }));
        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = false, Status = MatchStatus.Expired, ExpiresAt = null }));
        Assert.True(vm.IsWriting);

        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = true, Status = MatchStatus.Expired, ExpiresAt = null }));
        Assert.True(vm.IsLeaseEnded);
        Assert.Contains(_vm.I18n[LocaleKeys.ReplyLeaseExpiredTitle], _vm.Accessibility.Announced);

        await vm.ReclaimCommand.ExecuteAsync(null);
        Assert.True(vm.IsWriting);
        Assert.Equal(Reply, vm.ReplyText);
        Assert.Equal(2, _vm.Requests("POST", $"/api/v1/letters/{LetterId}/claim").Count);
    }

    [Fact]
    public async Task Refreshed_lease_resyncs_the_deadline_from_reply_context()
    {
        var vm = await OpenAsync(remaining: 120);
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}/reply-context", M.Context(LetterId, M.Lease(LetterId, 900)),
            HzJsonContext.Default.ReplyContextResponse);

        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = true, Status = MatchStatus.Offered, ExpiresAt = M.Now.AddMinutes(15) }));
        await Task.Delay(20);

        Assert.Equal(900, vm.RemainingSeconds);
    }

    [Fact]
    public async Task Coach_offers_three_reframings_and_lease_required_ends_the_lease()
    {
        var vm = await OpenAsync();
        vm.ReplyText = "짧아요";
        Assert.False(vm.CoachCommand.CanExecute(null));

        vm.ReplyText = Reply;
        _vm.OnJson("POST", "/api/v1/replies/coach", M.Coach(LetterId, Reply), HzJsonContext.Default.CoachResponse);
        await vm.CoachCommand.ExecuteAsync(null);

        Assert.True(vm.IsCoachOpen);
        Assert.Equal([ReframingTone.Warm, ReframingTone.Listening, ReframingTone.Grounding], vm.Reframings.Select(r => r.Tone));
        Assert.Equal(_vm.I18n[LocaleKeys.AiCoachLabelListening], vm.Reframings[1].Label);
        Assert.Equal(Reply + " (coached)", vm.CoachedText);
        Assert.Equal([_vm.I18n.FormatToneFlag("judgmental")], vm.FlagTexts);
        vm.ApplyReframingCommand.Execute(vm.Reframings[2]);
        Assert.Equal("grounding version", vm.CoachedText);

        _vm.OnError("POST", "/api/v1/replies/coach", HttpStatusCode.Conflict, "LEASE_REQUIRED");
        await vm.CoachCommand.ExecuteAsync(null);
        Assert.True(vm.IsLeaseEnded);
        Assert.Null(vm.ErrorKey);
    }

    [Fact]
    public async Task Coach_without_a_model_says_so_and_shows_no_scores()
    {
        // The server's fallback returns the draft unchanged with placeholder scores: they are not an AI diagnosis.
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.OnJson("POST", "/api/v1/replies/coach", M.Coach(LetterId, Reply) with
        {
            AiMode = AiMode.OfflineFallback,
            CoachedText = Reply,
            Flags = [],
            Metrics = new ToneMetrics { Empathy = 85, Gentleness = 85, NonJudgmental = 85 },
            Reframings = [],
            Suggestions = [],
        }, HzJsonContext.Default.CoachResponse);

        await vm.CoachCommand.ExecuteAsync(null);

        Assert.False(vm.IsCoachOpen);
        Assert.Null(vm.Metrics);
        Assert.Null(vm.EmpathyText);
        Assert.Empty(vm.Reframings);
        Assert.Equal(string.Empty, vm.CoachedText);
        Assert.Equal(LocaleKeys.ReplyCoachUnavailable, vm.CoachNoticeKey);
        Assert.Contains(_vm.I18n[LocaleKeys.ReplyCoachUnavailable], _vm.Accessibility.Announced);

        _vm.OnJson("POST", "/api/v1/replies/coach", M.Coach(LetterId, Reply), HzJsonContext.Default.CoachResponse);
        await vm.CoachCommand.ExecuteAsync(null);
        Assert.True(vm.IsCoachOpen);
        Assert.Null(vm.CoachNoticeKey);
    }

    [Fact]
    public async Task Submit_sends_raw_and_coached_text_then_opens_the_inbox()
    {
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        vm.CoachedText = "다듬은 답장";
        _vm.OnJson("POST", "/api/v1/replies", M.Submitted(LetterId), HzJsonContext.Default.SubmitReplyResponse, HttpStatusCode.Created);

        await vm.SubmitCommand.ExecuteAsync(null);

        using var body = JsonDocument.Parse(_vm.Requests("POST", "/api/v1/replies").Single().Body!);
        Assert.Equal("다듬은 답장", body.RootElement.GetProperty("coachedText").GetString());
        Assert.Equal(Reply, body.RootElement.GetProperty("rawText").GetString());
        // The UDP origin probe is gone: no probe is asked for and no probe id is sent.
        Assert.False(body.RootElement.TryGetProperty("originProbeId", out _));
        Assert.Empty(_vm.Requests("POST", "/api/v1/origin-probes"));
        Assert.Equal(AppRoutes.Inbox, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.InboxReplySubmittedSuccess, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Theory]
    [InlineData(RiskLevel.High)]
    [InlineData(RiskLevel.Blocked)]
    public async Task A_reply_the_screen_routes_to_support_opens_the_support_resources_not_the_inbox(RiskLevel risk)
    {
        // HIGH: held for a moderator; BLOCKED: rejected. Either way the writer sees the support resources, as a routed
        // letter does, and is never told the reply was submitted.
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.OnJson("POST", "/api/v1/replies", M.Submitted(LetterId, risk), HzJsonContext.Default.SubmitReplyResponse, HttpStatusCode.Created);

        await vm.SubmitCommand.ExecuteAsync(null);

        Assert.Equal(ComposerState.Submitted, vm.State);
        Assert.Null(vm.ErrorKey);
        var (route, parameters, root) = _vm.Navigator.Last;
        Assert.Equal(AppRoutes.Exit, route);
        Assert.True(root);
        Assert.Equal(LocaleKeys.ResourcesHighRiskReplyNotice, parameters![NavParams.Notice]);
        Assert.DoesNotContain(_vm.Navigator.Calls, call => call.Route == AppRoutes.Inbox);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
        Assert.DoesNotContain(_vm.I18n[LocaleKeys.ReplyLeaseExpiredTitle], _vm.Accessibility.Announced);
    }

    [Fact]
    public async Task A_reply_rejected_on_submit_without_the_flag_is_never_called_submitted()
    {
        // No routedToSupport at all: the status decides, and a reply rejected on submit was never delivered.
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.On("POST", "/api/v1/replies", _ => Responses.Json(HttpStatusCode.Created,
            """{"reply":{"id":"r1","letterId":"l1","status":"REJECTED","coachedText":"c","createdAt":"2026-11-03T10:00:00Z"}}"""));

        await vm.SubmitCommand.ExecuteAsync(null);

        Assert.Equal(AppRoutes.Exit, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.ResourcesHighRiskReplyNotice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task A_reply_rejected_on_submit_that_the_server_says_is_not_routed_opens_the_inbox()
    {
        // An explicit routedToSupport: false is honoured whatever the status (as the web client does): a server that
        // rejects a reply on submit for a reason other than safety does not send the writer to the crisis page.
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.On("POST", "/api/v1/replies", _ => Responses.Json(HttpStatusCode.Created,
            """{"reply":{"id":"r1","letterId":"l1","status":"REJECTED","coachedText":"c","createdAt":"2026-11-03T10:00:00Z","riskLevel":"NORMAL"},"routedToSupport":false}"""));

        await vm.SubmitCommand.ExecuteAsync(null);

        Assert.Equal(ComposerState.Submitted, vm.State);
        Assert.Equal(AppRoutes.Inbox, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.InboxReplySubmittedSuccess, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.DoesNotContain(_vm.Navigator.Calls, call => call.Route == AppRoutes.Exit);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task A_routed_reply_announced_before_the_submit_answers_is_not_a_lost_lease()
    {
        // The lease event arrives inside the submit window, and the timer runs out while the answer is on its way: the
        // answer still decides, and "the reservation ended" is never said on the way to the support resources.
        var vm = await OpenAsync(remaining: 2);
        vm.ReplyText = Reply;
        _vm.On("POST", "/api/v1/replies", _ =>
        {
            _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = true, Status = MatchStatus.Responded, ExpiresAt = null }));
            _vm.Clock.Advance(TimeSpan.FromSeconds(5));
            return Responses.Json(HttpStatusCode.Created,
                JsonSerializer.Serialize(M.Submitted(LetterId, RiskLevel.High), HzJsonContext.Default.SubmitReplyResponse));
        });

        await vm.SubmitCommand.ExecuteAsync(null);

        Assert.Equal(ComposerState.Submitted, vm.State);
        Assert.DoesNotContain(_vm.I18n[LocaleKeys.ReplyLeaseExpiredTitle], _vm.Accessibility.Announced);
        Assert.Equal(AppRoutes.Exit, _vm.Navigator.Last.Route);
        Assert.Equal(0, _vm.Clock.ActiveTimers);

        // Once the answer is in, a late event changes nothing.
        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = true, Status = MatchStatus.Expired, ExpiresAt = null }));
        _vm.Clock.Advance(TimeSpan.FromSeconds(5));
        Assert.Equal(ComposerState.Submitted, vm.State);
        Assert.DoesNotContain(_vm.I18n[LocaleKeys.ReplyLeaseExpiredTitle], _vm.Accessibility.Announced);
    }

    [Theory]
    [InlineData("""{"reply":{"id":"r1","letterId":"l1","status":"PENDING","coachedText":"c","createdAt":"2026-11-03T10:00:00Z"}}""")]
    [InlineData("""{"reply":{"id":"r1","letterId":"l1","status":"PENDING","coachedText":"c","createdAt":"2026-11-03T10:00:00Z","riskLevel":"SENSITIVE"},"routedToSupport":false}""")]
    [InlineData("""{"reply":{"id":"r1","letterId":"l1","status":"HELD_FOR_LATER","coachedText":"c","createdAt":"2026-11-03T10:00:00Z","riskLevel":"WHISPER"}}""")]
    public async Task A_reply_not_routed_or_from_an_older_or_newer_server_without_the_flag_opens_the_inbox(string answer)
    {
        // A server from before reply screening sends no flag and no risk; a screened reply that is not routed says
        // false; a newer server's status and risk this build does not know read as unrecognized and change nothing.
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.On("POST", "/api/v1/replies", _ => Responses.Json(HttpStatusCode.Created, answer));

        await vm.SubmitCommand.ExecuteAsync(null);

        Assert.Equal(ComposerState.Submitted, vm.State);
        Assert.Null(vm.ErrorKey);
        Assert.Equal(AppRoutes.Inbox, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.InboxReplySubmittedSuccess, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task Our_reply_announced_before_the_submit_answers_is_not_a_lost_lease()
    {
        // The server publishes lease.updated RESPONDED for our lease just before it answers the submit, so the event
        // usually arrives first (on the stream's thread in the end-to-end run). The answer decides: the reply is sent,
        // and "the reservation ended" is never said.
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.OnJson("GET", $"/api/v1/letters/{LetterId}/reply-context", M.Context(LetterId, M.Lease(LetterId, 900)),
            HzJsonContext.Default.ReplyContextResponse);
        _vm.On("POST", "/api/v1/replies", _ =>
        {
            _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = true, Status = MatchStatus.Responded, ExpiresAt = null }));
            _vm.Publish(new HzResync(Synthetic: true));
            return Responses.Json(HttpStatusCode.Created, JsonSerializer.Serialize(M.Submitted(LetterId), HzJsonContext.Default.SubmitReplyResponse));
        });

        await vm.SubmitCommand.ExecuteAsync(null);

        Assert.Equal(ComposerState.Submitted, vm.State);
        Assert.Null(vm.ErrorKey);
        Assert.DoesNotContain(_vm.I18n[LocaleKeys.ReplyLeaseExpiredTitle], _vm.Accessibility.Announced);
        Assert.Empty(_vm.Requests("GET", $"/api/v1/letters/{LetterId}/reply-context"));
        Assert.Equal(AppRoutes.Inbox, _vm.Navigator.Last.Route);

        // Once the answer is in, events count again, and nothing changes a sent reply.
        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = true, Status = MatchStatus.Expired, ExpiresAt = null }));
        Assert.Equal(ComposerState.Submitted, vm.State);
    }

    [Fact]
    public async Task Lease_events_count_again_after_a_submit_that_failed()
    {
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.On("POST", "/api/v1/replies", _ => throw new HttpRequestException("reset"));

        await vm.SubmitCommand.ExecuteAsync(null);
        Assert.True(vm.IsWriting);
        Assert.Equal(LocaleKeys.CommonOffline, vm.ErrorKey);

        _vm.Publish(new HzLeaseUpdated(new LeaseUpdated { LetterId = LetterId, Mine = true, Status = MatchStatus.Expired, ExpiresAt = null }));
        Assert.True(vm.IsLeaseEnded);
    }

    [Fact]
    public async Task Submit_without_coaching_uses_the_typed_text_and_lease_required_shows_the_ended_state()
    {
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.OnError("POST", "/api/v1/replies", HttpStatusCode.Conflict, "LEASE_REQUIRED");

        await vm.SubmitCommand.ExecuteAsync(null);

        using var body = JsonDocument.Parse(_vm.Requests("POST", "/api/v1/replies").Single().Body!);
        Assert.Equal(Reply, body.RootElement.GetProperty("coachedText").GetString());
        Assert.True(vm.IsLeaseEnded);
        Assert.Equal(Reply, vm.ReplyText);
    }

    [Theory]
    [InlineData("LOCKED_BY_ANOTHER", HttpStatusCode.Conflict, ComposerState.ReservedByOther)]
    [InlineData("ALREADY_REPLIED", HttpStatusCode.Conflict, ComposerState.AlreadyReplied)]
    [InlineData("RESONANCE_LIMIT_REACHED", HttpStatusCode.Conflict, ComposerState.ResonanceFull)]
    [InlineData("INELIGIBLE_LETTER", HttpStatusCode.Conflict, ComposerState.Unavailable)]
    [InlineData("MINOR_PEER_REPLY", HttpStatusCode.Forbidden, ComposerState.Unavailable)]
    public async Task Claim_errors_map_to_states(string code, HttpStatusCode status, ComposerState expected)
    {
        var vm = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        _vm.OnError("POST", $"/api/v1/letters/{LetterId}/claim", status, code);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });

        await vm.OnAppearingAsync();

        Assert.Equal(expected, vm.State);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task A_minor_refused_on_the_claim_sees_why_and_holds_no_lease()
    {
        // Someone aged 14 to 17 on a server with the counselor pool: the letter is unavailable, with the error's text
        // (counselors answer their own letters), and nothing counts down.
        var vm = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        _vm.OnError("POST", $"/api/v1/letters/{LetterId}/claim", HttpStatusCode.Forbidden, "MINOR_PEER_REPLY");
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });

        await vm.OnAppearingAsync();

        Assert.True(vm.IsUnavailable);
        Assert.Equal(LocaleKeys.ErrorMinorPeerReply, vm.ErrorKey);
        Assert.Equal(_vm.I18n[LocaleKeys.ErrorMinorPeerReply], vm.ErrorText);
        Assert.Null(vm.Letter);
        Assert.False(vm.SubmitCommand.CanExecute(null));
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task A_minor_refused_on_submit_keeps_the_drafts_and_stops_the_timer()
    {
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.OnError("POST", "/api/v1/replies", HttpStatusCode.Forbidden, "MINOR_PEER_REPLY");

        await vm.SubmitCommand.ExecuteAsync(null);

        Assert.True(vm.IsUnavailable);
        Assert.Equal(LocaleKeys.ErrorMinorPeerReply, vm.ErrorKey);
        Assert.Equal(Reply, vm.ReplyText);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
        Assert.Empty(_vm.Navigator.Calls);
        Assert.DoesNotContain(_vm.I18n[LocaleKeys.ReplyLeaseExpiredTitle], _vm.Accessibility.Announced);
    }

    [Fact]
    public async Task A_minor_refused_on_the_coach_is_unavailable_too()
    {
        var vm = await OpenAsync();
        vm.ReplyText = Reply;
        _vm.OnError("POST", "/api/v1/replies/coach", HttpStatusCode.Forbidden, "MINOR_PEER_REPLY");

        await vm.CoachCommand.ExecuteAsync(null);

        Assert.True(vm.IsUnavailable);
        Assert.Equal(LocaleKeys.ErrorMinorPeerReply, vm.ErrorKey);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    /// <summary>One letter more than a person may hold is refused as a plain conflict: the field says which.</summary>
    [Fact]
    public async Task A_letter_too_many_says_what_to_do_first()
    {
        _vm.On("POST", $"/api/v1/letters/{LetterId}/claim", _ => Responses.Json(HttpStatusCode.Conflict,
            """{"error":{"code":"CONFLICT","fields":[{"field":"claim","code":"too_many_active"}]}}"""));
        var vm = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });

        await vm.OnAppearingAsync();

        Assert.True(vm.IsTooManyHeld);
        Assert.False(vm.HasError);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ReplyTooManyHeldDesc, ("minutes", BuildDefaults.LeaseDurationMinutes)), vm.TooManyHeldText);
        Assert.DoesNotContain("{", vm.TooManyHeldText, StringComparison.Ordinal);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task Reserved_by_another_states_the_configured_lease()
    {
        var lease = BuildDefaults.LeaseDurationMinutes + 4;
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Claiming = new ConfigClaiming { LeaseDurationMinutes = lease } },
            HzJsonContext.Default.PublicConfig);
        _vm.OnError("POST", $"/api/v1/letters/{LetterId}/claim", HttpStatusCode.Conflict, "LOCKED_BY_ANOTHER");
        var vm = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ReplyReservedByOtherDesc, ("minutes", BuildDefaults.LeaseDurationMinutes)), vm.ReservedByOtherText);

        await vm.OnAppearingAsync();

        Assert.True(vm.IsReservedByOther);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ReplyReservedByOtherDesc, ("minutes", lease)), vm.ReservedByOtherText);
        Assert.Contains($"{lease}분", vm.ReservedByOtherText, StringComparison.Ordinal);
        Assert.DoesNotContain("{", vm.ReservedByOtherText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Origin_notice_states_the_servers_retention_months()
    {
        var months = BuildDefaults.OriginRetentionMonths + 4;
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = months } },
            HzJsonContext.Default.PublicConfig);
        _vm.OnJson("POST", $"/api/v1/letters/{LetterId}/claim", M.Claim(LetterId), HzJsonContext.Default.ClaimResponse);
        var vm = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = LetterId });
        Assert.Equal(_vm.I18n.Format(LocaleKeys.PrivacyOriginNotice, ("months", BuildDefaults.OriginRetentionMonths)), vm.OriginNoticeText);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        await vm.OnAppearingAsync();

        Assert.True(vm.IsWriting);
        Assert.Contains(nameof(vm.OriginNoticeText), raised);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.PrivacyOriginNotice, ("months", months)), vm.OriginNoticeText);
        Assert.Contains($"{months}개월", vm.OriginNoticeText, StringComparison.Ordinal);
        Assert.DoesNotContain("{", vm.OriginNoticeText, StringComparison.Ordinal);
        vm.Dispose();
    }

    [Fact]
    public async Task Release_puts_the_letter_back_and_returns()
    {
        var vm = await OpenAsync();
        _vm.OnNoContent("POST", $"/api/v1/letters/{LetterId}/release");

        await vm.ReleaseCommand.ExecuteAsync(null);

        Assert.Single(_vm.Requests("POST", $"/api/v1/letters/{LetterId}/release"));
        Assert.Equal(1, _vm.Navigator.BackCount);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }
}
