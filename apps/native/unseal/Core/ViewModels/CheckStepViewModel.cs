using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>One item's result of <c>open --bundle</c>.</summary>
public sealed class CheckItemRow
{
    public CheckItemRow(UnsealText text, BundleItemStatus status, BundleInfoItem? item)
    {
        ArgumentNullException.ThrowIfNull(text);
        Status = status ?? throw new ArgumentNullException(nameof(status));
        var kind = item?.Kind ?? status.Kind;
        PositionText = status.Position.ToString(text.Culture);
        KindText = string.IsNullOrEmpty(kind) ? status.ItemId : text.ForCode("unseal.item.kind.", kind);
        TargetText = item is null ? string.Empty : text.ForCode("unseal.item.target.", item.TargetType) + " " + item.TargetId;
        StatusText = text.ForCode("unseal.item.status.", status.Status);
        Problem = Matches ? string.Empty : text.ForCode("unseal.error.", status.Code, UnsealKeys.ErrorUnknown);
        AccessibleText = Problem.Length == 0
            ? text.Format(UnsealKeys.ItemAccessible, ("position", PositionText), ("kind", KindText), ("target", TargetText), ("status", StatusText))
            : text.Format(UnsealKeys.ItemAccessibleProblem, ("position", PositionText), ("kind", KindText), ("target", TargetText),
                ("status", StatusText), ("problem", Problem));
    }

    public BundleItemStatus Status { get; }

    public bool Matches => Status.Status == "MATCH";

    public string PositionText { get; }

    public string KindText { get; }

    public string TargetText { get; }

    public string StatusText { get; }

    /// <summary>Why it does not match, in the app's words (empty for a match).</summary>
    public string Problem { get; }

    public string AccessibleText { get; }
}

/// <summary>One written file: what it is and its name in the result folder.</summary>
public sealed record WrittenFileRow(string Label, string FileName);

/// <summary>
/// Step 3 of a bundle: the representative types the key's passphrase once, and hz-unseal opens every item in memory with
/// one unlock (<c>open --bundle</c>), checks each against the signed manifest and, only when all match, writes the
/// verified records, the provision record, the draft Art. 18(5) request and the receipt into the result folder (never
/// over a file); for a person who asked for their own records, the verified records and one answer to them. The folder is chosen here; a new one under Documents is suggested.
/// </summary>
/// <remarks>
/// The password field is read only in <see cref="RunCommand"/>, right before the call, and cleared by that read; the
/// passphrase goes to hz-unseal's standard input and nowhere else (no property, notice or log holds it).
/// </remarks>
public sealed partial class CheckStepViewModel : ObservableObject
{

    private readonly UnsealText _text;
    private readonly SessionContext _context;
    private readonly IUnsealPickers _pickers;
    private readonly UnsealCli _cli;
    private readonly IShellLauncher _shell;
    private readonly Func<string> _documentsFolder;
    private readonly Func<string, string?>? _environment;

    public CheckStepViewModel(UnsealText text, SessionContext context, IUnsealPickers pickers, UnsealCli cli, IShellLauncher shell,
        Func<string> documentsFolder, Func<string, string?>? environment = null)
    {
        _environment = environment;
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _context = context ?? throw new ArgumentNullException(nameof(context));
        _pickers = pickers ?? throw new ArgumentNullException(nameof(pickers));
        _cli = cli ?? throw new ArgumentNullException(nameof(cli));
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        _documentsFolder = documentsFolder ?? throw new ArgumentNullException(nameof(documentsFolder));
        DocumentLanguages = UnsealText.SupportedLocales.Select(locale => new LanguageOption(locale, text.LanguageName(locale))).ToList();
        ChangeFolderCommand = new AsyncRelayCommand(ChangeFolderAsync, () => !IsBusy && !Succeeded);
        RunCommand = new AsyncRelayCommand<IPassphraseEntry?>(RunAsync, _ => CanRun);
        OpenFolderCommand = new RelayCommand(() => _shell.OpenFolder(OutputFolder), () => Succeeded);
        _context.KeyChanged += (_, _) => Reset();
        _context.BundleChanged += (_, _) => Reset();
        _text.LocaleChanged += (_, _) => OnPropertyChanged(string.Empty);
    }

    /// <summary>What to do with the files: print them for the agency, or send them to the person whose records they are.</summary>
    public string NextSteps => _context.Current?.Bundle?.Request.IsOwnRecords == true ? _text.CheckAnswerNextSteps : _text.CheckNextSteps;

    public IAsyncRelayCommand ChangeFolderCommand { get; }

    /// <summary>Opens the bundle; its parameter is the step's password field.</summary>
    public IAsyncRelayCommand<IPassphraseEntry?> RunCommand { get; }

    public IRelayCommand OpenFolderCommand { get; }

    /// <summary>The documents go to Korean agencies: Korean first, English and Chinese on request.</summary>
    public IReadOnlyList<LanguageOption> DocumentLanguages { get; }

    [ObservableProperty]
    public partial int DocumentLanguageIndex { get; set; }

    public ObservableCollection<CheckItemRow> Results { get; } = [];

