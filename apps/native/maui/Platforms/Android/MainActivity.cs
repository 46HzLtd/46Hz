using Android.App;
using Android.Content.PM;
using Android.Content.Res;
using Android.OS;

namespace Hz46.Maui;

// Locale and LayoutDirection are handled here too: a per-app language change (AppLocaleSync) must not recreate the
// activity; the app's own text follows I18nService.
[Activity(Theme = "@style/Maui.SplashTheme", MainLauncher = true, LaunchMode = LaunchMode.SingleTop,
    ConfigurationChanges = ConfigChanges.ScreenSize | ConfigChanges.Orientation | ConfigChanges.UiMode | ConfigChanges.ScreenLayout
        | ConfigChanges.SmallestScreenSize | ConfigChanges.Density | ConfigChanges.Locale | ConfigChanges.LayoutDirection)]
public class MainActivity : MauiAppCompatActivity
{
    protected override void OnCreate(Bundle? savedInstanceState)
    {
        base.OnCreate(savedInstanceState);
        BottomBarContentFit.Attach(this);
    }

    public override void OnConfigurationChanged(Configuration newConfig)
    {
        base.OnConfigurationChanged(newConfig);
        AppLocaleSync.OnConfigurationChanged();
    }
}
