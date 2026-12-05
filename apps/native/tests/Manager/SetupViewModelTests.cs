using System.Text.Json;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Processes;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

/// <summary>Everything a <see cref="SetupViewModel"/> needs: a fresh installation folder and a scripted hz-server.</summary>
internal sealed class SetupWorld : IDisposable
{
    public SetupWorld(bool createEnvFile = false, bool chooseEnvFile = true)
    {
        Install = new TempInstallation(createEnvFile);
        Server = new HzServerCli(Runner, () => Path.Combine(Install.Home, "hz-server.exe"));
        State = new InstallationState(Preferences, new MgrStartupOptions { EnvFile = chooseEnvFile ? Install.EnvFile : null });
        ViewModel = new SetupViewModel(Server, State, Text, Dialogs, Shell, Navigator, Time);
        Runner.OnJson(["config", "describe"], PageDocs.Describe());
        Runner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, healthOk: false, envFile: null));
        Runner.OnJson(["config", "check"], PageDocs.Check(Install.EnvFile));
        Runner.OnJson(["seal", "status"], PageDocs.SealStatus(Install.Home, configured: false, ok: false));
        Runner.OnJson(["staff", "list"], Docs.StaffList());
        Runner.OnJson(["config", "set"], PageDocs.Write(Install.EnvFile, ["HZ_ENV"]));
        Runner.OnJson(["config", "generate-secret"], PageDocs.Write(Install.EnvFile, ["HZ_SESSION_SECRET"]));
        ShowValues(new Dictionary<string, string?> { ["HZ_ENV"] = "production" });
    }

    public TempInstallation Install { get; }

    public FakeProcessRunner Runner { get; } = new();

    public MemoryPreferences Preferences { get; } = new();

    public FakeDialogs Dialogs { get; } = new();

    public FakeShell Shell { get; } = new();

    public FakeNavigator Navigator { get; } = new();

    public ReswText Text { get; } = new();

    /// <summary>2026-11-03 10:00 UTC (whether unused sign-in words still work).</summary>
    public ManualTimeProvider Time { get; } = new();

    public HzServerCli Server { get; }

    public InstallationState State { get; }

    public SetupViewModel ViewModel { get; }

    public void ShowValues(IReadOnlyDictionary<string, string?> values) =>
        Runner.OnJson(["config", "show"], PageDocs.Show(Install.EnvFile, values));

    /// <summary>The value one variable got on the standard input of a <c>config set</c>.</summary>
    public static string? StdinValue(ProcessRequest run, string name)
    {
        using var document = JsonDocument.Parse(run.StandardInput ?? "{}");
        return document.RootElement.TryGetProperty(name, out var value) ? value.GetString() : null;
    }

    public void Dispose() => Install.Dispose();
}

