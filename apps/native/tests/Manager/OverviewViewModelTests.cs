using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Machine;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.Trial;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

/// <summary>Everything an <see cref="OverviewViewModel"/> needs, scripted.</summary>
internal sealed class OverviewWorld : IDisposable
{
    public OverviewWorld(string? serverProgram = Docs.Server, string? indexerProgram = Docs.Indexer, string? envFile = null)
    {
        Server = new HzServerCli(ServerRunner, () => serverProgram);
        Indexer = new HzIndexerCli(IndexerRunner, () => indexerProgram);
        State = new InstallationState(Preferences, new MgrStartupOptions { EnvFile = envFile });
        Trial = new TrialRunService(TrialFactory);
        ViewModel = new OverviewViewModel(Server, Indexer, State, Clock, Disk, Trial, new ReswText(), Dialogs, Shell, Navigator,
            new ImmediateUi(), Time);
        IndexerRunner.OnJson(["manage", "status"], Docs.IndexerStatus());
    }

    public FakeProcessRunner ServerRunner { get; } = new();

    public FakeProcessRunner IndexerRunner { get; } = new();

    public MemoryPreferences Preferences { get; } = new();

    public FakeClock Clock { get; } = new();

    public FakeDisk Disk { get; } = new();

    public FakeDialogs Dialogs { get; } = new();

    public FakeShell Shell { get; } = new();

    public FakeNavigator Navigator { get; } = new();

    public FakeTrialFactory TrialFactory { get; } = new();

    public ManualTimeProvider Time { get; } = new();

    public HzServerCli Server { get; }

    public HzIndexerCli Indexer { get; }

    public InstallationState State { get; }

    public TrialRunService Trial { get; }

    public OverviewViewModel ViewModel { get; }

    /// <summary>A healthy production installation: the service runs, every check passes.</summary>
    public OverviewWorld Healthy()
    {
        ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus());
        ServerRunner.OnJson(["config", "show"], PageDocs.Show(@"C:\46Hz\hz-server.env", new Dictionary<string, string?>
        {
            ["HZ_ENV"] = "production",
            ["HZ_WEBAUTHN_ORIGINS"] = "https://zetin.46hz.kr",
        }));
        ServerRunner.OnJson(["config", "check"], Docs.CheckValid);
        ServerRunner.OnJson(["origin", "stats"], Docs.OriginStats());
        ServerRunner.OnJson(["staff", "list"], Docs.StaffList(("lead", "ADMIN", "ACTIVE", 1)));
        return this;
    }

    public IEnumerable<string> NoticeIdsShown => ViewModel.Notices.Select(n => n.Id);

    public void Dispose()
    {
        ViewModel.Dispose();
        Trial.Dispose();
    }
}

public sealed class OverviewViewModelTests
{
    [WindowsFact]
    public async Task A_healthy_installation_shows_its_state_and_no_notices()
    {
        using var world = new OverviewWorld().Healthy();
        await world.ViewModel.OnAppearingAsync();
        var vm = world.ViewModel;

        Assert.Empty(vm.Notices);
        Assert.Equal(ServiceDisplayState.Running, vm.ServerState);
        Assert.Equal("Running", vm.ServerStateText);
        Assert.Contains("process 5120", vm.ServerDetailsText, StringComparison.Ordinal);
        Assert.True(vm.HealthOk);
        Assert.Equal("Answers at http://127.0.0.1:8787/api/v1/health (4 ms)", vm.HealthText);
        Assert.Equal("1 d 2 h", vm.UptimeText);
        Assert.Equal("hz-server 1.0.0", vm.VersionText);
        Assert.Equal("sqlite, schema 11", vm.DatabaseText);
        Assert.Equal(@"C:\46Hz\hz-server.env (the service's)", vm.EnvFileText);
        Assert.Equal("https://zetin.46hz.kr/admin", vm.ConsoleUrl);
        Assert.True(vm.CanStop);
        Assert.True(vm.CanRestart);
        Assert.False(vm.CanStart);
        Assert.False(vm.CanStartTrial);
        Assert.False(vm.IsBusy);
        Assert.StartsWith("Updated ", vm.LastUpdatedText, StringComparison.Ordinal);
        Assert.Equal(@"C:\46Hz", Assert.Single(world.Disk.Probed));

        // The checks read the service's environment file; nothing was written.
        Assert.Equal(["config", "check", "--env-file", @"C:\46Hz\hz-server.env", "--json"], world.ServerRunner.RunsOf("config", "check").Single().Arguments);
        Assert.Empty(world.ServerRunner.RunsOf("config", "set"));
        Assert.Empty(world.ServerRunner.RunsOf("service"));
    }

