using CommunityToolkit.Maui;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.I18n;
using Hz46.Core.Safety;
using Hz46.Core.Session;
using Hz46.Core.Vault;
using Hz46.Core.ViewModels;
using Hz46.Maui.Localization;
using Hz46.Maui.Services;
using Hz46.Maui.Views;
using IPreferences = Hz46.Core.Session.IPreferences;

namespace Hz46.Maui;

public static class MauiProgram
{
    public static MauiApp CreateMauiApp()
    {
        AppTrace.HookUnhandledExceptions();
        var builder = MauiApp.CreateBuilder();
        builder
            .UseMauiApp<App>()
            .UseMauiCommunityToolkit()
            .ConfigureFonts(fonts =>
            {
                // Brand fonts (linked from apps/web/fonts): interface text and letters.
                fonts.AddFont("NanumSquareRoundOTFR.otf", "UiRegular");
                fonts.AddFont("NanumSquareRoundOTFB.otf", "UiBold");
                fonts.AddFont("NanumSquareRoundOTFEB.otf", "UiExtraBold");
                fonts.AddFont("MaruBuri-Regular.otf", "LetterRegular");
                fonts.AddFont("MaruBuri-SemiBold.otf", "LetterSemiBold");
            });

        var services = builder.Services;
#if ANDROID
        // Simplified Chinese in Resource Han Rounded SC behind each brand alias (Android 10+; ChineseFallbackFontManager).
        services.AddSingleton<IFontManager>(sp => new ChineseFallbackFontManager(new FontManager(sp.GetRequiredService<IFontRegistrar>(), sp)));
#endif

        // Platform services.
        services.AddSingleton<ISecureStore, MauiSecureStore>();
        services.AddSingleton<IPreferences, MauiPreferences>();
        services.AddSingleton<IMainThread, MauiMainThread>();
        services.AddSingleton<Hz46.Core.ViewModels.IClipboard, MauiClipboard>();
        services.AddSingleton<Hz46.Core.ViewModels.IPhoneDialer, MauiPhoneDialer>();
        services.AddSingleton<IExternalBrowser, MauiExternalBrowser>();
        services.AddSingleton<IAccessibility, MauiAccessibility>();
        services.AddSingleton<IHaptics, MauiHaptics>();
        services.AddSingleton<IDialogs, MauiDialogs>();
        services.AddSingleton<INavigator, MauiNavigator>();
        services.AddSingleton<MauiThemeService>();
        services.AddSingleton<IThemeService>(sp => sp.GetRequiredService<MauiThemeService>());
        services.AddSingleton<IKeepsakeFileSaver, MauiKeepsakeFileSaver>();
        services.AddSingleton<IMessenger>(WeakReferenceMessenger.Default);

        // Core services.
        services.AddHzNetworking(DiscoveryOverrides.Resolve(), identity: AppIdentity());
        services.AddSingleton(sp => new I18nService(sp.GetRequiredService<IPreferences>()));
        services.AddSingleton(sp => new KeepsakeVaultService(
            Path.Combine(FileSystem.AppDataDirectory, "keepsake-vault.db"), sp.GetRequiredService<ISecureStore>(),
            sp.GetRequiredService<I18nService>().Catalog));
        services.AddSingleton<OfflineSafetyPreview>(sp => new OfflineSafetyPreview(sp.GetRequiredService<I18nService>().Catalog));
        services.AddSingleton<ServerConfigService>();
        services.AddSingleton<PrivacyPolicyLink>();
        services.AddSingleton<StaffConsoleLink>();
        services.AddSingleton<LiveEventsService>();
        services.AddSingleton<AppShellViewModel>();
        services.AddSingleton<ISessionRouter>(sp => sp.GetRequiredService<AppShellViewModel>());

        // View models (screens) and pages.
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

        services.AddSingleton<AppShell>();
        services.AddTransient<StartupPage>();
        services.AddTransient<ServerPickerPage>();
        services.AddTransient<OnboardingPage>();
        services.AddTransient<MigrationRecoveryPage>();
        services.AddTransient<WriteLetterPage>();
        services.AddTransient<ReviewDiffPage>();
        services.AddTransient<ReplyPoolPage>();
        services.AddTransient<ReplyComposerPage>();
        services.AddTransient<InboxPage>();
        services.AddTransient<LetterDetailPage>();
        services.AddTransient<ExitSupportPage>();
        services.AddTransient<SettingsPage>();
        services.AddTransient<MyRecordsPage>();
        services.AddTransient<DeleteMailboxPage>();
        services.AddTransient<ConsentPage>();

#if ANDROID
        ChoiceChipAccessibility.Register();
        ChipSelectionAccessibility.Register();
        RefreshIndicatorTheme.Register();
#endif
        var app = builder.Build();
        TranslateExtension.Service = app.Services.GetRequiredService<I18nService>();
#if ANDROID
        AppLocaleSync.Initialize(app.Services.GetRequiredService<I18nService>());
#endif
        // Off the UI thread: compiling and running the ~45 safety patterns once takes a moment on a slow phone.
        _ = Task.Run(OfflineSafetyPreview.WarmUp);
        return app;
    }

    /// <summary>What the app tells hz-server about itself: its version, and the phone's manufacturer, model and OS
    /// version for origin records. Never <c>DeviceInfo.Name</c> (the name the owner gave the phone).</summary>
    private static ClientIdentity AppIdentity()
    {
        var device = DeviceInfo.Current;
        return ClientIdentity.ForMaui(AppInfo.Current.VersionString, device.Manufacturer, device.Model,
            device.Platform.ToString(), device.VersionString);
    }
}

/// <summary>
/// Discovery configuration: the compiled-in indexer URL / pinned keys (MSBuild <c>HzIndexerUrl</c> /
/// <c>HzIndexerPublicKey</c>). Debug builds additionally honor <c>HZ46_DEV_INDEXER_URL</c> /
/// <c>HZ46_DEV_INDEXER_KEY</c> for local end-to-end runs (loopback http is accepted only in Debug).
/// </summary>
internal static class DiscoveryOverrides
{
    public static DiscoveryOptions? Resolve()
    {
#if DEBUG
        var url = Environment.GetEnvironmentVariable("HZ46_DEV_INDEXER_URL");
        var key = Environment.GetEnvironmentVariable("HZ46_DEV_INDEXER_KEY");
        if (!string.IsNullOrWhiteSpace(url))
        {
            return new DiscoveryOptions
            {
                IndexerUrls = DiscoveryOptions.ParseIndexerUrls(url),
                PinnedKeys = DiscoveryOptions.ParsePinnedKeys(key),
            };
        }
#endif
        return null;
    }
}
