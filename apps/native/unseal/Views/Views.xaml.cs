using Hz46.Unseal.Core.ViewModels;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.Unseal.Views;

// The screens of the wizard. Each binds to the one WizardViewModel of the app; none holds logic of its own. Status
// colours come from x:Bind functions, so a change of theme (or high contrast) reads them again.
//
// Password fields: a step's PasswordBox reaches its view model only as the parameter of the command that calls hz-unseal
// (an IPassphraseEntry over the box, below). The command reads it right before the call and the read clears the box;
// no binding, property, log or notice ever holds the passphrase, which goes on hz-unseal's standard input only.

/// <summary>A step's password field(s) as the view models read them: once, right before the call, cleared at once.</summary>
internal sealed class PasswordBoxEntry : IPassphraseEntry
{
    private readonly PasswordBox _passphrase;
    private readonly PasswordBox? _repeat;

    public PasswordBoxEntry(PasswordBox passphrase, PasswordBox? repeat = null)
    {
        _passphrase = passphrase ?? throw new ArgumentNullException(nameof(passphrase));
        _repeat = repeat;
    }

    public PassphraseInput Take()
    {
        var input = new PassphraseInput(_passphrase.Password, _repeat?.Password);
        _passphrase.Password = string.Empty;
        if (_repeat is not null)
        {
            _repeat.Password = string.Empty;
        }
        return input;
    }

    /// <summary>
    /// Empties <paramref name="boxes"/> whenever the wizard moves to another step (Back, Next, Start over): a passphrase
    /// typed but never used does not wait in a hidden box for the next session.
    /// </summary>
    public static void ClearOnStepChange(WizardViewModel wizard, params PasswordBox[] boxes)
    {
        wizard.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(WizardViewModel.Step))
            {
                foreach (var box in boxes)
                {
                    box.Password = string.Empty;
                }
            }
        };
    }
}

public sealed partial class HomeView : UserControl
{
    public HomeView()
    {
        InitializeComponent();
        ActualThemeChanged += (_, _) => Bindings.Update();
    }

    public WizardViewModel Vm => App.Wizard;
}

public sealed partial class KeyView : UserControl
{
    public KeyView()
    {
        InitializeComponent();
        ActualThemeChanged += (_, _) => Bindings.Update();
    }

    public WizardViewModel Vm => App.Wizard;
}

public sealed partial class BundleView : UserControl
{
    public BundleView()
    {
        InitializeComponent();
        ActualThemeChanged += (_, _) => Bindings.Update();
    }

    public WizardViewModel Vm => App.Wizard;
}

public sealed partial class CheckView : UserControl
{
    public CheckView()
    {
        InitializeComponent();
        Passphrase = new PasswordBoxEntry(PassphraseBox);
        PasswordBoxEntry.ClearOnStepChange(App.Wizard, PassphraseBox);
        ActualThemeChanged += (_, _) => Bindings.Update();
    }

    public WizardViewModel Vm => App.Wizard;

    /// <summary>The password field, for the command that opens the bundle.</summary>
    public IPassphraseEntry Passphrase { get; }
}

public sealed partial class PracticeView : UserControl
{
    public PracticeView()
    {
        InitializeComponent();
        Passphrase = new PasswordBoxEntry(PassphraseBox);
        PasswordBoxEntry.ClearOnStepChange(App.Wizard, PassphraseBox);
        ActualThemeChanged += (_, _) => Bindings.Update();
    }

    public WizardViewModel Vm => App.Wizard;

    /// <summary>The password field, for the command that runs the drill.</summary>
    public IPassphraseEntry Passphrase { get; }
}

public sealed partial class CreateKeyView : UserControl
{
    public CreateKeyView()
    {
        InitializeComponent();
        NewPassphrase = new PasswordBoxEntry(NewPassphraseBox, RepeatPassphraseBox);
        BackupPassphrase = new PasswordBoxEntry(BackupPassphraseBox);
        PasswordBoxEntry.ClearOnStepChange(App.Wizard, NewPassphraseBox, RepeatPassphraseBox, BackupPassphraseBox);
        ActualThemeChanged += (_, _) => Bindings.Update();
    }

    public WizardViewModel Vm => App.Wizard;

    /// <summary>The new passphrase and its repetition, for the command that makes the key.</summary>
    public IPassphraseEntry NewPassphrase { get; }

    /// <summary>The passphrase once more, for the command that backs the key up.</summary>
    public IPassphraseEntry BackupPassphrase { get; }
}

public sealed partial class DoneView : UserControl
{
    public DoneView()
    {
        InitializeComponent();
        ActualThemeChanged += (_, _) => Bindings.Update();
    }

    public WizardViewModel Vm => App.Wizard;
}
