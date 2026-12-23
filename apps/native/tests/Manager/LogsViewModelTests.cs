using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Logs;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.Trial;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

public sealed class LogsViewModelTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("hz46-mgr-logsvm-").FullName;
    private readonly FakeProcessRunner _serverRunner = new();
    private readonly FakeProcessRunner _indexerRunner = new();
    private readonly MemoryPreferences _preferences = new();
    private readonly FakeShell _shell = new();
    private readonly ManualTimeProvider _time = new();
    private readonly FakeTrialFactory _trialFactory = new();
    private readonly TrialRunService _trial;
    private readonly LogsViewModel _vm;

    public LogsViewModelTests()
    {
        _trial = new TrialRunService(_trialFactory);
        _vm = Create(_time);
    }

    private LogsViewModel Create(TimeProvider time)
    {
        var server = new HzServerCli(_serverRunner, () => Docs.Server);
        var indexer = new HzIndexerCli(_indexerRunner, () => Docs.Indexer);
        var state = new InstallationState(_preferences, new MgrStartupOptions());
        return new LogsViewModel(server, indexer, state, _trial, _preferences, new ReswText(), _shell, new ImmediateUi(), time);
    }

    /// <summary>Lets the follow timer tick until its read shows. One tick is not enough: the page skips a tick while a
    /// read is still ending, and the text a test waits for is set just before the read ends.</summary>
    private static async Task Follow(ManualTimeProvider time, Func<bool> shown)
    {
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(10);
        do
        {
            Assert.True(DateTime.UtcNow < deadline, "the follow timer's read did not happen");
            time.Advance(LogsViewModel.FollowInterval);
            await Task.Delay(10);
        }
        while (!shown());
    }

    public void Dispose()
    {
        _vm.Dispose();
        _trial.Dispose();
        Directory.Delete(_dir, recursive: true);
    }

    private string TodayLog => Path.Combine(_dir, "hz-server.2026-11-16.log");

    private void ServerLogsHere(string? logDir = null, string? todayLog = null) =>
        _serverRunner.OnJson(["manage", "status"], Docs.ManageStatus(logDir: logDir ?? _dir, todayLog: todayLog ?? TodayLog));

    private const string Sample = """
        2026-11-16T03:00:00Z  INFO hz_server::serve: listening addr=127.0.0.1:8787
        2026-11-16T03:00:01Z DEBUG hz_server::api: request path=/api/v1/health
        2026-11-16T03:00:02Z  WARN hz_server::api: slow request ms=812
        2026-11-16T03:00:03Z ERROR hz_server::origin: seal failed
           caused by: key expired

        """;

    [Fact]
    public async Task Shows_todays_log_with_info_and_above_by_default()
    {
        File.WriteAllText(TodayLog, Sample);
        ServerLogsHere();
        await _vm.OnAppearingAsync();

        Assert.Equal(LogFilter.Info, _vm.CurrentFilter);
        Assert.Equal(LogSource.Server, _vm.CurrentSource);
        Assert.Equal(4, _vm.Lines.Count);
        Assert.DoesNotContain(_vm.Lines, l => l.Level == LogLevel.Debug);
        Assert.Equal("caused by: key expired", _vm.Lines[^1].Message.Trim());
        Assert.Equal(string.Empty, _vm.Lines[^1].LevelText);
        Assert.Equal("ERROR", _vm.Lines[^2].LevelText);
        Assert.Equal(TodayLog, _vm.SourceText);
        Assert.Equal(_dir, _vm.FolderPath);
        Assert.Equal("Showing 4 of 5 lines.", _vm.StatusText);
        Assert.Equal(1, _time.ActiveTimers);

        _vm.OnDisappearing();
        Assert.Equal(0, _time.ActiveTimers);
    }

    [Fact]
    public async Task Level_and_text_filters_narrow_the_lines_and_are_remembered()
    {
        File.WriteAllText(TodayLog, Sample);
        ServerLogsHere();
        await _vm.OnAppearingAsync();

        _vm.SelectedFilter = _vm.Filters.Single(f => f.Value == LogFilter.Errors);
        Assert.Equal(2, _vm.Lines.Count);
        Assert.Equal("error", _preferences.Current.LogFilter);

        _vm.SelectedFilter = _vm.Filters.Single(f => f.Value == LogFilter.All);
        Assert.Equal(5, _vm.Lines.Count);
        Assert.Equal(string.Empty, _vm.StatusText);

        _vm.SearchText = "SLOW";
        Assert.Equal("slow request ms=812", Assert.Single(_vm.Lines).Message);
    }

    [Fact]
    public async Task Following_reads_new_lines_only_when_the_file_changed()
    {
        File.WriteAllText(TodayLog, Sample);
        ServerLogsHere();
        await _vm.OnAppearingAsync();
        var before = _vm.Lines;

        await _vm.LoadAsync(refreshStatus: false);
        Assert.Same(before, _vm.Lines);

        File.AppendAllText(TodayLog, "2026-11-16T03:00:09Z  INFO hz_server::serve: shutting down\n");
        await _vm.LoadAsync(refreshStatus: false);
        Assert.Equal("shutting down", _vm.Lines[^1].Message);
        // The program was asked where its log is once.
        Assert.Single(_serverRunner.RunsOf("manage", "status"));
    }

    [Fact]
    public async Task Following_moves_to_the_next_days_file_after_midnight_utc()
    {
        // The status was read before midnight UTC (the Overview is not shown, so nothing refreshes it).
        var time = new ManualTimeProvider(new DateTimeOffset(2026, 11, 16, 23, 59, 58, TimeSpan.Zero));
        using var vm = Create(time);
        File.WriteAllText(TodayLog, "2026-11-16T23:59:57Z  INFO a: last of the day\n");
        ServerLogsHere();
        await vm.OnAppearingAsync();
        Assert.Equal("last of the day", Assert.Single(vm.Lines).Message);
        Assert.Equal(TodayLog, vm.SourceText);

        // Past midnight, before hz-server writes the new day's file: yesterday's is the newest, and says so.
        await Follow(time, () => vm.SourceText.Contains("newest", StringComparison.Ordinal));
        Assert.StartsWith(TodayLog, vm.SourceText, StringComparison.Ordinal);

        // hz-server opened the new day's file: the next tick reads it, and nothing asked the program again.
        var next = Path.Combine(_dir, "hz-server.2026-11-17.log");
        File.WriteAllText(next, "2026-11-17T00:00:02Z  INFO a: first of the day\n");
        await Follow(time, () => vm.Lines is [{ Message: "first of the day" }]);
        Assert.Equal(next, vm.SourceText);
        File.AppendAllText(next, "2026-11-17T00:00:05Z  INFO a: second of the day\n");
        await Follow(time, () => vm.Lines.Count == 2);
        Assert.Equal("second of the day", vm.Lines[^1].Message);
        Assert.Single(_serverRunner.RunsOf("manage", "status"));
    }

    [Fact]
    public async Task Without_todays_file_the_newest_one_is_shown()
    {
        var older = Path.Combine(_dir, "hz-server.2026-11-15.log");
        File.WriteAllText(older, "2026-11-15T23:59:00Z  INFO a: yesterday\n");
        ServerLogsHere();
        await _vm.OnAppearingAsync();
        Assert.Equal("yesterday", Assert.Single(_vm.Lines).Message);
        Assert.StartsWith(older, _vm.SourceText, StringComparison.Ordinal);
        Assert.Contains("newest", _vm.SourceText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_server_without_log_files_says_so()
    {
        _serverRunner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, logDir: null, todayLog: null));
        await _vm.OnAppearingAsync();
        Assert.Empty(_vm.Lines);
        Assert.Null(_vm.FolderPath);
        Assert.False(_vm.CanOpenFolder);
        Assert.StartsWith("hz-server writes its log to standard output", _vm.StatusText, StringComparison.Ordinal);
    }

    [Fact]
    public async Task An_empty_folder_and_the_open_folder_button()
    {
        ServerLogsHere();
        await _vm.OnAppearingAsync();
        Assert.Equal($"There is no log file in {_dir} yet.", _vm.StatusText);
        _vm.OpenFolderCommand.Execute(null);
        Assert.Equal([_dir], _shell.Folders);
    }

    [Fact]
    public async Task The_indexer_log_comes_from_its_own_status()
    {
        var indexerLog = Path.Combine(_dir, "hz-indexer.2026-11-16.log");
        File.WriteAllText(indexerLog, "2026-11-16T03:00:00Z  INFO hz_indexer::probe: probed 3 servers\n");
        _indexerRunner.OnJson(["manage", "status"], Docs.IndexerStatus(installed: true, state: "running")
            .Replace("\"logDir\": null", "\"logDir\": \"" + _dir.Replace("\\", "\\\\", StringComparison.Ordinal) + "\"", StringComparison.Ordinal)
            .Replace("\"todayLog\": null", "\"todayLog\": \"" + indexerLog.Replace("\\", "\\\\", StringComparison.Ordinal) + "\"", StringComparison.Ordinal));
        _vm.Select(LogSource.Indexer);
        await _vm.OnAppearingAsync();
        Assert.Equal("probed 3 servers", Assert.Single(_vm.Lines).Message);
        Assert.Equal("indexer", _preferences.Current.LogSource);
        Assert.Empty(_serverRunner.Runs);
    }

    [Fact]
    public async Task The_trial_runs_output_is_shown_live()
    {
        var env = Path.Combine(_dir, "hz-server.env");
        File.WriteAllText(env, "HZ_ENV=development\n");
        _vm.Select(LogSource.Trial);
        await _vm.OnAppearingAsync();
        Assert.Equal("No trial run yet. Start one on the Overview page.", _vm.StatusText);

        _trial.Start(Docs.Server, env, null);
        var process = _trialFactory.Started[0];
        process.Emit("2026-11-16T03:00:00Z  INFO hz_server::serve: listening addr=127.0.0.1:8787");
        process.Emit("2026-11-16T03:00:01Z ERROR hz_server::serve: hz-server failed");
        Assert.Equal(2, _vm.Lines.Count);
        Assert.Equal("Running (process 4242)", _vm.SourceText);
        Assert.Null(_vm.FolderPath);
        Assert.Empty(_serverRunner.Runs);
    }

    [Theory]
    [InlineData(LogLevel.Error, LogLevel.Warn, null, true)]
    [InlineData(LogLevel.Info, LogLevel.Warn, null, false)]
    [InlineData(LogLevel.None, LogLevel.Info, null, false)]
    [InlineData(LogLevel.None, LogLevel.None, null, true)]
    [InlineData(LogLevel.Warn, LogLevel.None, "needle", false)]
    [InlineData(LogLevel.Warn, LogLevel.None, "NEEDLE", true)]
    public void A_line_passes_by_level_and_text(LogLevel level, LogLevel minimum, string? search, bool expected)
    {
        var line = new LogLine(null, level, null, "message", level == LogLevel.Warn && search == "NEEDLE" ? "with a needle" : "message");
        Assert.Equal(expected, LogsViewModel.Passes(line, minimum, search));
    }
}
