using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Machine;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.Trial;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>
/// The Overview: the hz-server service (state, start / stop / restart with confirmation), whether it answers on this
/// machine, its version and uptime, the environment file, a summary of hz-indexer, the trial run, and the problems as
/// notices: failed production checks (<c>config check</c>), seal failures and submissions without an address
/// (<c>origin stats</c>), a key that expires soon, a clock that is not synchronised (<c>w32tm</c>), a low disk, and no
/// admin who can sign in with a passkey or enroll one (<c>staff list</c>).
/// </summary>
/// <remarks>
/// A light refresh (both <c>manage status</c> documents) runs every <see cref="AutoRefreshInterval"/> while the page is
/// shown; the deeper checks run when the page first appears, on Refresh and after every service action. Every rule is
/// hz-server's: this class only reads the documents. It never shows a secret and has no way to open a seal.
/// </remarks>
public sealed partial class OverviewViewModel : ObservableObject, IDisposable
{
    public static readonly TimeSpan AutoRefreshInterval = TimeSpan.FromSeconds(15);

    /// <summary>The longest list of configuration findings shown one by one.</summary>
    public const int MaxFindingNotices = 4;

    private readonly HzServerCli _server;
    private readonly HzIndexerCli _indexer;
    private readonly InstallationState _state;
    private readonly IClockSyncChecker _clock;
    private readonly IDiskSpaceProbe _disk;
    private readonly TrialRunService _trial;
    private readonly IMgrText _text;
    private readonly IMgrDialogs _dialogs;
    private readonly IShellLauncher _shell;
    private readonly IMgrNavigator _navigator;
    private readonly IUiDispatcher _ui;
    private readonly TimeProvider _time;

    private List<Notice> _statusNotices = [];
    private List<Notice> _deepNotices = [];
    private Notice? _actionNotice;
    private ITimer? _timer;
    private bool _refreshing;
    private bool _deepChecked;
    private bool _visible;
    private ShowReport? _lastShown;
    private string? _lastShownEnvFile;

    public OverviewViewModel(HzServerCli server, HzIndexerCli indexer, InstallationState state, IClockSyncChecker clock,
        IDiskSpaceProbe disk, TrialRunService trial, IMgrText text, IMgrDialogs dialogs, IShellLauncher shell,
        IMgrNavigator navigator, IUiDispatcher ui, TimeProvider? time = null)
    {
        _server = server ?? throw new ArgumentNullException(nameof(server));
        _indexer = indexer ?? throw new ArgumentNullException(nameof(indexer));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _clock = clock ?? throw new ArgumentNullException(nameof(clock));
        _disk = disk ?? throw new ArgumentNullException(nameof(disk));
        _trial = trial ?? throw new ArgumentNullException(nameof(trial));
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _ui = ui ?? throw new ArgumentNullException(nameof(ui));
        _time = time ?? TimeProvider.System;
        _trial.StateChanged += OnTrialStateChanged;
        EnvFileInput = _state.ChosenEnvFile ?? string.Empty;
        UpdateTrial();
    }

    /// <summary>The notices, most serious first (the result of the last action on top).</summary>
    public ObservableCollection<Notice> Notices { get; } = [];