    [Fact]
    public async Task Failed_production_checks_are_errors_and_skip_the_database_checks()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["config", "check"], Docs.CheckInvalid, exitCode: 1);
        await world.ViewModel.OnAppearingAsync();

        var first = world.ViewModel.Notices[0];
        Assert.Equal(NoticeIds.ConfigError, first.Id);
        Assert.Equal(NoticeSeverity.Error, first.Severity);
        Assert.Equal("Configuration error: HZ_MIGRATION_CODE_PEPPER", first.Title);
        Assert.Equal("HZ_MIGRATION_CODE_PEPPER is required in production", first.Message);
        var warning = world.ViewModel.Notices.Single(n => n.Id == NoticeIds.ConfigWarning);
        Assert.Equal("Configuration warning: the file", warning.Title);
        Assert.Empty(world.ServerRunner.RunsOf("origin", "stats"));
        Assert.Empty(world.ServerRunner.RunsOf("staff", "list"));
    }

    [Fact]
    public async Task Seal_failures_missing_addresses_key_expiry_no_admin_clock_and_disk_are_reported()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["origin", "stats"], Docs.OriginStats(failed30: 3, failed24: 1, noAddress30: 5, noAddress24: 2, expiresSoon: true));
        world.ServerRunner.OnJson(["staff", "list"], Docs.StaffList(("lead", "ADMIN", "DISABLED", 1), ("sol", "MODERATOR", "ACTIVE", 1)));
        world.Clock.Report = new ClockSyncReport { State = ClockSyncState.NotSynchronized, Detail = "no reachable time source" };
        world.Disk.Report = new DiskSpaceReport { Drive = @"C:\", FreeBytes = 1024L * 1024 * 1024, TotalBytes = 500L * 1024 * 1024 * 1024 };
        await world.ViewModel.OnAppearingAsync();

        var ids = world.NoticeIdsShown.ToList();
        Assert.Equal(NoticeIds.SealFailures, ids[0]);
        Assert.Contains(NoticeIds.NoAddress, ids);
        Assert.Contains(NoticeIds.SealKeyExpiring, ids);
        Assert.Contains(NoticeIds.NoAdmin, ids);
        Assert.Contains(NoticeIds.Clock, ids);
        Assert.Contains(NoticeIds.Disk, ids);

        var failures = world.ViewModel.Notices[0];
        Assert.Equal("3 origin records failed to seal in the last 30 days", failures.Title);
        Assert.StartsWith("1 in the last 24 hours", failures.Message, StringComparison.Ordinal);
        var noAddress = world.ViewModel.Notices.Single(n => n.Id == NoticeIds.NoAddress);
        Assert.Equal("5 submissions without an address in the last 30 days", noAddress.Title);
        Assert.Contains(new string('B', 40), world.ViewModel.Notices.Single(n => n.Id == NoticeIds.SealKeyExpiring).Message, StringComparison.Ordinal);
        // Errors before warnings.
        Assert.True(world.ViewModel.Notices.Select(n => (int)n.Severity).SequenceEqual(world.ViewModel.Notices.Select(n => (int)n.Severity).OrderDescending()));
    }

    [Fact]
    public async Task Broken_seal_keys_are_an_error_and_missing_keys_a_warning()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["origin", "stats"], Docs.OriginStats(sealError: "key ABC expired on 2026-11-01"));
        await world.ViewModel.OnAppearingAsync();
        var keys = world.ViewModel.Notices.Single(n => n.Id == NoticeIds.SealKeys);
        Assert.Equal(NoticeSeverity.Error, keys.Severity);
        Assert.Equal("key ABC expired on 2026-11-01", keys.Message);

        world.ServerRunner.OnJson(["origin", "stats"], Docs.OriginStats(sealConfigured: false));
        await world.ViewModel.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(NoticeSeverity.Warning, world.ViewModel.Notices.Single(n => n.Id == NoticeIds.SealNotConfigured).Severity);
    }

    [Fact]
    public async Task Pending_masking_submissions_raise_a_warning_until_drained()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["origin", "stats"], Docs.OriginStats(pendingLetters: 2, pendingReplies: 1, pendingComments: 3));
        await world.ViewModel.OnAppearingAsync();

        var notice = Assert.Single(world.ViewModel.Notices, n => n.Id == NoticeIds.PendingMasking);
        Assert.Equal(NoticeSeverity.Warning, notice.Severity);
        Assert.Equal("6 submission(s) waiting for local PII masking", notice.Title);
        Assert.Contains("letters: 2, replies: 1, comments: 3", notice.Message, StringComparison.Ordinal);

        world.ServerRunner.OnJson(["origin", "stats"], Docs.OriginStats());
        await world.ViewModel.RefreshCommand.ExecuteAsync(null);
        Assert.DoesNotContain(NoticeIds.PendingMasking, world.NoticeIdsShown);
    }

    [Fact]
    public async Task A_newer_program_than_the_running_server_does_not_touch_the_staff_database()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(runningVersion: "0.9.0",
            warnings: "[\"the running server is version 0.9.0 and this program 1.0.0: restart the service to run the new version\"]"));
        await world.ViewModel.OnAppearingAsync();

        Assert.Empty(world.ServerRunner.RunsOf("staff", "list"));
        Assert.Contains(NoticeIds.StaffSkipped, world.NoticeIdsShown);
        Assert.Contains(NoticeIds.ServerWarning, world.NoticeIdsShown);
        Assert.Equal("hz-server 1.0.0 here, 0.9.0 running: restart the service to run 1.0.0", world.ViewModel.VersionText);
    }

    [Fact]
    public async Task Without_a_service_or_a_file_it_says_how_to_go_on()
    {
        using var world = new OverviewWorld();
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, envFile: null, healthOk: false, logDir: null, todayLog: null));
        await world.ViewModel.OnAppearingAsync();
        var vm = world.ViewModel;

        Assert.Equal(ServiceDisplayState.NotInstalled, vm.ServerState);
        Assert.Contains(NoticeIds.ServiceNotInstalled, world.NoticeIdsShown);
        Assert.Contains(NoticeIds.EnvFileUnknown, world.NoticeIdsShown);
        Assert.DoesNotContain(NoticeIds.HealthNoAnswer, world.NoticeIdsShown);
        Assert.Empty(world.ServerRunner.RunsOf("config", "check"));
        Assert.False(vm.CanStart);
        Assert.False(vm.CanStop);
        Assert.True(vm.CanStartTrial);
        Assert.Null(vm.ConsoleUrl);
        Assert.Equal("None: no service is installed and no file is chosen", vm.EnvFileText);
    }

    [Fact]
    public async Task A_server_that_answers_without_a_service_is_said_to_run_another_way()
    {
        using var world = new OverviewWorld();
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, healthOk: true));
        world.ServerRunner.OnJson(["config", "show"], PageDocs.Show(@"C:\46Hz\hz-server.env", new Dictionary<string, string?>()));
        await world.ViewModel.OnAppearingAsync();

        var notice = Assert.Single(world.ViewModel.Notices, n => n.Id == NoticeIds.ServiceNotInstalled);
        Assert.Equal("hz-server runs, but not as a Windows service", notice.Title);
        Assert.Equal(NoticeSeverity.Informational, notice.Severity);
    }

    [Fact]
    public async Task A_missing_hz_server_is_an_error_and_runs_nothing()
    {
        using var world = new OverviewWorld(serverProgram: null);
        await world.ViewModel.OnAppearingAsync();
        Assert.Equal(NoticeIds.ServerMissing, world.ViewModel.Notices[0].Id);
        Assert.Empty(world.ServerRunner.Runs);
        Assert.False(world.ViewModel.CanStartTrial);
    }

    [Fact]
    public async Task A_running_service_that_does_not_answer_is_a_warning()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(healthOk: false));
        await world.ViewModel.OnAppearingAsync();
        var notice = world.ViewModel.Notices.Single(n => n.Id == NoticeIds.HealthNoAnswer);
        Assert.Contains("connection refused", notice.Message, StringComparison.Ordinal);
        Assert.Null(world.ViewModel.ConsoleUrl);
    }

    [Fact]
    public async Task Starting_asks_first_then_reports_the_snapshot()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(state: "stopped", healthOk: false));
        world.ServerRunner.OnJson(["service", "start"], """
            { "action": "start",
              "service": { "name": "hz-server", "supported": true, "installed": true, "state": "running", "processId": 6000,
                "account": null, "displayName": null, "startType": "auto", "commandLine": null, "exitCode": 0, "serviceExitCode": null, "error": null },
              "snapshot": { "effectiveSettings": true, "dir": "d", "recorded": true, "id": "fedcba9876543210", "changedFiles": [], "warning": null } }
            """);
        await world.ViewModel.OnAppearingAsync();
        Assert.True(world.ViewModel.CanStart);

        world.Dialogs.Answer = false;
        await world.ViewModel.StartServiceCommand.ExecuteAsync(null);
        Assert.Empty(world.ServerRunner.RunsOf("service", "start"));

        world.Dialogs.Answer = true;
        await world.ViewModel.StartServiceCommand.ExecuteAsync(null);
        Assert.Equal(["service", "start", "--name", "hz-server", "--json"], world.ServerRunner.RunsOf("service", "start").Single().Arguments);
        var action = world.ViewModel.Notices[0];
        Assert.Equal(NoticeIds.Action, action.Id);
        Assert.Equal(NoticeSeverity.Success, action.Severity);
        Assert.Equal("The hz-server service started", action.Title);
        Assert.Equal("Configuration snapshot fedcba9 recorded.", action.Message);
        Assert.Equal(2, world.Dialogs.Confirmations.Count);
        Assert.Contains("Start the hz-server service?", world.Dialogs.Confirmations[1], StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_failed_stop_shows_the_programs_reason()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.On(["service", "stop"], FakeProcessRunner.Error(1, "hz-server: access denied: run this from an elevated (Run as administrator) prompt"));
        await world.ViewModel.OnAppearingAsync();
        await world.ViewModel.StopServiceCommand.ExecuteAsync(null);

        var action = world.ViewModel.Notices[0];
        Assert.Equal(NoticeSeverity.Error, action.Severity);
        Assert.Equal("The hz-server service did not stop", action.Title);
        Assert.Equal("access denied: run this from an elevated (Run as administrator) prompt", action.Message);
        Assert.False(world.ViewModel.IsBusy);
    }

    [Fact]
    public async Task The_timer_refreshes_the_status_but_not_the_deep_checks()
    {
        using var world = new OverviewWorld().Healthy();
        await world.ViewModel.OnAppearingAsync();
        world.Time.Advance(OverviewViewModel.AutoRefreshInterval);
        world.Time.Advance(OverviewViewModel.AutoRefreshInterval);
        Assert.Equal(3, world.ServerRunner.RunsOf("manage", "status").Count());
        Assert.Single(world.ServerRunner.RunsOf("config", "check"));

        world.ViewModel.OnDisappearing();
        world.Time.Advance(OverviewViewModel.AutoRefreshInterval);
        Assert.Equal(3, world.ServerRunner.RunsOf("manage", "status").Count());

        // Coming back does a light refresh; Refresh runs the checks again.
        await world.ViewModel.OnAppearingAsync();
        Assert.Single(world.ServerRunner.RunsOf("config", "check"));
        await world.ViewModel.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(2, world.ServerRunner.RunsOf("config", "check").Count());
    }

    [WindowsFact]
    public async Task A_chosen_env_file_is_passed_and_remembered()
    {
        using var world = new OverviewWorld().Healthy();
        await world.ViewModel.OnAppearingAsync();
        world.ViewModel.EnvFileInput = @"D:\kr-2\hz-server.env";
        await world.ViewModel.UseEnvFileCommand.ExecuteAsync(null);

        Assert.Equal(@"D:\kr-2\hz-server.env", world.Preferences.Current.EnvFile);
        var last = world.ServerRunner.RunsOf("manage", "status").Last();
        Assert.Equal(["manage", "status", "--name", "hz-server", "--env-file", @"D:\kr-2\hz-server.env", "--json"], last.Arguments);
        Assert.Equal(@"D:\kr-2\hz-server.env", world.ServerRunner.RunsOf("config", "check").Last().Arguments[3]);
        Assert.Equal(@"D:\kr-2\hz-server.env (chosen here)", world.ViewModel.EnvFileText);

        await world.ViewModel.UseServiceEnvFileCommand.ExecuteAsync(null);
        Assert.Null(world.Preferences.Current.EnvFile);
        Assert.Equal(string.Empty, world.ViewModel.EnvFileInput);
    }

    [Fact]
    public async Task The_console_and_the_logs_open_from_here()
    {
        using var world = new OverviewWorld().Healthy();
        await world.ViewModel.OnAppearingAsync();
        world.ViewModel.OpenConsoleCommand.Execute(null);
        world.ViewModel.OpenLogsCommand.Execute(null);
        world.ViewModel.OpenIndexerCommand.Execute(null);
        Assert.Equal(["https://zetin.46hz.kr/admin"], world.Shell.Urls);
        Assert.Equal([MgrPages.Logs, MgrPages.Indexer], world.Navigator.Pages);
    }

    [Fact]
    public async Task The_indexer_summary_shows_only_an_installed_indexers_problems()
    {
        using var world = new OverviewWorld().Healthy();
        await world.ViewModel.OnAppearingAsync();
        Assert.True(world.ViewModel.IndexerAvailable);
        Assert.Equal("Not installed", world.ViewModel.IndexerStateText);
        Assert.Equal("hz-indexer 1.0.0", world.ViewModel.IndexerVersionText);
        Assert.DoesNotContain(world.ViewModel.Notices, n => n.Id.StartsWith("indexer", StringComparison.Ordinal));

        world.IndexerRunner.OnJson(["manage", "status"], Docs.IndexerStatus(installed: true, state: "running"));
        await world.ViewModel.RefreshCommand.ExecuteAsync(null);
        Assert.Equal("Running", world.ViewModel.IndexerStateText);
        Assert.Contains(NoticeIds.IndexerHealth, world.NoticeIdsShown);
    }

    [Fact]
    public async Task Without_hz_indexer_the_card_says_so()
    {
        using var world = new OverviewWorld(indexerProgram: null).Healthy();
        await world.ViewModel.OnAppearingAsync();
        Assert.False(world.ViewModel.IndexerAvailable);
        Assert.Equal("hz-indexer.exe is not next to the manager", world.ViewModel.IndexerStateText);
        Assert.Empty(world.IndexerRunner.Runs);
    }

    [Fact]
    public async Task Production_without_webauthn_origins_never_offers_a_loopback_console_url()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["config", "show"], PageDocs.Show(@"C:\46Hz\hz-server.env", new Dictionary<string, string?>
        {
            ["HZ_ENV"] = "production",
        }));
        await world.ViewModel.OnAppearingAsync();

        Assert.Null(world.ViewModel.ConsoleUrl);
        Assert.False(world.ViewModel.CanOpenConsole);
    }

    [Fact]
    public async Task Development_without_webauthn_origins_rewrites_loopback_to_localhost()
    {
        using var world = new OverviewWorld().Healthy();
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(environment: "development"));
        world.ServerRunner.OnJson(["config", "show"], PageDocs.Show(@"C:\46Hz\hz-server.env", new Dictionary<string, string?>
        {
            ["HZ_ENV"] = "development",
        }));
        await world.ViewModel.OnAppearingAsync();

        Assert.Equal("http://localhost:8787/admin", world.ViewModel.ConsoleUrl);
        Assert.True(world.ViewModel.CanOpenConsole);
        world.ViewModel.OpenConsoleCommand.Execute(null);
        Assert.Equal(["http://localhost:8787/admin"], world.Shell.Urls);
    }

    [Fact]
    public void Console_url_resolution_handles_configured_origins_and_loopback_fallbacks()
    {
        var healthOk = new HealthReport { Status = "ok", Url = "http://127.0.0.1:8787/api/v1/health" };
        var healthV6 = new HealthReport { Status = "ok", Url = "http://[::1]:8787/api/v1/health" };
        var healthDown = new HealthReport { Status = null, Url = "http://127.0.0.1:8787/api/v1/health" };
        var withOrigins = new ShowReport
        {
            Variables =
            [
                new ShownVariable { Name = "HZ_WEBAUTHN_ORIGINS", Set = true, Value = " , ftp://ignored, https://zetin.46hz.kr/ , https://backup.46hz.kr" },
            ],
        };

        Assert.Equal("https://zetin.46hz.kr/admin", ConsoleUrls.Resolve(withOrigins, healthOk, "production"));
        Assert.Equal("https://zetin.46hz.kr/admin", ConsoleUrls.Resolve(withOrigins, healthOk, "development"));
        Assert.Null(ConsoleUrls.Resolve(withOrigins, healthDown, "production"));
        Assert.Null(ConsoleUrls.Resolve(null, healthOk, "production"));
        Assert.Equal("http://localhost:8787/admin", ConsoleUrls.Resolve(null, healthOk, "development"));
        Assert.Equal("http://localhost:8787/admin", ConsoleUrls.Resolve(null, healthV6, "development"));
        Assert.Null(ConsoleUrls.Resolve(null, healthDown, "development"));
    }
}

