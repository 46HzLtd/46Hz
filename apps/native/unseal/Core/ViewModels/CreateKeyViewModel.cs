using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>
/// Creating the representative's seal key on the offline key PC, in four steps: the checklist (network off, two USB
/// drives, a paper card); making the key into an empty folder on the first USB drive (<c>hz-unseal generate</c>: a user
/// id and a new passphrase typed twice; hz-unseal writes the five files and checks the key end to end); copying the
/// fingerprint card by hand; and the backup to an empty folder on the second drive (<c>hz-unseal backup</c>: the
/// passphrase once; the copy is compared byte for byte and drilled, which is the practice of that copy). Folders that
/// OneDrive copies off the PC are refused.
/// </summary>
/// <remarks>
/// Three passphrase entries in all (the new one twice, then once for the backup); nothing is kept between them. The
/// password fields are read only in <see cref="GenerateCommand"/> and <see cref="BackupCommand"/>, right before the call,
/// and cleared by that read; the passphrase goes to hz-unseal's standard input and nowhere else.
/// </remarks>
public sealed partial class CreateKeyViewModel : ObservableObject
{
    /// <summary>
    /// The longest user id the screen takes, in UTF-16 units: at most 3 UTF-8 bytes each, so it always stays within
    /// hz-unseal's 256 bytes (MAX_USER_ID_BYTES), whatever script the name is in.
    /// </summary>
    public const int MaxUserIdLength = 85;

    private const string DefaultSecretFile = "secret.asc";

    private readonly UnsealText _text;
    private readonly IUnsealPickers _pickers;
    private readonly UnsealCli _cli;
    private readonly Func<string, string?>? _environment;
    private readonly Func<string, string?> _volumeOf;