public sealed class SetupViewModelTests
{
    [Fact]
    public async Task Step_one_creates_the_file_and_generates_the_secrets_without_showing_them()
    {
        using var world = new SetupWorld();
        world.Runner.On(["config", "set"], _ =>
        {
            File.WriteAllText(world.Install.EnvFile, "HZ_ENV=production\n");
            return FakeProcessRunner.Ok(PageDocs.Write(world.Install.EnvFile, ["HZ_ENV"]));
        });
        await world.ViewModel.OnAppearingAsync();
        Assert.Equal(world.Install.EnvFile, world.ViewModel.EnvFilePath);
        Assert.False(world.ViewModel.EnvFileReady);
        Assert.Equal($"{world.Install.EnvFile} does not exist yet.", world.ViewModel.EnvFileStateText);

        await world.ViewModel.CreateEnvFileCommand.ExecuteAsync(null);

        var set = world.Runner.RunsOf("config", "set").Single();
        Assert.Equal("{\"HZ_ENV\":\"production\"}", set.StandardInput);
        var generated = world.Runner.RunsOf("config", "generate-secret").Select(r => r.Arguments[2]).ToList();
        Assert.Equal(["HZ_SESSION_SECRET", "HZ_MIGRATION_CODE_PEPPER", "HZ_SETTINGS_ENCRYPTION_KEY"], generated);
        Assert.All(world.Runner.RunsOf("config", "generate-secret"), r =>
        {
            Assert.DoesNotContain("--replace", r.Arguments);
            Assert.Null(r.StandardInput);
        });
        Assert.Equal(world.Install.EnvFile, world.State.ChosenEnvFile);
        var result = world.ViewModel.Notices[0];
        Assert.Equal("The environment file is ready", result.Title);
        Assert.Contains("Generated now: HZ_SESSION_SECRET, HZ_MIGRATION_CODE_PEPPER, HZ_SETTINGS_ENCRYPTION_KEY", result.Message, StringComparison.Ordinal);
        Assert.Contains("Already set: none", result.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Step_one_keeps_what_is_set_and_the_file_s_environment()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.ShowValues(new Dictionary<string, string?> { ["HZ_ENV"] = "development", ["HZ_SESSION_SECRET"] = "set" });
        await world.ViewModel.OnAppearingAsync();
        Assert.False(world.ViewModel.UseProduction);
        Assert.Equal($"{world.Install.EnvFile} exists, but HZ_MIGRATION_CODE_PEPPER is not set yet.", world.ViewModel.EnvFileStateText);

        await world.ViewModel.CreateEnvFileCommand.ExecuteAsync(null);

        Assert.Empty(world.Runner.RunsOf("config", "set"));
        Assert.Equal(["HZ_MIGRATION_CODE_PEPPER", "HZ_SETTINGS_ENCRYPTION_KEY"],
            world.Runner.RunsOf("config", "generate-secret").Select(r => r.Arguments[2]));
        Assert.Contains("Already set: HZ_SESSION_SECRET", world.ViewModel.Notices[0].Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_step_that_needs_the_file_says_so_and_runs_nothing()
    {
        using var world = new SetupWorld(createEnvFile: false, chooseEnvFile: false);
        await world.ViewModel.OnAppearingAsync();
        var before = world.Runner.Runs.Count;

        await world.ViewModel.CreateSigningKeyCommand.ExecuteAsync(null);

        Assert.Equal(before, world.Runner.Runs.Count);
        Assert.Equal("Create the environment file first", world.ViewModel.Notices[0].Title);
    }

    [Fact]
    public async Task Step_two_creates_the_signing_key_next_to_the_file_and_points_the_setting_at_it()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.Runner.On(["seal-signing-key"], FakeProcessRunner.Ok(PageDocs.Fingerprint('d') + "\n"));
        await world.ViewModel.OnAppearingAsync();
        Assert.Equal("Not created yet", world.ViewModel.SigningKeyText);

        await world.ViewModel.CreateSigningKeyCommand.ExecuteAsync(null);

        var keyPath = Path.Combine(world.Install.KeysFolder, "seal-signing.asc");
        Assert.Equal(["seal-signing-key", keyPath], world.Runner.RunsOf("seal-signing-key").Single().Arguments);
        var set = world.Runner.RunsOf("config", "set").Single();
        Assert.Equal(keyPath, SetupWorld.StdinValue(set, "HZ_SEAL_SIGNING_KEY"));
        var result = world.ViewModel.Notices[0];
        Assert.Equal("The server's signing key is ready", result.Title);
        Assert.Contains("DDDD DDDD", result.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task An_existing_signing_key_is_used_never_replaced()
    {
        using var world = new SetupWorld(createEnvFile: true);
        Directory.CreateDirectory(world.Install.KeysFolder);
        var keyPath = Path.Combine(world.Install.KeysFolder, "seal-signing.asc");
        File.WriteAllText(keyPath, "a key file that must stay as it is");
        world.Runner.OnJson(["seal", "status"], PageDocs.SealStatus(world.Install.Home, ok: false, error: "no public key"));
        await world.ViewModel.OnAppearingAsync();

        await world.ViewModel.CreateSigningKeyCommand.ExecuteAsync(null);

        Assert.Empty(world.Runner.RunsOf("seal-signing-key"));
        // HZ_SEAL_SIGNING_KEY already names it.
        Assert.Empty(world.Runner.RunsOf("config", "set"));
        Assert.Equal("a key file that must stay as it is", File.ReadAllText(keyPath));
    }

    [Fact]
    public async Task Step_two_refuses_a_secret_key_and_imports_a_public_one()
    {
        using var world = new SetupWorld(createEnvFile: true);
        var source = Path.Combine(world.Install.Home, "usb");
        Directory.CreateDirectory(source);
        var secret = Path.Combine(source, "secret.asc");
        File.WriteAllText(secret, "-----BEGIN 46HZ SEAL SECRET KEY V4-----\nnever\n-----END 46HZ SEAL SECRET KEY V4-----\n");
        var publicKey = Path.Combine(source, "rep.asc");
        File.WriteAllText(publicKey, "-----BEGIN 46HZ SEAL PUBLIC KEY V4-----\nkey\n-----END 46HZ SEAL PUBLIC KEY V4-----\n");
        await world.ViewModel.OnAppearingAsync();

        world.ViewModel.PublicKeyPaths = publicKey + ";" + secret;
        await world.ViewModel.ImportPublicKeysCommand.ExecuteAsync(null);

        Assert.Equal("The keys were not imported", world.ViewModel.Notices[0].Title);
        Assert.Contains("holds a secret key", world.ViewModel.Notices[0].Message, StringComparison.Ordinal);
        Assert.False(Directory.Exists(world.Install.KeysFolder));
        Assert.Empty(world.Runner.RunsOf("config", "set"));

        world.Runner.OnJson(["seal", "status"], PageDocs.SealStatus(world.Install.Home));
        world.ViewModel.PublicKeyPaths = "\"" + publicKey + "\"";
        await world.ViewModel.ImportPublicKeysCommand.ExecuteAsync(null);

        var copied = Path.Combine(world.Install.KeysFolder, "rep.asc");
        Assert.True(File.Exists(copied));
        Assert.Equal(copied, SetupWorld.StdinValue(world.Runner.RunsOf("config", "set").Single(), "HZ_SEAL_PUBLIC_KEYS"));
        Assert.Equal("The representative's keys are in place", world.ViewModel.Notices[0].Title);
        Assert.True(world.ViewModel.SealReady);
        Assert.True(world.ViewModel.Steps[(int)SetupStep.SealKeys].IsDone);
        Assert.Contains("BBBB BBBB", world.ViewModel.PublicKeysText, StringComparison.Ordinal);
        Assert.Equal(string.Empty, world.ViewModel.PublicKeyPaths);
    }

    [Fact]
    public async Task Step_three_saves_only_what_changed_and_shows_the_check()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.ShowValues(new Dictionary<string, string?> { ["HZ_ENV"] = "production", ["HZ_BIND"] = "127.0.0.1:8787" });
        world.Runner.OnJson(["config", "set"], PageDocs.Write(world.Install.EnvFile, ["HZ_SERVER_ID", "HZ_COOKIE_SECURE"], valid: false,
            errorVariable: "HZ_SEAL_SIGNING_KEY"));
        await world.ViewModel.OnAppearingAsync();
        Assert.Equal("127.0.0.1:8787", world.ViewModel.BindAddress);
        Assert.Equal("Default: 127.0.0.1:4646", world.ViewModel.BindPlaceholder);

        world.ViewModel.ServerId = "kr-1";
        world.ViewModel.CookieSecure = true;
        await world.ViewModel.SaveAddressCommand.ExecuteAsync(null);

        Assert.Equal("{\"HZ_SERVER_ID\":\"kr-1\",\"HZ_COOKIE_SECURE\":\"true\"}", world.Runner.RunsOf("config", "set").Single().StandardInput);
        Assert.False(world.ViewModel.ConfigValid);
        Assert.Equal("The address is saved", world.ViewModel.Notices[0].Title);
        Assert.Contains(world.ViewModel.Notices, n => n.Title == "Configuration error: HZ_SEAL_SIGNING_KEY");
        Assert.StartsWith("The configuration does not pass yet", world.ViewModel.AddressStateText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Step_three_saves_bind_and_cookie_for_a_valid_production_check()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.ShowValues(new Dictionary<string, string?>
        {
            ["HZ_ENV"] = "production",
            ["HZ_BIND"] = "127.0.0.1:4646",
            ["HZ_SESSION_SECRET"] = "set",
            ["HZ_MIGRATION_CODE_PEPPER"] = "set",
            ["HZ_SEAL_SIGNING_KEY"] = Path.Combine(world.Install.KeysFolder, "seal-signing.asc"),
            ["HZ_SEAL_PUBLIC_KEYS"] = Path.Combine(world.Install.KeysFolder, "rep.asc"),
        });
        world.Runner.OnJson(["config", "check"], PageDocs.Check(world.Install.EnvFile, valid: false, errorVariable: "HZ_BIND"), exitCode: 1);
        await world.ViewModel.OnAppearingAsync();
        Assert.False(world.ViewModel.ConfigValid);
        Assert.False(world.ViewModel.Steps[(int)SetupStep.Address].IsDone);

        world.Runner.On(["config", "set"], _ =>
        {
            world.ShowValues(new Dictionary<string, string?>
            {
                ["HZ_ENV"] = "production",
                ["HZ_BIND"] = "127.0.0.1:4600",
                ["HZ_COOKIE_SECURE"] = "true",
                ["HZ_SESSION_SECRET"] = "set",
                ["HZ_MIGRATION_CODE_PEPPER"] = "set",
                ["HZ_SEAL_SIGNING_KEY"] = Path.Combine(world.Install.KeysFolder, "seal-signing.asc"),
                ["HZ_SEAL_PUBLIC_KEYS"] = Path.Combine(world.Install.KeysFolder, "rep.asc"),
            });
            return FakeProcessRunner.Ok(PageDocs.Write(world.Install.EnvFile,
                ["HZ_BIND", "HZ_COOKIE_SECURE"], valid: true));
        });

        world.ViewModel.BindAddress = "127.0.0.1:4600";
        world.ViewModel.CookieSecure = true;
        await world.ViewModel.SaveAddressCommand.ExecuteAsync(null);

        var set = world.Runner.RunsOf("config", "set").Single();
        Assert.Equal("127.0.0.1:4600", SetupWorld.StdinValue(set, "HZ_BIND"));
        Assert.Equal("true", SetupWorld.StdinValue(set, "HZ_COOKIE_SECURE"));
        Assert.True(world.ViewModel.ConfigValid);
        Assert.True(world.ViewModel.Steps[(int)SetupStep.Address].IsDone);
        Assert.Equal("The configuration passes the production checks.", world.ViewModel.AddressStateText);
        Assert.Equal("127.0.0.1:4600", world.ViewModel.BindAddress);
    }

    [Fact]
    public async Task Step_four_installs_without_json_after_confirmation_then_starts()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.ShowValues(new Dictionary<string, string?> { ["HZ_ENV"] = "production" });
        await world.ViewModel.OnAppearingAsync();
        Assert.True(world.ViewModel.CanInstallService);
        Assert.False(world.ViewModel.CanStartService);
        world.Runner.On(["service", "install"], _ =>
        {
            world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(state: "stopped", healthOk: false, envFile: world.Install.EnvFile));
            return new ProcessResult
            {
                ExitCode = 0,
                StandardOutput = "installed the service `hz-server` (account NT SERVICE\\hz-server)\n",
                StandardError = "warning: the log folder is shared\n",
            };
        });

        world.Dialogs.Answer = false;
        await world.ViewModel.InstallServiceCommand.ExecuteAsync(null);
        Assert.Empty(world.Runner.RunsOf("service", "install"));

        world.Dialogs.Answer = true;
        await world.ViewModel.InstallServiceCommand.ExecuteAsync(null);

        Assert.Equal(["service", "install", "--env-file", world.Install.EnvFile, "--name", "hz-server"],
            world.Runner.RunsOf("service", "install").Single().Arguments);
        Assert.Equal("The hz-server service is installed", world.ViewModel.Notices[0].Title);
        Assert.Contains("NT SERVICE", world.ViewModel.Notices[0].Message, StringComparison.Ordinal);
        Assert.Contains(world.ViewModel.Notices, n => n.Severity == NoticeSeverity.Warning && n.Message == "the log folder is shared");
        Assert.False(world.ViewModel.CanInstallService);
        Assert.True(world.ViewModel.CanStartService);

        world.Runner.OnJson(["service", "start"], """
            { "action": "start",
              "service": { "name": "hz-server", "supported": true, "installed": true, "state": "running", "processId": 7,
                "account": "NT SERVICE\\hz-server", "displayName": null, "startType": "auto", "commandLine": null, "exitCode": 0,
                "serviceExitCode": null, "error": null },
              "snapshot": { "effectiveSettings": false, "dir": "d", "recorded": true, "id": "1234567890abcdef", "changedFiles": [], "warning": null } }
            """);
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(envFile: world.Install.EnvFile));
        await world.ViewModel.StartServiceCommand.ExecuteAsync(null);

        Assert.Equal(["service", "start", "--name", "hz-server", "--env-file", world.Install.EnvFile, "--json"],
            world.Runner.RunsOf("service", "start").Single().Arguments);
        Assert.True(world.ViewModel.ServiceRunning);
        Assert.True(world.ViewModel.Steps[(int)SetupStep.Service].IsDone);
        Assert.Equal("http://localhost:8787/admin", world.ViewModel.ConsoleUrl);
    }

    [Fact]
    public async Task A_service_installed_with_another_file_is_pointed_out()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(envFile: @"C:\other\hz-server.env"));
        await world.ViewModel.OnAppearingAsync();

