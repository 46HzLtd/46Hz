using Hz46.Maui.Services;

namespace Hz46.Maui;

public partial class App : Application
{
    private readonly AppShell _shell;

    public App(AppShell shell, MauiThemeService theme)
    {
        InitializeComponent();
#if ANDROID
        // Material 3 Expressive on Android: merged last, so its styles replace the shared ones from Styles.xaml.
        Resources.MergedDictionaries.Add(new global::Hz46.Maui.Resources.Styles.Material3());
        RequestedThemeChanged += (_, e) => SystemBarsTheme.Apply(e.RequestedTheme);
#endif
        _shell = shell;
        theme.ApplyToApp(theme.Current);
    }

    protected override Window CreateWindow(IActivationState? activationState) => new(_shell) { Title = AppInfo.Current.Name };
}
