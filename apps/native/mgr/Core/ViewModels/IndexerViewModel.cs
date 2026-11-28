using System.Text;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>
/// One of the indexer's two configuration files as the Indexer page edits it: <c>indexer.toml</c> or the servers file
/// it names. Neither holds a secret (the signing key is a separate file that the manager never reads). The text box
/// may hand back its own line breaks (a WinUI <c>TextBox</c> uses a lone carriage return), so the text is compared and
/// saved with the file's own line endings.
/// </summary>
public sealed partial class IndexerFileEditor : ObservableObject
{
    public IndexerFileEditor(IndexerConfigFile kind)
    {
        Kind = kind;
    }

    public IndexerConfigFile Kind { get; }

    /// <summary>The text in the editor (two-way).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsDirty))]
    public partial string Text { get; set; } = string.Empty;

    /// <summary>The text of the file as last read or saved.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsDirty))]
    public partial string LoadedText { get; private set; } = string.Empty;

    /// <summary>The file's full path; <c>null</c> while it is not known (or cannot be edited here).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasPath), nameof(FileName))]
    public partial string? FilePath { get; private set; }

    [ObservableProperty]
    public partial bool Exists { get; private set; }

    /// <summary>Where the file is, or why it cannot be edited.</summary>
    [ObservableProperty]
    public partial string StateText { get; private set; } = string.Empty;

    /// <summary>The file used CRLF line endings; a save keeps them.</summary>
    public bool UsesCrLf { get; private set; }

    public bool HasPath => FilePath is not null;

    /// <summary>The file's name for headings and messages.</summary>
    public string FileName => FilePath is { } path ? Path.GetFileName(path) : DefaultName(Kind);

    /// <summary>The editor holds a change that is not saved (line endings do not count).</summary>
    public bool IsDirty => !string.Equals(Normalize(Text), Normalize(LoadedText), StringComparison.Ordinal);

    /// <summary>The usual name of each file (hz-indexer's defaults), shown while the real path is not known.</summary>
    public static string DefaultName(IndexerConfigFile kind) => kind == IndexerConfigFile.Indexer ? "indexer.toml" : "servers.toml";

    /// <summary>The text with LF line endings (CRLF and a lone CR become LF; TOML has no lone CR).</summary>
    public static string Normalize(string? text) =>
        (text ?? string.Empty).Replace("\r\n", "\n", StringComparison.Ordinal).Replace('\r', '\n');

    /// <summary>The text as it is written: the file's own line endings.</summary>
    public string ForSave()
    {
        var text = Normalize(Text);
        return UsesCrLf ? text.Replace("\n", "\r\n", StringComparison.Ordinal) : text;
    }

    /// <summary>Puts the file's text in the editor (an unsaved change is replaced).</summary>
    internal void Load(string path, bool exists, string text, string stateText)
    {
        FilePath = path;
        Exists = exists;
        UsesCrLf = text.Contains("\r\n", StringComparison.Ordinal);
        LoadedText = text;
        Text = text;
        StateText = stateText;
    }

    /// <summary>The file as it is on disk now, keeping the operator's unsaved change in the editor.</summary>
    internal void Rebase(string path, bool exists, string diskText, string stateText)
    {
        FilePath = path;
        Exists = exists;
        UsesCrLf = diskText.Contains("\r\n", StringComparison.Ordinal);
        LoadedText = diskText;
        StateText = stateText;
    }

    /// <summary>Nothing can be edited (no path known, unreadable, too large); an unsaved change stays visible.</summary>
    internal void Unavailable(string stateText)
    {
        FilePath = null;
        Exists = false;
        if (!IsDirty)
        {
            LoadedText = string.Empty;
            Text = string.Empty;
        }
        StateText = stateText;
    }

    /// <summary>The file now holds <paramref name="saved"/>.</summary>
    internal void MarkSaved(string saved)
    {
        LoadedText = saved;
        Exists = true;
    }

    /// <summary>Drops the unsaved change.</summary>
    public void Revert() => Text = LoadedText;
}

/// <summary>
/// The Indexer page: the <c>hz-indexer</c> service (state, start / stop / restart with confirmation), whether it answers
/// on this machine and what its signed server list holds (servers per state, when the list was built, the signing key),
/// and its two files, <c>indexer.toml</c> and the servers file, edited as text. A draft is checked with
/// <c>config write --dry-run</c> and saved with <c>config write</c>, which replaces the file only when hz-indexer's own
/// check passes and records the change in the configuration history. Every rule is hz-indexer's: this class only runs
/// its <c>--json</c> commands and reads the two text files to edit them. It never reads the signing key file.
/// </summary>
public sealed partial class IndexerViewModel : PageViewModelBase
{
    /// <summary>The most hz-indexer takes on standard input (<c>MAX_STDIN_BYTES</c> of crates/hz-indexer/src/manage.rs).</summary>
    public const int MaxFileBytes = 1024 * 1024;

