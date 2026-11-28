using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

/// <summary>
/// Everything an <see cref="IndexerViewModel"/> needs: a throwaway folder with indexer.toml and servers.toml (the page
/// reads the files it edits) and a scripted hz-indexer whose documents point at them.
/// </summary>
internal sealed class IndexerWorld : IDisposable
{
    public const string IndexerToml = "bind = \"127.0.0.1:4647\"\nservers_file = \"servers.toml\"\nsigning_key_file = \"indexer.pk8\"\nkey_id = \"k1\"\n";
    public const string ServersToml = "[[server]]\nid = \"kr-seoul-1\"\nurl = \"https://kr.example.com\"\nregion = \"KR\"\n[server.name]\nko_KR = \"서울 1\"\n";
    public const string PublicKey = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_AbCdE";

    public IndexerWorld(string? indexerProgram = Docs.Indexer, bool createFiles = true)
    {
        Home = Directory.CreateTempSubdirectory("hz46-mgr-indexer-").FullName;
        Config = Path.Combine(Home, "indexer.toml");
        Servers = Path.Combine(Home, "servers.toml");
        if (createFiles)
        {
            File.WriteAllText(Config, IndexerToml);
            File.WriteAllText(Servers, ServersToml);
        }
        Cli = new HzIndexerCli(Runner, () => indexerProgram);
        State = new InstallationState(Preferences, new MgrStartupOptions());
        ViewModel = new IndexerViewModel(Cli, State, new ReswText(), Dialogs, Shell, Time);
        Runner.OnJson(["manage", "status"], Status());
        Runner.OnJson(["--config", Config, "config", "check"], Check());
    }

    public string Home { get; }

    public string Config { get; }

    public string Servers { get; }

    public FakeProcessRunner Runner { get; } = new();

    public FakeDialogs Dialogs { get; } = new();

    public FakeShell Shell { get; } = new();

    public MemoryPreferences Preferences { get; } = new();

    public ManualTimeProvider Time { get; } = new();

    public HzIndexerCli Cli { get; }

    public InstallationState State { get; }

    public IndexerViewModel ViewModel { get; }

    /// <summary><c>manage status --json</c> of an indexer installed with <paramref name="config"/> (default: <see cref="Config"/>).</summary>
    public string Status(string state = "running", bool installed = true, bool answered = true, bool signing = true, string keyId = "k1",
        string? generatedAt = "2026-11-16T03:00:00Z", string runningVersion = "1.0.0", bool withLogDir = true, ulong uptimeSeconds = 600,
        string? config = null, string? configError = null, string[]? warnings = null)
    {
        var path = config ?? Config;
        object? body = answered
            ? new
            {
                status = generatedAt is null ? "starting" : "ok",
                service = "46hz-indexer",
                name = "46Hz",
                version = runningVersion,
                ready = generatedAt is not null,
                uptimeSeconds,
                generatedAt,
                servers = new { total = 3, online = 2, degraded = 1, offline = 0 },
                signing,
                keyId = signing ? keyId : null,
            }
            : null;
        return PageDocs.Json(new
        {
            program = "hz-indexer",
            version = "1.0.0",
            service = new
            {
                name = "hz-indexer",
                supported = true,
                installed,
                state = installed ? state : null,
                processId = installed && state == "running" ? 9 : (int?)null,
                account = installed ? "NT SERVICE\\hz-indexer" : null,
                displayName = installed ? "46Hz indexer" : null,
                startType = installed ? "auto" : null,
                commandLine = (string?)null,
                exitCode = installed ? 0 : (int?)null,
                serviceExitCode = (int?)null,
                error = (string?)null,
            },
            config = path,
            configExists = File.Exists(path),
            configError,
            bind = "127.0.0.1:4647",
            health = new
            {
                url = "http://127.0.0.1:4647/api/v1/health",
                ok = answered && generatedAt is not null,
                httpStatus = answered ? 200 : (int?)null,
                body,
                error = answered ? null : "connection refused",
            },
            logDir = withLogDir ? Path.Combine(Home, "logs") : null,
            todayLog = withLogDir ? Path.Combine(Home, "logs", "hz-indexer.2026-11-16.log") : null,
            configHistoryDir = Path.Combine(Path.GetDirectoryName(path)!, "config-history"),
            warnings = warnings ?? Array.Empty<string>(),
        });
    }

