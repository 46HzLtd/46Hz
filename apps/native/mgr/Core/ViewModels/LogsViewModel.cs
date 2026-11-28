using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Logs;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.Trial;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>A program of the Logs page's combo box (a plain class: x:Bind casts to it two-way).</summary>
public sealed class LogSourceChoice
{
    public LogSourceChoice(LogSource value, string label)
    {
        Value = value;
        Label = label;
    }

    public LogSource Value { get; }

    public string Label { get; }

    public override string ToString() => Label;
}

/// <summary>A level filter of the Logs page's combo box.</summary>
public sealed class LogFilterChoice
{
    public LogFilterChoice(LogFilter value, string label)
    {
        Value = value;
        Label = label;
    }

    public LogFilter Value { get; }

    public string Label { get; }

    public override string ToString() => Label;
}

/// <summary>Which log the Logs page shows.</summary>
public enum LogSource
{
    Server,
    Indexer,
    Trial,
}

/// <summary>Which lines the Logs page shows.</summary>
public enum LogFilter
{
    All,

    /// <summary>Info, warnings and errors (no debug or trace lines).</summary>
    Info,

    Warnings,
    Errors,
}

/// <summary>One shown line.</summary>
public sealed class LogLineItem
{
    public LogLineItem(LogLine line)
    {
        Line = line ?? throw new ArgumentNullException(nameof(line));
    }

    public LogLine Line { get; }

    public LogLevel Level => Line.Level;

    /// <summary>Local time with milliseconds; empty for a continuation line.</summary>
    public string TimeText => Line.Timestamp is { } at ? at.ToLocalTime().ToString("HH:mm:ss.fff", CultureInfo.InvariantCulture) : string.Empty;

    public string LevelText => Line.IsContinuation ? string.Empty : Line.Level switch
    {
        LogLevel.Error => "ERROR",
        LogLevel.Warn => "WARN",
        LogLevel.Info => "INFO",
        LogLevel.Debug => "DEBUG",
        LogLevel.Trace => "TRACE",
        _ => string.Empty,
    };

    public string Message => Line.Message;

    public string Target => Line.Target ?? string.Empty;

    /// <summary>The whole line for a screen reader and the tooltip.</summary>
    public string AccessibleText => string.Join(' ', new[] { TimeText, LevelText, Target, Message }.Where(s => s.Length > 0));
}

/// <summary>
/// The Logs page: the end of today's log of hz-server or hz-indexer (the files <c>manage status</c> names) or the trial
/// run's output, filtered by level and text, followed while the page is shown, and the log folder opened in Explorer.
/// The programs never write a secret to their logs; the page shows the lines as written.
/// </summary>
public sealed partial class LogsViewModel : ObservableObject, IDisposable
{
    public static readonly TimeSpan FollowInterval = TimeSpan.FromSeconds(3);

    private readonly HzServerCli _server;
    private readonly HzIndexerCli _indexer;
    private readonly InstallationState _state;
    private readonly TrialRunService _trial;
    private readonly IPreferencesStore _preferences;
    private readonly IMgrText _text;
    private readonly IShellLauncher _shell;
    private readonly IUiDispatcher _ui;
    private readonly TimeProvider _time;

    private IReadOnlyList<LogLine> _all = [];
    private string? _folder;
    private long _lastLength = -1;
    private DateTime _lastWrite;
    private string? _lastFile;
    private bool _lastOlder;
    private ITimer? _timer;
    private bool _visible;
    private bool _loading;
    private int _trialUpdatePending;
    private bool _reloadPending;
    private readonly bool _ready;

