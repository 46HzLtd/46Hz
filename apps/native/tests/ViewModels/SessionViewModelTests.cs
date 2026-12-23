using System.Net;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.ViewModels;

namespace Hz46.Tests.ViewModels;

public sealed class OnboardingViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new(signedIn: false);

    public void Dispose() => _vm.Dispose();

    private const string OnboardPath = "/api/v1/session/onboard";

    private OnboardingViewModel Create() => new(_vm.Api, _vm.Sessions, _vm.Active, _vm.Config, _vm.Preferences, _vm.Clipboard,
        _vm.Dialer, _vm.Privacy, _vm.Navigator, _vm.Router, _vm.I18n, _vm.Clock);

    private void OnboardReturns(string token = "tok-new", string code = "46HZ-ABCD-EFGH") =>
        _vm.OnJson("POST", OnboardPath, new OnboardResponse
        {
            MigrationCode = code,
            SessionExpiresAt = M.Now.AddDays(30),
            SessionToken = token,
            User = M.User(),
        }, HzJsonContext.Default.OnboardResponse, HttpStatusCode.Created);

    private static OptionItem<OnboardAgeRange> Age(OnboardingViewModel vm, OnboardAgeRange age) => vm.AgeOptions.Single(o => o.Value == age);

    /// <summary>A screen on which 18 and over is already chosen (nothing is chosen beforehand).</summary>
    private OnboardingViewModel CreateAdult()
    {
        var vm = Create();
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Adult));
        return vm;
    }

    [Fact]
    public async Task Onboarding_stores_the_token_reveals_the_code_once_and_forgets_it_on_continue()
    {
        OnboardReturns();
        var vm = Create();
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under18));
        vm.SelectReplyTypeCommand.Execute(vm.ReplyTypeOptions[3]);
        vm.HasConsented = true;

        await vm.StartCommand.ExecuteAsync(null);

        var request = Assert.Single(_vm.Requests("POST", OnboardPath));
        Assert.Equal("maui", request.Header(HzApiClient.ClientHeaderName));
        Assert.Contains("\"ageRange\":\"UNDER_18\"", request.Body, StringComparison.Ordinal);
        Assert.Contains("\"preferredReplyType\":\"JUST_BEING_HEARD\"", request.Body, StringComparison.Ordinal);
        Assert.Contains("\"language\":\"ko_KR\"", request.Body, StringComparison.Ordinal);
        // The consent travels with the request, with the version of the wording this build shows.
        Assert.Contains("\"sensitiveConsent\":true", request.Body, StringComparison.Ordinal);
        Assert.Contains($"\"consentVersion\":\"{_vm.I18n[LocaleKeys.OnboardingConsentVersion]}\"", request.Body, StringComparison.Ordinal);
        Assert.Equal("tok-new", await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.True(vm.IsCodeRevealed);
        Assert.Equal("46HZ-ABCD-EFGH", vm.MigrationCode);
        Assert.Null(await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));

        await vm.CopyCodeCommand.ExecuteAsync(null);
        Assert.Equal("46HZ-ABCD-EFGH", _vm.Clipboard.Text);
        Assert.True(vm.IsCodeCopied);

        await vm.ContinueCommand.ExecuteAsync(null);
        Assert.Null(vm.MigrationCode);
        Assert.Equal(["signin:" + AppRoutes.Write], _vm.Router.Calls);
        Assert.Null(await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
    }

    [Fact]
    public async Task Opt_in_keeps_the_code_in_secure_storage_for_this_server_only()
    {
        OnboardReturns();
        var vm = CreateAdult();
        vm.HasConsented = true;
        await vm.StartCommand.ExecuteAsync(null);

        await vm.SaveCodeSecurelyCommand.ExecuteAsync(null);

        Assert.True(vm.IsCodeSavedSecurely);
        Assert.Equal("46HZ-ABCD-EFGH", await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
        Assert.Contains(SessionStore.MigrationCodeKey(VmWorld.Origin), _vm.Secure.Keys);
        Assert.Null(_vm.Preferences.Get(SessionStore.MigrationCodeKey(VmWorld.Origin)));
    }

    [Fact]
    public async Task Server_errors_show_only_the_error_key()
    {
        _vm.OnError("POST", OnboardPath, HttpStatusCode.TooManyRequests, "RATE_LIMITED");
        var vm = CreateAdult();
        vm.HasConsented = true;

        await vm.StartCommand.ExecuteAsync(null);

        Assert.Equal(LocaleKeys.ErrorRateLimited, vm.ErrorKey);
        Assert.Equal(_vm.I18n[LocaleKeys.ErrorRateLimited], vm.ErrorText);
        Assert.False(vm.IsCodeRevealed);
        Assert.False(vm.IsBusy);
    }

    // ---- the counselor pool (14 to 17) ----

    [Fact]
    public async Task Choosing_under_18_on_a_server_with_the_counselor_pool_shows_the_counselor_note()
    {
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { CounselorPool = true }, HzJsonContext.Default.PublicConfig);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.False(vm.ShowsUnder18CounselorNote);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);

        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under18));

        Assert.True(vm.ShowsUnder18CounselorNote);
        Assert.Contains(nameof(vm.ShowsUnder18CounselorNote), raised);

        // Another band takes it away again; "under 14" makes no letterbox at all.
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Adult));
        Assert.False(vm.ShowsUnder18CounselorNote);
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under14));
        Assert.False(vm.ShowsUnder18CounselorNote);
    }

    [Theory]
    [InlineData(null)]
    [InlineData(false)]
    public async Task A_server_without_the_counselor_pool_says_nothing_about_counselors(bool? counselorPool)
    {
        // An older server sends no flag: its minors are answered by peers as before.
        var config = M.Config() with { CounselorPool = counselorPool };
        Assert.Equal(counselorPool is not null,
            System.Text.Json.JsonSerializer.Serialize(config, HzJsonContext.Default.PublicConfig).Contains("counselorPool", StringComparison.Ordinal));
        _vm.OnJson("GET", "/api/v1/config/public", config, HzJsonContext.Default.PublicConfig);
        var vm = Create();
        await vm.OnAppearingAsync();

        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under18));

        Assert.False(vm.ShowsUnder18CounselorNote);
    }

    [Fact]
    public async Task The_counselor_note_waits_for_the_servers_config()
    {
        // Under 18 chosen before the config arrived (or while it cannot be fetched): no note until the server says so.
        var vm = Create();
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under18));
        Assert.False(vm.ShowsUnder18CounselorNote);

        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { CounselorPool = true }, HzJsonContext.Default.PublicConfig);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);
        await vm.OnAppearingAsync();

        Assert.True(vm.ShowsUnder18CounselorNote);
        Assert.Contains(nameof(vm.ShowsUnder18CounselorNote), raised);
    }

    // ---- the age range ----

    /// <summary>The range decides whether counselors or peers read the letters and cannot be changed later: a choice
    /// made beforehand would turn a 15-year-old who skips the question into an adult.</summary>
    [Fact]
    public async Task No_age_is_chosen_beforehand_and_nothing_is_sent_without_one()
    {
        OnboardReturns();
        var vm = Create();
        Assert.Null(vm.SelectedAge);
        Assert.All(vm.AgeOptions, option => Assert.False(option.IsSelected));

        // Consenting is not enough.
        vm.HasConsented = true;
        await vm.StartCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Handler.Requests);
        Assert.Equal(LocaleKeys.OnboardingAgeRequired, vm.ErrorKey);
        Assert.False(vm.IsCodeRevealed);

        // Choosing one takes the reminder away and keeps the consent.
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under18));
        Assert.Null(vm.ErrorKey);
        Assert.True(vm.HasConsented);
        await vm.StartCommand.ExecuteAsync(null);
        Assert.Contains("\"ageRange\":\"UNDER_18\"", Assert.Single(_vm.Requests("POST", OnboardPath)).Body, StringComparison.Ordinal);
    }

    // ---- consent to the processing of sensitive information ----

    [Fact]
    public async Task Without_the_consent_nothing_is_sent_and_the_screen_asks_for_it()
    {
        OnboardReturns();
        var vm = CreateAdult();
        Assert.False(vm.HasConsented);

        await vm.StartCommand.ExecuteAsync(null);

        Assert.Empty(_vm.Handler.Requests);
        Assert.Equal(LocaleKeys.OnboardingConsentRequired, vm.ErrorKey);
        Assert.False(vm.IsCodeRevealed);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));

        // Ticking the box takes the reminder away; unticking it again sends nothing either.
        vm.HasConsented = true;
        Assert.Null(vm.ErrorKey);
        vm.HasConsented = false;
        await vm.StartCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Handler.Requests);

        vm.HasConsented = true;
        await vm.StartCommand.ExecuteAsync(null);
        Assert.Single(_vm.Requests("POST", OnboardPath));
        Assert.True(vm.IsCodeRevealed);
    }

    [Fact]
    public async Task The_consent_states_the_servers_retention_months_and_leaves_them_out_when_unknown()
    {
        var vm = Create();
        // No config yet (and a server from before the troubling tier publishes no months for it): no number is made up.
        Assert.Null(vm.ConsentRetentionText);
        Assert.False(vm.HasConsentRetention);

        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = 5, TroublingRetentionMonths = 18 } },
            HzJsonContext.Default.PublicConfig);
        var raised = new List<string?>();
        vm.PropertyChanged += (_, e) => raised.Add(e.PropertyName);
        await vm.OnAppearingAsync();

        Assert.True(vm.HasConsentRetention);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.OnboardingConsentRetention, ("originMonths", 5), ("troublingMonths", 18)), vm.ConsentRetentionText);
        Assert.Contains("18", vm.ConsentRetentionText, StringComparison.Ordinal);
        Assert.DoesNotContain("{", vm.ConsentRetentionText, StringComparison.Ordinal);
        Assert.Contains(nameof(OnboardingViewModel.ConsentRetentionText), raised);

        // In the shown language.
        _vm.I18n.SetLocale("en_US");
        Assert.Equal(_vm.I18n.Format(LocaleKeys.OnboardingConsentRetention, ("originMonths", 5), ("troublingMonths", 18)), vm.ConsentRetentionText);
    }

    [Fact]
    public async Task The_chosen_servers_privacy_policy_can_be_read_before_consenting_without_changing_anything()
    {
        OnboardReturns();
        var vm = Create();
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under18));
        Assert.True(vm.HasPrivacyPolicy);

        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);

        // The chosen server's own page, in the browser; nothing went to the API and the screen kept its state.
        Assert.Equal([new Uri("https://seoul.46hz.kr/privacy")], _vm.Browser.Opened);
        Assert.Empty(_vm.Handler.Requests);
        Assert.Null(vm.ErrorKey);
        Assert.False(vm.HasConsented);
        Assert.Equal(OnboardAgeRange.Under18, vm.SelectedAge?.Value);
        Assert.True(vm.ShowsChoices);
        Assert.Empty(_vm.Navigator.Calls);

        // A browser that does not take the page says so with the fallback error, and still sends nothing.
        _vm.Browser.Accepts = false;
        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.CommonErrorFallback, vm.ErrorKey);
        Assert.Empty(_vm.Handler.Requests);
    }

    [Fact]
    public void The_consent_version_is_the_same_in_every_language_and_fits_what_the_server_accepts()
    {
        var vm = Create();
        var version = vm.ConsentVersion;
        Assert.InRange(version.Length, 1, 32);
        Assert.All(version, c => Assert.True(char.IsAsciiLetterOrDigit(c) || c is '.' or '-' or '_', version));
        foreach (var locale in new[] { "en_US", "zh_CN", "ko_KR" })
        {
            _vm.I18n.SetLocale(locale);
            Assert.Equal(version, vm.ConsentVersion);
        }
    }

    // ---- under 14 ----

    [Fact]
    public async Task Choosing_under_14_alone_commits_nothing_and_the_choice_can_still_be_changed()
    {
        OnboardReturns();
        var vm = Create();
        Assert.Equal([OnboardAgeRange.Under14, OnboardAgeRange.Under18, OnboardAgeRange.Adult], vm.AgeOptions.Select(o => o.Value));
        Assert.Equal(_vm.I18n[LocaleKeys.AgeUnder14], vm.AgeOptions[0].Label);

        // Stepping through the choices (arrow keys in a radio group select as they go) holds nothing.
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under14));
        Assert.True(vm.AgeOptions[0].IsSelected);
        Assert.False(vm.IsUnder14Blocked);
        Assert.True(vm.ShowsChoices);
        Assert.Null(_vm.Preferences.Get(Under14Gate.PreferenceKey));

        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Adult));
        vm.HasConsented = true;
        await vm.StartCommand.ExecuteAsync(null);
        Assert.Contains("\"ageRange\":\"ADULT\"", Assert.Single(_vm.Requests("POST", OnboardPath)).Body, StringComparison.Ordinal);
        Assert.True(vm.IsCodeRevealed);
    }

    [Fact]
    public async Task Answering_under_14_sends_nothing_makes_no_session_and_shows_the_youth_line_without_a_server()
    {
        // No server at all: the notice, the youth line and the support screen are bundled with the app.
        _vm.Unreachable = true;
        var vm = Create();
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Under14));
        // The age is answered before the consent is looked at, with or without the box ticked.
        vm.HasConsented = true;

        await vm.StartCommand.ExecuteAsync(null);

        Assert.Empty(_vm.Handler.Requests);
        Assert.True(vm.IsUnder14Blocked);
        Assert.False(vm.ShowsChoices);
        Assert.False(vm.IsCodeRevealed);
        Assert.False(vm.HasConsented);
        Assert.Null(vm.ErrorKey);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Empty(_vm.Secure.Keys);
        Assert.Empty(_vm.Router.Calls);
        // Only the time the question opens again is kept, on the device.
        Assert.Equal(_vm.Clock.GetUtcNow().Add(Under14Gate.RememberFor).ToUnixTimeSeconds().ToString(System.Globalization.CultureInfo.InvariantCulture),
            _vm.Preferences.Get(Under14Gate.PreferenceKey));

        // The youth line is one of the bundled Korean hotlines.
        Assert.Equal("1388", vm.YouthLine.Number);
        Assert.Equal(CrisisRegion.Kr, vm.YouthLine.Hotline.Region);
        Assert.Equal(_vm.I18n[LocaleKeys.ResourcesHotlineTitle1388], vm.YouthLine.Title);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.OnboardingUnder14Retry, ("hours", 24)), vm.Under14RetryText);

        // The support screen opens without a session.
        await vm.OpenSupportCommand.ExecuteAsync(null);
        Assert.Equal((AppRoutes.Exit, false), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.Empty(_vm.Handler.Requests);

        // Pressing Start again, or choosing another age, does nothing while the answer is remembered.
        vm.SelectAgeCommand.Execute(Age(vm, OnboardAgeRange.Adult));
        Assert.Equal(OnboardAgeRange.Under14, vm.SelectedAge?.Value);
        vm.HasConsented = true;
        await vm.StartCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Handler.Requests);
        Assert.True(vm.IsUnder14Blocked);
    }

    [Fact]
    public async Task The_under_14_answer_is_remembered_on_the_device_for_a_day_and_then_the_question_opens_again()
    {
        OnboardReturns();
        var first = Create();
        first.SelectAgeCommand.Execute(Age(first, OnboardAgeRange.Under14));
        await first.StartCommand.ExecuteAsync(null);
        Assert.True(first.IsUnder14Blocked);

        // The app was closed and opened again (a new screen over the same device preferences), an hour before the day
        // is over: still held, and nothing can be sent.
        _vm.Clock.Advance(Under14Gate.RememberFor - TimeSpan.FromHours(1));
        var later = Create();
        await later.OnAppearingAsync();
        Assert.True(later.IsUnder14Blocked);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.OnboardingUnder14Retry, ("hours", 1)), later.Under14RetryText);
        later.HasConsented = true;
        await later.StartCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Requests("POST", OnboardPath));

        // The day is over: the same screen opens the question again with no age chosen, the consent unticked.
        _vm.Clock.Advance(TimeSpan.FromHours(1));
        await later.OnAppearingAsync();
        Assert.False(later.IsUnder14Blocked);
        Assert.True(later.ShowsChoices);
        Assert.False(later.HasConsented);
        Assert.Null(_vm.Preferences.Get(Under14Gate.PreferenceKey));

        // The first screen still showed "under 14" as its choice: it is taken away too.
        await first.OnAppearingAsync();
        Assert.False(first.IsUnder14Blocked);
        Assert.Null(first.SelectedAge);
        Assert.All(first.AgeOptions, option => Assert.False(option.IsSelected));

        later.SelectAgeCommand.Execute(Age(later, OnboardAgeRange.Adult));
        later.HasConsented = true;
        await later.StartCommand.ExecuteAsync(null);
        Assert.Single(_vm.Requests("POST", OnboardPath));
        Assert.True(later.IsCodeRevealed);
    }

    [Fact]
    public async Task A_server_that_refuses_for_age_is_believed_and_no_session_is_kept()
    {
        _vm.OnError("POST", OnboardPath, HttpStatusCode.Forbidden, "UNDER_14");
        var vm = CreateAdult();
        vm.HasConsented = true;

        await vm.StartCommand.ExecuteAsync(null);

        Assert.True(vm.IsUnder14Blocked);
        Assert.Null(vm.ErrorKey);
        Assert.False(vm.IsCodeRevealed);
        Assert.False(vm.IsBusy);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.NotNull(_vm.Preferences.Get(Under14Gate.PreferenceKey));
    }

    [Fact]
    public async Task The_youth_line_is_called_with_one_tap_or_its_number_is_copied()
    {
        var vm = Create();
        Assert.True(vm.CanDial);
        await vm.CallYouthLineCommand.ExecuteAsync(null);
        Assert.Equal(["1388"], _vm.Dialer.Dialed);
        Assert.Null(vm.NoticeKey);

        _vm.Dialer.IsSupported = false;
        Assert.False(vm.CanDial);
        await vm.CallYouthLineCommand.ExecuteAsync(null);
        Assert.Equal("1388", _vm.Clipboard.Text);
        Assert.Equal(LocaleKeys.ResourcesNumberCopied, vm.NoticeKey);
        Assert.Equal(["1388"], _vm.Dialer.Dialed);
    }
}