    public static object Finding(string? key, string code, string message) => new { key, code, message };

    /// <summary>The <c>IndexerCheckReport</c> object (also inside a write report).</summary>
    public object CheckObject(bool valid = true, bool signingEnabled = true, bool signingOk = true, string keyId = "k1",
        object[]? errors = null, object[]? warnings = null, bool withServers = true, string? config = null, string? servers = null)
    {
        var loaded = signingEnabled && signingOk;
        return new
        {
            config = config ?? Config,
            valid,
            bind = "127.0.0.1:4647",
            servers = withServers ? new { file = servers ?? Servers, ok = true, count = 1, enabled = 1 } : null,
            signing = withServers ? new { enabled = signingEnabled, ok = signingOk, keyId = loaded ? keyId : null, publicKey = loaded ? PublicKey : null } : null,
            errors = errors ?? Array.Empty<object>(),
            warnings = warnings ?? Array.Empty<object>(),
        };
    }

    public string Check(bool valid = true, bool signingEnabled = true, bool signingOk = true, string keyId = "k1", object[]? errors = null,
        object[]? warnings = null, bool withServers = true, string? config = null, string? servers = null) =>
        PageDocs.Json(CheckObject(valid, signingEnabled, signingOk, keyId, errors, warnings, withServers, config, servers));

    /// <summary>What <c>config write</c> prints.</summary>
    public string Write(bool valid = true, bool dryRun = false, string[]? written = null, bool restartRequired = false,
        string? historyId = PageDocs.HistoryId, string? historyWarning = null, object[]? errors = null, object[]? warnings = null) =>
        PageDocs.Json(new
        {
            written = written ?? Array.Empty<string>(),
            dryRun,
            restartRequired,
            check = CheckObject(valid, errors: errors, warnings: warnings),
            history = written is { Length: > 0 }
                ? new
                {
                    dir = Path.Combine(Home, "config-history"),
                    recorded = historyId is not null,
                    id = historyId,
                    changedFiles = written.Select(path => Path.GetFileName(path)).ToArray(),
                    warning = historyWarning,
                }
                : null,
        });

    /// <summary>What <c>service start|stop|restart --json</c> prints.</summary>
    public static string Control(string action, string state, string? snapshotId = PageDocs.HistoryId) => PageDocs.Json(new
    {
        action,
        service = new
        {
            name = "hz-indexer",
            supported = true,
            installed = true,
            state,
            processId = state == "running" ? 10 : (int?)null,
            account = "NT SERVICE\\hz-indexer",
            displayName = "46Hz indexer",
            startType = "auto",
            commandLine = (string?)null,
            exitCode = 0,
            serviceExitCode = (int?)null,
            error = (string?)null,
        },
        snapshot = action == "stop"
            ? null
            : new { dir = "d", recorded = snapshotId is not null, id = snapshotId, changedFiles = Array.Empty<string>(), warning = (string?)null },
    });

    /// <summary>Answers <c>config write &lt;file&gt;</c> like hz-indexer: a valid save replaces the file with standard input.</summary>
    public void AnswerWrites(string file, string path, Func<string> json, bool replaces = true, int exitCode = 0) =>
        Runner.On(["--config", Config, "config", "write", file], request =>
        {
            if (replaces && !request.Arguments.Contains("--dry-run"))
            {
                File.WriteAllText(path, request.StandardInput);
            }
            return FakeProcessRunner.Ok(json(), exitCode);
        });

    public void Dispose()
    {
        try
        {
            Directory.Delete(Home, recursive: true);
        }
        catch (IOException)
        {
        }
    }
}