        var notice = Assert.Single(world.ViewModel.Notices, n => n.Id == NoticeIds.ServiceEnvFileDiffers);
        Assert.Contains(@"C:\other\hz-server.env", notice.Message, StringComparison.Ordinal);
        // Read without --env-file, so the service's own file is what comes back.
        Assert.Contains(world.Runner.RunsOf("manage", "status"), r => !r.Arguments.Contains("--env-file"));
    }

    [Fact]
    public async Task Step_five_shows_the_first_admin_s_words_once_and_nowhere_else()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(envFile: world.Install.EnvFile));
        const string Words = "abacus river stone";
        world.Runner.On(["staff", "add"], _ =>
        {
            // Just made: unused words valid for a week until first sign-in.
            world.Runner.OnJson(["staff", "list"], Docs.StaffListWith(("lead", "ADMIN", "ACTIVE", true, "2026-11-10T10:00:00.000Z")));
            return FakeProcessRunner.Ok(PageDocs.Words("lead", "ADMIN", Words));
        });
        await world.ViewModel.OnAppearingAsync();
        Assert.False(world.ViewModel.HasAdmin);
        Assert.Equal("No admin can sign in yet.", world.ViewModel.AdminStateText);
        Assert.False(world.ViewModel.CanCreateAdmin);

        world.ViewModel.AdminLoginId = "lead";
        world.ViewModel.AdminDisplayName = "Lead Kim";
        Assert.True(world.ViewModel.CanCreateAdmin);
        await world.ViewModel.CreateAdminCommand.ExecuteAsync(null);

        Assert.Equal(["staff", "add", "lead", "--role", "admin", "--name", "Lead Kim", "--env-file", world.Install.EnvFile, "--json"],
            world.Runner.RunsOf("staff", "add").Single().Arguments);
        var shown = Assert.Single(world.Dialogs.ShownOnce);
        Assert.Equal("Sign-in words for lead", shown.Title);
        Assert.Equal(Words, shown.Value);
        Assert.All(world.ViewModel.Notices, n => Assert.DoesNotContain("abacus", n.AccessibleText, StringComparison.Ordinal));
        Assert.DoesNotContain("abacus", world.ViewModel.AdminStateText, StringComparison.Ordinal);
        Assert.Equal(string.Empty, world.ViewModel.AdminLoginId);
        Assert.True(world.ViewModel.HasAdmin);
        Assert.Equal("Admins who can sign in: lead.", world.ViewModel.AdminStateText);
        Assert.True(world.ViewModel.Steps[(int)SetupStep.Admin].IsDone);
    }

    [Fact]
    public async Task A_running_server_of_another_version_keeps_its_database_untouched()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.Runner.OnJson(["manage", "status"],
            Docs.ManageStatus(envFile: world.Install.EnvFile, runningVersion: "1.0.0", version: "1.1.0"));
        await world.ViewModel.OnAppearingAsync();

        Assert.Empty(world.Runner.RunsOf("staff", "list"));
        Assert.False(world.ViewModel.HasAdmin);
        Assert.Equal(world.Text.Get(TextKeys.StaffSkippedMessage), world.ViewModel.AdminStateText);
    }

    [Fact]
    public async Task The_steps_move_back_and_forth_and_say_whether_they_are_done()
    {
        using var world = new SetupWorld();
        await world.ViewModel.OnAppearingAsync();
        var vm = world.ViewModel;

        Assert.True(vm.IsEnvFileStep);
        Assert.False(vm.CanGoBack);
        Assert.Equal("Step 1 of 6: Environment file", vm.StepHeading);
        Assert.Equal("Step 1 of 6, Environment file: not done yet", vm.Steps[0].AccessibleText);

        vm.NextCommand.Execute(null);
        Assert.True(vm.IsSealStep);
        Assert.True(vm.Steps[1].IsCurrent);
        Assert.False(vm.Steps[0].IsCurrent);
        Assert.Equal("Step 2 of 6: Seal keys", vm.StepHeading);

        vm.Steps[5].SelectCommand.Execute(null);
        Assert.True(vm.IsFinishStep);
        Assert.False(vm.CanGoNext);
        vm.NextCommand.Execute(null);
        Assert.True(vm.IsFinishStep);

        vm.BackCommand.Execute(null);
        Assert.True(vm.IsAdminStep);
        Assert.Equal("The server does not answer on this PC yet: start the service, then open the console.", vm.FinishText);
    }

    [Fact]
    public async Task Finish_opens_the_local_web_console_and_the_overview()
    {
        using var world = new SetupWorld(createEnvFile: true);
        world.ShowValues(new Dictionary<string, string?> { ["HZ_ENV"] = "production" });
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(envFile: world.Install.EnvFile));
        await world.ViewModel.OnAppearingAsync();

        Assert.True(world.ViewModel.CanOpenConsole);
        world.ViewModel.OpenConsoleCommand.Execute(null);
        world.ViewModel.OpenOverviewCommand.Execute(null);

        Assert.Equal(["http://localhost:8787/admin"], world.Shell.Urls);
        Assert.Equal([MgrPages.Overview], world.Navigator.Pages);
        Assert.Equal("Open the web console at http://localhost:8787/admin.", world.ViewModel.FinishText);
    }
}
