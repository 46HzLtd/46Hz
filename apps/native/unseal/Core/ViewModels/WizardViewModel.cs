using System.Collections.ObjectModel;
using System.ComponentModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>The screens of the wizard.</summary>
public enum WizardStep
{
    Home,
    Key,
    Bundle,
    Check,
    Practice,
    Checklist,
    Create,
    Card,
    Backup,
    Done,
}

public enum StepState
{
    Upcoming,
    Current,
    Done,
}

/// <summary>One step of the step bar: its number, its name and whether it is behind, at or ahead of the current one.</summary>
public sealed partial class StepItem : ObservableObject
{
    private readonly UnsealText _text;
    private readonly string _titleKey;
    private readonly int _total;

    public StepItem(UnsealText text, WizardStep step, int number, int total, string titleKey)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        Step = step;
        Number = number;
        _total = total;
        _titleKey = titleKey;
    }

    public WizardStep Step { get; }

    public int Number { get; }

    public string NumberText => Number.ToString(_text.Culture);

    public string Title => _text.Get(_titleKey);

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsCurrent), nameof(IsDone), nameof(IsUpcoming), nameof(AccessibleText))]
    public partial StepState State { get; set; }

    public bool IsCurrent => State == StepState.Current;

    public bool IsDone => State == StepState.Done;

    public bool IsUpcoming => State == StepState.Upcoming;

    /// <summary>The last step (no connector after it in the step bar).</summary>
    public bool IsLast => Number == _total;

    /// <summary>The step for a screen reader, with its place and whether it is done, current or to come.</summary>
    public string AccessibleText =>
        _text.Format(UnsealKeys.StepProgress, ("current", Number), ("total", _total), ("name", Title), ("state", State switch
        {
            StepState.Current => _text.StepStateCurrent,
            StepState.Done => _text.StepStateDone,
            _ => _text.StepStateUpcoming,
        }));

    public void Refresh() => OnPropertyChanged(string.Empty);
}

/// <summary>
/// The wizard: the start screen, then the steps of the chosen mode (bundle: keys, open, check, done; practice: keys,
/// practice, done; create key: checklist, make, card, backup, done), the step bar, Back and Next. The app keeps nothing
/// to wipe (hz-unseal reads the key where it lies and opens everything in memory), so leaving early only waits while
/// hz-unseal runs. Every rule stays in hz-unseal; this only moves between the steps.
/// </summary>
public sealed partial class WizardViewModel : ObservableObject
{
    private readonly IUnsealDialogs _dialogs;

    public WizardViewModel(UnsealText text, UnsealCli cli, IUnsealPickers pickers, IUnsealDialogs dialogs, IShellLauncher shell,
        INetworkProbe network, TimeProvider time, Func<string> documentsFolder, string? temporaryRoot = null,
        Func<string, string?>? environment = null, Func<string, string?>? volumeOf = null)
    {
        Text = text ?? throw new ArgumentNullException(nameof(text));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        Home = new HomeViewModel(text, cli, network, temporaryRoot);
        Context = new SessionContext();
        Key = new KeyStepViewModel(text, Context, pickers, cli, time);
        Bundle = new BundleStepViewModel(text, Context, pickers, cli);
        Check = new CheckStepViewModel(text, Context, pickers, cli, shell, documentsFolder, environment);
        Practice = new PracticeStepViewModel(text, Context, cli);
        Create = new CreateKeyViewModel(text, pickers, cli, environment, volumeOf);
        Done = new DoneStepViewModel(text, Context, shell);

        StartBundleCommand = new RelayCommand(() => Start(WizardMode.Bundle), () => Home.CanStart);
        StartPracticeCommand = new RelayCommand(() => Start(WizardMode.Practice), () => Home.CanStart);
        StartCreateKeyCommand = new RelayCommand(() => Start(WizardMode.CreateKey), () => Home.CanStart);
        NextCommand = new RelayCommand(Next, () => CanGoNext);
        BackCommand = new RelayCommand(Back, () => CanGoBack);
        // Not while hz-unseal runs: its answer belongs to the step that asked.
        StartOverCommand = new RelayCommand(StartOver, () => !IsBusy);

        foreach (INotifyPropertyChanged child in new INotifyPropertyChanged[] { Home, Key, Bundle, Check, Practice, Create, Done })
        {
            child.PropertyChanged += (_, _) => UpdateNavigation();
        }
        Text.LocaleChanged += (_, _) =>
        {
            foreach (var item in Steps)
            {
                item.Refresh();
            }
            OnPropertyChanged(string.Empty);
        };
    }

    public UnsealText Text { get; }

