using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Unseal.Core.Localization;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>
/// The practice, the restore drill on any copy of the key: the representative types the passphrase, and hz-unseal
/// (<c>practice</c>) seals sample records (documentation values, a throwaway stamp) to the key's own public half, opens
/// and verifies them in memory exactly as it opens real ones, and checks that the OpenSSL emergency copy beside the key
/// holds the same key. It writes nothing. Passing proves the key file, the passphrase, the emergency copy and the tool.
/// </summary>
/// <remarks>The password field is read only in <see cref="RunCommand"/>, right before the call, and cleared by that read.</remarks>
public sealed partial class PracticeStepViewModel : ObservableObject
{
    private readonly UnsealText _text;
    private readonly SessionContext _context;
    private readonly Cli.UnsealCli _cli;

    public PracticeStepViewModel(UnsealText text, SessionContext context, Cli.UnsealCli cli)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _context = context ?? throw new ArgumentNullException(nameof(context));
        _cli = cli ?? throw new ArgumentNullException(nameof(cli));
        RunCommand = new AsyncRelayCommand<IPassphraseEntry?>(RunAsync, _ => !IsBusy && !Succeeded);
        _context.KeyChanged += (_, _) => Reset();
        _text.LocaleChanged += (_, _) => OnPropertyChanged(string.Empty);
    }

    /// <summary>Runs the drill; its parameter is the step's password field.</summary>
    public IAsyncRelayCommand<IPassphraseEntry?> RunCommand { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    [ObservableProperty]
    public partial string BusyText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool Succeeded { get; private set; }

    [ObservableProperty]
    public partial Notice? Notice { get; private set; }

    partial void OnIsBusyChanged(bool value) => RunCommand.NotifyCanExecuteChanged();

    partial void OnSucceededChanged(bool value) => RunCommand.NotifyCanExecuteChanged();

    public void Reset()
    {
        Succeeded = false;
        Notice = null;
    }

    private async Task RunAsync(IPassphraseEntry? entry)
    {
        if (entry is null || _context.Current is not { SecretFile: { } secretFile })
        {
            return;
        }
        // Read right before the call; the read clears the field.
        var passphrase = entry.Take().Passphrase;
        Notice = null;
        if (passphrase.Length == 0)
        {
            Notice = new Notice(NoticeSeverity.Error, _text.PracticeFailed, _text.ErrorPassphraseMissing);
            return;
        }
        IsBusy = true;
        BusyText = _text.PracticeOpening;
        try
        {
            var result = await _cli.PracticeAsync(secretFile, passphrase);
            if (!result.IsSuccess)
            {
                var why = Notices.For(_text, result);
                Notice = new Notice(NoticeSeverity.Error, _text.PracticeFailed, why.Title, why.Details);
                return;
            }
            Succeeded = true;
            Notice = new Notice(NoticeSeverity.Success, _text.PracticeSuccess,
                _text.Format(UnsealKeys.PracticeFormat, ("format", string.Join(", ", result.Value!.Formats))));
        }
        finally
        {
            IsBusy = false;
            BusyText = string.Empty;
        }
    }
}
