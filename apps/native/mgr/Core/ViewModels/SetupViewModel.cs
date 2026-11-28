using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.Setup;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>The steps of the first-run setup, in order.</summary>
public enum SetupStep
{
    EnvFile,
    SealKeys,
    Address,
    Service,
    Admin,
    Finish,
}

/// <summary>One step in the setup's step list (selecting it shows the step).</summary>
public sealed partial class SetupStepItem : ObservableObject
{
    private readonly IMgrText _text;
    private readonly int _count;

    public SetupStepItem(SetupStep step, int number, int count, string title, IMgrText text, Action<SetupStep> select)
    {
        ArgumentNullException.ThrowIfNull(select);
        Step = step;
        Number = number;
        _count = count;
        Title = title ?? string.Empty;
        _text = text ?? throw new ArgumentNullException(nameof(text));
        SelectCommand = new RelayCommand(() => select(step));
    }

    public SetupStep Step { get; }

    public int Number { get; }

    public string NumberText => Number.ToString(System.Globalization.CultureInfo.InvariantCulture);

    public string Title { get; }

    public IRelayCommand SelectCommand { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(AccessibleText))]
    public partial bool IsCurrent { get; set; }

    /// <summary>What the installation shows for this step (read from hz-server, not remembered).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(AccessibleText))]
    public partial bool IsDone { get; set; }

    public string AccessibleText => _text.Format(TextKeys.SetupStepAccessible, Number, _count, Title,
        _text.Get(IsDone ? TextKeys.SetupStepDone : TextKeys.SetupStepNotDone));
}

/// <summary>
/// The first-run setup (private spec section 1): the environment file and its secrets, the seal keys (the server's
/// signing key, the representative's public key files and their check), the address and port, the Windows service
/// (install and start), the first admin (enrollment words shown once: they enroll the admin's first passkey) and the
/// web console. Every step runs hz-server's own
/// commands; whether a step is done is read back from the installation, so the setup can be opened again at any time
/// and never repeats or overwrites what exists (no secret is replaced, no key file overwritten).
/// </summary>
public sealed partial class SetupViewModel : PageViewModelBase
{
    private static readonly string[] RequiredSecrets = [GeneratedSecrets.SessionSecret, GeneratedSecrets.MigrationCodePepper];

    private readonly HzServerCli _server;
    private readonly InstallationState _state;
    private readonly IMgrDialogs _dialogs;
    private readonly IShellLauncher _shell;
    private readonly IMgrNavigator _navigator;
    private readonly TimeProvider _time;
    private bool _envInputsFilled;
    private bool _addressInputsFilled;
    private bool _fillingAddressInputs;
    private bool _proposingWebAuthnOrigins;
    private string? _addressInputsEnvFile;
    private string? _proposedWebAuthnOrigins;
    private ShowReport? _shown;
    private ManageStatus? _service;

    public SetupViewModel(HzServerCli server, InstallationState state, IMgrText text, IMgrDialogs dialogs, IShellLauncher shell,
        IMgrNavigator navigator, TimeProvider? time = null)
        : base(text)
    {
        _time = time ?? TimeProvider.System;
        _server = server ?? throw new ArgumentNullException(nameof(server));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        var titles = new (SetupStep Step, string Key)[]
        {
            (SetupStep.EnvFile, TextKeys.SetupStepEnvFile),
            (SetupStep.SealKeys, TextKeys.SetupStepSeal),
            (SetupStep.Address, TextKeys.SetupStepAddress),
            (SetupStep.Service, TextKeys.SetupStepService),
            (SetupStep.Admin, TextKeys.SetupStepAdmin),
            (SetupStep.Finish, TextKeys.SetupStepFinish),
        };
        Steps = [.. titles.Select((t, i) => new SetupStepItem(t.Step, i + 1, titles.Length, Text.Get(t.Key), Text, GoTo))];
        Steps[0].IsCurrent = true;
    }

    public IReadOnlyList<SetupStepItem> Steps { get; }