    public LogsViewModel(HzServerCli server, HzIndexerCli indexer, InstallationState state, TrialRunService trial,
        IPreferencesStore preferences, IMgrText text, IShellLauncher shell, IUiDispatcher ui, TimeProvider? time = null)
    {
        _server = server ?? throw new ArgumentNullException(nameof(server));
        _indexer = indexer ?? throw new ArgumentNullException(nameof(indexer));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _trial = trial ?? throw new ArgumentNullException(nameof(trial));
        _preferences = preferences ?? throw new ArgumentNullException(nameof(preferences));
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        _ui = ui ?? throw new ArgumentNullException(nameof(ui));
        _time = time ?? TimeProvider.System;

        Sources =
        [
            new(LogSource.Server, _text.Get(TextKeys.LogSourceServer)),
            new(LogSource.Indexer, _text.Get(TextKeys.LogSourceIndexer)),
            new(LogSource.Trial, _text.Get(TextKeys.LogSourceTrial)),
        ];
        Filters =
        [
            new(LogFilter.All, _text.Get(TextKeys.LogFilterAll)),
            new(LogFilter.Info, _text.Get(TextKeys.LogFilterInfo)),
            new(LogFilter.Warnings, _text.Get(TextKeys.LogFilterWarnings)),
            new(LogFilter.Errors, _text.Get(TextKeys.LogFilterErrors)),
        ];
        SelectedSource = Sources.FirstOrDefault(s => SourceKey(s.Value) == _preferences.Current.LogSource) ?? Sources[0];
        SelectedFilter = Filters.FirstOrDefault(f => FilterKey(f.Value) == _preferences.Current.LogFilter) ?? Filters[1];
        _trial.OutputChanged += OnTrialOutput;
        _ready = true;
    }

    public IReadOnlyList<LogSourceChoice> Sources { get; }

    public IReadOnlyList<LogFilterChoice> Filters { get; }

    /// <summary>The lines that pass the filter, oldest first (replaced as a whole: one list change per read).</summary>
    [ObservableProperty]
    public partial IReadOnlyList<LogLineItem> Lines { get; private set; } = [];

    [ObservableProperty]
    public partial LogSourceChoice? SelectedSource { get; set; }

    [ObservableProperty]
    public partial LogFilterChoice? SelectedFilter { get; set; }

    [ObservableProperty]
    public partial string SearchText { get; set; } = string.Empty;

    /// <summary>Re-read the file (or the trial output) while the page is shown.</summary>
    [ObservableProperty]
    public partial bool IsFollowing { get; set; } = true;

    [ObservableProperty]
    public partial bool IsBusy { get; private set; }

    /// <summary>The file shown (or the trial run), and how much of it.</summary>
    [ObservableProperty]
    public partial string SourceText { get; private set; } = string.Empty;