public sealed class IndexerViewModelTests
{
    [Fact]
    public async Task The_service_the_signed_list_and_both_files_are_shown()
    {
        using var world = new IndexerWorld();
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.True(vm.IsAvailable);
        Assert.Equal(ServiceDisplayState.Running, vm.ServiceState);
        Assert.Equal("Running", vm.ServiceStateText);
        Assert.Contains("process 9", vm.ServiceDetailsText, StringComparison.Ordinal);
        Assert.True(vm.HealthOk);
        Assert.Equal("Answers at http://127.0.0.1:4647/api/v1/health: 2 of 3 servers online", vm.HealthText);
        Assert.Equal("hz-indexer 1.0.0", vm.VersionText);
        Assert.Equal("10 min", vm.UptimeText);
        Assert.Equal("127.0.0.1:4647", vm.BindText);
        Assert.StartsWith("3 servers: 2 online, 1 degraded, 0 offline (list built ", vm.DirectoryText, StringComparison.Ordinal);
        Assert.Equal("Signs its responses with key k1", vm.SigningRunningText);
        Assert.Equal("signing_key_file loads: key k1", vm.SigningConfigText);
        Assert.Equal("k1:" + IndexerWorld.PublicKey, vm.PublicKeyText);
        Assert.Equal($"1 servers, 1 enabled, in {world.Servers}", vm.ServersText);
        Assert.Equal($"{world.Config} (the one the service was installed with)", vm.ConfigFileText);
        Assert.Equal(Path.Combine(world.Home, "logs"), vm.LogDirText);
        Assert.True(vm.CanOpenLogs);

        Assert.Equal(world.Config, vm.IndexerFile.FilePath);
        Assert.Equal(IndexerWorld.IndexerToml, vm.IndexerFile.Text);
        Assert.Equal(world.Servers, vm.ServersFile.FilePath);
        Assert.Equal(IndexerWorld.ServersToml, vm.ServersFile.Text);
        Assert.Equal("servers.toml", vm.ServersFile.FileName);
        Assert.False(vm.IndexerFile.IsDirty);
        Assert.True(vm.CanCheckIndexer);
        Assert.False(vm.CanSaveIndexer);
        Assert.False(vm.CanRevertIndexer);
        Assert.True(vm.CanStop);
        Assert.True(vm.CanRestart);
        Assert.False(vm.CanStart);
        Assert.Empty(vm.Notices);

        Assert.Equal(["manage", "status", "--name", "hz-indexer", "--json"], world.Runner.RunsOf("manage", "status").Single().Arguments);
        Assert.Equal(["--config", world.Config, "config", "check", "--json"], world.Runner.RunsOf("--config", world.Config, "config", "check").Single().Arguments);
        // The other pages (Logs, Configuration history) read the shared status.
        Assert.Equal(world.Config, world.State.Indexer?.Config);

        vm.OpenLogFolderCommand.Execute(null);
        Assert.Equal([Path.Combine(world.Home, "logs")], world.Shell.Folders);
    }

    [Fact]
    public async Task A_draft_is_checked_without_writing_and_without_asking()
    {
        using var world = new IndexerWorld();
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();
        vm.IndexerFile.Text = "bind = 4647\n";
        Assert.True(vm.IndexerFile.IsDirty);
        Assert.True(vm.CanSaveIndexer);
        Assert.True(vm.CanRevertIndexer);
        world.AnswerWrites("indexer", world.Config,
            () => world.Write(valid: false, dryRun: true, errors: [IndexerWorld.Finding("bind", "CONFIG", "bind must be host:port")]), exitCode: 1);

        await vm.CheckIndexerCommand.ExecuteAsync(null);

        var run = world.Runner.RunsOf("--config", world.Config, "config", "write").Single();
        Assert.Equal(["--config", world.Config, "config", "write", "indexer", "--stdin", "--dry-run", "--json"], run.Arguments);
        Assert.Equal("bind = 4647\n", run.StandardInput);
        Assert.Empty(world.Dialogs.Confirmations);
        Assert.Equal("indexer.toml does not pass the check", vm.Notices[0].Title);
        Assert.Equal(NoticeSeverity.Error, vm.Notices[0].Severity);
        Assert.Contains(vm.Notices, n => n.Title == "hz-indexer: bind" && n.Message == "bind must be host:port");
        Assert.Equal(IndexerWorld.IndexerToml, File.ReadAllText(world.Config));
        Assert.True(vm.IndexerFile.IsDirty);

        vm.RevertIndexerCommand.Execute(null);
        Assert.False(vm.IndexerFile.IsDirty);
        Assert.Equal(IndexerWorld.IndexerToml, vm.IndexerFile.Text);
    }