    private readonly HzIndexerCli _indexer;
    private readonly InstallationState _state;
    private readonly IMgrDialogs _dialogs;
    private readonly IShellLauncher _shell;
    private readonly TimeProvider _time;
    private bool _loaded;
    private DateTimeOffset? _savedAt;
    private string? _configFile;
    private string? _logDir;

    public IndexerViewModel(HzIndexerCli indexer, InstallationState state, IMgrText text, IMgrDialogs dialogs, IShellLauncher shell,
        TimeProvider? time = null)
        : base(text)
    {
        _indexer = indexer ?? throw new ArgumentNullException(nameof(indexer));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        _time = time ?? TimeProvider.System;
        IndexerFile = new IndexerFileEditor(IndexerConfigFile.Indexer);
        ServersFile = new IndexerFileEditor(IndexerConfigFile.Servers);
        IndexerFile.PropertyChanged += (_, _) => RaiseEditorStates();
        ServersFile.PropertyChanged += (_, _) => RaiseEditorStates();
        ConfigInput = _state.ChosenIndexerConfig ?? string.Empty;
        IsAvailable = _indexer.IsAvailable;
    }

    public IndexerFileEditor IndexerFile { get; }

    public IndexerFileEditor ServersFile { get; }

    // ───────────────────────────── observable state ─────────────────────────────

    /// <summary>hz-indexer.exe is next to the manager.</summary>
    [ObservableProperty]
    public partial bool IsAvailable { get; private set; }

    [ObservableProperty]
    public partial ServiceDisplayState ServiceState { get; private set; } = ServiceDisplayState.Unknown;

    [ObservableProperty]
    public partial string ServiceStateText { get; private set; } = string.Empty;

    /// <summary>Process, account and start type of the installed service.</summary>
    [ObservableProperty]
    public partial string ServiceDetailsText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string HealthText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool HealthOk { get; private set; }

    [ObservableProperty]
    public partial string VersionText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string UptimeText { get; private set; } = string.Empty;

    /// <summary>The address in indexer.toml (<c>bind</c>).</summary>
    [ObservableProperty]
    public partial string BindText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string LogDirText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool HasLogDir { get; private set; }

    [ObservableProperty]
    public partial string HistoryDirText { get; private set; } = string.Empty;

    /// <summary>The config file the page works with and where that choice comes from.</summary>
    [ObservableProperty]
    public partial string ConfigFileText { get; private set; } = string.Empty;

    /// <summary>The indexer config box (two-way); applied with <see cref="UseConfigCommand"/>.</summary>
    [ObservableProperty]
    public partial string ConfigInput { get; set; } = string.Empty;

    /// <summary>The signed list as the running indexer serves it: servers per state and when it was built.</summary>
    [ObservableProperty]
    public partial string DirectoryText { get; private set; } = string.Empty;

    /// <summary>How the running indexer signs (its health document).</summary>
    [ObservableProperty]
    public partial string SigningRunningText { get; private set; } = string.Empty;

    /// <summary>How indexer.toml says it should sign (<c>config check</c>).</summary>
    [ObservableProperty]
    public partial string SigningConfigText { get; private set; } = string.Empty;

    /// <summary><c>keyId:publicKey</c>, what the native apps pin (public, not a secret); empty when not signing.</summary>
    [ObservableProperty]
    public partial string PublicKeyText { get; private set; } = string.Empty;

    /// <summary>The servers file as <c>config check</c> counts it.</summary>
    [ObservableProperty]
    public partial string ServersText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string LastUpdatedText { get; private set; } = string.Empty;

    /// <summary>A saved indexer.toml waits for a restart of the running service.</summary>
    [ObservableProperty]
    public partial bool IsRestartNeeded { get; private set; }

    [ObservableProperty]
    public partial string RestartText { get; private set; } = string.Empty;

    public bool CanStart => IsIdle && IsAvailable && ServiceStates.CanStart(ServiceState);

    public bool CanStop => IsIdle && IsAvailable && ServiceStates.CanStop(ServiceState);

    public bool CanRestart => IsIdle && IsAvailable && ServiceStates.CanRestart(ServiceState);

    public bool CanOpenLogs => HasLogDir;

    public bool CanUseConfig => IsIdle && IsAvailable;