    /// <summary>Why nothing is shown, or how many lines the filter hides.</summary>
    [ObservableProperty]
    public partial string StatusText { get; private set; } = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanOpenFolder))]
    public partial string? FolderPath { get; private set; }

    public bool CanOpenFolder => FolderPath is not null;

    /// <summary>The selected program (a combo box may clear its selection for a moment).</summary>
    public LogSource CurrentSource => (SelectedSource ?? Sources[0]).Value;

    public LogFilter CurrentFilter => (SelectedFilter ?? Filters[1]).Value;

    partial void OnSelectedSourceChanged(LogSourceChoice? value)
    {
        if (!_ready || value is null)
        {
            return;
        }
        _preferences.Current.LogSource = SourceKey(value.Value);
        _preferences.Save();
        _lastLength = -1;
        if (_visible)
        {
            _ = LoadAsync(refreshStatus: false);
        }
    }

    partial void OnSelectedFilterChanged(LogFilterChoice? value)
    {
        if (!_ready || value is null)
        {
            return;
        }
        _preferences.Current.LogFilter = FilterKey(value.Value);
        _preferences.Save();
        ApplyFilter();
    }

    partial void OnSearchTextChanged(string value)
    {
        if (_ready)
        {
            ApplyFilter();
        }
    }

    public async Task OnAppearingAsync()
    {
        _visible = true;
        _timer ??= _time.CreateTimer(_ => _ui.Post(() => _ = FollowAsync()), null, FollowInterval, FollowInterval);
        _lastLength = -1;
        await LoadAsync(refreshStatus: false);
    }

    public void OnDisappearing()
    {
        _visible = false;
        _timer?.Dispose();
        _timer = null;
    }

    /// <summary>Shows <paramref name="source"/> (the Overview's "View output" opens the trial run's output).</summary>
    public void Select(LogSource source) => SelectedSource = Sources.First(s => s.Value == source);

    /// <summary>Asks the program again where its log is, then reads it.</summary>
    [RelayCommand]
    private Task RefreshAsync()
    {
        _lastLength = -1;
        return LoadAsync(refreshStatus: true);
    }

    [RelayCommand]
    private void OpenFolder()
    {
        if (FolderPath is { } folder)
        {
            _shell.OpenFolder(folder);
        }
    }

    private async Task FollowAsync()
    {
        if (_visible && IsFollowing && !_loading && CurrentSource != LogSource.Trial)
        {
            await LoadAsync(refreshStatus: false);
        }
    }

    /// <summary>Reads the selected source (a file only when it changed since the last read).</summary>
    public async Task LoadAsync(bool refreshStatus)
    {
        if (_loading)
        {
            _reloadPending = true;
            return;
        }
        _loading = true;
        IsBusy = true;
        try
        {
            switch (CurrentSource)
            {
                case LogSource.Trial:
                    LoadTrial();
                    break;
                case LogSource.Indexer:
                    await LoadFileAsync(await IndexerLogAsync(refreshStatus), ToolLocator.IndexerProgram);
                    break;
                default:
                    await LoadFileAsync(await ServerLogAsync(refreshStatus), ToolLocator.ServerProgram);
                    break;
            }
        }
        finally
        {
            IsBusy = false;
            _loading = false;
        }
        if (_reloadPending)
        {
            // The program was switched while a read was running.
            _reloadPending = false;
            _lastLength = -1;
            await LoadAsync(refreshStatus: false);
        }
    }

    private async Task<(string? TodayLog, string? LogDir, string? Problem)> ServerLogAsync(bool refresh)
    {
        var status = _state.Server;
        if (status is null || refresh)
        {
            if (!_server.IsAvailable)
            {
                return (null, null, _text.Format(TextKeys.ServerMissingMessage, ToolLocator.ExecutableName(ToolLocator.ServerProgram)));
            }
            var result = await _server.ManageStatusAsync(_state.ServerServiceName, _state.ChosenEnvFile);
            if (result.Value is null)
            {
                return (null, null, result.Message ?? _text.Get(TextKeys.FailureTimedOut));
            }
            status = result.Value;
            _state.Update(status, _state.Indexer, _time.GetUtcNow());
        }
        return status.LogDir is null
            ? (null, null, _text.Get(TextKeys.LogsStdoutServer))
            : (status.TodayLog, status.LogDir, null);
    }

    private async Task<(string? TodayLog, string? LogDir, string? Problem)> IndexerLogAsync(bool refresh)
    {
        var status = _state.Indexer;
        if (status is null || refresh)
        {
            if (!_indexer.IsAvailable)
            {
                return (null, null, _text.Get(TextKeys.IndexerNotIncluded));
            }
            var result = await _indexer.ManageStatusAsync(_state.ChosenIndexerConfig, _state.IndexerServiceName);
            if (result.Value is null)
            {
                return (null, null, result.Message ?? _text.Get(TextKeys.FailureTimedOut));
            }
            status = result.Value;
            _state.Update(_state.Server, status, _time.GetUtcNow());
        }
        return status.LogDir is null
            ? (null, null, _text.Get(TextKeys.LogsStdoutIndexer))
            : (status.TodayLog, status.LogDir, null);
    }

    private async Task LoadFileAsync((string? TodayLog, string? LogDir, string? Problem) location, string prefix)
    {
        if (location.Problem is { } problem)
        {
            Show([], string.Empty, problem, null);
            return;
        }
        _folder = location.LogDir;
        // The cached status may predate midnight UTC (only the Overview refreshes it): today's file then has today's
        // date, so following moves on to it once the program writes it instead of watching yesterday's file.
        var current = LogTail.CurrentFile(location.TodayLog, prefix, DateOnly.FromDateTime(_time.GetUtcNow().UtcDateTime));
        var file = LogTail.ChooseFile(current, location.LogDir, prefix);
        if (file is null)
        {
            Show([], string.Empty, _text.Format(TextKeys.LogsNoFile, location.LogDir ?? "-"), _folder);
            return;
        }
        try
        {
            var isOlder = file != current;
            var info = new FileInfo(file);
            if (info.Exists && file == _lastFile && isOlder == _lastOlder && info.Length == _lastLength && info.LastWriteTimeUtc == _lastWrite)
            {
                return;
            }
            var tail = await LogTail.ReadAsync(file);
            _lastFile = file;
            _lastOlder = isOlder;
            _lastLength = tail.Length;
            _lastWrite = tail.LastWriteUtc;
            var older = isOlder ? _text.Get(TextKeys.LogsOlderFile) : string.Empty;
            var source = tail.Truncated
                ? _text.Format(TextKeys.LogsFileTail, file, DisplayText.Number(tail.Lines.Count))
                : _text.Format(TextKeys.LogsFileWhole, file);
            Show(tail.Lines, (source + " " + older).Trim(), null, _folder);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Show([], file, _text.Format(TextKeys.LogsReadFailed, ex.Message), _folder);
        }
    }

    private void LoadTrial()
    {
        _folder = null;
        var lines = _trial.Snapshot();
        var source = _trial.State switch
        {
            TrialState.Idle => _text.Get(TextKeys.LogsTrialIdle),
            TrialState.Exited => _text.Format(TextKeys.TrialEnded, _trial.ExitCode?.ToString(CultureInfo.InvariantCulture) ?? "-"),
            TrialState.Stopping => _text.Get(TextKeys.TrialStopping),
            _ => _text.Format(TextKeys.TrialRunning, _trial.ProcessId ?? 0),
        };
        Show(lines, source, lines.Count == 0 && _trial.State == TrialState.Idle ? _text.Get(TextKeys.LogsTrialEmpty) : null, null);
    }

    private void Show(IReadOnlyList<LogLine> lines, string source, string? problem, string? folder)
    {
        _all = lines;
        SourceText = source;
        FolderPath = folder;
        ApplyFilter(problem);
    }

    /// <summary>Rebuilds <see cref="Lines"/> from the read lines, the level filter and the text.</summary>
    private void ApplyFilter(string? problem = null)
    {
        var minimum = CurrentFilter switch
        {
            LogFilter.Errors => LogLevel.Error,
            LogFilter.Warnings => LogLevel.Warn,
            LogFilter.Info => LogLevel.Info,
            _ => LogLevel.None,
        };
        var search = SearchText?.Trim();
        var shown = _all.Where(line => Passes(line, minimum, search)).Select(line => new LogLineItem(line)).ToList();
        Lines = shown;
        if (problem is not null)
        {
            StatusText = problem;
        }
        else if (_all.Count == 0)
        {
            StatusText = CurrentSource == LogSource.Trial ? _text.Get(TextKeys.LogsTrialEmpty) : _text.Get(TextKeys.LogsEmpty);
        }
        else if (shown.Count < _all.Count)
        {
            StatusText = _text.Format(TextKeys.LogsFiltered, DisplayText.Number(shown.Count), DisplayText.Number(_all.Count));
        }
        else
        {
            StatusText = string.Empty;
        }
    }

    /// <summary>A line passes when its level is at least <paramref name="minimum"/> and it contains the text.</summary>
    public static bool Passes(LogLine line, LogLevel minimum, string? search)
    {
        ArgumentNullException.ThrowIfNull(line);
        // A line with no level of its own (a start-up message before the first entry) is shown with "all" only.
        if (minimum != LogLevel.None && line.Level < minimum)
        {
            return false;
        }
        return string.IsNullOrEmpty(search) || line.Raw.Contains(search, StringComparison.OrdinalIgnoreCase);
    }

    private void OnTrialOutput(object? sender, EventArgs e)
    {
        // Coalesced: a busy server writes many lines a second.
        if (Interlocked.Exchange(ref _trialUpdatePending, 1) == 1)
        {
            return;
        }
        _ui.Post(() =>
        {
            Interlocked.Exchange(ref _trialUpdatePending, 0);
            if (_visible && CurrentSource == LogSource.Trial && IsFollowing)
            {
                LoadTrial();
            }
        });
    }

    private static string SourceKey(LogSource source) => source switch
    {
        LogSource.Indexer => "indexer",
        LogSource.Trial => "trial",
        _ => "server",
    };

    private static string FilterKey(LogFilter filter) => filter switch
    {
        LogFilter.All => "all",
        LogFilter.Warnings => "warn",
        LogFilter.Errors => "error",
        _ => "info",
    };

    public void Dispose()
    {
        _trial.OutputChanged -= OnTrialOutput;
        _timer?.Dispose();
        _timer = null;
    }
}
