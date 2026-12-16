using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Machine;
using Hz46.Mgr.Core.Processes;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.Trial;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Mgr.Services;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace Hz46.Mgr;

/// <summary>
/// Composition root of the server manager: the process runner, the two program wrappers (hz-server.exe and
/// hz-indexer.exe found next to the app), the shared installation state, the trial run and the page view models.
/// Command line (MgrStartupOptions): --tools-dir, --env-file, --indexer-config, --preferences, --lang.
/// </summary>
public partial class App : Application
{
    private readonly MgrStartupOptions _options = MgrStartupOptions.Parse(Environment.GetCommandLineArgs().Skip(1).ToArray());

    public App()
    {
        var system = System.Globalization.CultureInfo.CurrentUICulture.TwoLetterISOLanguageName;
        Microsoft.Windows.Globalization.ApplicationLanguages.PrimaryLanguageOverride =
            _options.Language ?? (system == "ko" ? "ko-KR" : "en-US");
        InitializeComponent();
    }

    public static IServiceProvider Services { get; private set; } = null!;

    public static MainWindow? MainWindow { get; private set; }

    public static T GetService<T>()
        where T : notnull => Services.GetRequiredService<T>();

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var queue = DispatcherQueue.GetForCurrentThread();
        Services = ConfigureServices(queue, _options);