    /// <param name="environment">The environment variables OneDrive sets (tests replace them).</param>
    /// <param name="volumeOf">The drive a folder is on (tests replace it); the path's root by default.</param>
    public CreateKeyViewModel(UnsealText text, IUnsealPickers pickers, UnsealCli cli, Func<string, string?>? environment = null,
        Func<string, string?>? volumeOf = null)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _pickers = pickers ?? throw new ArgumentNullException(nameof(pickers));
        _cli = cli ?? throw new ArgumentNullException(nameof(cli));
        _environment = environment;
        _volumeOf = volumeOf ?? (path => Path.GetPathRoot(Path.GetFullPath(path)));
        PickKeyFolderCommand = new AsyncRelayCommand(PickKeyFolderAsync, () => !IsBusy && !IsGenerated);
        GenerateCommand = new AsyncRelayCommand<IPassphraseEntry?>(GenerateAsync, _ => CanGenerate);
        PickBackupFolderCommand = new AsyncRelayCommand(PickBackupFolderAsync, () => !IsBusy && IsGenerated && !IsBackedUp);
        BackupCommand = new AsyncRelayCommand<IPassphraseEntry?>(BackupAsync, _ => CanBackup);
        _text.LocaleChanged += (_, _) => OnPropertyChanged(string.Empty);
    }

    public IAsyncRelayCommand PickKeyFolderCommand { get; }

    /// <summary>Makes the key; its parameter is the step's two password fields.</summary>
    public IAsyncRelayCommand<IPassphraseEntry?> GenerateCommand { get; }

    public IAsyncRelayCommand PickBackupFolderCommand { get; }

    /// <summary>Backs the key up; its parameter is the step's password field.</summary>
    public IAsyncRelayCommand<IPassphraseEntry?> BackupCommand { get; }

    // ── The checklist ──

    [ObservableProperty]
    public partial bool ChecklistConfirmed { get; set; }

    // ── Making the key ──

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle), nameof(CanGenerate), nameof(CanBackup), nameof(CanEditKey), nameof(CanEditBackup))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    [ObservableProperty]
    public partial string BusyText { get; private set; } = string.Empty;

    /// <summary>The empty folder on the first USB drive the key is made into.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasKeyFolder), nameof(CanGenerate), nameof(KeyFolderText))]
    public partial string KeyFolder { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial Notice? KeyFolderNotice { get; private set; }

    /// <summary>The key's name, typed by the representative (it goes into the public key: nothing private).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanGenerate))]
    public partial string UserId { get; set; } = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsGenerated), nameof(CanGenerate), nameof(CanBackup), nameof(CanEditKey), nameof(CanEditBackup), nameof(PrimaryFingerprint),
        nameof(SubkeyFingerprint), nameof(CreatedAtText), nameof(AlgorithmsText), nameof(UserIdText))]
    public partial GenerateResult? Generated { get; private set; }

    [ObservableProperty]
    public partial Notice? CreateNotice { get; private set; }

    public bool HasKeyFolder => KeyFolder.Length > 0;

    public string KeyFolderText => HasKeyFolder ? KeyFolder : Display.None;

    public bool IsGenerated => Generated is not null;

    public bool CanGenerate => !IsBusy && !IsGenerated && HasKeyFolder && UserId.Trim().Length > 0;

    /// <summary>The folder, the name and the passphrase can still be changed (nothing runs, no key is made yet).</summary>
    public bool CanEditKey => !IsBusy && !IsGenerated;

    /// <summary>The rule for the new passphrase, with its least length.</summary>
    public string PassphraseRuleText => _text.Format(UnsealKeys.PassphraseRule, ("min", PassphraseRule.MinChars));

    // ── The fingerprint card ──

    public string PrimaryFingerprint => Display.Fingerprint(Generated?.Fingerprint);

    public string SubkeyFingerprint => Display.Fingerprint(Generated?.EncryptionSubkey);

    public string CreatedAtText => Display.Time(Generated?.CreatedAt);

    public string AlgorithmsText => Generated is { } key ? key.Algorithms.Primary + "\n" + key.Algorithms.Encryption : Display.None;

    public string UserIdText => Generated?.UserId is { Length: > 0 } id ? id : Display.None;

    [ObservableProperty]
    public partial bool CardConfirmed { get; set; }

    // ── The backup ──

    /// <summary>The empty folder on the second USB drive.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasBackupFolder), nameof(CanBackup), nameof(BackupFolderText))]
    public partial string BackupFolder { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial Notice? BackupFolderNotice { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsBackedUp), nameof(CanBackup), nameof(CanEditBackup))]
    public partial BackupResult? BackedUp { get; private set; }

    [ObservableProperty]
    public partial Notice? BackupNotice { get; private set; }

    public bool HasBackupFolder => BackupFolder.Length > 0;

    public string BackupFolderText => HasBackupFolder ? BackupFolder : Display.None;

    public bool IsBackedUp => BackedUp is not null;

    public bool CanBackup => !IsBusy && IsGenerated && !IsBackedUp && HasBackupFolder;

    /// <summary>The backup folder and the passphrase can still be changed (nothing runs, no backup is made yet).</summary>
    public bool CanEditBackup => !IsBusy && IsGenerated && !IsBackedUp;

    partial void OnIsBusyChanged(bool value) => NotifyCommands();

    partial void OnKeyFolderChanged(string value) => GenerateCommand.NotifyCanExecuteChanged();

    partial void OnUserIdChanged(string value) => GenerateCommand.NotifyCanExecuteChanged();

    partial void OnGeneratedChanged(GenerateResult? value) => NotifyCommands();

    partial void OnBackupFolderChanged(string value) => BackupCommand.NotifyCanExecuteChanged();

    partial void OnBackedUpChanged(BackupResult? value) => NotifyCommands();

    /// <summary>Forgets everything (a new run). Files already written stay on the drives.</summary>
    public void Reset()
    {
        ChecklistConfirmed = false;
        KeyFolder = string.Empty;
        KeyFolderNotice = null;
        UserId = string.Empty;
        Generated = null;
        CreateNotice = null;
        CardConfirmed = false;
        BackupFolder = string.Empty;
        BackupFolderNotice = null;
        BackedUp = null;
        BackupNotice = null;
    }

    private void NotifyCommands()
    {
        PickKeyFolderCommand.NotifyCanExecuteChanged();
        GenerateCommand.NotifyCanExecuteChanged();
        PickBackupFolderCommand.NotifyCanExecuteChanged();
        BackupCommand.NotifyCanExecuteChanged();
    }

    private async Task PickKeyFolderAsync()
    {
        if (await _pickers.PickFolderAsync(PickedFolder.KeyDrive) is not { } folder)
        {
            return;
        }
        KeyFolderNotice = FolderProblem(folder, otherDrive: null);
        KeyFolder = KeyFolderNotice is null ? Path.GetFullPath(folder) : string.Empty;
    }

    private async Task PickBackupFolderAsync()
    {
        if (await _pickers.PickFolderAsync(PickedFolder.BackupDrive) is not { } folder)
        {
            return;
        }
        BackupFolderNotice = FolderProblem(folder, otherDrive: KeyFolder);
        BackupFolder = BackupFolderNotice is null ? Path.GetFullPath(folder) : string.Empty;
    }

    /// <summary>
    /// Why a folder cannot hold the key files: copied to OneDrive, not empty (hz-unseal writes only into an empty or new
    /// folder), or on the same drive as the first copy.
    /// </summary>
    private Notice? FolderProblem(string folder, string? otherDrive)
    {
        if (SyncedFolders.IsSynced(folder, _environment))
        {
            return new Notice(NoticeSeverity.Error, _text.CreateFolderSynced);
        }
        try
        {
            if (Directory.Exists(folder) && Directory.EnumerateFileSystemEntries(folder).Any())
            {
                return new Notice(NoticeSeverity.Error, _text.CreateFolderNotEmpty);
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return new Notice(NoticeSeverity.Error, _text.ErrorIo, details: ex.Message);
        }
        if (!string.IsNullOrEmpty(otherDrive)
            && string.Equals(_volumeOf(folder), _volumeOf(otherDrive), StringComparison.OrdinalIgnoreCase))
        {
            return new Notice(NoticeSeverity.Error, _text.CreateSameDrive);
        }
        return null;
    }

    private async Task GenerateAsync(IPassphraseEntry? entry)
    {
        if (entry is null || !CanGenerate)
        {
            return;
        }
        // Read right before the call; the read clears both fields.
        var input = entry.Take();
        CreateNotice = null;
        if (PassphraseRule.CharCount(input.Passphrase) < PassphraseRule.MinChars)
        {
            CreateNotice = new Notice(NoticeSeverity.Error, _text.Format(UnsealKeys.PassphraseTooShort, ("min", PassphraseRule.MinChars)));
            return;
        }
        if (!string.Equals(input.Passphrase, input.Repeat, StringComparison.Ordinal))
        {
            CreateNotice = new Notice(NoticeSeverity.Error, _text.PassphraseMismatch);
            return;
        }
        IsBusy = true;
        BusyText = _text.CreateGenerating;
        try
        {
            var result = await _cli.GenerateAsync(KeyFolder, UserId.Trim(), input.Passphrase, input.Repeat!);
            if (!result.IsSuccess)
            {
                CreateNotice = Notices.For(_text, result);
                return;
            }
            Generated = result.Value;
            CreateNotice = new Notice(NoticeSeverity.Success, _text.Format(UnsealKeys.CreateGenerated, ("path", KeyFolder)));
        }
        finally
        {
            IsBusy = false;
            BusyText = string.Empty;
        }
    }

    private async Task BackupAsync(IPassphraseEntry? entry)
    {
        if (entry is null || !CanBackup || Generated is not { } key)
        {
            return;
        }
        // Read right before the call; the read clears the field.
        var passphrase = entry.Take().Passphrase;
        BackupNotice = null;
        if (passphrase.Length == 0)
        {
            BackupNotice = new Notice(NoticeSeverity.Error, _text.ErrorPassphraseMissing);
            return;
        }
        IsBusy = true;
        BusyText = _text.CreateBackingUp;
        try
        {
            // The secret key where the first copy was made (a bare name from hz-unseal, else its fixed one).
            var name = Path.GetFileName(key.Files.Secret);
            var secret = Path.Combine(KeyFolder, string.IsNullOrEmpty(name) ? DefaultSecretFile : name);
            var result = await _cli.BackupAsync(secret, BackupFolder, passphrase);
            if (!result.IsSuccess)
            {
                BackupNotice = Notices.For(_text, result);
                return;
            }
            BackedUp = result.Value;
            BackupNotice = new Notice(NoticeSeverity.Success, _text.CreateBackedUp,
                result.Value!.TransferCopy == "WRITTEN" ? _text.CreateTransferWritten : null);
        }
        finally
        {
            IsBusy = false;
            BusyText = string.Empty;
        }
    }
}
