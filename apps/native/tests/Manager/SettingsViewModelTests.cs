using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

/// <summary>Everything a <see cref="SettingsViewModel"/> needs, scripted, over a real (throwaway) environment file.</summary>
internal sealed class SettingsWorld : IDisposable
{
    public const string NewSecret = "a-new-session-secret-that-must-never-leak-0123456789";

    public SettingsWorld(bool createEnvFile = true)
    {
        Install = new TempInstallation(createEnvFile);
        Server = new HzServerCli(Runner, () => Docs.Server);
        State = new InstallationState(Preferences, new MgrStartupOptions { EnvFile = Install.EnvFile });
        ViewModel = new SettingsViewModel(Server, State, Text, Dialogs, Navigator, Time);
        Runner.OnJson(["manage", "status"], Docs.ManageStatus(envFile: Install.EnvFile));
        Runner.OnJson(["config", "describe"], PageDocs.Describe());
        Runner.OnJson(["config", "check"], PageDocs.Check(Install.EnvFile));
        ShowValues(new Dictionary<string, string?>
        {
            ["HZ_ENV"] = "production",
            ["HZ_BIND"] = "127.0.0.1:8787",
            ["HZ_SESSION_SECRET"] = "set",
            ["HZ_MIGRATION_CODE_PEPPER"] = "set",
        });
    }

    public TempInstallation Install { get; }

    public FakeProcessRunner Runner { get; } = new();

    public MemoryPreferences Preferences { get; } = new();

    public FakeDialogs Dialogs { get; } = new();

    public FakeNavigator Navigator { get; } = new();

    public ManualTimeProvider Time { get; } = new();

    public ReswText Text { get; } = new();

    public HzServerCli Server { get; }

    public InstallationState State { get; }

    public SettingsViewModel ViewModel { get; }

    public void ShowValues(IReadOnlyDictionary<string, string?> values, params string[] unknown) =>
        Runner.OnJson(["config", "show"], PageDocs.Show(Install.EnvFile, values, unknown));

    public SettingItem Item(string name) => ViewModel.Item(name) ?? throw new InvalidOperationException(name);

    public void Dispose() => Install.Dispose();
}

public sealed class SettingsViewModelTests
{
    [Fact]
    public async Task The_page_is_built_from_describe_and_shows_secrets_only_as_set()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        var vm = world.ViewModel;

        Assert.True(vm.IsLoaded);
        Assert.False(vm.NeedsSetup);
        Assert.Equal(0, vm.PendingCount);
        // Describe order; the retired group only appears while one of its variables is in the file.
        Assert.Equal(["server", "secrets", "storage", "paths", "seal"], vm.Groups.Select(g => g.Key));
        Assert.Equal("Server", vm.Groups[0].Title);
        Assert.Equal($"Environment file: {world.Install.EnvFile}", vm.EnvFileText);

        var bind = world.Item("HZ_BIND");
        Assert.True(bind.IsTextKind);
        Assert.Equal("127.0.0.1:8787", bind.Text);
        Assert.Equal("Default: 127.0.0.1:4646", bind.PlaceholderText);
        Assert.False(bind.HasChange);

        var session = world.Item("HZ_SESSION_SECRET");
        Assert.True(session.IsSecret);
        Assert.True(session.IsSet);
        Assert.Null(session.OriginalValue);
        Assert.Equal("Set. The value is never shown.", session.StateText);
        Assert.True(session.CanGenerate);
        Assert.True(session.CanRemove);
        Assert.Contains("Required in production", session.BadgesText, StringComparison.Ordinal);
        Assert.False(world.Item("DATABASE_URL").CanGenerate);

        var environment = world.Item("HZ_ENV");
        Assert.True(environment.IsChoiceKind);
        Assert.Equal(["Not set (default: development)", "development", "production"], environment.Options.Select(o => o.Label));
        Assert.Equal("production", environment.SelectedOption?.Value);

