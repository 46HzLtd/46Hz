using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Processes;
using Hz46.Unseal.Core.Services;
using Hz46.Unseal.Core.ViewModels;
using Hz46.Unseal.Services;
using Microsoft.UI.Xaml;

namespace Hz46.Unseal;

/// <summary>
/// Composition root of the key-PC app: the text (Korean first), the process runner, hz-unseal of this kit (never one
/// from PATH), the pickers and dialogs, and the wizard. Command line: <see cref="UnsealStartupOptions"/>. Nothing is saved
/// between runs: no settings file, no log, no recent files.
/// </summary>
public partial class App : Application
{
    public App()
    {
        InitializeComponent();
    }

    public static WizardViewModel Wizard { get; private set; } = null!;

    public static MainWindow? MainWindow { get; private set; }

    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        var options = UnsealStartupOptions.Parse(Environment.GetCommandLineArgs().Skip(1).ToArray());
        var text = new UnsealText(options.Locale);
        var tools = new UnsealToolLocator(AppContext.BaseDirectory, options.ToolsDirectory);
        Wizard = new WizardViewModel(
            text,
            new UnsealCli(new SystemProcessRunner(), tools.Find),
            new WindowPickers(() => MainWindow, text),
            new DialogService(),
            new ExplorerShellLauncher(),
            new SystemNetworkProbe(),
            TimeProvider.System,
            // Never a folder OneDrive copies off the PC: the verified records hold addresses in clear.
            () => options.DocumentsDirectory ?? SyncedFolders.ResultParent(
                Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments),
                Environment.GetFolderPath(Environment.SpecialFolder.UserProfile)),
            options.TemporaryRoot);
        MainWindow = new MainWindow(Wizard);
        MainWindow.Activate();
        await Wizard.InitializeAsync();
    }
}