    public ObservableCollection<WrittenFileRow> Files { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanRun), nameof(OutputSynced))]
    public partial string OutputFolder { get; private set; } = string.Empty;

    /// <summary>The chosen folder is copied to OneDrive: the screen warns (the records hold addresses in clear).</summary>
    public bool OutputSynced => SyncedFolders.IsSynced(OutputFolder, _environment);

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle), nameof(CanRun))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanRun), nameof(CanChangeSettings))]
    public partial bool Succeeded { get; private set; }

    [ObservableProperty]
    public partial Notice? Notice { get; private set; }

    [ObservableProperty]
    public partial string BundleSha256 { get; private set; } = string.Empty;

    public bool CanRun =>
        !IsBusy && !Succeeded && OutputFolder.Length > 0 && _context.Current is { Bundle: not null, SecretFile: not null };

    public bool CanChangeSettings => !Succeeded;

    public bool HasResults => Results.Count > 0;

    partial void OnIsBusyChanged(bool value) => NotifyCommands();

    partial void OnSucceededChanged(bool value) => NotifyCommands();

    partial void OnOutputFolderChanged(string value) => RunCommand.NotifyCanExecuteChanged();

    /// <summary>Entering the step: suggests a result folder that does not exist yet (a folder already chosen stays).</summary>
    public void Prepare()
    {
        if (Succeeded || OutputFolder.Length > 0)
        {
            return;
        }
        OutputFolder = SuggestFolder();
        RunCommand.NotifyCanExecuteChanged();
    }

    public void Reset()
    {
        Results.Clear();
        Files.Clear();
        OnPropertyChanged(nameof(HasResults));
        Notice = null;
        Succeeded = false;
        BundleSha256 = string.Empty;
        OutputFolder = string.Empty;
        DocumentLanguageIndex = 0;
    }

    private void NotifyCommands()
    {
        ChangeFolderCommand.NotifyCanExecuteChanged();
        RunCommand.NotifyCanExecuteChanged();
        OpenFolderCommand.NotifyCanExecuteChanged();
    }

    /// <summary>Documents\46Hz 제공 문서\&lt;document number&gt;, with " (2)", " (3)" while that folder exists.</summary>
    private string SuggestFolder()
    {
        var number = _context.Current?.Bundle?.Request.DocumentNumber ?? string.Empty;
        var parent = Path.Combine(_documentsFolder(), Display.SafeFolderName(_text.CheckDefaultFolder, "46Hz"));
        var name = Display.SafeFolderName(number, "bundle");
        var candidate = Path.Combine(parent, name);
        for (var n = 2; Directory.Exists(candidate) || File.Exists(candidate); n++)
        {
            candidate = Path.Combine(parent, $"{name} ({n})");
        }
        return candidate;
    }

    private async Task ChangeFolderAsync()
    {
        if (await _pickers.PickFolderAsync(PickedFolder.Results) is { } folder)
        {
            OutputFolder = folder;
        }
    }

    private async Task RunAsync(IPassphraseEntry? entry)
    {
        if (entry is null
            || _context.Current is not { Bundle: { } bundle, BundleFile: { } bundleFile, SecretFile: { } secretFile } session
            || _context.SignerFile is not { } signer)
        {
            return;
        }
        // Read right before the call; the read clears the field.
        var passphrase = entry.Take().Passphrase;
        Notice = null;
        Results.Clear();
        Files.Clear();
        OnPropertyChanged(nameof(HasResults));
        if (passphrase.Length == 0)
        {
            Notice = new Notice(NoticeSeverity.Error, _text.ErrorPassphraseMissing);
            return;
        }
        IsBusy = true;
        try
        {
            var locale = DocumentLanguages[Math.Clamp(DocumentLanguageIndex, 0, DocumentLanguages.Count - 1)].Locale;
            var result = await _cli.OpenBundleAsync(bundleFile, signer, secretFile, OutputFolder, locale, passphrase);
            var items = bundle.Items.ToDictionary(item => item.Position);
            foreach (var status in result.Value?.Items ?? [])
            {
                Results.Add(new CheckItemRow(_text, status, items.GetValueOrDefault(status.Position)));
            }
            if (!result.IsSuccess)
            {
                var problem = Notices.For(_text, result);
                // Items that do not match: nothing was written. A refusal before any item (a wrong passphrase, a file
                // already in the folder) is told as itself.
                Notice = result.Value is { Items.Count: > 0 }
                    ? new Notice(NoticeSeverity.Error, _text.CheckFailed, problem.Title, problem.Details)
                    : problem;
                return;
            }
            var written = result.Value!;
            BundleSha256 = written.BundleSha256;
            var ownRecords = bundle.Request.IsOwnRecords;
            if (written.Files is { } files)
            {
                Files.Add(new WrittenFileRow(ownRecords ? _text.CheckAnswer : _text.CheckProvision, files.Provision));
                if (files.Request is { } request)
                {
                    Files.Add(new WrittenFileRow(_text.CheckRequest, request));
                }
                if (files.Receipt is { } receipt)
                {
                    Files.Add(new WrittenFileRow(_text.CheckReceipt, receipt));
                }
                Files.Add(new WrittenFileRow(
                    _text.Format(UnsealKeys.CheckRecords, ("count", files.Records.Count)),
                    string.Join(", ", files.Records)));
            }
            session.OutputFolder = OutputFolder;
            Succeeded = true;
            OnPropertyChanged(nameof(NextSteps));
            var title = _text.Format(UnsealKeys.CheckSuccess, ("count", written.Items.Count));
            var others = written.Items.Where(item => item.OthersWriting).Select(item => item.Position.ToString(_text.Culture)).ToList();
            // An old copy of a deleted letter may hold what others wrote under it: left out for the person, but an authority's
            // paper that names the letter does not name that either.
            var keep = ownRecords ? _text.CheckAnswerWarning : _text.CheckRecordsWarning;
            var othersKey = ownRecords ? UnsealKeys.CheckOthersWriting : UnsealKeys.CheckOthersWritingAgency;
            Notice = others.Count > 0
                ? new Notice(NoticeSeverity.Warning, title, _text.Format(othersKey, ("positions", string.Join(", ", others))) + "\n" + keep)
                : new Notice(NoticeSeverity.Success, title, keep);
        }
        finally
        {
            IsBusy = false;
            OnPropertyChanged(nameof(HasResults));
        }
    }
}