    public bool CanCheckIndexer => CanCheck(IndexerFile);

    public bool CanSaveIndexer => CanSave(IndexerFile);

    public bool CanRevertIndexer => IsIdle && IndexerFile.IsDirty;

    public bool CanCheckServers => CanCheck(ServersFile);

    public bool CanSaveServers => CanSave(ServersFile);

    public bool CanRevertServers => IsIdle && ServersFile.IsDirty;

    private bool CanCheck(IndexerFileEditor editor) => IsIdle && IsAvailable && _configFile is not null && editor.HasPath;

    private bool CanSave(IndexerFileEditor editor) => CanCheck(editor) && editor.IsDirty;

    protected override void OnBusyChanged() => RaiseStates();

    partial void OnIsAvailableChanged(bool value) => RaiseStates();

    partial void OnServiceStateChanged(ServiceDisplayState value) => RaiseStates();

    partial void OnHasLogDirChanged(bool value) => OnPropertyChanged(nameof(CanOpenLogs));

    private void RaiseStates()
    {
        OnPropertyChanged(nameof(CanStart));
        OnPropertyChanged(nameof(CanStop));
        OnPropertyChanged(nameof(CanRestart));
        OnPropertyChanged(nameof(CanUseConfig));
        RaiseEditorStates();
    }

    private void RaiseEditorStates()
    {
        OnPropertyChanged(nameof(CanCheckIndexer));
        OnPropertyChanged(nameof(CanSaveIndexer));
        OnPropertyChanged(nameof(CanRevertIndexer));
        OnPropertyChanged(nameof(CanCheckServers));
        OnPropertyChanged(nameof(CanSaveServers));
        OnPropertyChanged(nameof(CanRevertServers));
    }

    // ───────────────────────────── page life cycle ─────────────────────────────

    public async Task OnAppearingAsync()
    {
        if (!_loaded)
        {
            await LoadAsync();
        }
    }

    [RelayCommand]
    private Task RefreshAsync()
    {
        ClearResults();
        return LoadAsync();
    }

    /// <summary>
    /// <c>manage status</c> (the service, its health and the config it uses), <c>config check</c> of that config (the
    /// servers file, the signing key, the findings) and the two files' text. An unsaved change in an editor is kept.
    /// </summary>
    public async Task LoadAsync()
    {
        BeginBusy(Text.Get(TextKeys.BusyLoadingIndexer));
        try
        {
            _loaded = true;
            var status = new List<Notice>();
            IsAvailable = _indexer.IsAvailable;
            if (!IsAvailable)
            {
                ShowNothing();
                status.Add(new Notice(NoticeIds.IndexerMissing, NoticeSeverity.Informational, Text.Get(TextKeys.IndexerNotIncluded),
                    Text.Get(TextKeys.IndexerMissingMessage)));
                SetStatusNotices(status);
                return;
            }

            var result = await _indexer.ManageStatusAsync(_state.ChosenIndexerConfig, _state.IndexerServiceName);
            var report = result.Value;
            IndexerHealthBody? body = null;
            if (report is null)
            {
                ShowUnknownService();
                status.Add(new Notice(NoticeIds.IndexerStatusFailed, NoticeSeverity.Error, Text.Get(TextKeys.IndexerStatusFailedTitle),
                    FailureText(result)));
                _configFile = FullPath(_state.ChosenIndexerConfig);
            }
            else
            {
                _state.Update(_state.Server, report, _time.GetUtcNow());
                body = ApplyStatus(report, status);
                // hz-indexer resolved the config (the chosen one, else the service's --config, else its default).
                _configFile = FullPath(string.IsNullOrEmpty(report.Config) ? _state.ChosenIndexerConfig : report.Config);
            }
            ConfigFileText = ConfigSource(report);

            IndexerCheckReport? check = null;
            if (_configFile is { } config)
            {
                var checkResult = await _indexer.CheckAsync(config);
                check = checkResult.Value;
                if (check is null)
                {
                    status.Add(new Notice(NoticeIds.CommandFailed, NoticeSeverity.Error,
                        Text.Format(TextKeys.IndexerCheckFailedTitle, Path.GetFileName(config)), FailureText(checkResult)));
                }
            }
            ApplyCheck(check, report, body, status);
            LoadEditors(check, status);
            if (report is not null)
            {
                CheckRestart(report, body);
            }
            LastUpdatedText = Text.Format(TextKeys.LastUpdated, DisplayText.ClockTime(_time.GetLocalNow()));
            SetStatusNotices(status);
        }
        finally
        {
            EndBusy();
            RaiseStates();
        }
    }