        var text = Services.GetRequiredService<IMgrText>();
        MainWindow = new MainWindow(text);
        MainWindow.Closed += (_, _) => Shutdown();
        MainWindow.Activate();
    }

    /// <summary>Ends the trial run (the job object would end it anyway) and the timers.</summary>
    private static void Shutdown()
    {
        if (Services is ServiceProvider provider)
        {
            provider.GetService<OverviewViewModel>()?.Dispose();
            provider.GetService<LogsViewModel>()?.Dispose();
            provider.GetService<TrialRunService>()?.Dispose();
            provider.GetService<WindowsProcessContainment>()?.Dispose();
        }
    }

    private static ServiceProvider ConfigureServices(DispatcherQueue queue, MgrStartupOptions options)
    {
        var services = new ServiceCollection();
        services.AddSingleton(options);
        services.AddSingleton(TimeProvider.System);

        // Platform services.
        services.AddSingleton<IMgrText, ResourceText>();
        services.AddSingleton<DialogService>();
        services.AddSingleton<IMgrDialogs>(sp => sp.GetRequiredService<DialogService>());
        services.AddSingleton<IShellLauncher, ExplorerShellLauncher>();
        services.AddSingleton<IUiDispatcher>(new DispatcherQueueUi(queue));
        services.AddSingleton<ShellNavigator>();
        services.AddSingleton<IMgrNavigator>(sp => sp.GetRequiredService<ShellNavigator>());
        services.AddSingleton<WindowsProcessContainment>();
        services.AddSingleton<IProcessContainment>(sp => sp.GetRequiredService<WindowsProcessContainment>());
        // --preferences names another file (scripts/verify_mgr.ts keeps the operator's own one out of a check).
        services.AddSingleton<IPreferencesStore>(_ => new JsonPreferencesStore(options.PreferencesFile ?? JsonPreferencesStore.DefaultPath()));

        // The programs of this installation, never one from PATH.
        services.AddSingleton(_ => new ToolLocator(AppContext.BaseDirectory, options.ToolsDirectory));
        services.AddSingleton<IProcessRunner, SystemProcessRunner>();
        services.AddSingleton(sp =>
        {
            var tools = sp.GetRequiredService<ToolLocator>();
            return new HzServerCli(sp.GetRequiredService<IProcessRunner>(), () => tools.Find(ToolLocator.ServerProgram));
        });
        services.AddSingleton(sp =>
        {
            var tools = sp.GetRequiredService<ToolLocator>();
            return new HzIndexerCli(sp.GetRequiredService<IProcessRunner>(), () => tools.Find(ToolLocator.IndexerProgram));
        });
        services.AddSingleton<IClockSyncChecker, W32tmClockSyncChecker>();
        services.AddSingleton<IDiskSpaceProbe, DriveInfoDiskSpaceProbe>();
        services.AddSingleton<InstallationState>();
        services.AddSingleton<ITrialProcessFactory, SystemTrialProcessFactory>();
        services.AddSingleton<TrialRunService>();

        // Pages: one view model each for the app's lifetime, so a page keeps its state when the operator comes back.
        services.AddSingleton(sp => new OverviewViewModel(
            sp.GetRequiredService<HzServerCli>(), sp.GetRequiredService<HzIndexerCli>(), sp.GetRequiredService<InstallationState>(),
            sp.GetRequiredService<IClockSyncChecker>(), sp.GetRequiredService<IDiskSpaceProbe>(), sp.GetRequiredService<TrialRunService>(),
            sp.GetRequiredService<IMgrText>(), sp.GetRequiredService<IMgrDialogs>(), sp.GetRequiredService<IShellLauncher>(),
            sp.GetRequiredService<IMgrNavigator>(), sp.GetRequiredService<IUiDispatcher>(), sp.GetRequiredService<TimeProvider>()));
        services.AddSingleton(sp => new LogsViewModel(
            sp.GetRequiredService<HzServerCli>(), sp.GetRequiredService<HzIndexerCli>(), sp.GetRequiredService<InstallationState>(),
            sp.GetRequiredService<TrialRunService>(), sp.GetRequiredService<IPreferencesStore>(), sp.GetRequiredService<IMgrText>(),
            sp.GetRequiredService<IShellLauncher>(), sp.GetRequiredService<IUiDispatcher>(), sp.GetRequiredService<TimeProvider>()));
        services.AddSingleton(sp => new SettingsViewModel(
            sp.GetRequiredService<HzServerCli>(), sp.GetRequiredService<InstallationState>(), sp.GetRequiredService<IMgrText>(),
            sp.GetRequiredService<IMgrDialogs>(), sp.GetRequiredService<IMgrNavigator>(), sp.GetRequiredService<TimeProvider>()));
        services.AddSingleton(sp => new SetupViewModel(
            sp.GetRequiredService<HzServerCli>(), sp.GetRequiredService<InstallationState>(), sp.GetRequiredService<IMgrText>(),
            sp.GetRequiredService<IMgrDialogs>(), sp.GetRequiredService<IShellLauncher>(), sp.GetRequiredService<IMgrNavigator>(),
            sp.GetRequiredService<TimeProvider>()));
        services.AddSingleton(sp => new StaffViewModel(
            sp.GetRequiredService<HzServerCli>(), sp.GetRequiredService<InstallationState>(), sp.GetRequiredService<IMgrText>(),
            sp.GetRequiredService<IMgrDialogs>(), sp.GetRequiredService<TimeProvider>()));
        services.AddSingleton(sp => new SealViewModel(
            sp.GetRequiredService<HzServerCli>(), sp.GetRequiredService<InstallationState>(), sp.GetRequiredService<IMgrText>(),
            sp.GetRequiredService<TimeProvider>()));
        services.AddSingleton(sp => new HistoryViewModel(
            sp.GetRequiredService<HzServerCli>(), sp.GetRequiredService<HzIndexerCli>(), sp.GetRequiredService<InstallationState>(),
            sp.GetRequiredService<IMgrText>(), sp.GetRequiredService<IMgrDialogs>(), sp.GetRequiredService<TimeProvider>()));
        services.AddSingleton(sp => new IndexerViewModel(
            sp.GetRequiredService<HzIndexerCli>(), sp.GetRequiredService<InstallationState>(), sp.GetRequiredService<IMgrText>(),
            sp.GetRequiredService<IMgrDialogs>(), sp.GetRequiredService<IShellLauncher>(), sp.GetRequiredService<TimeProvider>()));

        return services.BuildServiceProvider();
    }
}