    // ───────────────────────────── navigation ─────────────────────────────

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsEnvFileStep), nameof(IsSealStep), nameof(IsAddressStep), nameof(IsServiceStep), nameof(IsAdminStep),
        nameof(IsFinishStep), nameof(StepHeading), nameof(CanGoBack), nameof(CanGoNext))]
    public partial SetupStep CurrentStep { get; private set; }

    public bool IsEnvFileStep => CurrentStep == SetupStep.EnvFile;

    public bool IsSealStep => CurrentStep == SetupStep.SealKeys;

    public bool IsAddressStep => CurrentStep == SetupStep.Address;

    public bool IsServiceStep => CurrentStep == SetupStep.Service;

    public bool IsAdminStep => CurrentStep == SetupStep.Admin;

    public bool IsFinishStep => CurrentStep == SetupStep.Finish;

    public string StepHeading
    {
        get
        {
            var item = Steps[(int)CurrentStep];
            return Text.Format(TextKeys.SetupStepHeading, item.Number, Steps.Count, item.Title);
        }
    }

    public bool CanGoBack => CurrentStep != SetupStep.EnvFile;

    public bool CanGoNext => CurrentStep != SetupStep.Finish;

    partial void OnCurrentStepChanged(SetupStep value)
    {
        foreach (var step in Steps)
        {
            step.IsCurrent = step.Step == value;
        }
        // The result of the last action belongs to the step it was taken on.
        ClearResults();
    }

    public void GoTo(SetupStep step) => CurrentStep = step;

    [RelayCommand]
    private void Next()
    {
        if (CanGoNext)
        {
            CurrentStep = CurrentStep + 1;
        }
    }

    [RelayCommand]
    private void Back()
    {
        if (CanGoBack)
        {
            CurrentStep = CurrentStep - 1;
        }
    }

    // ───────────────────────────── step 1: environment file ─────────────────────────────

    /// <summary>The environment file to create or complete (two-way).</summary>
    [ObservableProperty]
    public partial string EnvFilePath { get; set; } = string.Empty;

    /// <summary><c>HZ_ENV=production</c> (else development, for a test machine).</summary>
    [ObservableProperty]
    public partial bool UseProduction { get; set; } = true;

    /// <summary>Also generate <c>HZ_SETTINGS_ENCRYPTION_KEY</c> (keeps an AI key entered in the web console across restarts).</summary>
    [ObservableProperty]
    public partial bool CreateEncryptionKey { get; set; } = true;

    [ObservableProperty]
    public partial string EnvFileStateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool EnvFileReady { get; private set; }

    partial void OnEnvFileReadyChanged(bool value) => Steps[(int)SetupStep.EnvFile].IsDone = value;

    /// <summary>
    /// Creates the file when it is missing (with <c>HZ_ENV</c>), then generates each required secret that is not set yet
    /// (and the settings encryption key when asked). Nothing that is set is replaced. The file becomes the one the manager
    /// works with.
    /// </summary>
    [RelayCommand]
    private async Task CreateEnvFileAsync()
    {
        if (IsBusy)
        {
            return;
        }
        if (!TryFullPath(EnvFilePath, out var path, out var pathError))
        {
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.EnvFileInvalidTitle), pathError));
            return;
        }
        BeginBusy(Text.Get(TextKeys.BusyCreatingEnvFile));
        try
        {
            var folder = Path.GetDirectoryName(path)!;
            try
            {
                Directory.CreateDirectory(folder);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.EnvFileCreateFailedTitle),
                    Text.Format(TextKeys.FolderCreateFailed, folder, ex.Message)));
                return;
            }

            ShowReport? shown = null;
            if (File.Exists(path))
            {
                var show = await _server.ShowAsync(path);
                if (show.Value is null)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.EnvFileCreateFailedTitle), FailureText(show)));
                    return;
                }
                shown = show.Value;
            }

            var environment = UseProduction ? "production" : "development";
            if (shown is null || ValueOf(shown, "HZ_ENV") != environment)
            {
                var set = await _server.SetAsync(path, new Dictionary<string, string?> { ["HZ_ENV"] = environment });
                if (!set.IsSuccess)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.EnvFileCreateFailedTitle), FailureText(set)));
                    return;
                }
            }

            string[] wanted = CreateEncryptionKey ? [.. RequiredSecrets, GeneratedSecrets.SettingsEncryptionKey] : RequiredSecrets;
            var generated = new List<string>();
            var present = new List<string>();
            foreach (var name in wanted)
            {
                if (shown is not null && IsSet(shown, name))
                {
                    present.Add(name);
                    continue;
                }
                var result = await _server.GenerateSecretAsync(name, path, replace: false);
                if (!result.IsSuccess)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.EnvFileCreateFailedTitle),
                        Text.Format(TextKeys.GenerateFailedTitle, name) + ": " + FailureText(result)));
                    _state.ChooseEnvFile(path);
                    return;
                }
                generated.Add(name);
            }

            _state.ChooseEnvFile(path);
            EnvFilePath = path;
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Get(TextKeys.EnvFileCreatedTitle),
                Text.Format(TextKeys.EnvFileCreatedMessage, path, List(generated), List(present))));
        }
        finally
        {
            EndBusy();
        }
        await RefreshCoreAsync();
    }

    // ───────────────────────────── step 2: seal keys ─────────────────────────────

    [ObservableProperty]
    public partial string SigningKeyText { get; private set; } = string.Empty;

    /// <summary>Where the public half of the signing key is, for the representative's key PC.</summary>
    [ObservableProperty]
    public partial string SigningPublicHalfText { get; private set; } = string.Empty;

    /// <summary>One or two public key files of the representative, separated by <c>;</c> (two-way).</summary>
    [ObservableProperty]
    public partial string PublicKeyPaths { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string PublicKeysText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string SealStateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool SealReady { get; private set; }

    partial void OnSealReadyChanged(bool value) => Steps[(int)SetupStep.SealKeys].IsDone = value;

    /// <summary>
    /// <c>seal-signing-key</c> into <c>keys\seal-signing.asc</c> next to the environment file (or the file
    /// <c>HZ_SEAL_SIGNING_KEY</c> already names), then <c>HZ_SEAL_SIGNING_KEY</c> pointing at it. An existing key file is
    /// used as it is, never overwritten.
    /// </summary>
    [RelayCommand]
    private async Task CreateSigningKeyAsync()
    {
        if (IsBusy || !RequireEnvFile(out var envFile))
        {
            return;
        }
        BeginBusy(Text.Get(TextKeys.BusyCreatingSigningKey));
        try
        {
            var seal = await _server.SealStatusAsync(envFile);
            if (seal.Value is not { } status)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SigningKeyFailedTitle), FailureText(seal)));
                return;
            }
            var configured = status.SigningKey?.Path;
            var keyPath = string.IsNullOrWhiteSpace(configured)
                ? Path.Combine(HomeOf(envFile), PublicKeyFiles.KeysFolder, "seal-signing.asc")
                : configured;
            string? fingerprint = status.SigningKey is { Exists: true } existing ? existing.Fingerprint : null;
            if (!File.Exists(keyPath))
            {
                var created = await _server.SealSigningKeyAsync(keyPath);
                if (!created.IsSuccess)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SigningKeyFailedTitle), FailureText(created)));
                    return;
                }
                fingerprint = created.FirstLine;
            }
            if (!string.Equals(configured, keyPath, StringComparison.OrdinalIgnoreCase))
            {
                var set = await _server.SetAsync(envFile, new Dictionary<string, string?> { ["HZ_SEAL_SIGNING_KEY"] = keyPath });
                if (!set.IsSuccess)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SigningKeyFailedTitle), FailureText(set)));
                    return;
                }
            }
            var notices = new List<Notice>
            {
                new(NoticeIds.Result, NoticeSeverity.Success, Text.Get(TextKeys.SigningKeyCreatedTitle),
                    Text.Format(TextKeys.SigningKeyCreatedMessage, DisplayText.Fingerprint(fingerprint) is { Length: > 0 } f ? f : Text.Get(TextKeys.NotAvailable))),
            };
            if (PublicHalfOf(keyPath) is { } publicHalf)
            {
                notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Informational, Text.Get(TextKeys.SigningPublicHalfTitle),
                    Text.Format(TextKeys.SigningPublicHalf, publicHalf)));
            }
            SetResultNotices(notices);
        }
        finally
        {
            EndBusy();
        }
        await RefreshSealAsync();
    }

    /// <summary>
    /// Copies the representative's public key file(s) into <c>keys\</c> next to the environment file (a file that holds a
    /// secret key is refused and never copied), sets <c>HZ_SEAL_PUBLIC_KEYS</c> and lets <c>seal status</c> check them.
    /// </summary>
    [RelayCommand]
    private async Task ImportPublicKeysAsync()
    {
        if (IsBusy || !RequireEnvFile(out var envFile))
        {
            return;
        }
        var sources = (PublicKeyPaths ?? string.Empty).Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        if (sources.Length == 0)
        {
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Warning, Text.Get(TextKeys.PublicKeysImportFailedTitle),
                Text.Get(TextKeys.PublicKeysNeedPath)));
            return;
        }
        if (sources.Length > 2)
        {
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Warning, Text.Get(TextKeys.PublicKeysImportFailedTitle),
                Text.Get(TextKeys.PublicKeysTooMany)));
            return;
        }
        BeginBusy(Text.Get(TextKeys.BusyImportingKeys));
        try
        {
            // Every file is inspected before any is copied.
            var full = new List<string>();
            foreach (var source in sources)
            {
                if (!TryFullPath(source.Trim('"'), out var path, out var pathError))
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.PublicKeysImportFailedTitle), pathError));
                    return;
                }
                var problem = PublicKeyFiles.Inspect(path) switch
                {
                    PublicKeyFileCheck.Missing => Text.Format(TextKeys.PublicKeyMissing, path),
                    PublicKeyFileCheck.TooLarge => Text.Format(TextKeys.PublicKeyTooLarge, path),
                    PublicKeyFileCheck.SecretKey => Text.Format(TextKeys.PublicKeySecret, path),
                    PublicKeyFileCheck.Unreadable => Text.Format(TextKeys.PublicKeyUnreadable, path),
                    _ => null,
                };
                if (problem is not null)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.PublicKeysImportFailedTitle), problem));
                    return;
                }
                full.Add(path);
            }
            var targets = new List<string>();
            var keysFolder = Path.Combine(HomeOf(envFile), PublicKeyFiles.KeysFolder);
            foreach (var path in full)
            {
                try
                {
                    targets.Add(PublicKeyFiles.ImportInto(path, keysFolder));
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.PublicKeysImportFailedTitle), ex.Message));
                    return;
                }
            }
            var set = await _server.SetAsync(envFile, new Dictionary<string, string?> { ["HZ_SEAL_PUBLIC_KEYS"] = string.Join(";", targets) });
            if (!set.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.PublicKeysImportFailedTitle), FailureText(set)));
                return;
            }
            var seal = await _server.SealStatusAsync(envFile);
            if (seal.Value is { } status)
            {
                ApplySeal(status);
                SetResult(status.Ok
                    ? new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Get(TextKeys.PublicKeysImportedTitle), PublicKeysText)
                    : new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SealKeysTitle), status.Error ?? SealStateText));
            }
            else
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Warning, Text.Get(TextKeys.SealCheckFailedTitle), FailureText(seal)));
            }
            PublicKeyPaths = string.Empty;
        }
        finally
        {
            EndBusy();
        }
    }

    // ───────────────────────────── step 3: address and port ─────────────────────────────

    [ObservableProperty]
    public partial string BindAddress { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string ServerId { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string WebAuthnRpId { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string WebAuthnOrigins { get; set; } = string.Empty;

    /// <summary><c>HZ_COOKIE_SECURE</c>: on behind HTTPS (Caddy).</summary>
    [ObservableProperty]
    public partial bool CookieSecure { get; set; }

    partial void OnWebAuthnRpIdChanged(string value)
    {
        if (_fillingAddressInputs)
        {
            return;
        }
        var proposed = ProposedOriginsForRpId(value);
        var current = WebAuthnOrigins.Trim();
        if (string.IsNullOrEmpty(current)
            || (_proposedWebAuthnOrigins is not null && string.Equals(current, _proposedWebAuthnOrigins, StringComparison.Ordinal)))
        {
            _proposingWebAuthnOrigins = true;
            try
            {
                WebAuthnOrigins = proposed ?? string.Empty;
            }
            finally
            {
                _proposingWebAuthnOrigins = false;
            }
            _proposedWebAuthnOrigins = proposed;
        }
    }

    partial void OnWebAuthnOriginsChanged(string value)
    {
        if (_fillingAddressInputs || _proposingWebAuthnOrigins)
        {
            return;
        }
        _proposedWebAuthnOrigins = null;
    }

    [ObservableProperty]
    public partial string BindPlaceholder { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string AddressStateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool ConfigValid { get; private set; }

    partial void OnConfigValidChanged(bool value) => Steps[(int)SetupStep.Address].IsDone = value;

    /// <summary>Saves the address, server id, WebAuthn relying-party settings and cookie flag (only what changed), then shows the whole check.</summary>
    [RelayCommand]
    private async Task SaveAddressAsync()
    {
        if (IsBusy || !RequireEnvFile(out var envFile))
        {
            return;
        }
        BeginBusy(Text.Get(TextKeys.BusySavingAddress));
        try
        {
            var show = await _server.ShowAsync(envFile);
            if (show.Value is not { } shown)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.ShowFailedTitle), FailureText(show)));
                return;
            }
            var changes = new Dictionary<string, string?>(StringComparer.Ordinal);
            AddIfChanged(changes, shown, "HZ_BIND", BindAddress);
            AddIfChanged(changes, shown, "HZ_SERVER_ID", ServerId);
            AddIfChanged(changes, shown, "HZ_WEBAUTHN_RP_ID", WebAuthnRpId);
            AddIfChanged(changes, shown, "HZ_WEBAUTHN_ORIGINS", WebAuthnOrigins);
            var cookie = CookieSecure ? "true" : "false";
            if ((ValueOf(shown, "HZ_COOKIE_SECURE") ?? "false") != cookie)
            {
                changes["HZ_COOKIE_SECURE"] = cookie;
            }
            CheckReport? report;
            var notices = new List<Notice>();
            if (changes.Count > 0)
            {
                var set = await _server.SetAsync(envFile, changes);
                if (set.Value is not { } written || !set.IsSuccess)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SaveFailedTitle), FailureText(set)));
                    return;
                }
                report = written.Check;
                notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Get(TextKeys.AddressSavedTitle),
                    Text.Format(TextKeys.SavedMessage, string.Join(", ", written.Changed.Count > 0 ? written.Changed : changes.Keys.ToList()))));
                notices.AddRange(written.Warnings.Select(w =>
                    new Notice(NoticeIds.ChangeWarning, NoticeSeverity.Warning, Text.Get(TextKeys.ChangeWarningTitle), w)));
            }
            else
            {
                var check = await _server.CheckAsync(envFile);
                report = check.Value;
                if (report is null)
                {
                    SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.ConfigCheckFailedTitle), FailureText(check)));
                    return;
                }
            }
            ApplyCheck(report);
            notices.Add(report.Valid
                ? new Notice(NoticeIds.Finding, NoticeSeverity.Success, Text.Get(TextKeys.CheckValidTitle), Text.Get(TextKeys.CheckValidMessage))
                : new Notice(NoticeIds.Finding, NoticeSeverity.Error, Text.Get(TextKeys.CheckInvalidTitle), Text.Get(TextKeys.CheckInvalidMessage)));
            notices.AddRange(FindingNotices(report.Errors, NoticeIds.Finding, NoticeSeverity.Error, TextKeys.ConfigErrorTitle));
            notices.AddRange(FindingNotices(report.Warnings, NoticeIds.Finding, NoticeSeverity.Warning, TextKeys.ConfigWarningTitle));
            SetResultNotices(notices);
            _addressInputsFilled = false;
            _shown = await ShowOrNullAsync(envFile);
            FillAddressInputs(_shown, envFile);
            UpdateConsoleUrl();
        }
        finally
        {
            EndBusy();
        }
    }

    // ───────────────────────────── step 4: Windows service ─────────────────────────────

    [ObservableProperty]
    public partial string ServiceStateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool CanInstallService { get; private set; }

    [ObservableProperty]
    public partial bool CanStartService { get; private set; }

    [ObservableProperty]
    public partial bool ServiceRunning { get; private set; }

    partial void OnServiceRunningChanged(bool value) => Steps[(int)SetupStep.Service].IsDone = value;

    /// <summary><c>service install</c> with the environment file (hz-server validates the configuration and keys first).</summary>
    [RelayCommand]
    private async Task InstallServiceAsync()
    {
        if (IsBusy || !RequireEnvFile(out var envFile))
        {
            return;
        }
        var name = _state.ServerServiceName;
        if (!await _dialogs.ConfirmAsync(Text.Get(TextKeys.ServiceInstallConfirmTitle), Text.Format(TextKeys.ServiceInstallConfirmMessage, name, envFile),
            Text.Get(TextKeys.ServiceInstallConfirmAccept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        BeginBusy(Text.Format(TextKeys.BusyInstalling, name));
        try
        {
            var result = await _server.ServiceInstallAsync(envFile, name);
            if (!result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.ServiceInstallFailedTitle, name), FailureText(result)));
                return;
            }
            var notices = new List<Notice>
            {
                new(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.ServiceInstalledTitle, name), result.Output),
            };
            notices.AddRange(result.Warnings.Select(w =>
                new Notice(NoticeIds.ChangeWarning, NoticeSeverity.Warning, Text.Get(TextKeys.ServiceInstallWarningTitle), w)));
            SetResultNotices(notices);
        }
        finally
        {
            EndBusy();
        }
        await RefreshServiceAsync();
    }

    /// <summary><c>service start</c> (a configuration snapshot is recorded first; it waits until the server runs).</summary>
    [RelayCommand]
    private async Task StartServiceAsync()
    {
        if (IsBusy)
        {
            return;
        }
        var name = _state.ServerServiceName;
        if (!await _dialogs.ConfirmAsync(Text.Get(TextKeys.StartConfirmTitle), Text.Format(TextKeys.StartConfirmMessage, name),
            Text.Get(TextKeys.StartConfirmAccept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        BeginBusy(Text.Format(TextKeys.BusyStarting, name));
        try
        {
            var result = await _server.ServiceAsync(ServiceAction.Start, name, _state.ChosenEnvFile);
            if (result.Value is { } report && result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.ServiceStarted, name),
                    report.Snapshot?.Warning is { } warning
                        ? Text.Format(TextKeys.SnapshotWarning, warning)
                        : report.Snapshot?.ShortId is { } id ? Text.Format(TextKeys.SnapshotRecorded, id) : string.Empty));
            }
            else
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.ServiceStartFailed, name), FailureText(result)));
            }
        }
        finally
        {
            EndBusy();
        }
        await RefreshServiceAsync();
        await RefreshAdminAsync();
    }

    // ───────────────────────────── step 5: first admin ─────────────────────────────

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanCreateAdmin))]
    public partial string AdminLoginId { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string AdminDisplayName { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string AdminStateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool HasAdmin { get; private set; }

    partial void OnHasAdminChanged(bool value) => Steps[(int)SetupStep.Admin].IsDone = value;

    public bool CanCreateAdmin => IsIdle && !string.IsNullOrWhiteSpace(AdminLoginId);

    protected override void OnBusyChanged() => OnPropertyChanged(nameof(CanCreateAdmin));

    /// <summary><c>staff add --role admin</c>: the three enrollment words are shown once in a dialog and kept nowhere.</summary>
    [RelayCommand]
    private async Task CreateAdminAsync()
    {
        if (!CanCreateAdmin || !RequireEnvFile(out var envFile))
        {
            return;
        }
        var loginId = AdminLoginId.Trim();
        var displayName = string.IsNullOrWhiteSpace(AdminDisplayName) ? null : AdminDisplayName.Trim();
        BeginBusy(Text.Get(TextKeys.BusyCreatingAdmin));
        try
        {
            var result = await _server.StaffAddAsync(loginId, StaffRole.Admin, displayName, envFile);
            if (result.Value is not { } report || !result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.AdminCreateFailedTitle), FailureText(result)));
                return;
            }
            AdminLoginId = string.Empty;
            AdminDisplayName = string.Empty;
            await _dialogs.ShowOnceAsync(Text.Format(TextKeys.WordsTitle, report.Account.LoginId), Text.Get(TextKeys.WordsAddedMessage),
                report.Words, Text.Get(TextKeys.WordsClose));
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.AdminCreatedTitle, report.Account.LoginId),
                Text.Get(TextKeys.AdminCreatedMessage)));
        }
        finally
        {
            EndBusy();
        }
        await RefreshAdminAsync();
    }

    // ───────────────────────────── step 6: finish ─────────────────────────────

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanOpenConsole))]
    public partial string? ConsoleUrl { get; private set; }

    public bool CanOpenConsole => ConsoleUrl is not null;

    [ObservableProperty]
    public partial string FinishText { get; private set; } = string.Empty;

    [RelayCommand]
    private void OpenConsole()
    {
        if (ConsoleUrl is { } url)
        {
            _shell.OpenConsoleUrl(url);
        }
    }

    [RelayCommand]
    private void OpenOverview() => _navigator.Navigate(MgrPages.Overview);

    // ───────────────────────────── reading the installation ─────────────────────────────

    public Task OnAppearingAsync() => RefreshCoreAsync();

    [RelayCommand]
    private Task RefreshAsync()
    {
        ClearResults();
        return RefreshCoreAsync();
    }

    /// <summary>Reads every step's state: the file, the seal keys, the check, the service and the staff accounts.</summary>
    public async Task RefreshCoreAsync()
    {
        if (IsBusy)
        {
            return;
        }
        BeginBusy(Text.Get(TextKeys.BusySetupReading));
        try
        {
            var status = new List<Notice>();
            if (!_server.IsAvailable)
            {
                status.Add(new Notice(NoticeIds.ServerMissing, NoticeSeverity.Error, Text.Get(TextKeys.ServerMissingTitle),
                    Text.Format(TextKeys.ServerMissingMessage, ToolLocator.ExecutableName(ToolLocator.ServerProgram))));
                SetStatusNotices(status);
                return;
            }
            if (_state.Description is null && (await _server.DescribeAsync()).Value is { } described)
            {
                _state.SetDescription(described);
            }
            BindPlaceholder = _state.Describe("HZ_BIND")?.Default is { Length: > 0 } bind
                ? Text.Format(TextKeys.SettingDefault, bind)
                : string.Empty;

            await RefreshServiceCoreAsync(status);
            var envFile = _state.EnvFile;
            if (string.IsNullOrWhiteSpace(EnvFilePath))
            {
                EnvFilePath = envFile ?? DefaultEnvFile();
            }
            if (!string.Equals(envFile, _addressInputsEnvFile, StringComparison.OrdinalIgnoreCase))
            {
                _addressInputsFilled = false;
            }
            var shown = envFile is not null && File.Exists(envFile) ? await ShowOrNullAsync(envFile) : null;
            _shown = shown;
            ApplyEnvFile(envFile, shown);
            FillAddressInputs(shown, envFile);
            UpdateConsoleUrl();
            if (shown is not null && envFile is not null)
            {
                await RefreshSealCoreAsync(envFile);
                var check = await _server.CheckAsync(envFile);
                if (check.Value is { } report)
                {
                    ApplyCheck(report);
                }
                else
                {
                    ConfigValid = false;
                    AddressStateText = FailureText(check);
                }
            }
            else
            {
                SealReady = false;
                ConfigValid = false;
                SigningKeyText = Text.Get(TextKeys.SigningKeyMissing);
                SigningPublicHalfText = string.Empty;
                PublicKeysText = Text.Get(TextKeys.PublicKeysNone);
                SealStateText = string.Empty;
                AddressStateText = Text.Get(TextKeys.AddressStateUnknown);
            }
            await RefreshAdminCoreAsync(envFile);
            SetStatusNotices(status);
        }
        finally
        {
            EndBusy();
        }
    }

    private async Task RefreshSealAsync()
    {
        if (_state.EnvFile is { } envFile)
        {
            BeginBusy(Text.Get(TextKeys.BusySetupReading));
            try
            {
                await RefreshSealCoreAsync(envFile);
            }
            finally
            {
                EndBusy();
            }
        }
    }

    private async Task RefreshServiceAsync()
    {
        BeginBusy(Text.Get(TextKeys.BusySetupReading));
        try
        {
            var status = new List<Notice>();
            await RefreshServiceCoreAsync(status);
            SetStatusNotices(status);
        }
        finally
        {
            EndBusy();
        }
    }

    private async Task RefreshAdminAsync()
    {
        BeginBusy(Text.Get(TextKeys.BusySetupReading));
        try
        {
            await RefreshAdminCoreAsync(_state.EnvFile);
        }
        finally
        {
            EndBusy();
        }
    }

    private void ApplyEnvFile(string? envFile, ShowReport? shown)
    {
        if (envFile is null)
        {
            EnvFileReady = false;
            EnvFileStateText = Text.Get(TextKeys.EnvFileStateNone);
            return;
        }
        if (shown is null)
        {
            EnvFileReady = false;
            EnvFileStateText = Text.Format(TextKeys.EnvFileStateMissing, envFile);
            return;
        }
        if (!_envInputsFilled)
        {
            UseProduction = ValueOf(shown, "HZ_ENV") is not "development";
            CreateEncryptionKey = true;
            _envInputsFilled = true;
        }
        var missing = RequiredSecrets.Where(name => !IsSet(shown, name)).ToList();
        EnvFileReady = missing.Count == 0;
        EnvFileStateText = missing.Count == 0
            ? Text.Format(TextKeys.EnvFileStateReady, envFile)
            : Text.Format(TextKeys.EnvFileStateIncomplete, envFile, string.Join(", ", missing));
    }

    private void FillAddressInputs(ShowReport? shown, string? envFile)
    {
        if (_addressInputsFilled || shown is null)
        {
            return;
        }
        _fillingAddressInputs = true;
        try
        {
            BindAddress = ValueOf(shown, "HZ_BIND") ?? string.Empty;
            ServerId = ValueOf(shown, "HZ_SERVER_ID") ?? string.Empty;
            WebAuthnRpId = ValueOf(shown, "HZ_WEBAUTHN_RP_ID") ?? string.Empty;
            WebAuthnOrigins = ValueOf(shown, "HZ_WEBAUTHN_ORIGINS") ?? string.Empty;
            CookieSecure = ValueOf(shown, "HZ_COOKIE_SECURE") == "true";
            var proposed = ProposedOriginsForRpId(WebAuthnRpId);
            _proposedWebAuthnOrigins = proposed is not null
                && string.Equals(WebAuthnOrigins.Trim(), proposed, StringComparison.Ordinal)
                ? proposed
                : null;
            _addressInputsEnvFile = envFile;
            _addressInputsFilled = true;
        }
        finally
        {
            _fillingAddressInputs = false;
        }
    }

    private static string? ProposedOriginsForRpId(string? rpId)
    {
        var trimmed = rpId?.Trim();
        if (string.IsNullOrEmpty(trimmed) || !trimmed.Contains('.', StringComparison.Ordinal)
            || trimmed.Contains("://", StringComparison.Ordinal) || trimmed.Contains('/', StringComparison.Ordinal))
        {
            return null;
        }
        return "https://" + trimmed;
    }

    private async Task RefreshSealCoreAsync(string envFile)
    {
        var seal = await _server.SealStatusAsync(envFile);
        if (seal.Value is { } status)
        {
            ApplySeal(status);
        }
        else
        {
            SealReady = false;
            SealStateText = FailureText(seal);
        }
    }

    private void ApplySeal(SealStatus status)
    {
        SealReady = status.Configured && status.Ok;
        var signing = status.SigningKey;
        if (signing is null || string.IsNullOrEmpty(signing.Path))
        {
            SigningKeyText = Text.Get(TextKeys.SigningKeyMissing);
            SigningPublicHalfText = string.Empty;
        }
        else if (!signing.Exists)
        {
            SigningKeyText = Text.Format(TextKeys.SigningKeyFileMissing, signing.Path);
            SigningPublicHalfText = string.Empty;
        }
        else
        {
            SigningKeyText = Text.Format(TextKeys.SigningKeyReady,
                DisplayText.Fingerprint(signing.Fingerprint) is { Length: > 0 } f ? f : Text.Get(TextKeys.NotAvailable), signing.Path);
            SigningPublicHalfText = PublicHalfOf(signing.Path) is { } half ? Text.Format(TextKeys.SigningPublicHalf, half) : string.Empty;
        }
        PublicKeysText = status.PublicKeys.Count == 0
            ? Text.Get(TextKeys.PublicKeysNone)
            : string.Join("\n", status.PublicKeys.Select(PublicKeyLine));
        SealStateText = !status.Configured
            ? Text.Get(TextKeys.SealStateNotConfiguredText)
            : status.Ok
                ? Text.Get(TextKeys.SealStateOkText)
                : Text.Format(TextKeys.SealStateBroken, status.Error ?? "-");
    }

    private string PublicKeyLine(SealPublicKey key)
    {
        if (!key.Exists)
        {
            return Text.Format(TextKeys.KeyFileMissing, key.Path);
        }
        var expiry = key.ExpiresAt is null
            ? Text.Get(TextKeys.KeyNoExpiry)
            : Text.Format(key.ExpiresSoon ? TextKeys.KeyExpiresSoon : TextKeys.KeyExpires, DisplayText.LocalTime(key.ExpiresAt));
        return Text.Format(TextKeys.PublicKeyLine, key.Path,
            DisplayText.Fingerprint(key.Fingerprint) is { Length: > 0 } f ? f : Text.Get(TextKeys.NotAvailable), expiry);
    }

    private void ApplyCheck(CheckReport report)
    {
        ConfigValid = report.Valid;
        var first = report.Errors.FirstOrDefault();
        AddressStateText = report.Valid
            ? Text.Get(TextKeys.AddressStateValid)
            : Text.Format(TextKeys.AddressStateInvalid, first is null ? "-" : (first.Variable is { } v ? v + ": " : string.Empty) + first.Message);
    }

    /// <summary>The service as the service manager knows it (without --env-file, so its own file is reported).</summary>
    private async Task RefreshServiceCoreAsync(List<Notice> status)
    {
        var result = await _server.ManageStatusAsync(_state.ServerServiceName, null);
        _service = result.Value;
        if (_service is not { } current)
        {
            ServiceStateText = FailureText(result);
            CanInstallService = false;
            CanStartService = false;
            ServiceRunning = false;
            UpdateConsoleUrl();
            return;
        }
        var service = current.Service;
        var state = service.DisplayState;
        ServiceStateText = DisplayText.ServiceState(Text, state);
        CanInstallService = service.Supported && service.Error is null && !service.Installed;
        CanStartService = ServiceStates.CanStart(state);
        ServiceRunning = state == ServiceDisplayState.Running;
        UpdateConsoleUrl();
        if (service.Installed && current.EnvFile is { } serviceFile && _state.EnvFile is { } chosen
            && !string.Equals(Path.GetFullPath(serviceFile), Path.GetFullPath(chosen), StringComparison.OrdinalIgnoreCase))
        {
            status.Add(new Notice(NoticeIds.ServiceEnvFileDiffers, NoticeSeverity.Warning, Text.Get(TextKeys.ServiceEnvFileDiffersTitle),
                Text.Format(TextKeys.ServiceEnvFileDiffersMessage, service.Name, serviceFile, chosen)));
        }
        if (!service.Supported)
        {
            status.Add(new Notice(NoticeIds.ServiceUnsupported, NoticeSeverity.Error, Text.Get(TextKeys.ServiceUnsupportedTitle),
                service.Error ?? string.Empty));
        }
        else if (service.Error is { } error)
        {
            status.Add(new Notice(NoticeIds.ServiceQueryFailed, NoticeSeverity.Warning, Text.Get(TextKeys.ServiceQueryFailedTitle), error));
        }
    }

    private void UpdateConsoleUrl()
    {
        var environment = (_shown is not null ? ValueOf(_shown, "HZ_ENV") : null)
            ?? (UseProduction ? "production" : "development");
        ConsoleUrl = _service is { } current
            ? ConsoleUrls.Resolve(_shown, current.Health, environment)
            : null;
        FinishText = ConsoleUrl is { } url
            ? Text.Format(TextKeys.FinishConsoleReady, url)
            : Text.Get(TextKeys.FinishConsoleUnknown);
    }

    /// <summary>The staff accounts, once the service has made its database (a staff command never creates one).</summary>
    private async Task RefreshAdminCoreAsync(string? envFile)
    {
        if (envFile is null || _service?.Service is not { Installed: true })
        {
            HasAdmin = false;
            AdminStateText = Text.Get(TextKeys.AdminStateUnknown);
            return;
        }
        if (_service.RunningVersionDiffers)
        {
            // The running server is another version: its database is left alone (hz-server refuses a schema of
            // another version anyway) until the service runs the program next to the manager.
            HasAdmin = false;
            AdminStateText = Text.Get(TextKeys.StaffSkippedMessage);
            return;
        }
        var staff = await _server.StaffListAsync(envFile);
        if (staff.Value is not { } list)
        {
            HasAdmin = false;
            AdminStateText = FailureText(staff);
            return;
        }
        var now = _time.GetUtcNow();
        var admins = list.Accounts.Where(a => a.IsUsableAdminAt(now)).Select(a => a.LoginId).ToList();
        HasAdmin = admins.Count > 0;
        AdminStateText = HasAdmin ? Text.Format(TextKeys.AdminStateHas, string.Join(", ", admins)) : Text.Get(TextKeys.AdminStateNone);
    }

    // ───────────────────────────── helpers ─────────────────────────────

    private async Task<ShowReport?> ShowOrNullAsync(string envFile) => (await _server.ShowAsync(envFile)).Value;

    private bool RequireEnvFile(out string envFile)
    {
        envFile = _state.EnvFile ?? string.Empty;
        if (envFile.Length > 0 && File.Exists(envFile))
        {
            return true;
        }
        SetResult(new Notice(NoticeIds.NoEnvFile, NoticeSeverity.Warning, Text.Get(TextKeys.SetupNeedsEnvFileTitle),
            Text.Get(TextKeys.SetupNeedsEnvFileMessage)));
        return false;
    }

    /// <summary><c>hz-server.env</c> next to hz-server.exe (else next to the manager).</summary>
    private string DefaultEnvFile()
    {
        var folder = _server.ProgramPath is { } program ? Path.GetDirectoryName(program) : null;
        return Path.Combine(string.IsNullOrEmpty(folder) ? AppContext.BaseDirectory : folder, "hz-server.env");
    }

    private static string HomeOf(string envFile) => Path.GetDirectoryName(Path.GetFullPath(envFile)) ?? AppContext.BaseDirectory;

    /// <summary>hz-server writes the public half of a signing key as <c>&lt;stem&gt;.public.asc</c> next to it.</summary>
    private static string? PublicHalfOf(string keyPath)
    {
        try
        {
            var half = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(keyPath)) ?? string.Empty,
                Path.GetFileNameWithoutExtension(keyPath) + ".public.asc");
            return File.Exists(half) ? half : null;
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return null;
        }
    }

    private bool TryFullPath(string? input, out string path, out string error)
    {
        path = string.Empty;
        error = string.Empty;
        var trimmed = input?.Trim().Trim('"');
        if (string.IsNullOrEmpty(trimmed))
        {
            error = Text.Get(TextKeys.PathRequired);
            return false;
        }
        try
        {
            path = Path.GetFullPath(trimmed);
            return true;
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            error = ex.Message;
            return false;
        }
    }

    private static string? ValueOf(ShowReport shown, string name) =>
        shown.Variables.FirstOrDefault(v => v.Name == name)?.Value;

    private static bool IsSet(ShowReport shown, string name) =>
        shown.Variables.Any(v => v.Name == name && v.Set);

    private static void AddIfChanged(Dictionary<string, string?> changes, ShowReport shown, string name, string input)
    {
        var wanted = string.IsNullOrWhiteSpace(input) ? null : input.Trim();
        if (!string.Equals(ValueOf(shown, name), wanted, StringComparison.Ordinal))
        {
            changes[name] = wanted;
        }
    }

    private string List(IReadOnlyCollection<string> names) => names.Count == 0 ? Text.Get(TextKeys.NoneListed) : string.Join(", ", names);
}
