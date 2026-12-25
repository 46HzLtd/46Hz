using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.Support;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

public sealed class ExitSupportViewModelTests : IDisposable
{
    private static readonly string[] Allowed =
        ["109", "1393", "1577-0199", "1388", "1588-9191", "1588-5644", "400-161-9995", "12355", "010-82951332"];

    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private ExitSupportViewModel Create() =>
        new(_vm.Config, _vm.Dialer, _vm.Clipboard, _vm.Haptics, _vm.Accessibility, _vm.MainThread, _vm.I18n, _vm.Clock);

    [Fact]
    public async Task Works_offline_with_kr_hotlines_only_and_shows_cn_on_a_chinese_screen_whose_server_offers_it()
    {
        _vm.Unreachable = true;
        using var vm = Create();
        await vm.OnAppearingAsync();

        Assert.NotEmpty(vm.Hotlines);
        Assert.All(vm.Hotlines, h => Assert.Equal(CrisisRegion.Kr, h.Hotline.Region));
        Assert.All(vm.Hotlines, h => Assert.Contains(h.Number, Allowed));
        Assert.Contains(vm.Hotlines, h => h.Number == "109");

        _vm.Unreachable = false;
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(china: true), HzJsonContext.Default.PublicConfig);
        // On a Korean or English screen 010-82951332 reads like a Korean mobile phone.
        foreach (var locale in new[] { "ko_KR", "en_US" })
        {
            _vm.I18n.CurrentLocale = locale;
            await vm.OnAppearingAsync();
            Assert.All(vm.Hotlines, h => Assert.Equal(CrisisRegion.Kr, h.Hotline.Region));
            Assert.Equal(["109", "1393"], vm.QuickCalls.Select(h => h.Number));
            // Every line of a Korean screen is Korean: none says so.
            Assert.All(vm.Hotlines, h => Assert.Equal(locale != "ko_KR", h.ShowsRegion));
        }

        // The open screen follows the language at once, both ways.
        _vm.I18n.CurrentLocale = "zh_CN";
        Assert.Contains(vm.Hotlines, h => h.Hotline.Region == CrisisRegion.Cn);
        Assert.All(vm.Hotlines, h => Assert.Contains(h.Number, Allowed));
        Assert.Equal(["109", "400-161-9995"], vm.QuickCalls.Select(h => h.Number));
        _vm.I18n.CurrentLocale = "ko_KR";
        Assert.All(vm.Hotlines, h => Assert.Equal(CrisisRegion.Kr, h.Hotline.Region));
    }

    [Fact]
    public void A_quick_call_says_who_answers_and_the_button_name_holds_those_words()
    {
        using var vm = Create();
        Assert.All(vm.QuickCalls, call =>
        {
            Assert.StartsWith(call.Number + " · ", call.QuickCallText, StringComparison.Ordinal);
            Assert.Contains(call.QuickCallText, call.QuickCallDescription, StringComparison.Ordinal);
            Assert.EndsWith(_vm.I18n[LocaleKeys.ResourcesCallAction], call.QuickCallDescription, StringComparison.Ordinal);
        });
    }

    [Fact]
    public async Task Calls_with_one_tap_or_copies_the_number_where_the_device_cannot_dial()
    {
        using var vm = Create();
        await vm.CallCommand.ExecuteAsync(vm.Hotlines[0]);
        Assert.Equal([vm.Hotlines[0].Number], _vm.Dialer.Dialed);

        _vm.Dialer.IsSupported = false;
        await vm.CallCommand.ExecuteAsync(vm.Hotlines[0]);
        Assert.Equal(vm.Hotlines[0].Number, _vm.Clipboard.Text);
        Assert.Equal(LocaleKeys.ResourcesNumberCopied, vm.NoticeKey);
    }

    [Fact]
    public void Breathing_follows_4_5_4_with_haptics_and_announcements()
    {
        using var vm = Create();

        vm.ToggleBreathingCommand.Execute(null);
        Assert.True(vm.IsBreathing);
        Assert.Equal(BreathingPhase.Inhale, vm.Phase);
        Assert.Equal(_vm.I18n[LocaleKeys.ResourcesExitBreathStop], vm.BreathToggleText);

        _vm.Clock.Advance(TimeSpan.FromSeconds(4));
        Assert.Equal(BreathingPhase.Hold, vm.Phase);
        Assert.Equal(1.0, vm.RingScale, 3);
        _vm.Clock.Advance(TimeSpan.FromSeconds(5));
        Assert.Equal(BreathingPhase.Exhale, vm.Phase);
        // One distinct cue per phase, in order.
        var breathing = _vm.Haptics.Performed.Where(k => k is HapticKind.BreatheIn or HapticKind.BreatheHold or HapticKind.BreatheOut).ToList();
        Assert.Equal(new[] { HapticKind.BreatheHold, HapticKind.BreatheOut }, breathing.SkipWhile(k => k == HapticKind.BreatheIn));
        Assert.DoesNotContain(HapticKind.Tick, _vm.Haptics.Performed);
        Assert.Contains(_vm.I18n[LocaleKeys.ResourcesBreathExhale], _vm.Accessibility.Announced);

        vm.ToggleBreathingCommand.Execute(null);
        Assert.False(vm.IsBreathing);
    }

    [Fact]
    public void Reduced_motion_turns_off_haptics_and_the_ring_animation()
    {
        _vm.Accessibility.PrefersReducedMotion = true;
        using var vm = Create();

        vm.ToggleBreathingCommand.Execute(null);
        _vm.Clock.Advance(TimeSpan.FromSeconds(5));

        Assert.False(vm.AnimationsEnabled);
        Assert.Equal(1.0, vm.RingScale);
        Assert.Empty(_vm.Haptics.Performed);
        Assert.NotEmpty(_vm.Accessibility.Announced);
    }
}