    [Fact]
    public async Task Saving_asks_first_writes_through_hz_indexer_and_asks_for_a_restart()
    {
        using var world = new IndexerWorld();
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();
        var edited = IndexerWorld.IndexerToml.Replace("4647", "4648", StringComparison.Ordinal);
        // A WinUI TextBox hands its text back with lone carriage returns.
        vm.IndexerFile.Text = edited.Replace("\n", "\r", StringComparison.Ordinal);
        world.AnswerWrites("indexer", world.Config, () => world.Write(written: [world.Config], restartRequired: true));

        world.Dialogs.Answer = false;
        await vm.SaveIndexerCommand.ExecuteAsync(null);
        Assert.Empty(world.Runner.RunsOf("--config", world.Config, "config", "write"));
        Assert.StartsWith("Save indexer.toml?|", Assert.Single(world.Dialogs.Confirmations), StringComparison.Ordinal);

        world.Dialogs.Answer = true;
        await vm.SaveIndexerCommand.ExecuteAsync(null);

        var run = world.Runner.RunsOf("--config", world.Config, "config", "write").Single();
        Assert.Equal(["--config", world.Config, "config", "write", "indexer", "--stdin", "--json"], run.Arguments);
        Assert.Equal(edited, run.StandardInput);
        Assert.Equal(edited, File.ReadAllText(world.Config));
        Assert.Equal("indexer.toml saved", vm.Notices[0].Title);
        Assert.Equal(NoticeSeverity.Success, vm.Notices[0].Severity);
        Assert.Contains("Recorded in the configuration history as 0123456.", vm.Notices[0].Message, StringComparison.Ordinal);
        Assert.False(vm.IndexerFile.IsDirty);
        Assert.Equal(edited, vm.IndexerFile.Text);
        Assert.True(vm.IsRestartNeeded);
        Assert.Equal("Restart the hz-indexer service to use the saved settings.", vm.RestartText);

        // The page read everything again, keeping the result on top.
        Assert.Equal(2, world.Runner.RunsOf("manage", "status").Count());
        Assert.Equal("indexer.toml saved", vm.Notices[0].Title);

        world.Time.Advance(TimeSpan.FromMinutes(1));
        world.Runner.OnJson(["service", "restart"], IndexerWorld.Control("restart", "running"));
        await vm.RestartServiceCommand.ExecuteAsync(null);
        Assert.Equal(["service", "restart", "--name", "hz-indexer", "--json"], world.Runner.RunsOf("service", "restart").Single().Arguments);
        Assert.False(vm.IsRestartNeeded);
        Assert.Equal("The hz-indexer service restarted", vm.Notices[0].Title);
        Assert.Equal("Configuration snapshot 0123456 recorded.", vm.Notices[0].Message);
    }

    [Fact]
    public async Task A_refused_save_writes_nothing_and_keeps_the_draft()
    {
        using var world = new IndexerWorld();
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();
        vm.IndexerFile.Text = "bind = 4647\n";
        world.AnswerWrites("indexer", world.Config,
            () => world.Write(valid: false, errors: [IndexerWorld.Finding("bind", "CONFIG", "bind must be host:port")]), replaces: false, exitCode: 1);

        await vm.SaveIndexerCommand.ExecuteAsync(null);

        Assert.Equal("indexer.toml was not saved: the result does not pass the check", vm.Notices[0].Title);
        Assert.Contains(vm.Notices, n => n.Title == "hz-indexer: bind");
        Assert.True(vm.IndexerFile.IsDirty);
        Assert.Equal("bind = 4647\n", vm.IndexerFile.Text);
        Assert.False(vm.IsRestartNeeded);
        Assert.Equal(IndexerWorld.IndexerToml, File.ReadAllText(world.Config));
    }

