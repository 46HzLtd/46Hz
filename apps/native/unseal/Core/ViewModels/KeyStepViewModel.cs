using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>
/// Step 1 of a bundle or a practice: the representative's secret key file on the USB drive is described by hz-unseal
/// (<c>key-info</c>, no passphrase: a damaged, unprotected or classical file is refused there), and its fingerprint is
/// compared with the paper card. The app never copies or reads the file itself. In bundle mode the server stamp's public
/// key is read by hz-unseal and its fingerprint compared with the paper too.
/// </summary>
public sealed partial class KeyStepViewModel : ObservableObject
{
    private readonly UnsealText _text;
    private readonly SessionContext _context;
    private readonly IUnsealPickers _pickers;
    private readonly UnsealCli _cli;
    private readonly TimeProvider _time;

    public KeyStepViewModel(UnsealText text, SessionContext context, IUnsealPickers pickers, UnsealCli cli, TimeProvider time)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _context = context ?? throw new ArgumentNullException(nameof(context));
        _pickers = pickers ?? throw new ArgumentNullException(nameof(pickers));
        _cli = cli ?? throw new ArgumentNullException(nameof(cli));
        _time = time ?? throw new ArgumentNullException(nameof(time));
        PickSecretCommand = new AsyncRelayCommand(PickSecretAsync, () => !IsBusy);
        PickSignerCommand = new AsyncRelayCommand(PickSignerAsync, () => !IsBusy);
        _text.LocaleChanged += (_, _) => OnPropertyChanged(string.Empty);
    }

    public IAsyncRelayCommand PickSecretCommand { get; }

    public IAsyncRelayCommand PickSignerCommand { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle), nameof(IsReady))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    [ObservableProperty]
    public partial string BusyText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string? SecretFile { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSecretKey), nameof(SecretFingerprint), nameof(SecretUserIds), nameof(SecretSubkey),
        nameof(SecretExpires), nameof(SecretExpiresSoon), nameof(HasSecretExpiresSoon), nameof(IsReady), nameof(PickSecretText))]
    public partial SecretKeyInfo? SecretKey { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsReady))]
    public partial bool SecretConfirmed { get; set; }

    [ObservableProperty]
    public partial Notice? SecretNotice { get; private set; }

    [ObservableProperty]
    public partial string? SignerFile { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSigner), nameof(SignerFingerprintText), nameof(IsReady), nameof(PickSignerText))]
    public partial string? SignerFingerprint { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsReady))]
    public partial bool SignerConfirmed { get; set; }

    [ObservableProperty]
    public partial Notice? SignerNotice { get; private set; }

    /// <summary>The server stamp is needed for a bundle, not for the practice (its samples have their own throwaway stamp).</summary>
    public bool ShowSigner => _context.Mode == WizardMode.Bundle;

    public bool HasSecretKey => SecretKey is not null;

    public bool HasSigner => SignerFingerprint is not null;

    public string SecretFingerprint => Display.Fingerprint(SecretKey?.Fingerprint);

    public string SecretUserIds => SecretKey is { UserIds.Count: > 0 } key ? string.Join('\n', key.UserIds) : Display.None;

    public string SecretSubkey => Display.Fingerprint(SecretKey?.EncryptionSubkey);

    /// <summary>When the key expires, as hz-seal counts it; keys hz-unseal makes never do.</summary>
    public string SecretExpires => Display.Parse(SecretKey?.ExpiresAt) is { } at ? Display.Date(at) : _text.KeyNever;

    public string SecretExpiresSoon =>
        Display.Parse(SecretKey?.ExpiresAt) is { } at && at - _time.GetUtcNow() <= TimeSpan.FromDays(90)
            ? _text.Format(UnsealKeys.KeyExpiresSoon, ("date", Display.Date(at)))
            : string.Empty;

    public bool HasSecretExpiresSoon => SecretExpiresSoon.Length > 0;

    public string SignerFingerprintText => Display.Fingerprint(SignerFingerprint);

    public string PickSecretText => HasSecretKey ? _text.KeyChange : _text.KeyPickSecret;

    public string PickSignerText => HasSigner ? _text.KeyChange : _text.KeyPickSigner;

    /// <summary>Both fingerprints compared with the paper (the stamp only in bundle mode), and nothing running.</summary>
    public bool IsReady =>
        !IsBusy && HasSecretKey && SecretConfirmed && (!ShowSigner || (HasSigner && SignerConfirmed));

    partial void OnIsBusyChanged(bool value)
    {
        PickSecretCommand.NotifyCanExecuteChanged();
        PickSignerCommand.NotifyCanExecuteChanged();
    }

    /// <summary>Re-reads every shown value (the mode decides whether the stamp is asked for).</summary>
    public void Refresh() => OnPropertyChanged(string.Empty);

    /// <summary>Forgets everything shown (a new session).</summary>
    public void Reset()
    {
        SecretFile = null;
        SecretKey = null;
        SecretConfirmed = false;
        SecretNotice = null;
        SignerFile = null;
        SignerFingerprint = null;
        SignerConfirmed = false;
        SignerNotice = null;
        OnPropertyChanged(nameof(ShowSigner));
    }

    private async Task PickSecretAsync()
    {
        if (_context.Current is not { } session)
        {
            return;
        }
        var file = await _pickers.PickFileAsync(PickedFile.SecretKey);
        if (file is null)
        {
            return;
        }
        IsBusy = true;
        BusyText = _text.HomeChecking;
        SecretNotice = null;
        try
        {
            // Another file: whatever later steps did with the earlier key starts over.
            session.ClearKey();
            SecretKey = null;
            SecretFile = null;
            SecretConfirmed = false;
            _context.OnKeyChanged();

            var result = await _cli.KeyInfoAsync(file);
            if (!result.IsSuccess)
            {
                SecretNotice = Notices.For(_text, result);
                return;
            }
            session.SecretFile = file;
            session.Key = result.Value;
            SecretFile = file;
            SecretKey = result.Value;
        }
        finally
        {
            IsBusy = false;
            BusyText = string.Empty;
        }
    }

    private async Task PickSignerAsync()
    {
        var file = await _pickers.PickFileAsync(PickedFile.SignerKey);
        if (file is null)
        {
            return;
        }
        IsBusy = true;
        BusyText = _text.HomeChecking;
        SignerNotice = null;
        try
        {
            SignerFingerprint = null;
            SignerFile = null;
            SignerConfirmed = false;
            var result = await _cli.SignerCheckAsync(file);
            if (!result.IsSuccess)
            {
                // No stamp now: a bundle checked with the earlier one is checked again.
                _context.SetSigner(null, null);
                SignerNotice = Notices.For(_text, result);
                return;
            }
            _context.SetSigner(file, result.Value!.Fingerprint);
            SignerFile = file;
            SignerFingerprint = result.Value.Fingerprint;
        }
        finally
        {
            IsBusy = false;
            BusyText = string.Empty;
        }
    }
}
