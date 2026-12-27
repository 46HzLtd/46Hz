using System.Net;
using System.Text.Json;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.Safety;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

public sealed class WriteLetterViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private WriteLetterViewModel Create() =>
        new(_vm.Api, _vm.Config, _vm.Safety, _vm.Navigator, _vm.MainThread, _vm.Messenger, _vm.I18n, _vm.Clipboard, _vm.Clock);

    [Fact]
    public async Task Spam_preserves_the_original_and_supports_copy_again()
    {
        _vm.OnError("POST", "/api/v1/letters/preview", HttpStatusCode.UnprocessableEntity, "SPAM_DETECTED");
        var vm = Create();
        vm.Text = "  " + LongText + " ";
        Assert.Equal(LongText.Length, vm.CharacterCount);
        await vm.ReviewCommand.ExecuteAsync(null);
        Assert.True(vm.HasSpamNotice);
        Assert.Equal(vm.Text, _vm.Clipboard.Text);
        _vm.Clipboard.Text = null;
        await vm.CopyOriginalCommand.ExecuteAsync(null);
        Assert.Equal("  " + LongText + " ", _vm.Clipboard.Text);
        vm.Text = "  " + LongText[1..] + "  ";
        Assert.False(vm.CanReview);
        Assert.NotEmpty(vm.LengthHint);
        Assert.False(vm.HasSpamNotice);
    }

    private static readonly string LongText = new string('가', 39) + "요";

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task Says_that_an_AI_company_reads_the_masked_text_only_while_it_does(bool enabled)
    {
        var config = M.Config();
        _vm.OnJson("GET", "/api/v1/config/public", config with { Ai = config.Ai with { Enabled = enabled } }, HzJsonContext.Default.PublicConfig);
        var vm = Create();
        // Nothing is known about the server yet: it may use an AI, and that is said.
        Assert.Contains(_vm.I18n[LocaleKeys.WritePrivacyAssuranceAi], vm.PrivacyAssuranceText, StringComparison.Ordinal);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        await vm.OnAppearingAsync();

        Assert.Contains(nameof(vm.PrivacyAssuranceText), raised);
        Assert.StartsWith(_vm.I18n[LocaleKeys.WritePrivacyAssurance], vm.PrivacyAssuranceText, StringComparison.Ordinal);
        Assert.Equal(enabled, vm.PrivacyAssuranceText.Contains(_vm.I18n[LocaleKeys.WritePrivacyAssuranceAi], StringComparison.Ordinal));
    }

    [Fact]
    public async Task Counter_uses_utf16_units_and_the_configured_minimum()
    {
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(letterMin: 40), HzJsonContext.Default.PublicConfig);
        var vm = Create();
        await vm.OnAppearingAsync();

        vm.Text = new string('가', 39);
        Assert.False(vm.CanReview);
        Assert.False(vm.ReviewCommand.CanExecute(null));
        Assert.Equal(_vm.I18n.Format(LocaleKeys.WriteCounter, ("current", 39), ("min", 40)), vm.CounterText);

        vm.Text = LongText;
        Assert.True(vm.CanReview);
        Assert.True(vm.ReviewCommand.CanExecute(null));

        vm.Text = new string('가', 38) + "\U0001F600";
        Assert.Equal(40, vm.CharacterCount);
    }

    [Fact]
    public void Safety_preview_runs_after_the_debounce_and_flags_pii_and_crisis()
    {
        var vm = Create();
        vm.Text = "제 전화번호는 010-1234-5678 이에요. 요즘은 그냥 죽고 싶다는 생각만 들어요.";
        Assert.False(vm.HasSafetyNotes);

        _vm.Clock.Advance(WriteLetterViewModel.SafetyDebounce);

        Assert.True(vm.ShowPiiWarning);
        Assert.True(vm.ShowCrisisWarning);
        Assert.Contains(_vm.I18n[LocaleKeys.SafetyPiiPhone], vm.PiiLabelsText, StringComparison.Ordinal);

        vm.Text = string.Empty;
        _vm.Clock.Advance(WriteLetterViewModel.SafetyDebounce);
        Assert.False(vm.HasSafetyNotes);
    }

    [Fact]
    public void Leaving_the_page_right_after_the_last_words_keeps_their_safety_note()
    {
        var vm = Create();
        vm.Text = "요즘은 그냥 죽고 싶다는 생각만 들어요.";
        vm.OnDisappearing();
        Assert.True(vm.ShowCrisisWarning);
        _vm.Clock.Advance(WriteLetterViewModel.SafetyDebounce);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
    }

    [Fact]
    public async Task Review_previews_and_navigates_with_the_draft()
    {
        var draft = M.Draft();
        _vm.OnJson("POST", "/api/v1/letters/preview", draft, HzJsonContext.Default.LetterDraft);
        var vm = Create();
        vm.Text = LongText;

        await vm.ReviewCommand.ExecuteAsync(null);

        var request = Assert.Single(_vm.Requests("POST", "/api/v1/letters/preview"));
        Assert.Contains("\"language\":\"ko_KR\"", request.Body, StringComparison.Ordinal);
        Assert.Equal(AppRoutes.Review, _vm.Navigator.Last.Route);
        Assert.Equal(draft.Id, ((LetterDraft)_vm.Navigator.Last.Parameters![NavParams.Draft]).Id);
    }

    [Fact]
    public async Task Review_error_keeps_the_text_and_shows_the_error_key()
    {
        _vm.OnError("POST", "/api/v1/letters/preview", HttpStatusCode.TooManyRequests, "RATE_LIMITED");
        var vm = Create();
        vm.Text = LongText;

        await vm.ReviewCommand.ExecuteAsync(null);

        Assert.Equal(LocaleKeys.ErrorRateLimited, vm.ErrorKey);
        Assert.Equal(LongText, vm.Text);
        Assert.Empty(_vm.Navigator.Calls);
    }

    [Fact]
    public async Task Sparks_follow_config_and_insert_text_and_a_fetch_that_brings_none_says_so()
    {
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(sparks: false), HzJsonContext.Default.PublicConfig);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.False(vm.SparksEnabled);

        _vm.OnJson("POST", "/api/v1/ai/writing-sparks", new WritingSparksResponse
        {
            AiMode = AiMode.Online,
            Sparks = [new WritingSpark { Id = "s1", Prompt = "p", Text = "요즘 나는" }],
            SuggestedEmotionTags = ["lonely"],
        }, HzJsonContext.Default.WritingSparksResponse);
        vm.SelectMoodCommand.Execute(vm.Moods[2]);
        await vm.GetSparksCommand.ExecuteAsync(null);
        Assert.Contains("\"mood\":\"lonely\"", _vm.Requests("POST", "/api/v1/ai/writing-sparks").Single().Body, StringComparison.Ordinal);
        Assert.Single(vm.Sparks);
        Assert.Null(vm.SparksStatus);
        Assert.Equal([_vm.I18n.FormatTag("lonely")], vm.SuggestedTags);

        vm.InsertSparkCommand.Execute(vm.Sparks[0]);
        Assert.StartsWith("요즘 나는", vm.Text, StringComparison.Ordinal);

        _vm.OnError("POST", "/api/v1/ai/writing-sparks", HttpStatusCode.ServiceUnavailable, "AI_UNAVAILABLE");
        await vm.GetSparksCommand.ExecuteAsync(null);
        Assert.Single(vm.Sparks);
        Assert.Null(vm.ErrorKey);
        Assert.Equal(_vm.I18n[LocaleKeys.WriteAiSparksNone], vm.SparksStatus);

        // No model behind the server: it answers, with nothing. A press never ends in silence.
        _vm.OnJson("POST", "/api/v1/ai/writing-sparks", new WritingSparksResponse
        {
            AiMode = AiMode.OfflineFallback,
            Sparks = [],
            SuggestedEmotionTags = [],
        }, HzJsonContext.Default.WritingSparksResponse);
        await vm.GetSparksCommand.ExecuteAsync(null);
        Assert.Empty(vm.Sparks);
        Assert.Equal(_vm.I18n[LocaleKeys.WriteAiSparksNone], vm.SparksStatus);
    }

    [Fact]
    public void The_safety_preview_reads_what_was_typed_in_a_windows_text_box_line_by_line()
    {
        // "leaving ... set the date" in one breath is a crisis phrase; on two lines it is a job and a day out.
        const string Lines = "오래 다닌 회사를 떠나요\r날짜를 정했어요, 친구들과 바다를 보러 가는 날이에요.";
        var safety = new OfflineSafetyPreview();
        Assert.True(safety.Assess(Lines, "ko_KR").IsCrisis);
        Assert.False(safety.Assess(LineEnds.Unix(Lines), "ko_KR").IsCrisis);

        var vm = Create();
        vm.Text = Lines;
        vm.AssessNow();
        Assert.False(vm.ShowCrisisWarning);
    }

    [Fact]
    public async Task A_letter_typed_in_a_windows_text_box_is_sent_with_the_lines_every_client_reads()
    {
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        _vm.OnJson("POST", "/api/v1/letters/preview", M.Draft(), HzJsonContext.Default.LetterDraft);
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.Text = "이사 온 동네가 아직 낯설어요.\r저녁이면 전에 살던 곳을 검색해 보게 돼요.\r\n다들 언제쯤 마음을 붙이셨나요?";
        await vm.ReviewCommand.ExecuteAsync(null);
        var body = _vm.Requests("POST", "/api/v1/letters/preview").Single().Body;
        Assert.DoesNotContain("\\r", body, StringComparison.Ordinal);
        Assert.Equal(2, body!.Split("\\n").Length - 1);
    }

    [Fact]
    public void Submitted_letter_clears_the_editor()
    {
        var vm = Create();
        vm.Text = LongText;

        _vm.Messenger.Send(new LetterSubmittedMessage("l1"));

        Assert.Equal(string.Empty, vm.Text);
    }

    [Fact]
    public void Discarded_letter_clears_the_editor()
    {
        var vm = Create();
        vm.Text = LongText;

        _vm.Messenger.Send(new LetterDiscardedMessage());

        Assert.Equal(string.Empty, vm.Text);
    }
}