    private IndexerHealthBody? ApplyStatus(IndexerStatus report, List<Notice> status)
    {
        var service = report.Service;
        ServiceState = service.DisplayState;
        ServiceStateText = DisplayText.ServiceState(Text, service.DisplayState);
        ServiceDetailsText = ServiceDetails(service);
        if (!service.Supported)
        {
            status.Add(new Notice(NoticeIds.ServiceUnsupported, NoticeSeverity.Error, Text.Get(TextKeys.ServiceUnsupportedTitle),
                service.Error ?? string.Empty));
        }
        else if (service.Error is { } error)
        {
            status.Add(new Notice(NoticeIds.ServiceQueryFailed, NoticeSeverity.Warning, Text.Get(TextKeys.ServiceQueryFailedTitle), error));
        }
        else if (!service.Installed)
        {
            status.Add(report.Health?.Ok == true
                ? new Notice(NoticeIds.ServiceNotInstalled, NoticeSeverity.Informational,
                    Text.Format(TextKeys.ServiceOutsideTitle, service.Name), Text.Get(TextKeys.IndexerOutsideMessage))
                : new Notice(NoticeIds.ServiceNotInstalled, NoticeSeverity.Informational,
                    Text.Format(TextKeys.ServiceNotInstalledTitle, service.Name), Text.Get(TextKeys.IndexerNotInstalledMessage)));
        }
        foreach (var warning in report.Warnings)
        {
            status.Add(new Notice(NoticeIds.IndexerWarning, NoticeSeverity.Warning, Text.Get(TextKeys.IndexerWarningTitle), warning));
        }

        var health = report.Health;
        var body = health?.ReadBody();
        HealthOk = health?.Ok == true;
        HealthText = health switch
        {
            null => Text.Get(TextKeys.NotAvailable),
            { Ok: true } answered => Text.Format(TextKeys.IndexerHealthOk, answered.Url, body?.ServersOnline ?? 0, body?.ServersTotal ?? 0),
            { Body: not null } starting => Text.Format(TextKeys.IndexerHealthStarting, starting.Url),
            { } silent => Text.Format(TextKeys.HealthNoAnswerShort, silent.Url),
        };
        if (service.DisplayState == ServiceDisplayState.Running && health is { Body: null } quiet)
        {
            status.Add(new Notice(NoticeIds.IndexerHealth, NoticeSeverity.Warning, Text.Get(TextKeys.IndexerHealthTitle),
                Text.Format(TextKeys.HealthNoAnswerMessage, quiet.Url, quiet.Error ?? "-")));
        }
        VersionText = body?.Version is { Length: > 0 } running && running != report.Version
            ? Text.Format(TextKeys.IndexerVersionDiffers, report.Version, running)
            : Text.Format(TextKeys.IndexerVersion, report.Version);
        UptimeText = body?.UptimeSeconds is { } up ? DisplayText.Duration(Text, up) : Text.Get(TextKeys.NotAvailable);
        BindText = report.Bind ?? Text.Get(TextKeys.NotAvailable);
        _logDir = report.LogDir;
        HasLogDir = report.LogDir is not null;
        LogDirText = report.LogDir ?? Text.Get(TextKeys.IndexerLogStdout);
        HistoryDirText = string.IsNullOrEmpty(report.ConfigHistoryDir) ? Text.Get(TextKeys.NotAvailable) : report.ConfigHistoryDir;
        DirectoryText = body switch
        {
            null => Text.Get(TextKeys.IndexerDirectoryUnknown),
            { GeneratedAt: null } => Text.Get(TextKeys.IndexerDirectoryStarting),
            { } list => Text.Format(TextKeys.IndexerDirectoryValue, list.ServersTotal, list.ServersOnline, list.ServersDegraded,
                list.ServersOffline, DisplayText.LocalTime(list.GeneratedAt)),
        };
        SigningRunningText = body switch
        {
            null => Text.Get(TextKeys.NotAvailable),
            { Signing: true } signed => Text.Format(TextKeys.IndexerSigningRunning, signed.KeyId ?? "-"),
            _ => Text.Get(TextKeys.IndexerUnsignedRunning),
        };
        return body;
    }