public sealed class Under14GateTests
{
    private readonly InMemoryPreferences _preferences = new();
    private readonly Hz46.Tests.Support.ManualTimeProvider _clock = new();

    private Under14Gate Create() => new(_preferences, _clock);

    [Fact]
    public void Nothing_is_remembered_until_the_answer_is_given()
    {
        var gate = Create();
        Assert.False(gate.IsBlocked);
        Assert.Null(gate.BlockedUntil);
        Assert.Equal(0, gate.HoursLeft);
        Assert.Null(_preferences.Get(Under14Gate.PreferenceKey));
    }

    [Fact]
    public void The_answer_holds_for_a_day_counted_in_whole_hours_and_is_forgotten_afterwards()
    {
        var gate = Create();
        var until = gate.Remember();
        Assert.Equal(_clock.GetUtcNow() + Under14Gate.RememberFor, until);
        Assert.True(gate.IsBlocked);
        Assert.Equal(24, gate.HoursLeft);

        // 23 h 59 min left reads as 24, 1 h 59 min as 2, exactly 1 h as 1, 2 min as 1 (another screen reads the same).
        _clock.Advance(TimeSpan.FromMinutes(1));
        Assert.Equal(24, gate.HoursLeft);
        _clock.Advance(TimeSpan.FromHours(22));
        Assert.Equal(2, Create().HoursLeft);
        _clock.Advance(TimeSpan.FromMinutes(59));
        Assert.Equal(1, gate.HoursLeft);
        _clock.Advance(TimeSpan.FromMinutes(58));
        Assert.True(gate.IsBlocked);
        Assert.Equal(1, gate.HoursLeft);

        _clock.Advance(TimeSpan.FromMinutes(2));
        Assert.False(gate.IsBlocked);
        Assert.Equal(0, gate.HoursLeft);
        Assert.Null(_preferences.Get(Under14Gate.PreferenceKey));
    }