public sealed class SettingsViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private SettingsViewModel Create() => new(_vm.Api, _vm.Sessions, _vm.Active, _vm.Config, _vm.Vault, _vm.FileSaver, _vm.Theme,
        _vm.Clipboard, _vm.Dialogs, _vm.Navigator, _vm.Router, _vm.Privacy, _vm.StaffConsole, _vm.Messenger, _vm.I18n);

    private void Prefs() => _vm.OnJson("PATCH", "/api/v1/session/preferences",
        new PreferencesResponse { Locale = "ko_KR", Theme = "dark", User = M.User(ReplyType.Advice) }, HzJsonContext.Default.PreferencesResponse);

    [Fact]
    public async Task Loads_the_profile_and_switches_locale_theme_and_reply_preference()
    {
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        Prefs();
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.Equal("Letter ABCDE", vm.AnonymousHandle);
        Assert.Equal(ReplyType.Comfort, vm.SelectedReplyType!.Value);
        Assert.Empty(_vm.Requests("PATCH", "/api/v1/session/preferences"));

        vm.SelectLocaleCommand.Execute(vm.LocaleOptions.Single(o => o.Value == "en_US"));
        Assert.Equal("en_US", _vm.I18n.CurrentLocale);
        Assert.Equal(_vm.I18n[LocaleKeys.ThemeDark], vm.ThemeOptions[2].Label);

        vm.SelectThemeCommand.Execute(vm.ThemeOptions.Single(o => o.Value == ThemeIds.Dark));
        Assert.Equal(ThemeIds.Dark, _vm.Theme.Current);

        vm.SelectReplyTypeCommand.Execute(vm.ReplyTypeOptions[1]);
        await Task.Delay(20);
        var bodies = _vm.Requests("PATCH", "/api/v1/session/preferences").Select(r => r.Body!).ToList();
        Assert.Contains(bodies, b => b.Contains("\"theme\":\"dark\"", StringComparison.Ordinal));
        Assert.Contains(bodies, b => b.Contains("\"preferredReplyType\":\"ADVICE\"", StringComparison.Ordinal));
        Assert.Equal(LocaleKeys.SettingsSaved, vm.NoticeKey);
    }

    [Fact]
    public async Task A_locale_switch_already_sees_the_new_option_selected()
    {
        // The switch makes the radio chips re-read IsSelected; a stale flag there froze the Windows app.
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        Prefs();
        var vm = Create();
        await vm.OnAppearingAsync();
        var before = vm.LocaleOptions.Single(o => o.IsSelected);
        var next = vm.LocaleOptions.First(o => !ReferenceEquals(o, before));
        bool? nextSelected = null;
        bool? beforeSelected = null;
        _vm.I18n.LocaleChanged += (_, _) =>
        {
            nextSelected = next.IsSelected;
            beforeSelected = before.IsSelected;
        };

        vm.SelectLocaleCommand.Execute(next);

        Assert.Equal(next.Value, _vm.I18n.CurrentLocale);
        Assert.True(nextSelected);
        Assert.False(beforeSelected);
    }

    [Fact]
    public async Task Rotating_the_code_reveals_it_once_and_replaces_a_kept_copy()
    {
        await _vm.Sessions.SaveMigrationCodeAsync(VmWorld.Origin, "46HZ-OLDC-ODE2");
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnJson("POST", "/api/v1/session/rotate-code", new RotateCodeResponse { MigrationCode = "46HZ-NEWC-ODE3", RotatedAt = M.Now },
            HzJsonContext.Default.RotateCodeResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.HasSavedCode);
        Assert.DoesNotContain("OLDC", vm.MaskedMigrationCode, StringComparison.Ordinal);

        await vm.RotateCodeCommand.ExecuteAsync(null);

        Assert.Equal("46HZ-NEWC-ODE3", vm.NewMigrationCode);
        Assert.Equal("46HZ-NEWC-ODE3", await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
        await vm.CopyNewCodeCommand.ExecuteAsync(null);
        Assert.Equal("46HZ-NEWC-ODE3", _vm.Clipboard.Text);
        vm.OnDisappearing();
        Assert.Null(vm.NewMigrationCode);
    }

    [Fact]
    public async Task Logout_everywhere_asks_then_removes_this_servers_vault_entries()
    {
        await _vm.Vault.SaveLetterAsync(new Core.Vault.VaultLetter
        {
            Server = VmWorld.Origin.Value, Id = "l1", ProcessedText = "t", Status = LetterStatus.Approved, CreatedAt = M.Now,
        });
        _vm.OnNoContent("POST", "/api/v1/session/logout");
        var vm = Create();

        _vm.Dialogs.ConfirmAnswer = false;
        await vm.LogoutEverywhereCommand.ExecuteAsync(null);
        Assert.Empty(_vm.Requests("POST", "/api/v1/session/logout"));

        _vm.Dialogs.ConfirmAnswer = true;
        await vm.LogoutEverywhereCommand.ExecuteAsync(null);

        Assert.Contains("all=true", _vm.Requests("POST", "/api/v1/session/logout").Single().Uri.Query, StringComparison.Ordinal);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Empty(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
        Assert.Equal(["forget", "leave"], _vm.Router.Calls);
    }

    [Fact]
    public async Task A_failed_logout_everywhere_keeps_the_session_and_says_so()
    {
        await _vm.Vault.SaveLetterAsync(new Core.Vault.VaultLetter
        {
            Server = VmWorld.Origin.Value, Id = "l1", ProcessedText = "t", Status = LetterStatus.Approved, CreatedAt = M.Now,
        });
        _vm.Unreachable = true;
        var vm = Create();

        await vm.LogoutEverywhereCommand.ExecuteAsync(null);

        // Still signed in with the token, so trying again can still end the other devices' sessions.
        Assert.Equal(LocaleKeys.CommonOffline, vm.ErrorKey);
        Assert.Equal(VmWorld.Token, await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Single(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
        Assert.Empty(_vm.Router.Calls);

        _vm.Unreachable = false;
        _vm.OnNoContent("POST", "/api/v1/session/logout");
        await vm.LogoutEverywhereCommand.ExecuteAsync(null);

        Assert.Null(vm.ErrorKey);
        Assert.Equal("Bearer " + VmWorld.Token, _vm.Requests("POST", "/api/v1/session/logout")[^1].Header("Authorization"));
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Empty(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
        Assert.Equal(["forget", "leave"], _vm.Router.Calls);
    }

    [Fact]
    public async Task Logout_clears_the_local_token_even_offline()
    {
        _vm.Unreachable = true;
        var vm = Create();

        await vm.LogoutCommand.ExecuteAsync(null);

        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Equal(["leave"], _vm.Router.Calls);
    }

    [Fact]
    public async Task Vault_export_and_erase()
    {
        await _vm.Vault.SaveLetterAsync(new Core.Vault.VaultLetter
        {
            Server = VmWorld.Origin.Value, Id = "l1", ProcessedText = "간직한 편지", Status = LetterStatus.Approved, CreatedAt = M.Now,
        });
        var vm = Create();

        await vm.ExportVaultCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.VaultExported, vm.NoticeKey);
        Assert.Contains("간직한 편지", _vm.FileSaver.Content, StringComparison.Ordinal);

        _vm.FileSaver.Accept = false;
        vm.NoticeKey = null;
        await vm.ExportVaultCommand.ExecuteAsync(null);
        Assert.Null(vm.NoticeKey);

        await vm.EraseVaultCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.VaultErased, vm.NoticeKey);
        Assert.Empty(await _vm.Vault.GetLettersAsync());
    }

    [Fact]
    public async Task Change_server_keeps_the_session_for_its_origin()
    {
        var vm = Create();

        await vm.ChangeServerCommand.ExecuteAsync(null);

        Assert.Equal((AppRoutes.ServerPicker, true), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.Equal(VmWorld.Token, await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
    }

    [Fact]
    public async Task My_records_open_as_a_pushed_screen_without_asking_the_server_anything()
    {
        var vm = Create();

        await vm.OpenRecordsCommand.ExecuteAsync(null);

        Assert.Equal((AppRoutes.Records, false), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.Null(_vm.Navigator.Last.Parameters);
        Assert.Empty(_vm.Handler.Requests);
    }

    [Fact]
    public async Task Deleting_the_letterbox_opens_a_screen_of_its_own_and_deletes_nothing_here()
    {
        var vm = Create();

        await vm.OpenDeleteMailboxCommand.ExecuteAsync(null);

        Assert.Equal((AppRoutes.DeleteMailbox, false), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.Empty(_vm.Dialogs.Shown);
        Assert.Empty(_vm.Handler.Requests);
    }

    [Fact]
    public async Task The_privacy_policy_opens_this_servers_own_page_in_the_browser_without_asking_the_api()
    {
        var vm = Create();
        Assert.True(vm.HasPrivacyPolicy);

        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);

        Assert.Equal([new Uri("https://seoul.46hz.kr/privacy")], _vm.Browser.Opened);
        Assert.Null(vm.ErrorKey);
        Assert.Empty(_vm.Navigator.Calls);
        Assert.Empty(_vm.Handler.Requests);
    }

    [Fact]
    public async Task A_browser_that_does_not_take_the_privacy_policy_shows_the_fallback_error()
    {
        _vm.Browser.Accepts = false;
        var vm = Create();

        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);

        Assert.Single(_vm.Browser.Opened);
        Assert.Equal(LocaleKeys.CommonErrorFallback, vm.ErrorKey);
        Assert.Empty(_vm.Handler.Requests);
    }

    [Fact]
    public async Task Without_a_server_there_is_no_privacy_policy_to_open()
    {
        using var world = new VmWorld(connected: false);
        var vm = new SettingsViewModel(world.Api, world.Sessions, world.Active, world.Config, world.Vault, world.FileSaver,
            world.Theme, world.Clipboard, world.Dialogs, world.Navigator, world.Router, world.Privacy, world.StaffConsole, world.Messenger, world.I18n);
        Assert.False(vm.HasPrivacyPolicy);
        Assert.False(vm.HasStaffConsole);

        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);

        Assert.Empty(world.Browser.Opened);
        Assert.Equal(LocaleKeys.CommonErrorFallback, vm.ErrorKey);

        vm.ErrorKey = null;
        await vm.OpenStaffConsoleCommand.ExecuteAsync(null);

        Assert.Empty(world.Browser.Opened);
        Assert.Equal(LocaleKeys.CommonErrorFallback, vm.ErrorKey);
    }

    [Fact]
    public async Task The_staff_console_opens_this_servers_own_admin_page_in_the_browser_without_asking_the_api()
    {
        // Staff sign in there with their three words: the app has no staff screen, sign-in or token of its own.
        var vm = Create();
        Assert.True(vm.HasStaffConsole);

        await vm.OpenStaffConsoleCommand.ExecuteAsync(null);

        Assert.Equal([new Uri("https://seoul.46hz.kr/admin")], _vm.Browser.Opened);
        Assert.Null(vm.ErrorKey);
        Assert.Empty(_vm.Navigator.Calls);
        Assert.Empty(_vm.Handler.Requests);
        Assert.Equal(SessionStore.TokenKey(VmWorld.Origin), Assert.Single(_vm.Secure.Keys));
    }

    [Fact]
    public async Task A_browser_that_does_not_take_the_staff_console_shows_the_fallback_error()
    {
        _vm.Browser.Accepts = false;
        var vm = Create();

        await vm.OpenStaffConsoleCommand.ExecuteAsync(null);

        Assert.Single(_vm.Browser.Opened);
        Assert.Equal(LocaleKeys.CommonErrorFallback, vm.ErrorKey);
        Assert.Empty(_vm.Handler.Requests);
    }
}