    public SessionContext Context { get; }

    public HomeViewModel Home { get; }

    public KeyStepViewModel Key { get; }

    public BundleStepViewModel Bundle { get; }

    public CheckStepViewModel Check { get; }

    public PracticeStepViewModel Practice { get; }

    public CreateKeyViewModel Create { get; }

    public DoneStepViewModel Done { get; }

    public IRelayCommand StartBundleCommand { get; }

    public IRelayCommand StartPracticeCommand { get; }

    public IRelayCommand StartCreateKeyCommand { get; }

    public IRelayCommand NextCommand { get; }

    public IRelayCommand BackCommand { get; }

    public IRelayCommand StartOverCommand { get; }

    /// <summary>The step bar of the current mode.</summary>
    public ObservableCollection<StepItem> Steps { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsHome), nameof(IsKey), nameof(IsBundle), nameof(IsCheck), nameof(IsPractice), nameof(IsChecklist),
        nameof(IsCreate), nameof(IsCard), nameof(IsBackup), nameof(IsDone), nameof(IsCreateFlow), nameof(ShowStepBar), nameof(ShowFooter),
        nameof(ShowBack), nameof(ShowNext), nameof(CanGoBack), nameof(CanGoNext), nameof(StepTitle))]
    public partial WizardStep Step { get; private set; }

    public bool IsHome => Step == WizardStep.Home;

    public bool IsKey => Step == WizardStep.Key;

    public bool IsBundle => Step == WizardStep.Bundle;

    public bool IsCheck => Step == WizardStep.Check;

    public bool IsPractice => Step == WizardStep.Practice;

    public bool IsChecklist => Step == WizardStep.Checklist;

    public bool IsCreate => Step == WizardStep.Create;

    public bool IsCard => Step == WizardStep.Card;

    public bool IsBackup => Step == WizardStep.Backup;

    public bool IsDone => Step == WizardStep.Done;

    /// <summary>One of the four steps of creating a key (one screen shows whichever is current).</summary>
    public bool IsCreateFlow => Step is WizardStep.Checklist or WizardStep.Create or WizardStep.Card or WizardStep.Backup;

    /// <summary>The step bar belongs to the steps, not to the start screen.</summary>
    public bool ShowStepBar => Step != WizardStep.Home;

    /// <summary>The footer (Start over, Back, Next) too, except on the last step, which offers "Start over" itself.</summary>
    public bool ShowFooter => Step is not (WizardStep.Home or WizardStep.Done);

    public bool ShowBack =>
        Step is WizardStep.Bundle or WizardStep.Check or WizardStep.Practice or WizardStep.Create or WizardStep.Card or WizardStep.Backup;

    public bool ShowNext => Step is not (WizardStep.Home or WizardStep.Done);

    /// <summary>The window title's second half: the current step's name.</summary>
    public string StepTitle => Steps.FirstOrDefault(item => item.Step == Step)?.Title ?? string.Empty;

    /// <summary>hz-unseal runs: moving between steps waits.</summary>
    public bool IsBusy => Key.IsBusy || Bundle.IsBusy || Check.IsBusy || Practice.IsBusy || Create.IsBusy;

    public bool CanGoBack => !IsBusy && Step switch
    {
        WizardStep.Bundle or WizardStep.Practice or WizardStep.Create or WizardStep.Card => true,
        WizardStep.Check => !Check.Succeeded,
        WizardStep.Backup => !Create.IsBackedUp,
        _ => false,
    };

    public bool CanGoNext => !IsBusy && Step switch
    {
        WizardStep.Key => Key.IsReady,
        WizardStep.Bundle => Bundle.CanContinue,
        WizardStep.Check => Check.Succeeded,
        WizardStep.Practice => Practice.Succeeded,
        WizardStep.Checklist => Create.ChecklistConfirmed,
        WizardStep.Create => Create.IsGenerated,
        WizardStep.Card => Create.CardConfirmed,
        WizardStep.Backup => Create.IsBackedUp,
        _ => false,
    };

    /// <summary>Checks hz-unseal and wipes what an older version of the app left behind.</summary>
    public Task InitializeAsync() => Home.LoadAsync();

    /// <summary>
    /// Closing the window: refused (with a word why) while hz-unseal runs, so a key being written or a bundle being opened
    /// is never cut off; otherwise it closes. <c>false</c> keeps the window open.
    /// </summary>
    public async Task<bool> ConfirmCloseAsync()
    {
        if (IsBusy)
        {
            await _dialogs.AlertAsync(Text.NavBusyTitle, Text.NavBusyBody, Text.NavOk);
            return false;
        }
        Context.End();
        return true;
    }

    private void Start(WizardMode mode)
    {
        Home.ClearNotices();
        Context.Start(mode);
        ResetSteps();
        BuildSteps(mode);
        if (mode == WizardMode.CreateKey)
        {
            Home.RefreshNetwork();
            MoveTo(WizardStep.Checklist);
        }
        else
        {
            MoveTo(WizardStep.Key);
        }
    }

    private void Next()
    {
        if (!CanGoNext)
        {
            return;
        }
        switch (Step)
        {
            case WizardStep.Key:
                MoveTo(Context.Mode == WizardMode.Bundle ? WizardStep.Bundle : WizardStep.Practice);
                break;
            case WizardStep.Bundle:
                Check.Prepare();
                MoveTo(WizardStep.Check);
                break;
            case WizardStep.Checklist:
                MoveTo(WizardStep.Create);
                break;
            case WizardStep.Create:
                MoveTo(WizardStep.Card);
                break;
            case WizardStep.Card:
                MoveTo(WizardStep.Backup);
                break;
            case WizardStep.Check:
            case WizardStep.Practice:
            case WizardStep.Backup:
                Done.Prepare();
                MoveTo(WizardStep.Done);
                break;
        }
    }

    private void Back()
    {
        if (!CanGoBack)
        {
            return;
        }
        switch (Step)
        {
            case WizardStep.Bundle:
            case WizardStep.Practice:
                MoveTo(WizardStep.Key);
                break;
            case WizardStep.Check:
                MoveTo(WizardStep.Bundle);
                break;
            case WizardStep.Create:
                MoveTo(WizardStep.Checklist);
                break;
            case WizardStep.Card:
                MoveTo(WizardStep.Create);
                break;
            case WizardStep.Backup:
                MoveTo(WizardStep.Card);
                break;
        }
    }

    private void StartOver()
    {
        if (IsBusy)
        {
            return;
        }
        Context.End();
        ResetSteps();
        Steps.Clear();
        Home.RefreshNetwork();
        MoveTo(WizardStep.Home);
    }

    private void ResetSteps()
    {
        Key.Reset();
        Bundle.Reset();
        Check.Reset();
        Practice.Reset();
        Create.Reset();
        Done.Reset();
    }

    private void BuildSteps(WizardMode mode)
    {
        Steps.Clear();
        (WizardStep Step, string Key)[] steps = mode switch
        {
            WizardMode.Bundle =>
            [
                (WizardStep.Key, UnsealKeys.StepKey), (WizardStep.Bundle, UnsealKeys.StepBundle), (WizardStep.Check, UnsealKeys.StepCheck),
                (WizardStep.Done, UnsealKeys.StepDone),
            ],
            WizardMode.Practice =>
                [(WizardStep.Key, UnsealKeys.StepKey), (WizardStep.Practice, UnsealKeys.StepPractice), (WizardStep.Done, UnsealKeys.StepDone)],
            _ =>
            [
                (WizardStep.Checklist, UnsealKeys.StepChecklist), (WizardStep.Create, UnsealKeys.StepCreate), (WizardStep.Card, UnsealKeys.StepCard),
                (WizardStep.Backup, UnsealKeys.StepBackup), (WizardStep.Done, UnsealKeys.StepDone),
            ],
        };
        for (var i = 0; i < steps.Length; i++)
        {
            Steps.Add(new StepItem(Text, steps[i].Step, i + 1, steps.Length, steps[i].Key));
        }
    }

    private void MoveTo(WizardStep step)
    {
        Step = step;
        var reached = false;
        foreach (var item in Steps)
        {
            if (item.Step == step)
            {
                item.State = StepState.Current;
                reached = true;
            }
            else
            {
                item.State = reached ? StepState.Upcoming : StepState.Done;
            }
        }
        if (step == WizardStep.Key)
        {
            // Back on the keys: what was chosen and confirmed stays; the stamp's part follows the mode.
            Key.Refresh();
        }
        UpdateNavigation();
    }

    private void UpdateNavigation()
    {
        OnPropertyChanged(nameof(IsBusy));
        OnPropertyChanged(nameof(CanGoBack));
        OnPropertyChanged(nameof(CanGoNext));
        StartBundleCommand.NotifyCanExecuteChanged();
        StartPracticeCommand.NotifyCanExecuteChanged();
        StartCreateKeyCommand.NotifyCanExecuteChanged();
        NextCommand.NotifyCanExecuteChanged();
        BackCommand.NotifyCanExecuteChanged();
        StartOverCommand.NotifyCanExecuteChanged();
    }
}