    [Fact]
    public async Task Saving_the_servers_file_needs_no_restart()
    {
        using var world = new IndexerWorld();
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();
        var edited = IndexerWorld.ServersToml.Replace("kr-seoul-1", "kr-seoul-2", StringComparison.Ordinal);
        vm.ServersFile.Text = edited;
        world.AnswerWrites("servers", world.Servers, () => world.Write(written: [world.Servers]));

        await vm.SaveServersCommand.ExecuteAsync(null);

        var run = world.Runner.RunsOf("--config", world.Config, "config", "write").Single();
        Assert.Equal(["--config", world.Config, "config", "write", "servers", "--stdin", "--json"], run.Arguments);
        Assert.Equal(edited, File.ReadAllText(world.Servers));
        Assert.Equal("servers.toml saved", vm.Notices[0].Title);
        Assert.Contains("A running indexer reads it again by itself.", vm.Notices[0].Message, StringComparison.Ordinal);
        Assert.False(vm.IsRestartNeeded);
        Assert.False(vm.ServersFile.IsDirty);
    }

    [Fact]
    public async Task A_file_keeps_its_line_endings_and_line_endings_alone_are_no_change()
    {
        using var world = new IndexerWorld();
        var crlf = IndexerWorld.IndexerToml.Replace("\n", "\r\n", StringComparison.Ordinal);
        File.WriteAllText(world.Config, crlf);
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.True(vm.IndexerFile.UsesCrLf);
        vm.IndexerFile.Text = IndexerWorld.IndexerToml.Replace("\n", "\r", StringComparison.Ordinal);
        Assert.False(vm.IndexerFile.IsDirty);
        Assert.False(vm.CanSaveIndexer);

        vm.IndexerFile.Text = (IndexerWorld.IndexerToml + "name = \"46Hz\"\n").Replace("\n", "\r", StringComparison.Ordinal);
        Assert.True(vm.IndexerFile.IsDirty);
        Assert.Equal(crlf + "name = \"46Hz\"\r\n", vm.IndexerFile.ForSave());
        Assert.Equal("a\nb\nc", IndexerFileEditor.Normalize("a\r\nb\rc"));
    }

    [Fact]
    public async Task Without_hz_indexer_the_page_says_so_and_offers_nothing()
    {
        using var world = new IndexerWorld(indexerProgram: null);
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.False(vm.IsAvailable);
        var notice = Assert.Single(vm.Notices);
        Assert.Equal(NoticeIds.IndexerMissing, notice.Id);
        Assert.Equal("hz-indexer.exe is not next to the manager", notice.Title);
        Assert.Empty(world.Runner.Runs);
        Assert.False(vm.CanStart);
        Assert.False(vm.CanStop);
        Assert.False(vm.CanCheckIndexer);
        Assert.False(vm.CanCheckServers);
        Assert.False(vm.CanUseConfig);
        Assert.False(vm.IndexerFile.HasPath);
    }

    [Fact]
    public async Task Service_control_asks_first_and_names_the_indexer()
    {
        using var world = new IndexerWorld();
        world.Runner.OnJson(["manage", "status"], world.Status(state: "stopped", answered: false));
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();
        Assert.True(vm.CanStart);
        Assert.False(vm.CanStop);
        Assert.Equal("No answer at http://127.0.0.1:4647/api/v1/health", vm.HealthText);
        Assert.Equal("Not known: the indexer does not answer", vm.DirectoryText);

        world.Dialogs.Answer = false;
        await vm.StartServiceCommand.ExecuteAsync(null);
        Assert.Empty(world.Runner.RunsOf("service", "start"));
        var confirmation = Assert.Single(world.Dialogs.Confirmations);
        Assert.StartsWith("Start the service?|Start the hz-indexer service?", confirmation, StringComparison.Ordinal);

        world.Dialogs.Answer = true;
        world.Runner.OnJson(["service", "start"], IndexerWorld.Control("start", "running"));
        await vm.StartServiceCommand.ExecuteAsync(null);

        Assert.Equal(["service", "start", "--name", "hz-indexer", "--json"], world.Runner.RunsOf("service", "start").Single().Arguments);
        Assert.Equal("The hz-indexer service started", vm.Notices[0].Title);
        Assert.Equal(NoticeSeverity.Success, vm.Notices[0].Severity);
    }

