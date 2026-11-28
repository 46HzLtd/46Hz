using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

/// <summary>Everything a <see cref="HistoryViewModel"/> needs, scripted.</summary>
internal sealed class HistoryWorld
{
    public const string EnvFile = @"C:\46Hz\hz-server.env";
    public const string IndexerConfig = @"C:\46Hz\indexer.toml";
    public const string Newest = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    public const string Older = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    public HistoryWorld(string? indexerProgram = Docs.Indexer)
    {
        Server = new HzServerCli(ServerRunner, () => Docs.Server);
        Indexer = new HzIndexerCli(IndexerRunner, () => indexerProgram);
        State = new InstallationState(new MemoryPreferences(), new MgrStartupOptions { EnvFile = EnvFile });
        ViewModel = new HistoryViewModel(Server, Indexer, State, new ReswText(), Dialogs, new ManualTimeProvider());
        ServerRunner.OnJson(["manage", "status"], Docs.ManageStatus());
        ServerRunner.OnJson(["config", "history"], PageDocs.History(@"C:\46Hz\data\config-history",
            (Newest, "config set: HZ_BIND", new[] { "HZ_BIND" }),
            (Older, "config generate-secret: HZ_SESSION_SECRET", new[] { "HZ_SESSION_SECRET" })));
        ServerRunner.OnJson(["config", "diff"], PageDocs.Diff(Newest));
        IndexerRunner.OnJson(["manage", "status"], Docs.IndexerStatus(installed: true));
    }

    public FakeProcessRunner ServerRunner { get; } = new();

    public FakeProcessRunner IndexerRunner { get; } = new();

    public FakeDialogs Dialogs { get; } = new();

    public HzServerCli Server { get; }

    public HzIndexerCli Indexer { get; }

    public InstallationState State { get; }

    public HistoryViewModel ViewModel { get; }

    public async Task LoadAsync()
    {
        await ViewModel.OnAppearingAsync();
        await ViewModel.DiffTask;
    }
}

public sealed class HistoryViewModelTests
{
    [Fact]
    public async Task The_records_are_listed_newest_first_and_the_newest_one_compared()
    {
        var world = new HistoryWorld();
        await world.LoadAsync();
        var vm = world.ViewModel;

        Assert.True(vm.IsAvailable);
        Assert.True(vm.HasProgramChoice);
        Assert.Equal(["aaaaaaa", "bbbbbbb"], vm.Entries.Select(e => e.ShortId));
        Assert.Equal("Settings: HZ_BIND", vm.Entries[0].VariablesText);
        Assert.EndsWith(@"by SERVER\Administrator", vm.Entries[0].WhenText, StringComparison.Ordinal);
        Assert.Equal(vm.Entries[0].AccessibleText, vm.Entries[0].ToString());
        Assert.Same(vm.Entries[0], vm.SelectedEntry);
        Assert.Equal(@"History: C:\46Hz\data\config-history", vm.HistoryDirText);
        Assert.Equal(["config", "history", "--limit", "200", "--env-file", HistoryWorld.EnvFile, "--json"],
            world.ServerRunner.RunsOf("config", "history").Single().Arguments);
        Assert.Equal(["config", "diff", HistoryWorld.Newest, "--env-file", HistoryWorld.EnvFile, "--json"],
            world.ServerRunner.RunsOf("config", "diff").Single().Arguments);

        Assert.StartsWith("Record aaaaaaa, recorded ", vm.DiffHeaderText, StringComparison.Ordinal);
        Assert.Equal(
            [DiffLineKind.File, DiffLineKind.Hunk, DiffLineKind.Context, DiffLineKind.Removed, DiffLineKind.Added, DiffLineKind.Context],
            vm.DiffLines.Select(l => l.Kind));
        Assert.Equal("hz-server.env", vm.DiffLines[0].Text);
        Assert.Equal("@@ -1,2 +1,2 @@", vm.DiffLines[1].Text);
        Assert.Equal("- HZ_BIND=0.0.0.0:4646", vm.DiffLines[3].Text);
        Assert.Equal("+ HZ_BIND=127.0.0.1:4646", vm.DiffLines[4].Text);
        Assert.Equal("Added: HZ_BIND=127.0.0.1:4646", vm.DiffLines[4].AccessibleText);
        // A secret appears only as "set" and a fingerprint, exactly as hz-server recorded it.
        Assert.Equal("  HZ_SESSION_SECRET=set 1a2b3c4d", vm.DiffLines[5].Text);
        Assert.Empty(vm.Notices);
    }