public sealed class ReviewDiffViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    [Fact]
    public async Task Preview_tracks_the_masked_version_and_invalid_edits_cannot_be_sent()
    {
        var config = M.Config() with { Privacy = new ConfigPrivacy { OperatorName = "Office", OfficerName = "Officer",
            Contact = "desk", StaffAccessLogRetentionMonths = 17 } };
        _vm.OnJson("GET", "/api/v1/config/public", config, HzJsonContext.Default.PublicConfig);
        var vm = Create(M.Draft() with { KoreanTranslation = new ContentTranslationView { TranslatedText = "번역" } });
        await vm.OnAppearingAsync();
        Assert.Contains("Office", vm.OperatorTrust, StringComparison.Ordinal);
        Assert.Contains("17", vm.OperatorTrust, StringComparison.Ordinal);
        Assert.True(vm.HasPreviewTranslationKo);
        vm.ProcessedText = "  x  ";
        Assert.False(vm.HasPreviewTranslationKo);
        Assert.NotEmpty(vm.LengthHint);
        await vm.ConfirmCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Requests("POST", "/api/v1/letters"));
    }

    [Fact]
    public async Task Blocked_uses_its_own_notice()
    {
        var routed = M.Confirmed("d1", routed: true);
        _vm.OnJson("POST", "/api/v1/letters", routed with { Letter = routed.Letter with { RiskLevel = RiskLevel.Blocked } },
            HzJsonContext.Default.ConfirmResponse);
        await Create().ConfirmCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.ResourcesBlockedNotice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    private ReviewDiffViewModel Create(LetterDraft? draft = null)
    {
        var vm = new ReviewDiffViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Messenger, _vm.Haptics, _vm.I18n);
        vm.ApplyParameters(new Dictionary<string, object> { [NavParams.Draft] = draft ?? M.Draft() });
        return vm;
    }

    [Fact]
    public void Shows_the_masked_text_with_what_was_hidden_and_takes_edits_back()
    {
        var vm = Create();

        Assert.Equal(M.Draft().ProcessedText, vm.ProcessedText);
        // The kinds its rules found come from the server in English, a kind the model found in the letter's language.
        Assert.Equal([_vm.I18n[LocaleKeys.SafetyPiiName], "학교"], vm.FlaggedTerms);
        Assert.False(vm.IsEdited);

        // A Windows text box gives the same text back with line ends of its own.
        vm.Load(M.Draft(processed: "첫 줄이에요.\n둘째 줄이에요."));
        vm.ProcessedText = "첫 줄이에요.\r둘째 줄이에요.";
        Assert.False(vm.IsEdited);
        vm.Load(M.Draft());

        vm.ProcessedText += " 덧붙인 말";
        Assert.True(vm.IsEdited);
        vm.ResetEditsCommand.Execute(null);
        Assert.False(vm.IsEdited);
        Assert.Equal(M.Draft().ProcessedText, vm.ProcessedText);
    }

    [Fact]
    public async Task Delivery_note_uses_the_configured_delay_or_the_generic_copy()
    {
        var vm = Create();
        Assert.Equal(_vm.I18n[LocaleKeys.ReviewModerationNotice], vm.DeliveryNoteText);

        _vm.OnJson("GET", "/api/v1/config/public", M.Config(deliveryDelay: 2760), HzJsonContext.Default.PublicConfig);
        await vm.OnAppearingAsync();
        Assert.Equal(_vm.I18n.Format(LocaleKeys.ReviewDeliveryDelayNote, ("minutes", 46)), vm.DeliveryNoteText);
    }

    [Fact]
    public async Task Reading_hours_are_said_once_the_server_states_them_and_never_beside_a_letter_in_danger()
    {
        var vm = Create();
        vm.Load(M.Draft());
        Assert.False(vm.HasReadingHours);

        var config = M.Config();
        var hours = new ConfigReadingHours { Days = [1, 2, 3, 4, 5], Start = "09:00", End = "18:00", TimeZone = "Asia/Seoul" };
        _vm.OnJson("GET", "/api/v1/config/public", config with { Delivery = config.Delivery with { ReadingHours = hours } },
            HzJsonContext.Default.PublicConfig);
        await vm.OnAppearingAsync();
        Assert.True(vm.HasReadingHours);
        Assert.Contains(_vm.I18n[LocaleKeys.LetterReadingDaysWeek], vm.ReadingHoursText, StringComparison.Ordinal);

        vm.Load(M.Draft() with { SafetyRouted = true });
        Assert.False(vm.HasReadingHours);
    }

    [Theory]
    [InlineData(null)]
    [InlineData(9)]
    public async Task Unsent_note_states_the_servers_days_or_nothing(int? days)
    {
        var vm = Create();
        Assert.False(vm.HasUnsentNote);

        // An older server does not say how long it keeps an unsent letter: then nothing is promised.
        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = 3, DraftRetentionDays = days } },
            HzJsonContext.Default.PublicConfig);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);
        await vm.OnAppearingAsync();

        Assert.Contains(nameof(vm.HasUnsentNote), raised);
        Assert.Equal(days is not null, vm.HasUnsentNote);
        Assert.Equal(days is { } n ? _vm.I18n.Format(LocaleKeys.ReviewUnsentNote, ("draftDays", n)) : null, vm.UnsentNoteText);
    }

    [Fact]
    public async Task Origin_notice_states_the_servers_retention_months()
    {
        var vm = Create();
        Assert.Equal(_vm.I18n.Format(LocaleKeys.PrivacyOriginNotice, ("months", BuildDefaults.OriginRetentionMonths)), vm.OriginNoticeText);

        var months = BuildDefaults.OriginRetentionMonths + 4;
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = months } },
            HzJsonContext.Default.PublicConfig);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);
        await vm.OnAppearingAsync();

        Assert.Contains(nameof(vm.OriginNoticeText), raised);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.PrivacyOriginNotice, ("months", months)), vm.OriginNoticeText);
        Assert.Contains($"{months}개월", vm.OriginNoticeText, StringComparison.Ordinal);
        Assert.DoesNotContain("{", vm.OriginNoticeText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Confirm_sends_the_edited_text_keeps_the_letter_in_the_vault_and_opens_the_inbox()
    {
        _vm.OnJson("POST", "/api/v1/letters", M.Confirmed("d1", "edited text that is long enough to submit for review"), HzJsonContext.Default.ConfirmResponse, HttpStatusCode.Created);
        var submitted = new List<string>();
        _vm.Messenger.Register<LetterSubmittedMessage>(this, (_, m) => submitted.Add(m.LetterId));
        var vm = Create();
        vm.ProcessedText = "edited text that is long enough to submit for review";

        await vm.ConfirmCommand.ExecuteAsync(null);

        var body = _vm.Requests("POST", "/api/v1/letters").Single().Body;
        Assert.Contains("\"processedText\":\"edited text that is long enough to submit for review\"", body, StringComparison.Ordinal);
        // The UDP origin probe is gone: no probe is asked for and no probe id is sent.
        Assert.DoesNotContain("originProbeId", body, StringComparison.Ordinal);
        Assert.Empty(_vm.Requests("POST", "/api/v1/origin-probes"));
        Assert.Equal((AppRoutes.Inbox, LocaleKeys.LetterSubmitSuccess), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Parameters![NavParams.Notice]));
        Assert.Equal(["d1"], submitted);
        var kept = await _vm.Vault.GetLetterAsync(VmWorld.Origin, "d1");
        Assert.Equal("edited text that is long enough to submit for review", kept!.Letter.ProcessedText);
        Assert.Contains(HapticKind.Confirm, _vm.Haptics.Performed);
    }

    [Fact]
    public async Task Confirming_a_letter_of_the_counselor_pool_says_a_counselor_will_answer()
    {
        // Its writer is 14 to 17: a counselor answers it, which may take longer.
        var confirmed = M.Confirmed("d1", "edited text that is long enough to submit for review");
        _vm.OnJson("POST", "/api/v1/letters", confirmed with { Letter = confirmed.Letter with { Pool = LetterPool.Counselor } },
            HzJsonContext.Default.ConfirmResponse, HttpStatusCode.Created);
        var vm = Create();

        await vm.ConfirmCommand.ExecuteAsync(null);

        Assert.Equal((AppRoutes.Inbox, LocaleKeys.LetterCounselorSubmitSuccess), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Parameters![NavParams.Notice]));
    }

    [Theory]
    [InlineData(LetterPool.Peer)]
    [InlineData(LetterPool.Unrecognized)]
    public async Task Confirming_a_peer_letter_or_one_of_a_pool_this_build_does_not_know_keeps_the_usual_notice(LetterPool pool)
    {
        var confirmed = M.Confirmed("d1", "edited text that is long enough to submit for review");
        var json = JsonSerializer.Serialize(confirmed with { Letter = confirmed.Letter with { Pool = LetterPool.Peer } }, HzJsonContext.Default.ConfirmResponse);
        Assert.Contains("\"pool\":\"PEER\"", json, StringComparison.Ordinal);
        if (pool == LetterPool.Unrecognized)
        {
            json = json.Replace("\"pool\":\"PEER\"", "\"pool\":\"MENTOR\"", StringComparison.Ordinal);
        }
        _vm.On("POST", "/api/v1/letters", _ => Responses.Json(HttpStatusCode.Created, json));
        var vm = Create();

        await vm.ConfirmCommand.ExecuteAsync(null);

        Assert.Null(vm.ErrorKey);
        Assert.Equal((AppRoutes.Inbox, LocaleKeys.LetterSubmitSuccess), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Parameters![NavParams.Notice]));
    }

    [Fact]
    public async Task A_routed_letter_of_the_counselor_pool_still_opens_exit_support()
    {
        // HIGH: the support resources first (a counselor still sees it, first in the queue).
        var routed = M.Confirmed("d1", routed: true);
        _vm.OnJson("POST", "/api/v1/letters", routed with { Letter = routed.Letter with { Pool = LetterPool.Counselor } },
            HzJsonContext.Default.ConfirmResponse, HttpStatusCode.Created);
        var vm = Create(M.Draft(routed: true, risk: RiskLevel.High));

        await vm.ConfirmCommand.ExecuteAsync(null);

        Assert.Equal(AppRoutes.Exit, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.ResourcesHighRiskNotice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(null)]
    public async Task Confirm_keeps_no_copy_of_a_letter_the_server_hides_or_does_not_say_about(bool? masked)
    {
        // Held for review, or an older server that sends no `masked`: the inbox keeps the letter once it shows it
        // unmasked.
        var held = M.Confirmed("d1", "edited text that is long enough to submit for review");
        _vm.OnJson("POST", "/api/v1/letters", held with { Letter = held.Letter with { RiskLevel = RiskLevel.Sensitive, Masked = masked } },
            HzJsonContext.Default.ConfirmResponse, HttpStatusCode.Created);
        var vm = Create();
        vm.ProcessedText = "edited text that is long enough to submit for review";

        await vm.ConfirmCommand.ExecuteAsync(null);

        Assert.Equal(AppRoutes.Inbox, _vm.Navigator.Last.Route);
        Assert.Null(await _vm.Vault.GetLetterAsync(VmWorld.Origin, "d1"));
    }

    [Fact]
    public async Task Safety_routed_letters_open_exit_support()
    {
        _vm.OnJson("POST", "/api/v1/letters", M.Confirmed("d1", routed: true), HzJsonContext.Default.ConfirmResponse, HttpStatusCode.Created);
        var vm = Create(M.Draft(routed: true, risk: RiskLevel.High));
        Assert.True(vm.IsSafetyRouted);

        await vm.ConfirmCommand.ExecuteAsync(null);

        Assert.Equal(AppRoutes.Exit, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.ResourcesHighRiskNotice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Null(await _vm.Vault.GetLetterAsync(VmWorld.Origin, "d1"));
    }

    [Fact]
    public async Task Discard_asks_first_then_deletes_the_draft_and_goes_back()
    {
        _vm.OnNoContent("DELETE", "/api/v1/letters/d1/draft");
        var vm = Create();
        var discarded = 0;
        var editor = new object();
        _vm.Messenger.Register<LetterDiscardedMessage>(editor, (_, _) => discarded++);

        _vm.Dialogs.ConfirmAnswer = false;
        await vm.DiscardCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Requests("DELETE", "/api/v1/letters/d1/draft"));
        Assert.Equal(0, _vm.Navigator.BackCount);
        Assert.True(vm.HasDraft);
        Assert.Equal(0, discarded);

        _vm.Dialogs.ConfirmAnswer = true;
        await vm.DiscardCommand.ExecuteAsync(null);
        Assert.Single(_vm.Requests("DELETE", "/api/v1/letters/d1/draft"));
        Assert.Equal(1, _vm.Navigator.BackCount);
        // The question said that the letter will be gone: the editor clears it.
        Assert.Equal(1, discarded);
    }

    [Fact]
    public async Task Expired_draft_shows_the_draft_error()
    {
        _vm.OnError("POST", "/api/v1/letters", HttpStatusCode.NotFound, "DRAFT_NOT_FOUND");
        var vm = Create();

        await vm.ConfirmCommand.ExecuteAsync(null);

        Assert.Equal(LocaleKeys.ErrorDraftNotFound, vm.ErrorKey);
        Assert.False(vm.HasDraft);
        Assert.Empty(_vm.Navigator.Calls);
    }
}
