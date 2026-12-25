using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.I18n;
using Hz46.Core.Safety;
using Hz46.Core.Session;
using Hz46.Core.Vault;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Localization;
using Hz46.WinUI.Services;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace Hz46.WinUI;

/// <summary>
/// Composition root. It mirrors the MAUI app's MauiProgram: the same Core services and view models, with WinUI
/// platform services behind the same interfaces.
/// </summary>
public partial class App : Application
{
    /// <summary>The product name (window title and title bar), the same in every language.</summary>
    public const string ProductName = "46Hz";

    public App()
    {
        AppTrace.HookUnhandledExceptions();
        InitializeComponent();
        UnhandledException += (_, e) => AppTrace.Write("unhandled " + AppTrace.Describe(e.Exception));
    }

    public static IServiceProvider Services { get; private set; } = null!;

    public static MainWindow? MainWindow { get; private set; }

    /// <summary>Every locale key as a bindable property, for x:Bind in pages and the window.</summary>
    public static Strings Strings => Services.GetRequiredService<Strings>();

    public static T GetService<T>()
        where T : notnull => Services.GetRequiredService<T>();

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var queue = DispatcherQueue.GetForCurrentThread();
        Services = ConfigureServices(queue);
        // Before the window loads, so its controls fetch their own strings in the app's language.
        ControlLanguage.Follow(Services.GetRequiredService<I18nService>());

        var navigator = Services.GetRequiredService<WinUiNavigator>();
        MainWindow = new MainWindow(Strings, navigator, Services.GetRequiredService<IPreferences>());
        var theme = Services.GetRequiredService<ThemeService>();
        theme.ApplyToWindow(theme.Current);
        navigator.Attach(MainWindow.RootFrame, MainWindow.RootExitFrame, queue);
        MainWindow.Activate();

        // Off the UI thread: compiling and running the ~45 safety patterns once takes a moment.
        _ = Task.Run(OfflineSafetyPreview.WarmUp);
        _ = navigator.GoToRootAsync(AppRoutes.Startup);
    }

    private static ServiceProvider ConfigureServices(DispatcherQueue queue)
    {
        var services = new ServiceCollection();

        // Platform services.
        var mainThread = new DispatcherMainThread(queue);
        services.AddSingleton(mainThread);
        services.AddSingleton<IMainThread>(mainThread);
        services.AddSingleton<ISecureStore>(new DpapiSecureStore(AppPaths.File("secure.json")));
        services.AddSingleton<IPreferences>(new JsonPreferences(AppPaths.File("preferences.json")));
        services.AddSingleton<Hz46.Core.ViewModels.IClipboard, WinUiClipboard>();
        services.AddSingleton<Hz46.Core.ViewModels.IPhoneDialer, WinUiPhoneDialer>();
        services.AddSingleton<IExternalBrowser, WinUiExternalBrowser>();
        services.AddSingleton<IAccessibility, WinUiAccessibility>();
        services.AddSingleton<IHaptics, NoHaptics>();
        services.AddSingleton<DialogService>();
        services.AddSingleton<IDialogs>(sp => sp.GetRequiredService<DialogService>());
        services.AddSingleton<WinUiNavigator>();
        services.AddSingleton<INavigator>(sp => sp.GetRequiredService<WinUiNavigator>());
        services.AddSingleton<ThemeService>();
        services.AddSingleton<IThemeService>(sp => sp.GetRequiredService<ThemeService>());
        services.AddSingleton<IKeepsakeFileSaver, WinUiKeepsakeFileSaver>();
        services.AddSingleton<IMessenger>(WeakReferenceMessenger.Default);

        // Core services.
        services.AddHzNetworking(DiscoveryOverrides.Resolve(), identity: WindowsClientIdentity.Create());
        services.AddSingleton(sp => new I18nService(sp.GetRequiredService<IPreferences>()));
        services.AddSingleton(sp => new Strings(sp.GetRequiredService<I18nService>()));
        services.AddSingleton(sp => new KeepsakeVaultService(
            AppPaths.File("keepsake-vault.db"), sp.GetRequiredService<ISecureStore>(), sp.GetRequiredService<I18nService>().Catalog));
        services.AddSingleton(sp => new OfflineSafetyPreview(sp.GetRequiredService<I18nService>().Catalog));
        services.AddSingleton<ServerConfigService>();
        services.AddSingleton<PrivacyPolicyLink>();
        services.AddSingleton<StaffConsoleLink>();
        services.AddSingleton<LiveEventsService>();
        services.AddSingleton<AppShellViewModel>();
        services.AddSingleton<ISessionRouter>(sp => sp.GetRequiredService<AppShellViewModel>());

        // Screens.
        services.AddTransient<ServerPickerViewModel>();
        services.AddTransient<OnboardingViewModel>();
        services.AddTransient<MigrationRecoveryViewModel>();
        services.AddTransient<WriteLetterViewModel>();
        services.AddTransient<ReviewDiffViewModel>();
        services.AddTransient<ReplyPoolViewModel>();
        services.AddTransient<ReplyComposerViewModel>();
        services.AddTransient<InboxViewModel>();
        services.AddTransient<LetterDetailViewModel>();
        services.AddTransient<ExitSupportViewModel>();
        services.AddTransient<SettingsViewModel>();
        services.AddTransient<MyRecordsViewModel>();
        services.AddTransient<DeleteMailboxViewModel>();
        services.AddTransient<ConsentViewModel>();

        return services.BuildServiceProvider();
    }
}