    private void ApplyCheck(IndexerCheckReport? check, IndexerStatus? report, IndexerHealthBody? body, List<Notice> status)
    {
        if (check is null)
        {
            ServersText = Text.Get(TextKeys.NotAvailable);
            SigningConfigText = Text.Get(TextKeys.NotAvailable);
            PublicKeyText = string.Empty;
            // Without a check, the status document's own reading of the config is all there is.
            if (report?.ConfigError is { } configError)
            {
                status.Add(new Notice(NoticeIds.IndexerConfig, NoticeSeverity.Error, Text.Get(TextKeys.IndexerConfigTitle), configError));
            }
            return;
        }
        ServersText = check.Servers switch
        {
            null => Text.Get(TextKeys.NotAvailable),
            { Ok: true } servers => Text.Format(TextKeys.IndexerServersValue, servers.Count, servers.Enabled, servers.File),
            { } servers => Text.Format(TextKeys.IndexerServersInvalid, servers.File),
        };
        var signing = check.Signing;
        SigningConfigText = signing switch
        {
            null => Text.Get(TextKeys.NotAvailable),
            { Enabled: false } => Text.Get(TextKeys.IndexerSigningOff),
            { Ok: true } loaded => Text.Format(TextKeys.IndexerSigningOn, loaded.KeyId ?? "-"),
            _ => Text.Get(TextKeys.IndexerSigningBroken),
        };
        PublicKeyText = signing is { Enabled: true, Ok: true, KeyId: { Length: > 0 } keyId, PublicKey: { Length: > 0 } publicKey }
            ? keyId + ":" + publicKey
            : string.Empty;
        status.AddRange(Findings(check.Errors, NoticeSeverity.Error));
        status.AddRange(Findings(check.Warnings, NoticeSeverity.Warning));

        // indexer.toml is read only at start: the running indexer may still sign as the file used to say.
        if (body is not null && signing is { } configured && (!configured.Enabled || configured.Ok))
        {
            var runningKey = body.Signing ? body.KeyId : null;
            var configuredKey = configured.Enabled ? configured.KeyId : null;
            if (!string.Equals(runningKey, configuredKey, StringComparison.Ordinal))
            {
                var noKey = Text.Get(TextKeys.IndexerUnsignedShort);
                status.Add(new Notice(NoticeIds.IndexerKeyDiffers, NoticeSeverity.Warning, Text.Get(TextKeys.IndexerKeyDiffersTitle),
                    Text.Format(TextKeys.IndexerKeyDiffersMessage, runningKey ?? noKey, configuredKey ?? noKey, _state.IndexerServiceName)));
            }
        }
    }

    private IEnumerable<Notice> Findings(IEnumerable<IndexerFinding> findings, NoticeSeverity severity) =>
        findings.Select(finding => new Notice(NoticeIds.Finding, severity, Text.Format(TextKeys.IndexerFindingTitle, finding.Key ?? finding.Code),
            finding.Message));

    private string ConfigSource(IndexerStatus? report)
    {
        if (_configFile is not { } config)
        {
            return Text.Get(TextKeys.NotAvailable);
        }
        if (_state.ChosenIndexerConfig is not null)
        {
            return Text.Format(TextKeys.IndexerConfigChosen, config);
        }
        return report?.Service.Installed == true
            ? Text.Format(TextKeys.IndexerConfigFromService, config)
            : Text.Format(TextKeys.IndexerConfigDefault, config);
    }

    private string ServiceDetails(ServiceStatusReport service)
    {
        var details = new List<string>();
        if (service.ProcessId is { } pid and not 0)
        {
            details.Add(Text.Format(TextKeys.DetailProcess, pid));
        }
        if (!string.IsNullOrEmpty(service.Account))
        {
            details.Add(Text.Format(TextKeys.DetailAccount, service.Account));
        }
        if (!string.IsNullOrEmpty(service.StartType))
        {
            details.Add(Text.Format(TextKeys.DetailStartType, service.StartType));
        }
        if (service.DisplayState == ServiceDisplayState.Stopped && service.ServiceExitCode is { } code)
        {
            details.Add(Text.Format(TextKeys.DetailLastExit, code));
        }
        return string.Join(" · ", details);
    }

    private void ShowUnknownService()
    {
        var none = Text.Get(TextKeys.NotAvailable);
        ServiceState = ServiceDisplayState.Unknown;
        ServiceStateText = Text.Get(TextKeys.StateUnknown);
        ServiceDetailsText = string.Empty;
        HealthOk = false;
        HealthText = none;
        VersionText = none;
        UptimeText = none;
        BindText = none;
        DirectoryText = none;
        SigningRunningText = none;
        LogDirText = none;
        HistoryDirText = none;
        _logDir = null;
        HasLogDir = false;
    }

    private void ShowNothing()
    {
        ShowUnknownService();
        _configFile = null;
        var none = Text.Get(TextKeys.NotAvailable);
        ConfigFileText = none;
        ServersText = none;
        SigningConfigText = none;
        PublicKeyText = string.Empty;
        IndexerFile.Unavailable(string.Empty);
        ServersFile.Unavailable(string.Empty);
    }