public sealed class OverviewTrialTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("hz46-mgr-overview-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    [Fact]
    public async Task The_trial_is_refused_while_the_service_runs()
    {
        using var world = new OverviewWorld().Healthy();
        await world.ViewModel.OnAppearingAsync();
        await world.ViewModel.StartTrialCommand.ExecuteAsync(null);
        Assert.Single(world.Dialogs.Alerts);
        Assert.Empty(world.TrialFactory.Started);
    }

    [Fact]
    public async Task The_trial_is_refused_while_another_program_answers()
    {
        var env = Path.Combine(_dir, "hz-server.env");
        File.WriteAllText(env, "HZ_ENV=development\n");
        using var world = new OverviewWorld(envFile: env);
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, envFile: env, healthOk: true));
        world.ServerRunner.OnJson(["config", "show"], PageDocs.Show(env, new Dictionary<string, string?>()));
        world.ServerRunner.OnJson(["config", "check"], Docs.CheckValid);
        await world.ViewModel.OnAppearingAsync();
        await world.ViewModel.StartTrialCommand.ExecuteAsync(null);
        Assert.Contains("Something already answers at http://127.0.0.1:8787/api/v1/health", Assert.Single(world.Dialogs.Alerts), StringComparison.Ordinal);
        Assert.Empty(world.TrialFactory.Started);
    }

    [Fact]
    public async Task The_trial_starts_with_the_chosen_file_after_a_confirmation()
    {
        var env = Path.Combine(_dir, "hz-server.env");
        File.WriteAllText(env, "HZ_ENV=development\nHZ_BIND=127.0.0.1:4700\n");
        using var world = new OverviewWorld(envFile: env);
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, envFile: env, healthOk: false));
        world.ServerRunner.OnJson(["config", "check"], Docs.CheckValid);
        world.ServerRunner.OnJson(["config", "describe"], """
            { "program": "hz-server", "version": "1.0.0", "variables": [
              { "name": "HZ_BIND", "group": "server", "kind": "text", "secret": false, "requiredInProduction": false, "default": "127.0.0.1:8787",
                "choices": [], "toolsOnly": false, "retired": false, "description": "address" } ] }
            """);
        await world.ViewModel.OnAppearingAsync();
        Assert.True(world.ViewModel.CanStartTrial);

        await world.ViewModel.StartTrialCommand.ExecuteAsync(null);
        var process = Assert.Single(world.TrialFactory.Started);
        Assert.Equal("127.0.0.1:4700", process.Info.Environment["HZ_BIND"]);
        Assert.True(world.ViewModel.IsTrialRunning);
        Assert.False(world.ViewModel.CanStartTrial);
        Assert.False(world.ViewModel.CanStart);
        Assert.Equal("Running (process 4242)", world.ViewModel.TrialStateText);
        Assert.Equal(NoticeSeverity.Success, world.ViewModel.Notices[0].Severity);
        Assert.Equal(["HZ_BIND"], world.State.KnownVariables);

        // An unexpected exit is reported.
        process.Exit(1);
        Assert.False(world.ViewModel.IsTrialRunning);
        Assert.Equal("The trial run ended with exit code 1", world.ViewModel.Notices[0].Title);
    }

    [Fact]
    public async Task Stopping_the_trial_asks_the_server_to_drain()
    {
        var env = Path.Combine(_dir, "hz-server.env");
        File.WriteAllText(env, "HZ_ENV=development\n");
        using var world = new OverviewWorld(envFile: env);
        world.ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, envFile: env, healthOk: false));
        world.ServerRunner.OnJson(["config", "check"], Docs.CheckValid);
        await world.ViewModel.OnAppearingAsync();
        await world.ViewModel.StartTrialCommand.ExecuteAsync(null);
        await world.ViewModel.StopTrialCommand.ExecuteAsync(null);
        Assert.True(world.TrialFactory.Started[0].StopRequested);
        Assert.Equal(TrialState.Exited, world.Trial.State);
        Assert.Equal("Trial run ended (exit code 0)", world.ViewModel.TrialStateText);
    }
}
