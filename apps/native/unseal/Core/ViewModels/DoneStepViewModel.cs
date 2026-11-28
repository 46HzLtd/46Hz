using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>
/// The last step. After a bundle or a practice: where the documents are (they stay) and to put the key away; nothing
/// else is left of the run, since hz-unseal opened everything in memory. After creating the key: what both drives hold
/// and what alone leaves the PC.
/// </summary>
public sealed partial class DoneStepViewModel : ObservableObject
{
    private readonly UnsealText _text;
    private readonly SessionContext _context;
    private readonly IShellLauncher _shell;

    public DoneStepViewModel(UnsealText text, SessionContext context, IShellLauncher shell)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _context = context ?? throw new ArgumentNullException(nameof(context));
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        OpenResultsCommand = new RelayCommand(() => _shell.OpenFolder(ResultsFolder ?? string.Empty), () => HasResults);
        _text.LocaleChanged += (_, _) => OnPropertyChanged(string.Empty);
    }

    public IRelayCommand OpenResultsCommand { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasResults), nameof(ResultsKeptText))]
    public partial string? ResultsFolder { get; private set; }

    /// <summary>The run made the key (the screen lists the files on both drives).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsUnseal))]
    public partial bool IsCreate { get; private set; }

    /// <summary>The run opened a bundle or practised (the screen says to put the key away).</summary>
    public bool IsUnseal => !IsCreate;

    public bool HasResults => !string.IsNullOrEmpty(ResultsFolder);

    public string ResultsKeptText => HasResults ? _text.Format(UnsealKeys.DoneResultsKept, ("path", ResultsFolder)) : string.Empty;

    partial void OnResultsFolderChanged(string? value) => OpenResultsCommand.NotifyCanExecuteChanged();

    /// <summary>Entering the step: what the run left (the result folder of a bundle).</summary>
    public void Prepare()
    {
        IsCreate = _context.Mode == WizardMode.CreateKey;
        ResultsFolder = _context.Current?.OutputFolder;
    }

    public void Reset()
    {
        ResultsFolder = null;
        IsCreate = false;
    }
}