    // ───────────────────────────── the two files ─────────────────────────────

    private void LoadEditors(IndexerCheckReport? check, List<Notice> status)
    {
        if (_configFile is not { } config)
        {
            IndexerFile.Unavailable(string.Empty);
            ServersFile.Unavailable(string.Empty);
            return;
        }
        LoadEditor(IndexerFile, config, status);
        // The servers file is the one indexer.toml names, so it is known only when the check could read indexer.toml.
        if (check?.Servers is { File.Length: > 0 } servers && FullPath(servers.File) is { } serversFile)
        {
            LoadEditor(ServersFile, serversFile, status);
        }
        else
        {
            ServersFile.Unavailable(Text.Get(TextKeys.IndexerServersUnknown));
        }
    }

    private void LoadEditor(IndexerFileEditor editor, string path, List<Notice> status)
    {
        var name = Path.GetFileName(path);
        var read = ReadFile(path);
        if (read.Error is { } error)
        {
            status.Add(new Notice(NoticeIds.IndexerFile, NoticeSeverity.Error, Text.Format(TextKeys.IndexerFileReadFailedTitle, name), error));
            editor.Unavailable(path);
            return;
        }
        if (read.TooLarge)
        {
            status.Add(new Notice(NoticeIds.IndexerFile, NoticeSeverity.Warning, Text.Format(TextKeys.IndexerFileTooLargeTitle, name),
                Text.Format(TextKeys.IndexerFileTooLargeMessage, DisplayText.Bytes(MaxFileBytes))));
            editor.Unavailable(path);
            return;
        }
        var stateText = read.Exists ? path : Text.Format(TextKeys.IndexerFileMissing, path);
        if (editor.IsDirty && string.Equals(editor.FilePath, path, StringComparison.OrdinalIgnoreCase))
        {
            editor.Rebase(path, read.Exists, read.Text, stateText);
        }
        else
        {
            editor.Load(path, read.Exists, read.Text, stateText);
        }
    }

    /// <summary>What reading one configuration file gave.</summary>
    private readonly record struct FileRead(bool Exists, string Text, string? Error, bool TooLarge);

    private static FileRead ReadFile(string path)
    {
        try
        {
            var info = new FileInfo(path);
            if (!info.Exists)
            {
                return new FileRead(false, string.Empty, null, false);
            }
            if (info.Length > MaxFileBytes)
            {
                return new FileRead(true, string.Empty, null, true);
            }
            return new FileRead(true, File.ReadAllText(path), null, false);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException
            or System.Security.SecurityException)
        {
            return new FileRead(false, string.Empty, ex.Message, false);
        }
    }