    [Theory]
    [InlineData("")]
    [InlineData("tomorrow")]
    [InlineData("-5")]
    [InlineData("1.5")]
    [InlineData("99999999999999999999")]
    [InlineData("9223372036854775807")]
    public void A_value_that_is_no_time_is_dropped(string stored)
    {
        _preferences.Set(Under14Gate.PreferenceKey, stored);
        var gate = Create();
        Assert.False(gate.IsBlocked);
        Assert.Null(_preferences.Get(Under14Gate.PreferenceKey));
    }

    [Fact]
    public void A_time_further_away_than_a_day_never_holds_the_device_longer_than_a_day()
    {
        // The clock was set back after the answer (or the value was edited): a year away.
        var far = _clock.GetUtcNow().AddDays(365).ToUnixTimeSeconds();
        _preferences.Set(Under14Gate.PreferenceKey, far.ToString(System.Globalization.CultureInfo.InvariantCulture));
        var gate = Create();

        Assert.Equal(_clock.GetUtcNow() + Under14Gate.RememberFor, gate.BlockedUntil);
        Assert.Equal(24, gate.HoursLeft);
        _clock.Advance(Under14Gate.RememberFor);
        Assert.False(gate.IsBlocked);
    }
}

public sealed class MigrationRecoveryViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new(signedIn: false);

    public void Dispose() => _vm.Dispose();

    private MigrationRecoveryViewModel Create() => new(_vm.Api, _vm.Sessions, _vm.Active, _vm.Config, _vm.Clipboard, _vm.Router, _vm.I18n);

    private void RecoverReturns() =>
        _vm.OnJson("POST", "/api/v1/session/recover", new RecoverResponse
        {
            SessionExpiresAt = M.Now.AddDays(30),
            SessionToken = "tok-recovered",
            User = M.User(),
        }, HzJsonContext.Default.RecoverResponse);

    [Theory]
    [InlineData("abcd", "ABCD")]
    [InlineData("abcde", "ABCD-E")]
    [InlineData("46HZ-ABCD-EFGH", "ABCD-EFGH")]
    [InlineData("46hz-1234-5678", "1234-5678")]
    [InlineData("12345678", "1234-5678")]
    [InlineData("HZ-WXYZ-2345", "WXYZ-2345")]
    public void Formats_the_code_part_like_the_web(string raw, string expected) =>
        Assert.Equal(expected, MigrationRecoveryViewModel.FormatCodePart(raw, "HZ-"));

    [Fact]
    public async Task Recovers_with_the_configured_prefix_and_stores_the_new_token()
    {
        RecoverReturns();
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(prefix: "HZ-"), HzJsonContext.Default.PublicConfig);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.Equal("HZ-", vm.Prefix);

        vm.CodePart = "wxyz2345";
        Assert.Equal("WXYZ-2345", vm.CodePart);
        await vm.RecoverCommand.ExecuteAsync(null);

        Assert.Contains("\"migrationCode\":\"HZ-WXYZ-2345\"", Assert.Single(_vm.Requests("POST", "/api/v1/session/recover")).Body, StringComparison.Ordinal);
        Assert.Equal("tok-recovered", await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Equal(["signin:" + AppRoutes.Inbox + ":" + LocaleKeys.InboxRestoredSuccess], _vm.Router.Calls);
    }

    [Fact]
    public async Task Legacy_prefix_typed_in_full_is_kept()
    {
        RecoverReturns();
        var vm = Create();
        vm.CodePart = "46hz-abcd-efgh";

        await vm.RecoverCommand.ExecuteAsync(null);

        Assert.Contains("\"migrationCode\":\"46HZ-ABCD-EFGH\"", _vm.Requests("POST", "/api/v1/session/recover").Single().Body, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Incomplete_or_invalid_codes_show_the_invalid_code_copy()
    {
        _vm.OnError("POST", "/api/v1/session/recover", HttpStatusCode.Unauthorized, "INVALID_CODE");
        var vm = Create();
        vm.CodePart = "ABC";
        await vm.RecoverCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.OnboardingErrorInvalidCode, vm.ErrorKey);
        Assert.Empty(_vm.Requests("POST", "/api/v1/session/recover"));

        vm.CodePart = "ABCD-EFGH";
        await vm.RecoverCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.OnboardingErrorInvalidCode, vm.ErrorKey);
        Assert.Empty(_vm.Router.Calls);
    }

    [Fact]
    public async Task Paste_without_a_code_explains_and_with_a_code_restores_immediately()
    {
        RecoverReturns();
        var vm = Create();
        _vm.Clipboard.Text = "hello";
        await vm.PasteCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.OnboardingClipboardNoCode, vm.ErrorKey);

        _vm.Clipboard.Text = " 46HZ-QRST-2345 ";
        await vm.PasteCommand.ExecuteAsync(null);
        Assert.Contains("46HZ-QRST-2345", _vm.Requests("POST", "/api/v1/session/recover").Single().Body, StringComparison.Ordinal);
        Assert.Equal(string.Empty, vm.CodePart);
    }

    [Fact]
    public async Task Saved_code_from_secure_storage_can_be_used()
    {
        RecoverReturns();
        await _vm.Sessions.SaveMigrationCodeAsync(VmWorld.Origin, "46HZ-SAVE-D234");
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.HasSavedCode);

        await vm.UseSavedCodeCommand.ExecuteAsync(null);

        Assert.Contains("46HZ-SAVE-D234", _vm.Requests("POST", "/api/v1/session/recover").Single().Body, StringComparison.Ordinal);
    }
}