    // ───────────────────────────── observable state ─────────────────────────────

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle), nameof(CanStart), nameof(CanStop), nameof(CanRestart), nameof(CanStartTrial), nameof(CanStopTrial))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    /// <summary>What the manager is doing right now ("Starting the service…"), shown next to the progress ring.</summary>
    [ObservableProperty]
    public partial string BusyText { get; private set; } = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanStart), nameof(CanStop), nameof(CanRestart), nameof(CanStartTrial), nameof(IsServiceInstalled))]
    public partial ServiceDisplayState ServerState { get; private set; } = ServiceDisplayState.Unknown;

    public bool IsServiceInstalled => ServerState is not (ServiceDisplayState.NotInstalled or ServiceDisplayState.Unsupported or ServiceDisplayState.Unknown);

    [ObservableProperty]
    public partial string ServerStateText { get; private set; } = string.Empty;

    /// <summary>Process, account and start type of the installed service.</summary>
    [ObservableProperty]
    public partial string ServerDetailsText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string HealthText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool HealthOk { get; private set; }

    /// <summary>"hz-server 1.0.0" next to the manager, and the running server's version when it differs.</summary>
    [ObservableProperty]
    public partial string VersionText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string UptimeText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string DatabaseText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string EnvFileText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string EnvironmentText { get; private set; } = string.Empty;

    /// <summary>The environment file box (two-way); applied with <see cref="UseEnvFileCommand"/>.</summary>
    [ObservableProperty]
    public partial string EnvFileInput { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string LastUpdatedText { get; private set; } = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanOpenConsole))]
    public partial string? ConsoleUrl { get; private set; }

    public bool CanOpenConsole => ConsoleUrl is not null;

    [ObservableProperty]
    public partial bool IndexerAvailable { get; private set; }

    [ObservableProperty]
    public partial string IndexerStateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string IndexerHealthText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string IndexerVersionText { get; private set; } = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanStart), nameof(CanStartTrial), nameof(CanStopTrial))]
    public partial bool IsTrialRunning { get; private set; }

    [ObservableProperty]
    public partial string TrialStateText { get; private set; } = string.Empty;

    public bool CanStart => !IsBusy && !IsTrialRunning && ServiceStates.CanStart(ServerState);

    public bool CanStop => !IsBusy && ServiceStates.CanStop(ServerState);

    public bool CanRestart => !IsBusy && ServiceStates.CanRestart(ServerState);

    /// <summary>The service holds no port (stopped or not installed) and no trial runs.</summary>
    public bool CanStartTrial => !IsBusy && !IsTrialRunning && _server.IsAvailable && !ServiceStates.IsActive(ServerState)
        && ServerState != ServiceDisplayState.Unknown;

    public bool CanStopTrial => !IsBusy && IsTrialRunning;

    // ───────────────────────────── page life cycle ─────────────────────────────

    /// <summary>The page appeared: the full check the first time, then a light refresh; the timer starts.</summary>
    public async Task OnAppearingAsync()
    {
        _visible = true;
        _timer ??= _time.CreateTimer(_ => _ui.Post(() => _ = TickAsync()), null, AutoRefreshInterval, AutoRefreshInterval);
        await RefreshCoreAsync(deep: !_deepChecked);
    }

    public void OnDisappearing()
    {
        _visible = false;
        _timer?.Dispose();
        _timer = null;
    }

    private async Task TickAsync()
    {
        if (_visible && !_refreshing && !IsBusy)
        {
            await RefreshCoreAsync(deep: false);
        }
    }

    // ───────────────────────────── commands ─────────────────────────────

    [RelayCommand]
    private Task RefreshAsync()
    {
        _actionNotice = null;
        return RefreshCoreAsync(deep: true);
    }

    [RelayCommand]
    private Task StartServiceAsync() => ControlAsync(ServiceAction.Start);

    [RelayCommand]
    private Task StopServiceAsync() => ControlAsync(ServiceAction.Stop);

    [RelayCommand]
    private Task RestartServiceAsync() => ControlAsync(ServiceAction.Restart);

    [RelayCommand]
    private void OpenConsole()
    {
        if (ConsoleUrl is { } url)
        {
            _shell.OpenConsoleUrl(url);
        }
    }

    [RelayCommand]
    private void OpenLogs() => _navigator.Navigate(MgrPages.Logs);

    /// <summary>The Indexer page controls hz-indexer and edits its files.</summary>
    [RelayCommand]
    private void OpenIndexer() => _navigator.Navigate(MgrPages.Indexer);

    /// <summary>Uses the path in the box as the environment file (a blank box goes back to the service's).</summary>
    [RelayCommand]
    private Task UseEnvFileAsync()
    {
        var path = EnvFileInput?.Trim();
        if (!string.IsNullOrEmpty(path))
        {
            try
            {
                path = Path.GetFullPath(path);
            }
            catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
            {
                SetAction(new Notice(NoticeIds.Action, NoticeSeverity.Error, _text.Get(TextKeys.EnvFileInvalidTitle), ex.Message));
                return Task.CompletedTask;
            }
        }
        _state.ChooseEnvFile(path);
        EnvFileInput = path ?? string.Empty;
        _actionNotice = null;
        return RefreshCoreAsync(deep: true);
    }

    [RelayCommand]
    private Task UseServiceEnvFileAsync()
    {
        _state.ChooseEnvFile(null);
        EnvFileInput = string.Empty;
        _actionNotice = null;
        return RefreshCoreAsync(deep: true);
    }

    [RelayCommand]
    private async Task StartTrialAsync()
    {
        var program = _server.ProgramPath;
        var envFile = _state.EnvFile;
        if (program is null)
        {
            return;
        }
        if (envFile is null)
        {
            await _dialogs.AlertAsync(_text.Get(TextKeys.TrialTitle), _text.Get(TextKeys.TrialNeedsEnvFile), _text.Get(TextKeys.DialogClose));
            return;
        }
        // Fresh state: the service or another program must not hold the address.
        var status = await _server.ManageStatusAsync(_state.ServerServiceName, _state.ChosenEnvFile);
        if (status.Value is { } current)
        {
            var currentEnvFile = _state.ChosenEnvFile ?? current.EnvFile;
            var shown = string.Equals(currentEnvFile, _lastShownEnvFile, StringComparison.OrdinalIgnoreCase)
                ? _lastShown
                : null;
            ApplyServerStatus(current, shown);
            if (ServiceStates.IsActive(current.Service.DisplayState))
            {
                await _dialogs.AlertAsync(_text.Get(TextKeys.TrialTitle), _text.Get(TextKeys.TrialServiceRunning), _text.Get(TextKeys.DialogClose));
                return;
            }
            if (current.Health.Answered)
            {
                await _dialogs.AlertAsync(_text.Get(TextKeys.TrialTitle), _text.Format(TextKeys.TrialAddressInUse, current.Health.Url),
                    _text.Get(TextKeys.DialogClose));
                return;
            }
        }
        if (!await _dialogs.ConfirmAsync(_text.Get(TextKeys.TrialConfirmTitle), _text.Format(TextKeys.TrialConfirmMessage, envFile),
            _text.Get(TextKeys.TrialConfirmAccept), _text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        if (_state.KnownVariables is null && (await _server.DescribeAsync()).Value is { } described)
        {
            _state.SetKnownVariables(described.Variables.Select(v => v.Name));
        }
        try
        {
            _trial.Start(program, envFile, _state.KnownVariables);
            SetAction(new Notice(NoticeIds.Action, NoticeSeverity.Success, _text.Get(TextKeys.TrialStartedTitle),
                _text.Format(TextKeys.TrialStartedMessage, _trial.ProcessId ?? 0)));
        }
        catch (Exception ex) when (ex is EnvFileException or IOException or UnauthorizedAccessException or InvalidOperationException
            or System.ComponentModel.Win32Exception)
        {
            SetAction(new Notice(NoticeIds.Action, NoticeSeverity.Error, _text.Get(TextKeys.TrialFailedTitle), ex.Message));
        }
        UpdateTrial();
    }

    [RelayCommand]
    private async Task StopTrialAsync()
    {
        BeginBusy(_text.Get(TextKeys.BusyStoppingTrial));
        try
        {
            await _trial.StopAsync();
        }
        finally
        {
            EndBusy();
        }
        UpdateTrial();
        await RefreshCoreAsync(deep: false);
    }

    // ───────────────────────────── service control ─────────────────────────────

    private async Task ControlAsync(ServiceAction action)
    {
        var (title, message, accept, busy, done, failed) = action switch
        {
            ServiceAction.Start => (TextKeys.StartConfirmTitle, TextKeys.StartConfirmMessage, TextKeys.StartConfirmAccept,
                TextKeys.BusyStarting, TextKeys.ServiceStarted, TextKeys.ServiceStartFailed),
            ServiceAction.Stop => (TextKeys.StopConfirmTitle, TextKeys.StopConfirmMessage, TextKeys.StopConfirmAccept,
                TextKeys.BusyStopping, TextKeys.ServiceStopped, TextKeys.ServiceStopFailed),
            _ => (TextKeys.RestartConfirmTitle, TextKeys.RestartConfirmMessage, TextKeys.RestartConfirmAccept,
                TextKeys.BusyRestarting, TextKeys.ServiceRestarted, TextKeys.ServiceRestartFailed),
        };
        var name = _state.ServerServiceName;
        if (!await _dialogs.ConfirmAsync(_text.Get(title), _text.Format(message, name), _text.Get(accept), _text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        BeginBusy(_text.Format(busy, name));
        try
        {
            var result = await _server.ServiceAsync(action, name, _state.ChosenEnvFile);
            if (result.Value is { } report && result.IsSuccess)
            {
                ApplyServiceReport(report.Service);
                var snapshot = report.Snapshot;
                if (snapshot?.Warning is { } warning)
                {
                    SetAction(new Notice(NoticeIds.Action, NoticeSeverity.Warning, _text.Format(done, name),
                        _text.Format(TextKeys.SnapshotWarning, warning)));
                }
                else
                {
                    SetAction(new Notice(NoticeIds.Action, NoticeSeverity.Success, _text.Format(done, name),
                        snapshot?.ShortId is { } id ? _text.Format(TextKeys.SnapshotRecorded, id) : string.Empty));
                }
            }
            else
            {
                SetAction(new Notice(NoticeIds.Action, NoticeSeverity.Error, _text.Format(failed, name), FailureText(result)));
            }
        }
        finally
        {
            EndBusy();
        }
        await RefreshCoreAsync(deep: true);
    }

    // ───────────────────────────── refresh ─────────────────────────────

    /// <summary>
    /// Reads both status documents; with <paramref name="deep"/> also the configuration check, origin counts, staff
    /// accounts, clock and disk (in parallel).
    /// </summary>
    public async Task RefreshCoreAsync(bool deep)
    {
        if (_refreshing)
        {
            return;
        }
        _refreshing = true;
        BeginBusy(_text.Get(TextKeys.BusyRefreshing));
        try
        {
            var statusNotices = new List<Notice>();
            ManageStatus? server = null;
            if (!_server.IsAvailable)
            {
                ServerState = ServiceDisplayState.Unknown;
                ServerStateText = _text.Get(TextKeys.StateUnknown);
                ConsoleUrl = null;
                _lastShown = null;
                _lastShownEnvFile = null;
                statusNotices.Add(new Notice(NoticeIds.ServerMissing, NoticeSeverity.Error, _text.Get(TextKeys.ServerMissingTitle),
                    _text.Format(TextKeys.ServerMissingMessage, ToolLocator.ExecutableName(ToolLocator.ServerProgram))));
            }
            else
            {
                var result = await _server.ManageStatusAsync(_state.ServerServiceName, _state.ChosenEnvFile);
                if (result.Value is { } status)
                {
                    server = status;
                    var envFile = _state.ChosenEnvFile ?? status.EnvFile;
                    ShowReport? shown = null;
                    if (status.Health.Answered && envFile is not null)
                    {
                        shown = (await _server.ShowAsync(envFile)).Value;
                    }
                    _lastShown = shown;
                    _lastShownEnvFile = envFile;
                    ApplyServerStatus(status, shown);
                    statusNotices.AddRange(StatusNotices(status));
                }
                else
                {
                    ServerState = ServiceDisplayState.Unknown;
                    ServerStateText = _text.Get(TextKeys.StateUnknown);
                    ConsoleUrl = null;
                    _lastShown = null;
                    _lastShownEnvFile = null;
                    statusNotices.Add(new Notice(NoticeIds.ServerStatusFailed, NoticeSeverity.Error,
                        _text.Get(TextKeys.ServerStatusFailedTitle), FailureText(result)));
                }
            }

            var indexer = await RefreshIndexerAsync(statusNotices);
            _state.Update(server, indexer, _time.GetUtcNow());
            _statusNotices = statusNotices;

            if (deep)
            {
                _deepNotices = await DeepChecksAsync(server);
                _deepChecked = true;
            }
            LastUpdatedText = _text.Format(TextKeys.LastUpdated, DisplayText.ClockTime(_time.GetLocalNow()));
            RebuildNotices();
        }
        finally
        {
            EndBusy();
            _refreshing = false;
        }
    }

    private void ApplyServerStatus(ManageStatus status, ShowReport? shown)
    {
        ApplyServiceReport(status.Service);
        var health = status.Health;
        HealthOk = health.Ok;
        HealthText = health.Answered
            ? _text.Format(health.Ok ? TextKeys.HealthOk : TextKeys.HealthDegradedShort, health.Url, health.LatencyMs ?? 0)
            : _text.Format(TextKeys.HealthNoAnswerShort, string.IsNullOrEmpty(health.Url) ? "-" : health.Url);
        VersionText = health.Version is { } running && running != status.Version
            ? _text.Format(TextKeys.VersionDiffers, status.Version, running)
            : _text.Format(TextKeys.VersionSame, status.Version);
        UptimeText = health.UptimeSeconds is { } up ? DisplayText.Duration(_text, up) : _text.Get(TextKeys.NotAvailable);
        DatabaseText = health.DbEngine is { } engine
            ? _text.Format(TextKeys.DatabaseValue, engine, health.SchemaVersion?.ToString(System.Globalization.CultureInfo.InvariantCulture) ?? "-")
            : _text.Get(TextKeys.NotAvailable);
        var envFile = _state.ChosenEnvFile ?? status.EnvFile;
        EnvFileText = envFile is null
            ? _text.Get(TextKeys.EnvFileNone)
            : _text.Format(_state.ChosenEnvFile is null ? TextKeys.EnvFileFromService : TextKeys.EnvFileChosen, envFile);
        EnvironmentText = status.Environment ?? _text.Get(TextKeys.EnvironmentInvalid);
        ConsoleUrl = ConsoleUrls.Resolve(shown, health, status.Environment);
    }

    private void ApplyServiceReport(ServiceStatusReport service)
    {
        ServerState = service.DisplayState;
        ServerStateText = DisplayText.ServiceState(_text, service.DisplayState);
        var details = new List<string>();
        if (service.ProcessId is { } pid and not 0)
        {
            details.Add(_text.Format(TextKeys.DetailProcess, pid));
        }
        if (!string.IsNullOrEmpty(service.Account))
        {
            details.Add(_text.Format(TextKeys.DetailAccount, service.Account));
        }
        if (!string.IsNullOrEmpty(service.StartType))
        {
            details.Add(_text.Format(TextKeys.DetailStartType, service.StartType));
        }
        if (service.DisplayState == ServiceDisplayState.Stopped && service.ServiceExitCode is { } code)
        {
            details.Add(_text.Format(TextKeys.DetailLastExit, code));
        }
        ServerDetailsText = string.Join(" · ", details);
    }

    private List<Notice> StatusNotices(ManageStatus status)
    {
        var notices = new List<Notice>();
        var service = status.Service;
        if (!service.Supported)
        {
            notices.Add(new Notice(NoticeIds.ServiceUnsupported, NoticeSeverity.Error, _text.Get(TextKeys.ServiceUnsupportedTitle),
                service.Error ?? string.Empty));
        }
        else if (service.Error is { } error)
        {
            notices.Add(new Notice(NoticeIds.ServiceQueryFailed, NoticeSeverity.Warning, _text.Get(TextKeys.ServiceQueryFailedTitle), error));
        }
        else if (!service.Installed)
        {
            // A server that answers without a service was started another way (a script, a prompt): say so, rather
            // than "not installed" alone, which reads as if nothing ran.
            notices.Add(status.Health.Answered
                ? new Notice(NoticeIds.ServiceNotInstalled, NoticeSeverity.Informational,
                    _text.Format(TextKeys.ServiceOutsideTitle, service.Name), _text.Get(TextKeys.ServiceOutsideMessage))
                : new Notice(NoticeIds.ServiceNotInstalled, NoticeSeverity.Informational,
                    _text.Format(TextKeys.ServiceNotInstalledTitle, service.Name), _text.Get(TextKeys.ServiceNotInstalledMessage)));
        }
        foreach (var warning in status.Warnings)
        {
            notices.Add(new Notice(NoticeIds.ServerWarning, NoticeSeverity.Warning, _text.Get(TextKeys.ServerWarningTitle), warning));
        }
        var health = status.Health;
        if (health.IsDegraded)
        {
            notices.Add(new Notice(NoticeIds.HealthDegraded, NoticeSeverity.Warning, _text.Get(TextKeys.HealthDegradedTitle),
                _text.Format(TextKeys.HealthDegradedMessage, health.Url)));
        }
        else if (!health.Answered && service.DisplayState == ServiceDisplayState.Running)
        {
            notices.Add(new Notice(NoticeIds.HealthNoAnswer, NoticeSeverity.Warning, _text.Get(TextKeys.HealthNoAnswerTitle),
                _text.Format(TextKeys.HealthNoAnswerMessage, string.IsNullOrEmpty(health.Url) ? "-" : health.Url, health.Error ?? "-")));
        }
        return notices;
    }

    private async Task<IndexerStatus?> RefreshIndexerAsync(List<Notice> notices)
    {
        IndexerAvailable = _indexer.IsAvailable;
        if (!_indexer.IsAvailable)
        {
            IndexerStateText = _text.Get(TextKeys.IndexerNotIncluded);
            IndexerHealthText = string.Empty;
            IndexerVersionText = string.Empty;
            return null;
        }
        var result = await _indexer.ManageStatusAsync(_state.ChosenIndexerConfig, _state.IndexerServiceName);
        if (result.Value is not { } status)
        {
            IndexerStateText = _text.Get(TextKeys.StateUnknown);
            IndexerHealthText = string.Empty;
            notices.Add(new Notice(NoticeIds.IndexerStatusFailed, NoticeSeverity.Warning, _text.Get(TextKeys.IndexerStatusFailedTitle),
                FailureText(result)));
            return null;
        }
        var state = status.Service.DisplayState;
        IndexerStateText = DisplayText.ServiceState(_text, state);
        IndexerVersionText = _text.Format(TextKeys.IndexerVersion, status.Version);
        var body = status.Health?.ReadBody();
        IndexerHealthText = status.Health switch
        {
            null => _text.Get(TextKeys.NotAvailable),
            { Ok: true } health => _text.Format(TextKeys.IndexerHealthOk, health.Url, body?.ServersOnline ?? 0, body?.ServersTotal ?? 0),
            { Body: not null } health => _text.Format(TextKeys.IndexerHealthStarting, health.Url),
            { } health => _text.Format(TextKeys.HealthNoAnswerShort, health.Url),
        };
        // An installation without an indexer service is normal: only an installed one is reported on.
        if (status.Service.Installed)
        {
            if (status.ConfigError is { } configError)
            {
                notices.Add(new Notice(NoticeIds.IndexerConfig, NoticeSeverity.Warning, _text.Get(TextKeys.IndexerConfigTitle), configError));
            }
            foreach (var warning in status.Warnings)
            {
                notices.Add(new Notice(NoticeIds.IndexerWarning, NoticeSeverity.Warning, _text.Get(TextKeys.IndexerWarningTitle), warning));
            }
            if (state == ServiceDisplayState.Running && status.Health is { Ok: false } h && h.Body is null)
            {
                notices.Add(new Notice(NoticeIds.IndexerHealth, NoticeSeverity.Warning, _text.Get(TextKeys.IndexerHealthTitle),
                    _text.Format(TextKeys.HealthNoAnswerMessage, h.Url, h.Error ?? "-")));
            }
        }
        return status;
    }

    private async Task<List<Notice>> DeepChecksAsync(ManageStatus? server)
    {
        var notices = new List<Notice>();
        var clockTask = _clock.CheckAsync();
        var envFile = _state.EnvFile;

        if (server is not null && envFile is null)
        {
            notices.Add(new Notice(NoticeIds.EnvFileUnknown, NoticeSeverity.Informational, _text.Get(TextKeys.EnvFileUnknownTitle),
                _text.Get(TextKeys.EnvFileUnknownMessage)));
        }
        if (server is not null && envFile is not null)
        {
            var check = await _server.CheckAsync(envFile);
            var configValid = false;
            if (check.Value is { } report)
            {
                configValid = report.Valid;
                notices.AddRange(FindingNotices(report.Errors, NoticeIds.ConfigError, NoticeSeverity.Error, TextKeys.ConfigErrorTitle));
                notices.AddRange(FindingNotices(report.Warnings, NoticeIds.ConfigWarning, NoticeSeverity.Warning, TextKeys.ConfigWarningTitle));
            }
            else
            {
                notices.Add(new Notice(NoticeIds.ConfigCheckFailed, NoticeSeverity.Warning, _text.Get(TextKeys.ConfigCheckFailedTitle),
                    FailureText(check)));
            }
            if (configValid)
            {
                // Both read the database: only for a configuration the server would start with.
                var originTask = _server.OriginStatsAsync(envFile);
                var staffTask = server.RunningVersionDiffers ? null : _server.StaffListAsync(envFile);
                notices.AddRange(OriginNotices(await originTask));
                if (staffTask is null)
                {
                    notices.Add(new Notice(NoticeIds.StaffSkipped, NoticeSeverity.Informational, _text.Get(TextKeys.StaffSkippedTitle),
                        _text.Get(TextKeys.StaffSkippedMessage)));
                }
                else
                {
                    notices.AddRange(StaffNotices(await staffTask));
                }
            }
        }

        var clock = await clockTask;
        if (clock.State == ClockSyncState.NotSynchronized)
        {
            notices.Add(new Notice(NoticeIds.Clock, NoticeSeverity.Warning, _text.Get(TextKeys.ClockTitle),
                _text.Format(TextKeys.ClockMessage, clock.Detail ?? "-")));
        }

        if (FolderOf(envFile) is { } diskPath && _disk.Probe(diskPath) is { IsLow: true } disk)
        {
            notices.Add(new Notice(NoticeIds.Disk, NoticeSeverity.Warning, _text.Get(TextKeys.DiskTitle),
                _text.Format(TextKeys.DiskMessage, disk.Drive, DisplayText.Bytes(disk.FreeBytes), DisplayText.Bytes(disk.TotalBytes))));
        }
        return notices;
    }

    /// <summary>The folder of the environment file (where the data and logs usually are), else the manager's own.</summary>
    private static string? FolderOf(string? envFile)
    {
        if (envFile is null)
        {
            return AppContext.BaseDirectory;
        }
        try
        {
            return Path.GetDirectoryName(Path.GetFullPath(envFile));
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return null;
        }
    }

    private IEnumerable<Notice> FindingNotices(IReadOnlyList<ConfigFinding> findings, string id, NoticeSeverity severity, string titleKey)
    {
        foreach (var finding in findings.Take(MaxFindingNotices))
        {
            var title = finding.Variable is { } variable ? _text.Format(titleKey, variable) : _text.Format(titleKey, _text.Get(TextKeys.TheFile));
            yield return new Notice(id, severity, title, finding.Message);
        }
        if (findings.Count > MaxFindingNotices)
        {
            yield return new Notice(id, severity, _text.Format(TextKeys.MoreFindings, findings.Count - MaxFindingNotices),
                _text.Get(TextKeys.MoreFindingsMessage));
        }
    }

    private IEnumerable<Notice> OriginNotices(CliResult<OriginStatsReport> result)
    {
        if (result.Value is not { } stats)
        {
            yield return new Notice(NoticeIds.OriginUnavailable, NoticeSeverity.Informational, _text.Get(TextKeys.OriginUnavailableTitle),
                FailureText(result));
            yield break;
        }
        if (stats.SealError is { } sealError)
        {
            yield return new Notice(NoticeIds.SealKeys, NoticeSeverity.Error, _text.Get(TextKeys.SealKeysTitle), sealError);
        }
        else if (stats.Seal is null)
        {
            yield return new Notice(NoticeIds.SealNotConfigured, NoticeSeverity.Warning, _text.Get(TextKeys.SealNotConfiguredTitle),
                _text.Get(TextKeys.SealNotConfiguredMessage));
        }
        var failed = stats.CountOf(OriginStatsReport.Failed);
        if (failed.Last30Days > 0)
        {
            yield return new Notice(NoticeIds.SealFailures, NoticeSeverity.Error,
                _text.Format(TextKeys.SealFailuresTitle, DisplayText.Number(failed.Last30Days)),
                _text.Format(TextKeys.SealFailuresMessage, DisplayText.Number(failed.Last24Hours),
                    DisplayText.LocalTime(stats.NewestFailedAt) is { Length: > 0 } newest ? newest : "-"));
        }
        var noAddress = stats.CountOf(OriginStatsReport.NoAddress);
        if (noAddress.Last30Days > 0)
        {
            yield return new Notice(NoticeIds.NoAddress, NoticeSeverity.Warning,
                _text.Format(TextKeys.NoAddressTitle, DisplayText.Number(noAddress.Last30Days)),
                _text.Format(TextKeys.NoAddressMessage, DisplayText.Number(noAddress.Last24Hours)));
        }
        foreach (var recipient in stats.Seal?.Recipients ?? [])
        {
            if (recipient.ExpiresSoon)
            {
                yield return new Notice(NoticeIds.SealKeyExpiring, NoticeSeverity.Warning, _text.Get(TextKeys.SealKeyExpiringTitle),
                    _text.Format(TextKeys.SealKeyExpiringMessage, recipient.Fingerprint, DisplayText.LocalTime(recipient.ExpiresAt)));
            }
        }
        if (stats.PendingMasking is { Total: > 0 } pending)
        {
            yield return new Notice(NoticeIds.PendingMasking, NoticeSeverity.Warning,
                _text.Format(TextKeys.PendingMaskingTitle, DisplayText.Number(pending.Total)),
                _text.Format(TextKeys.PendingMaskingMessage,
                    DisplayText.Number(pending.Total),
                    DisplayText.Number(pending.Letters),
                    DisplayText.Number(pending.Replies),
                    DisplayText.Number(pending.Comments)));
        }
    }

    private IEnumerable<Notice> StaffNotices(CliResult<StaffListReport> result)
    {
        if (result.Value is not { } staff)
        {
            yield return new Notice(NoticeIds.StaffUnavailable, NoticeSeverity.Informational, _text.Get(TextKeys.StaffUnavailableTitle),
                FailureText(result));
            yield break;
        }
        if (!staff.HasUsableAdminAt(_time.GetUtcNow()))
        {
            yield return new Notice(NoticeIds.NoAdmin, NoticeSeverity.Warning, _text.Get(TextKeys.NoAdminTitle),
                _text.Get(staff.Accounts.Count == 0 ? TextKeys.NoStaffMessage : TextKeys.NoAdminMessage));
        }
    }

    private void SetAction(Notice notice)
    {
        _actionNotice = notice;
        RebuildNotices();
    }

    private void RebuildNotices()
    {
        var ordered = _statusNotices.Concat(_deepNotices)
            .Select((notice, index) => (notice, index))
            .OrderByDescending(n => n.notice.Severity)
            .ThenBy(n => n.index)
            .Select(n => n.notice)
            .ToList();
        if (_actionNotice is not null)
        {
            ordered.Insert(0, _actionNotice);
        }
        Notices.Clear();
        foreach (var notice in ordered)
        {
            Notices.Add(notice);
        }
    }

    /// <summary>The operator's text for a command that gave no document.</summary>
    private string FailureText<T>(CliResult<T> result)
        where T : class => result.Outcome switch
        {
            CliOutcome.ToolMissing => _text.Format(TextKeys.FailureToolMissing, result.Message ?? "-"),
            CliOutcome.TimedOut => _text.Get(TextKeys.FailureTimedOut),
            CliOutcome.InvalidOutput => _text.Format(TextKeys.FailureInvalidOutput, result.Message ?? "-"),
            CliOutcome.StartFailed => _text.Format(TextKeys.FailureStartFailed, result.Message ?? "-"),
            _ => result.Message ?? _text.Format(TextKeys.FailureExitCode, result.ExitCode),
        };

    // ───────────────────────────── trial ─────────────────────────────

    private void OnTrialStateChanged(object? sender, EventArgs e) => _ui.Post(() =>
    {
        var wasRunning = IsTrialRunning;
        UpdateTrial();
        if (wasRunning && _trial.State == TrialState.Exited && _trial.ExitCode is { } code and not 0)
        {
            SetAction(new Notice(NoticeIds.Action, NoticeSeverity.Warning, _text.Format(TextKeys.TrialExitedTitle, code),
                _text.Get(TextKeys.TrialExitedMessage)));
        }
    });

    private void UpdateTrial()
    {
        IsTrialRunning = _trial.IsRunning;
        TrialStateText = _trial.State switch
        {
            TrialState.Running => _text.Format(TextKeys.TrialRunning, _trial.ProcessId ?? 0),
            TrialState.Stopping => _text.Get(TextKeys.TrialStopping),
            TrialState.Exited => _text.Format(TextKeys.TrialEnded, _trial.ExitCode?.ToString(System.Globalization.CultureInfo.InvariantCulture) ?? "-"),
            _ => _text.Get(TextKeys.TrialIdle),
        };
    }

    private int _busy;

    private void BeginBusy(string text)
    {
        BusyText = text;
        if (++_busy == 1)
        {
            IsBusy = true;
        }
    }

    private void EndBusy()
    {
        if (--_busy <= 0)
        {
            _busy = 0;
            IsBusy = false;
            BusyText = string.Empty;
        }
    }

    public void Dispose()
    {
        _trial.StateChanged -= OnTrialStateChanged;
        _timer?.Dispose();
        _timer = null;
    }
}