        var cookie = world.Item("HZ_COOKIE_SECURE");
        Assert.Equal([null, "true", "false"], cookie.Options.Select(o => o.Value));
        Assert.Null(cookie.SelectedOption?.Value);

        Assert.Contains("no restart", world.Item("HZ_CONFIG_HISTORY_DIR").BadgesText, StringComparison.Ordinal);
        Assert.Empty(vm.Notices);
        Assert.Single(world.Runner.RunsOf("config", "describe"));
        Assert.Equal(["config", "show", "--env-file", world.Install.EnvFile, "--json"], world.Runner.RunsOf("config", "show").Single().Arguments);
    }

    [Fact]
    public async Task Unknown_variables_and_set_retired_ones_are_reported()
    {
        using var world = new SettingsWorld();
        world.ShowValues(new Dictionary<string, string?> { ["ADMIN_PASSCODE"] = "set" }, "HZ_TYPO");
        await world.ViewModel.OnAppearingAsync();

        var unknown = Assert.Single(world.ViewModel.Notices, n => n.Id == NoticeIds.UnknownVariable);
        Assert.Equal("HZ_TYPO is not a hz-server setting", unknown.Title);
        var retired = Assert.Single(world.ViewModel.Groups, g => g.Key == "retired");
        Assert.Equal("ADMIN_PASSCODE", Assert.Single(retired.Items).Name);
        Assert.Null(world.ViewModel.Item("HZ_TYPO"));
    }

    [Fact]
    public async Task A_missing_file_points_to_first_run_setup_without_reading_it()
    {
        using var world = new SettingsWorld(createEnvFile: false);
        await world.ViewModel.OnAppearingAsync();

        Assert.True(world.ViewModel.NeedsSetup);
        Assert.False(world.ViewModel.IsLoaded);
        Assert.Empty(world.ViewModel.Groups);
        Assert.Contains(world.ViewModel.Notices, n => n.Id == NoticeIds.EnvFileMissing);
        Assert.Empty(world.Runner.RunsOf("config", "show"));

        world.ViewModel.OpenSetupCommand.Execute(null);
        Assert.Equal([MgrPages.Setup], world.Navigator.Pages);
    }

    [Fact]
    public async Task Check_sends_the_unsaved_changes_on_standard_input_and_marks_the_cards()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        world.Item("HZ_BIND").Text = " 0.0.0.0:4646 ";
        world.Item("HZ_SESSION_SECRET").NewSecret = SettingsWorld.NewSecret;
        Assert.Equal(2, world.ViewModel.PendingCount);
        world.Runner.OnJson(["config", "check"], PageDocs.Check(world.Install.EnvFile, valid: false, errorVariable: "HZ_BIND",
            warningVariable: "HZ_COOKIE_SECURE"), exitCode: 1);

        await world.ViewModel.CheckCommand.ExecuteAsync(null);

        var run = world.Runner.RunsOf("config", "check").Single();
        Assert.Equal(["config", "check", "--env-file", world.Install.EnvFile, "--stdin", "--json"], run.Arguments);
        Assert.Equal("{\"HZ_BIND\":\"0.0.0.0:4646\",\"HZ_SESSION_SECRET\":\"" + SettingsWorld.NewSecret + "\"}", run.StandardInput);
        Assert.DoesNotContain(SettingsWorld.NewSecret, run.ToString(), StringComparison.Ordinal);

        var first = world.ViewModel.Notices[0];
        Assert.Equal(NoticeSeverity.Error, first.Severity);
        Assert.Equal("The service would not start with this configuration", first.Title);
        Assert.Equal("HZ_BIND is not usable", world.Item("HZ_BIND").FindingText);
        Assert.Equal(NoticeSeverity.Error, world.Item("HZ_BIND").FindingSeverity);
        Assert.Equal("HZ_COOKIE_SECURE deserves a look", world.Item("HZ_COOKIE_SECURE").FindingText);
        Assert.Empty(world.Runner.RunsOf("config", "set"));
        // A check changes nothing: the edits stay.
        Assert.Equal(2, world.ViewModel.PendingCount);
    }

    [Fact]
    public async Task Save_checks_first_warns_about_the_session_secret_and_forgets_the_typed_value()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        var session = world.Item("HZ_SESSION_SECRET");
        session.NewSecret = SettingsWorld.NewSecret;
        Assert.True(session.ReplacesSetSecret);
        Assert.Equal(world.Text.Get(TextKeys.SessionSecretWarning), session.ReplaceWarningText);
        world.Runner.OnJson(["config", "set"], PageDocs.Write(world.Install.EnvFile, ["HZ_SESSION_SECRET"],
            warnings: ["HZ_SESSION_SECRET changed: after the restart every staff member is signed out"]));

        await world.ViewModel.SaveCommand.ExecuteAsync(null);

        // Checked with the change before anything was written.
        var check = world.Runner.RunsOf("config", "check").First();
        Assert.Contains("--stdin", check.Arguments);
        Assert.True(world.Runner.Runs.IndexOf(check) < world.Runner.Runs.IndexOf(world.Runner.RunsOf("config", "set").Single()));
        // The confirmation names the file, the change and what the session secret invalidates.
        var confirmation = Assert.Single(world.Dialogs.Confirmations);
        Assert.Contains(world.Install.EnvFile, confirmation, StringComparison.Ordinal);
        Assert.Contains(world.Text.Get(TextKeys.SessionSecretWarning), confirmation, StringComparison.Ordinal);
        Assert.Contains(world.Text.Get(TextKeys.SaveConfirmRestart), confirmation, StringComparison.Ordinal);
        Assert.DoesNotContain(SettingsWorld.NewSecret, confirmation, StringComparison.Ordinal);

        var set = world.Runner.RunsOf("config", "set").Single();
        Assert.Equal(["config", "set", "--env-file", world.Install.EnvFile, "--stdin", "--json"], set.Arguments);
        Assert.Equal("{\"HZ_SESSION_SECRET\":\"" + SettingsWorld.NewSecret + "\"}", set.StandardInput);

        Assert.Equal(string.Empty, session.NewSecret);
        Assert.Equal(0, world.ViewModel.PendingCount);
        Assert.True(world.ViewModel.IsRestartNeeded);
        Assert.Equal("Restart the hz-server service to use the saved settings.", world.ViewModel.RestartText);
        var saved = world.ViewModel.Notices[0];
        Assert.Equal(NoticeSeverity.Success, saved.Severity);
        Assert.Equal("Settings saved", saved.Title);
        Assert.Contains("0123456", saved.Message, StringComparison.Ordinal);
        Assert.Contains(world.ViewModel.Notices, n => n.Id == NoticeIds.ChangeWarning && n.Message.StartsWith("HZ_SESSION_SECRET changed", StringComparison.Ordinal));
        Assert.All(world.ViewModel.Notices, n => Assert.DoesNotContain(SettingsWorld.NewSecret, n.AccessibleText, StringComparison.Ordinal));
        Assert.DoesNotContain(SettingsWorld.NewSecret, session.ToString(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task An_invalid_result_is_named_in_the_confirmation_and_cancelling_writes_nothing()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        world.Item("HZ_BIND").Text = "not an address";
        world.Runner.OnJson(["config", "check"], PageDocs.Check(world.Install.EnvFile, valid: false, errorVariable: "HZ_BIND"), exitCode: 1);
        world.Dialogs.Answer = false;

        await world.ViewModel.SaveCommand.ExecuteAsync(null);

        Assert.Contains("HZ_BIND: HZ_BIND is not usable", Assert.Single(world.Dialogs.Confirmations), StringComparison.Ordinal);
        Assert.Empty(world.Runner.RunsOf("config", "set"));
        Assert.Equal(1, world.ViewModel.PendingCount);
        Assert.Equal("not an address", world.Item("HZ_BIND").Text);
    }

    [Fact]
    public async Task Removing_and_clearing_send_null_and_choices_send_their_value()
    {
        using var world = new SettingsWorld();
        world.ShowValues(new Dictionary<string, string?>
        {
            ["HZ_ENV"] = "production",
            ["HZ_BIND"] = "127.0.0.1:8787",
            ["HZ_SETTINGS_ENCRYPTION_KEY"] = "set",
        });
        await world.ViewModel.OnAppearingAsync();
        var key = world.Item("HZ_SETTINGS_ENCRYPTION_KEY");
        key.RemoveCommand.Execute(null);
        Assert.True(key.RemoveRequested);
        Assert.Equal("Removed from the file when you select Save", key.ChangeText);
        world.Item("HZ_BIND").Text = string.Empty;
        var cookie = world.Item("HZ_COOKIE_SECURE");
        cookie.SelectedOption = cookie.Options.Single(o => o.Value == "true");
        world.Runner.OnJson(["config", "set"], PageDocs.Write(world.Install.EnvFile, ["HZ_BIND", "HZ_COOKIE_SECURE", "HZ_SETTINGS_ENCRYPTION_KEY"]));

        await world.ViewModel.SaveCommand.ExecuteAsync(null);

        Assert.Equal("{\"HZ_BIND\":null,\"HZ_COOKIE_SECURE\":\"true\",\"HZ_SETTINGS_ENCRYPTION_KEY\":null}",
            world.Runner.RunsOf("config", "set").Single().StandardInput);
    }

    [Fact]
    public async Task Generate_replaces_a_set_secret_only_after_confirmation()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        world.Runner.OnJson(["config", "generate-secret"], PageDocs.Write(world.Install.EnvFile, ["HZ_SESSION_SECRET"]));

        world.Dialogs.Answer = false;
        await world.Item("HZ_SESSION_SECRET").GenerateCommand.ExecuteAsync(null);
        Assert.Empty(world.Runner.RunsOf("config", "generate-secret"));
        Assert.Contains(world.Text.Get(TextKeys.SessionSecretWarning), Assert.Single(world.Dialogs.Confirmations), StringComparison.Ordinal);

        world.Dialogs.Answer = true;
        await world.Item("HZ_SESSION_SECRET").GenerateCommand.ExecuteAsync(null);
        Assert.Equal(["config", "generate-secret", "HZ_SESSION_SECRET", "--env-file", world.Install.EnvFile, "--replace", "--json"],
            world.Runner.RunsOf("config", "generate-secret").Single().Arguments);
        Assert.Equal("HZ_SESSION_SECRET generated", world.ViewModel.Notices[0].Title);

        // An unset secret is made without asking, and never with --replace.
        world.Dialogs.Confirmations.Clear();
        await world.Item("HZ_SETTINGS_ENCRYPTION_KEY").GenerateCommand.ExecuteAsync(null);
        Assert.Empty(world.Dialogs.Confirmations);
        Assert.DoesNotContain("--replace", world.Runner.RunsOf("config", "generate-secret", "HZ_SETTINGS_ENCRYPTION_KEY").Single().Arguments);
        // hz-server makes the values: nothing went to its standard input.
        Assert.All(world.Runner.RunsOf("config", "generate-secret"), r => Assert.Null(r.StandardInput));
    }

    [Fact]
    public async Task The_restart_banner_restarts_the_service_and_goes_away()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        world.Item("HZ_BIND").Text = "127.0.0.1:4700";
        world.Runner.OnJson(["config", "set"], PageDocs.Write(world.Install.EnvFile, ["HZ_BIND"]));
        await world.ViewModel.SaveCommand.ExecuteAsync(null);
        Assert.True(world.ViewModel.IsRestartNeeded);
        world.Runner.OnJson(["service", "restart"], """
            { "action": "restart",
              "service": { "name": "hz-server", "supported": true, "installed": true, "state": "running", "processId": 99,
                "account": null, "displayName": null, "startType": "auto", "commandLine": null, "exitCode": 0, "serviceExitCode": null, "error": null },
              "snapshot": { "effectiveSettings": true, "dir": "d", "recorded": true, "id": "abcdef0123456789", "changedFiles": [], "warning": null } }
            """);

        await world.ViewModel.RestartServiceCommand.ExecuteAsync(null);

        Assert.False(world.ViewModel.IsRestartNeeded);
        Assert.Equal(["service", "restart", "--name", "hz-server", "--env-file", world.Install.EnvFile, "--json"],
            world.Runner.RunsOf("service", "restart").Single().Arguments);
        Assert.Equal("The hz-server service restarted", world.ViewModel.Notices[0].Title);
    }

    [Fact]
    public async Task A_restart_done_elsewhere_clears_the_banner()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        world.Item("HZ_BIND").Text = "127.0.0.1:4700";
        world.Runner.OnJson(["config", "set"], PageDocs.Write(world.Install.EnvFile, ["HZ_BIND"]));
        await world.ViewModel.SaveCommand.ExecuteAsync(null);
        Assert.True(world.ViewModel.IsRestartNeeded);

        // The Overview restarted it: ten minutes later the server has run for one minute.
        world.Time.Advance(TimeSpan.FromMinutes(10));
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(envFile: world.Install.EnvFile)
            .Replace("\"uptimeSeconds\": 93784", "\"uptimeSeconds\": 60", StringComparison.Ordinal));
        await world.ViewModel.OnAppearingAsync();

        Assert.False(world.ViewModel.IsRestartNeeded);
    }

    [Fact]
    public async Task No_restart_is_asked_for_when_the_service_is_not_running()
    {
        using var world = new SettingsWorld();
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(state: "stopped", healthOk: false, envFile: world.Install.EnvFile));
        await world.ViewModel.OnAppearingAsync();
        world.Item("HZ_BIND").Text = "127.0.0.1:4700";
        world.Runner.OnJson(["config", "set"], PageDocs.Write(world.Install.EnvFile, ["HZ_BIND"]));

        await world.ViewModel.SaveCommand.ExecuteAsync(null);

        Assert.False(world.ViewModel.IsRestartNeeded);
        Assert.DoesNotContain(world.Text.Get(TextKeys.SaveConfirmRestart), Assert.Single(world.Dialogs.Confirmations), StringComparison.Ordinal);
    }

    [Fact]
    public async Task Discard_and_undo_go_back_to_the_file()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        var bind = world.Item("HZ_BIND");
        bind.Text = "x";
        world.Item("HZ_SESSION_SECRET").NewSecret = SettingsWorld.NewSecret;
        Assert.Equal(2, world.ViewModel.PendingCount);

        bind.UndoCommand.Execute(null);
        Assert.Equal("127.0.0.1:8787", bind.Text);
        Assert.Equal(1, world.ViewModel.PendingCount);

        world.ViewModel.DiscardCommand.Execute(null);
        Assert.Equal(0, world.ViewModel.PendingCount);
        Assert.Equal(string.Empty, world.Item("HZ_SESSION_SECRET").NewSecret);
        Assert.False(world.ViewModel.CanSave);
    }

    [Fact]
    public async Task Edits_survive_a_reload()
    {
        using var world = new SettingsWorld();
        await world.ViewModel.OnAppearingAsync();
        world.Item("HZ_BIND").Text = "127.0.0.1:4700";

        await world.ViewModel.RefreshCommand.ExecuteAsync(null);

        Assert.Equal("127.0.0.1:4700", world.Item("HZ_BIND").Text);
        Assert.Equal(1, world.ViewModel.PendingCount);
        Assert.Single(world.Runner.RunsOf("config", "describe"));
        Assert.Equal(2, world.Runner.RunsOf("config", "show").Count());
    }
}