    [Fact]
    public async Task Selecting_another_record_compares_it()
    {
        var world = new HistoryWorld();
        await world.LoadAsync();
        world.ServerRunner.OnJson(["config", "diff"], PageDocs.Diff(HistoryWorld.Older));

        world.ViewModel.SelectedEntry = world.ViewModel.Entries[1];
        await world.ViewModel.DiffTask;

        Assert.Equal(HistoryWorld.Older, world.ServerRunner.RunsOf("config", "diff").Last().Arguments[2]);
        Assert.StartsWith("Record bbbbbbb", world.ViewModel.DiffHeaderText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Restore_asks_first_and_says_what_came_back_and_what_did_not()
    {
        var world = new HistoryWorld();
        world.ServerRunner.OnJson(["config", "restore"], PageDocs.Restore(HistoryWorld.EnvFile, HistoryWorld.Older));
        await world.LoadAsync();
        world.ViewModel.SelectedEntry = world.ViewModel.Entries[1];
        await world.ViewModel.DiffTask;
        Assert.True(world.ViewModel.CanRestore);

        world.Dialogs.Answer = false;
        await world.ViewModel.RestoreCommand.ExecuteAsync(null);
        Assert.Empty(world.ServerRunner.RunsOf("config", "restore"));
        var confirmation = Assert.Single(world.Dialogs.Confirmations);
        Assert.StartsWith("Restore record bbbbbbb?|", confirmation, StringComparison.Ordinal);
        Assert.Contains("Secrets keep their current values", confirmation, StringComparison.Ordinal);

        world.Dialogs.Answer = true;
        await world.ViewModel.RestoreCommand.ExecuteAsync(null);

        Assert.Equal(["config", "restore", HistoryWorld.Older, "--env-file", HistoryWorld.EnvFile, "--json"],
            world.ServerRunner.RunsOf("config", "restore").Single().Arguments);
        var notices = world.ViewModel.Notices;
        Assert.Equal("Record bbbbbbb restored", notices[0].Title);
        Assert.Contains("Set back: HZ_BIND.", notices[0].Message, StringComparison.Ordinal);
        Assert.Contains("Removed: HZ_SERVER_ID.", notices[0].Message, StringComparison.Ordinal);
        Assert.Contains("fedcba9", notices[0].Message, StringComparison.Ordinal);
        Assert.Contains(notices, n => n.Title == "Secrets keep their current values" && n.Message.EndsWith("HZ_SESSION_SECRET.", StringComparison.Ordinal));
        Assert.Contains(notices, n => n.Id == NoticeIds.RestartNeeded);
        // The list is read again, keeping the result on top.
        Assert.Equal(2, world.ServerRunner.RunsOf("config", "history").Count());
        Assert.Equal("Record bbbbbbb restored", world.ViewModel.Notices[0].Title);
    }

    [Fact]
    public async Task The_indexer_s_history_uses_its_config_file()
    {
        var world = new HistoryWorld();
        world.IndexerRunner.OnJson(["--config", HistoryWorld.IndexerConfig, "config", "history"],
            PageDocs.History(@"C:\46Hz\config-history", (HistoryWorld.Newest, "config write servers", Array.Empty<string>())));
        world.IndexerRunner.OnJson(["--config", HistoryWorld.IndexerConfig, "config", "diff"], PageDocs.Diff(HistoryWorld.Newest));
        await world.LoadAsync();

        world.ViewModel.SelectedProgram = world.ViewModel.Programs.Single(p => p.Program == HistoryProgram.Indexer);
        await world.ViewModel.LoadAsync();
        await world.ViewModel.DiffTask;

        Assert.Equal(["--config", HistoryWorld.IndexerConfig, "config", "history", "--limit", "200", "--json"],
            world.IndexerRunner.RunsOf("--config", HistoryWorld.IndexerConfig, "config", "history").Last().Arguments);
        Assert.Equal(["config write servers"], world.ViewModel.Entries.Select(e => e.Summary));
        Assert.Equal(string.Empty, world.ViewModel.Entries[0].VariablesText);
        Assert.Contains(world.IndexerRunner.Runs, r => r.Arguments.Contains("diff"));
    }

    [Fact]
    public async Task Without_the_indexer_program_only_hz_server_is_offered()
    {
        var world = new HistoryWorld(indexerProgram: null);
        await world.LoadAsync();

        Assert.False(world.ViewModel.HasProgramChoice);
        Assert.Equal(HistoryProgram.Server, Assert.Single(world.ViewModel.Programs).Program);
    }

    [Fact]
    public async Task An_empty_history_says_how_it_begins_and_a_snapshot_with_nothing_new_says_so()
    {
        var world = new HistoryWorld();
        world.ServerRunner.OnJson(["config", "history"], PageDocs.History(@"C:\46Hz\data\config-history"));
        world.ServerRunner.OnJson(["config", "snapshot"], """
            { "effectiveSettings": true, "dir": "C:\\46Hz\\data\\config-history", "recorded": false, "id": null, "changedFiles": [], "warning": null }
            """);
        await world.LoadAsync();

        Assert.Empty(world.ViewModel.Entries);
        Assert.Null(world.ViewModel.SelectedEntry);
        Assert.False(world.ViewModel.CanRestore);
        Assert.StartsWith("Nothing is recorded yet", world.ViewModel.EmptyText, StringComparison.Ordinal);

        await world.ViewModel.SnapshotCommand.ExecuteAsync(null);

        Assert.Equal(["config", "snapshot", "--env-file", HistoryWorld.EnvFile, "--json"],
            world.ServerRunner.RunsOf("config", "snapshot").Single().Arguments);
        var result = world.ViewModel.Notices[0];
        Assert.Equal(NoticeSeverity.Informational, result.Severity);
        Assert.StartsWith("Nothing new to record", result.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_history_that_cannot_be_read_is_an_error_and_disables_restore()
    {
        var world = new HistoryWorld();
        world.ServerRunner.On(["config", "history"], FakeProcessRunner.Error(1, "hz-server: the configuration history is damaged\n"));
        await world.LoadAsync();

        Assert.False(world.ViewModel.IsAvailable);
        Assert.False(world.ViewModel.CanSnapshot);
        var notice = Assert.Single(world.ViewModel.Notices);
        Assert.Equal(NoticeSeverity.Error, notice.Severity);
        Assert.Equal("the configuration history is damaged", notice.Message);
    }
}