    private static string? FullPath(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return null;
        }
        try
        {
            return Path.GetFullPath(path.Trim());
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return null;
        }
    }

    private static bool TooLarge(string text) => Encoding.UTF8.GetByteCount(text) > MaxFileBytes;

    private Notice TooLargeNotice(IndexerFileEditor editor) =>
        new(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.IndexerFileTooLargeTitle, editor.FileName),
            Text.Format(TextKeys.IndexerFileTooLargeMessage, DisplayText.Bytes(MaxFileBytes)));

    [RelayCommand]
    private Task CheckIndexerAsync() => CheckFileAsync(IndexerFile);

    [RelayCommand]
    private Task SaveIndexerAsync() => SaveFileAsync(IndexerFile);

    [RelayCommand]
    private void RevertIndexer() => IndexerFile.Revert();

    [RelayCommand]
    private Task CheckServersAsync() => CheckFileAsync(ServersFile);

    [RelayCommand]
    private Task SaveServersAsync() => SaveFileAsync(ServersFile);

    [RelayCommand]
    private void RevertServers() => ServersFile.Revert();

    /// <summary><c>config write --dry-run</c>: what hz-indexer's check says about the draft; nothing is written.</summary>
    private async Task CheckFileAsync(IndexerFileEditor editor)
    {
        if (!CanCheck(editor) || _configFile is not { } config)
        {
            return;
        }
        var text = editor.ForSave();
        if (TooLarge(text))
        {
            SetResult(TooLargeNotice(editor));
            return;
        }
        var file = editor.FileName;
        BeginBusy(Text.Format(TextKeys.BusyCheckingIndexerFile, file));
        try
        {
            var result = await _indexer.WriteAsync(config, editor.Kind, text, dryRun: true);
            var notices = new List<Notice>();
            if (result.Value is not { } report)
            {
                notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.IndexerCheckFailedTitle, file), FailureText(result)));
            }
            else
            {
                notices.Add(report.Check.Valid
                    ? new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.IndexerDraftValidTitle, file),
                        Text.Get(TextKeys.IndexerDraftValidMessage))
                    : new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.IndexerDraftInvalidTitle, file),
                        Text.Get(TextKeys.IndexerDraftInvalidMessage)));
                notices.AddRange(Findings(report.Check.Errors, NoticeSeverity.Error));
                notices.AddRange(Findings(report.Check.Warnings, NoticeSeverity.Warning));
            }
            SetResultNotices(notices);
        }
        finally
        {
            EndBusy();
        }
    }

    /// <summary>
    /// <c>config write</c> after a confirmation: hz-indexer replaces the file only when the result passes its check
    /// (keeping the file's permissions) and records it in the configuration history. A saved indexer.toml needs a
    /// restart of a running service; the servers file is read again by the running indexer.
    /// </summary>
    private async Task SaveFileAsync(IndexerFileEditor editor)
    {
        if (!CanSave(editor) || _configFile is not { } config || editor.FilePath is not { } path)
        {
            return;
        }
        var text = editor.ForSave();
        if (TooLarge(text))
        {
            SetResult(TooLargeNotice(editor));
            return;
        }
        var file = editor.FileName;
        var message = Text.Format(editor.Kind == IndexerConfigFile.Indexer ? TextKeys.IndexerSaveConfirmIndexer : TextKeys.IndexerSaveConfirmServers, path);
        if (!await _dialogs.ConfirmAsync(Text.Format(TextKeys.IndexerSaveConfirmTitle, file), message, Text.Get(TextKeys.SaveConfirmAccept),
            Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        var notices = new List<Notice>();
        var restartRequired = false;
        BeginBusy(Text.Format(TextKeys.BusySavingIndexerFile, file));
        try
        {
            var result = await _indexer.WriteAsync(config, editor.Kind, text, dryRun: false);
            if (result.Value is not { } report)
            {
                notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.IndexerSaveFailedTitle, file), FailureText(result)));
            }
            else if (!result.IsSuccess || !report.Check.Valid)
            {
                // Refused: hz-indexer wrote nothing.
                notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.IndexerSaveRejectedTitle, file),
                    Text.Get(TextKeys.IndexerSaveRejectedMessage)));
                notices.AddRange(Findings(report.Check.Errors, NoticeSeverity.Error));
            }
            else
            {
                editor.MarkSaved(text);
                if (report.Written.Count == 0)
                {
                    notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Informational, Text.Format(TextKeys.IndexerSavedTitle, file),
                        Text.Get(TextKeys.IndexerSaveNothing)));
                }
                else
                {
                    var parts = new List<string> { Text.Format(TextKeys.IndexerSavedMessage, string.Join(", ", report.Written)) };
                    if (editor.Kind == IndexerConfigFile.Servers)
                    {
                        parts.Add(Text.Get(TextKeys.IndexerServersReloaded));
                    }
                    if (report.History?.ShortId is { } id)
                    {
                        parts.Add(Text.Format(TextKeys.SavedRecorded, id));
                    }
                    notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.IndexerSavedTitle, file),
                        string.Join(" ", parts)));
                    restartRequired = report.RestartRequired;
                }
                if (report.History?.Warning is { } historyWarning)
                {
                    notices.Add(new Notice(NoticeIds.HistoryWarning, NoticeSeverity.Warning, Text.Get(TextKeys.HistoryWarningTitle), historyWarning));
                }
                // The check's warnings stay on the page as findings (the reload below reads them again).
            }
        }
        finally
        {
            EndBusy();
        }
        if (restartRequired && ServiceStates.IsActive(ServiceState))
        {
            _savedAt = _time.GetUtcNow();
            IsRestartNeeded = true;
            RestartText = Text.Format(TextKeys.RestartBannerMessage, _state.IndexerServiceName);
        }
        SetResultNotices(notices);
        await LoadAsync();
    }

    /// <summary>The banner goes once the service was restarted after the save (or stopped: a start reads the file anyway).</summary>
    private void CheckRestart(IndexerStatus report, IndexerHealthBody? body)
    {
        if (!IsRestartNeeded || _savedAt is not { } savedAt)
        {
            return;
        }
        var restartedAfterSave = body?.UptimeSeconds is { } up && _time.GetUtcNow() - TimeSpan.FromSeconds((double)up) > savedAt;
        if (!ServiceStates.IsActive(report.Service.DisplayState) || restartedAfterSave)
        {
            IsRestartNeeded = false;
            _savedAt = null;
        }
    }

    // ───────────────────────────── the config file in use ─────────────────────────────

    /// <summary>Uses the path in the box as indexer.toml (the history and logs pages follow it).</summary>
    [RelayCommand]
    private async Task UseConfigAsync()
    {
        var input = ConfigInput?.Trim();
        if (string.IsNullOrEmpty(input))
        {
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.EnvFileInvalidTitle), Text.Get(TextKeys.PathRequired)));
            return;
        }
        string path;
        try
        {
            path = Path.GetFullPath(input);
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.EnvFileInvalidTitle), ex.Message));
            return;
        }
        await ChooseAsync(path);
    }

    /// <summary>Goes back to the config the installed service names.</summary>
    [RelayCommand]
    private Task UseServiceConfigAsync() => ChooseAsync(null);

    private async Task ChooseAsync(string? path)
    {
        if (IsBusy || !IsAvailable)
        {
            return;
        }
        var unsaved = new[] { IndexerFile, ServersFile }.Where(editor => editor.IsDirty).Select(editor => editor.FileName).ToList();
        if (unsaved.Count > 0 && !await _dialogs.ConfirmAsync(Text.Get(TextKeys.IndexerDiscardTitle),
            Text.Format(TextKeys.IndexerDiscardMessage, string.Join(", ", unsaved)), Text.Get(TextKeys.IndexerDiscardAccept),
            Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        IndexerFile.Revert();
        ServersFile.Revert();
        _state.ChooseIndexerConfig(path);
        ConfigInput = path ?? string.Empty;
        IsRestartNeeded = false;
        _savedAt = null;
        ClearResults();
        await LoadAsync();
    }

    // ───────────────────────────── service control ─────────────────────────────

    [RelayCommand]
    private Task StartServiceAsync() => ControlAsync(ServiceAction.Start);

    [RelayCommand]
    private Task StopServiceAsync() => ControlAsync(ServiceAction.Stop);

    [RelayCommand]
    private Task RestartServiceAsync() => ControlAsync(ServiceAction.Restart);

    private async Task ControlAsync(ServiceAction action)
    {
        if (IsBusy || !IsAvailable)
        {
            return;
        }
        var (title, message, accept, busy, done, failed) = action switch
        {
            ServiceAction.Start => (TextKeys.StartConfirmTitle, TextKeys.IndexerStartConfirmMessage, TextKeys.StartConfirmAccept,
                TextKeys.BusyStarting, TextKeys.ServiceStarted, TextKeys.ServiceStartFailed),
            ServiceAction.Stop => (TextKeys.StopConfirmTitle, TextKeys.IndexerStopConfirmMessage, TextKeys.StopConfirmAccept,
                TextKeys.BusyStopping, TextKeys.ServiceStopped, TextKeys.ServiceStopFailed),
            _ => (TextKeys.RestartConfirmTitle, TextKeys.IndexerRestartConfirmMessage, TextKeys.RestartConfirmAccept,
                TextKeys.BusyRestarting, TextKeys.ServiceRestarted, TextKeys.ServiceRestartFailed),
        };
        var name = _state.IndexerServiceName;
        if (!await _dialogs.ConfirmAsync(Text.Get(title), Text.Format(message, name), Text.Get(accept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        BeginBusy(Text.Format(busy, name));
        try
        {
            // The chosen config only: without one, hz-indexer records the files the service itself uses.
            var result = await _indexer.ServiceAsync(action, _state.ChosenIndexerConfig, name);
            if (result.Value is { } report && result.IsSuccess)
            {
                ServiceState = report.Service.DisplayState;
                ServiceStateText = DisplayText.ServiceState(Text, report.Service.DisplayState);
                if (action != ServiceAction.Stop)
                {
                    // A start reads indexer.toml again.
                    IsRestartNeeded = false;
                    _savedAt = null;
                }
                var snapshot = report.Snapshot;
                SetResult(snapshot?.Warning is { } warning
                    ? new Notice(NoticeIds.Result, NoticeSeverity.Warning, Text.Format(done, name), Text.Format(TextKeys.SnapshotWarning, warning))
                    : new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(done, name),
                        snapshot?.ShortId is { } id ? Text.Format(TextKeys.SnapshotRecorded, id) : string.Empty));
            }
            else
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(failed, name), FailureText(result)));
            }
        }
        finally
        {
            EndBusy();
        }
        await LoadAsync();
    }

    /// <summary>Shows the indexer's log folder in Explorer (the Logs page shows today's file).</summary>
    [RelayCommand]
    private void OpenLogFolder()
    {
        if (_logDir is { } dir)
        {
            _shell.OpenFolder(dir);
        }
    }
}