    [Fact]
    public async Task A_failed_service_action_is_an_error_with_the_program_s_words()
    {
        using var world = new IndexerWorld();
        world.Runner.On(["service", "stop"], FakeProcessRunner.Error(1, "hz-indexer: access is denied: run the manager as an administrator\n"));
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        await vm.StopServiceCommand.ExecuteAsync(null);

        Assert.Equal("The hz-indexer service did not stop", vm.Notices[0].Title);
        Assert.Equal(NoticeSeverity.Error, vm.Notices[0].Severity);
        Assert.Equal("access is denied: run the manager as an administrator", vm.Notices[0].Message);
    }

    [Theory]
    [InlineData(true, "k0", "Running: k0. Configured: k1.")]
    [InlineData(false, "k1", "Running: unsigned. Configured: k1.")]
    public async Task A_running_indexer_that_signs_otherwise_than_its_file_is_a_warning(bool signing, string runningKey, string expected)
    {
        using var world = new IndexerWorld();
        world.Runner.OnJson(["manage", "status"], world.Status(signing: signing, keyId: runningKey));
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        var notice = Assert.Single(vm.Notices, n => n.Id == NoticeIds.IndexerKeyDiffers);
        Assert.Equal(NoticeSeverity.Warning, notice.Severity);
        Assert.StartsWith(expected, notice.Message, StringComparison.Ordinal);
        Assert.EndsWith("restart the hz-indexer service to apply it.", notice.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Findings_of_the_check_are_notices_and_an_unsigned_file_is_said()
    {
        using var world = new IndexerWorld();
        world.Runner.OnJson(["manage", "status"], world.Status(signing: false));
        world.Runner.OnJson(["--config", world.Config, "config", "check"], world.Check(signingEnabled: false,
            warnings: [IndexerWorld.Finding("signing_key_file", "NO_SIGNING", "no signing_key_file: responses are unsigned")]));
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.Equal("No signing_key_file: responses are unsigned, and apps that pin a key reject them", vm.SigningConfigText);
        Assert.Equal("Does not sign its responses", vm.SigningRunningText);
        Assert.Equal(string.Empty, vm.PublicKeyText);
        var finding = Assert.Single(vm.Notices);
        Assert.Equal("hz-indexer: signing_key_file", finding.Title);
        Assert.Equal(NoticeSeverity.Warning, finding.Severity);
    }

    [Fact]
    public async Task An_unreadable_indexer_toml_leaves_the_servers_file_unknown()
    {
        using var world = new IndexerWorld();
        world.Runner.OnJson(["manage", "status"], world.Status(configError: "bind: invalid socket address"));
        world.Runner.OnJson(["--config", world.Config, "config", "check"], world.Check(valid: false, withServers: false,
            errors: [IndexerWorld.Finding("bind", "CONFIG", "bind: invalid socket address")]), exitCode: 1);
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.True(vm.IndexerFile.HasPath);
        Assert.False(vm.ServersFile.HasPath);
        Assert.False(vm.CanCheckServers);
        Assert.StartsWith("Not known yet: indexer.toml names the servers file", vm.ServersFile.StateText, StringComparison.Ordinal);
        // The check's finding, once (not again from the status document).
        var notice = Assert.Single(vm.Notices);
        Assert.Equal("hz-indexer: bind", notice.Title);
        Assert.Equal(NoticeSeverity.Error, notice.Severity);
    }

    [Fact]
    public async Task Missing_files_can_be_created_and_say_so()
    {
        using var world = new IndexerWorld(createFiles: false);
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.Equal(world.Config, vm.IndexerFile.FilePath);
        Assert.False(vm.IndexerFile.Exists);
        Assert.Equal($"{world.Config} does not exist yet: saving creates it.", vm.IndexerFile.StateText);
        Assert.Equal(string.Empty, vm.IndexerFile.Text);
        Assert.False(vm.CanSaveIndexer);
        vm.IndexerFile.Text = "bind = \"127.0.0.1:4647\"\n";
        Assert.True(vm.CanSaveIndexer);
        Assert.False(vm.ServersFile.Exists);
    }

    [Fact]
    public async Task A_file_too_large_for_hz_indexer_is_not_loaded()
    {
        using var world = new IndexerWorld();
        File.WriteAllText(world.Servers, new string('#', IndexerViewModel.MaxFileBytes + 1));
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.False(vm.ServersFile.HasPath);
        Assert.Equal(string.Empty, vm.ServersFile.Text);
        var notice = Assert.Single(vm.Notices, n => n.Id == NoticeIds.IndexerFile);
        Assert.Equal("servers.toml is too large to edit here", notice.Title);
        Assert.Contains("1 MB", notice.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Another_config_is_read_after_a_confirmation_when_a_change_is_unsaved()
    {
        using var world = new IndexerWorld();
        var other = Path.Combine(world.Home, "second", "indexer.toml");
        var otherServers = Path.Combine(world.Home, "second", "servers.toml");
        Directory.CreateDirectory(Path.GetDirectoryName(other)!);
        File.WriteAllText(other, "bind = \"127.0.0.1:4700\"\n");
        File.WriteAllText(otherServers, IndexerWorld.ServersToml);
        world.Runner.OnJson(["--config", other, "manage", "status"], world.Status(config: other));
        world.Runner.OnJson(["--config", other, "config", "check"], world.Check(config: other, servers: otherServers));
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();
        vm.IndexerFile.Text = "name = \"draft\"\n";
        vm.ConfigInput = other;

        world.Dialogs.Answer = false;
        await vm.UseConfigCommand.ExecuteAsync(null);
        Assert.Null(world.State.ChosenIndexerConfig);
        Assert.StartsWith("Discard the unsaved changes?|Your changes to indexer.toml", Assert.Single(world.Dialogs.Confirmations), StringComparison.Ordinal);
        Assert.Equal("name = \"draft\"\n", vm.IndexerFile.Text);

        world.Dialogs.Answer = true;
        await vm.UseConfigCommand.ExecuteAsync(null);

        Assert.Equal(other, world.State.ChosenIndexerConfig);
        Assert.Equal(other, world.Preferences.Current.IndexerConfig);
        Assert.Equal(other, vm.IndexerFile.FilePath);
        Assert.Equal("bind = \"127.0.0.1:4700\"\n", vm.IndexerFile.Text);
        Assert.Equal(otherServers, vm.ServersFile.FilePath);
        Assert.Equal($"{other} (chosen in the manager)", vm.ConfigFileText);
        Assert.Equal(["--config", other, "manage", "status", "--name", "hz-indexer", "--json"],
            world.Runner.RunsOf("--config", other, "manage", "status").Last().Arguments);

        await vm.UseServiceConfigCommand.ExecuteAsync(null);
        Assert.Null(world.State.ChosenIndexerConfig);
        Assert.Equal(world.Config, vm.IndexerFile.FilePath);
        Assert.Equal(string.Empty, vm.ConfigInput);
    }

    [Fact]
    public async Task A_blank_path_is_refused()
    {
        using var world = new IndexerWorld();
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();
        vm.ConfigInput = "   ";

        await vm.UseConfigCommand.ExecuteAsync(null);

        Assert.Equal("Enter a path.", vm.Notices[0].Message);
        Assert.Null(world.State.ChosenIndexerConfig);
    }

    [Fact]
    public async Task The_page_never_reads_the_signing_key_file()
    {
        using var world = new IndexerWorld();
        var keyFile = Path.Combine(world.Home, "indexer.pk8");
        File.WriteAllText(keyFile, "PRIVATE-KEY-MATERIAL");
        var vm = world.ViewModel;
        await vm.OnAppearingAsync();

        Assert.DoesNotContain("PRIVATE-KEY-MATERIAL", vm.IndexerFile.Text + vm.ServersFile.Text, StringComparison.Ordinal);
        Assert.DoesNotContain(world.Runner.Runs, r => (r.StandardInput ?? string.Empty).Contains("PRIVATE-KEY-MATERIAL", StringComparison.Ordinal));
        Assert.DoesNotContain(vm.Notices, n => n.Message.Contains("PRIVATE-KEY-MATERIAL", StringComparison.Ordinal));
        Assert.All(world.Runner.Runs, r => Assert.DoesNotContain(keyFile, r.Arguments));
    }
}
