using Android.Content.Res;
using AndroidX.Core.View;
using Google.Android.Material.BottomNavigation;
using Microsoft.Maui.Platform;
using AView = Android.Views.View;
using AViewGroup = Android.Views.ViewGroup;

namespace Hz46.Maui;

/// <summary>
/// The theme (Platforms/Android/Resources/values/themes.xml) resolves the system bar colors, their icon contrast and
/// the navigation bar's active indicator once, when the activity starts. MainActivity handles uiMode changes itself
/// (it is not recreated), so when the in-app theme switches between light and dark these few native pieces are
/// updated here to the matching Material 3 roles; everything MAUI draws follows its AppThemeBinding already.
/// </summary>
internal static class SystemBarsTheme
{
    public static void Apply(AppTheme theme)
    {
        if (Platform.CurrentActivity?.Window is not { } window || Application.Current?.Resources is not { } resources)
        {
            return;
        }
        var dark = theme == AppTheme.Dark;
        Android.Graphics.Color Role(string role) =>
            resources.TryGetValue(role + (dark ? "Dark" : "Light"), out var value) && value is Color color
                ? color.ToPlatform()
                : Android.Graphics.Color.Transparent;

#pragma warning disable CA1422 // Status and navigation bar colors: deprecated for edge-to-edge (API 35), which MAUI opts out of.
        window.SetStatusBarColor(Role("MdSurface"));
        window.SetNavigationBarColor(Role("MdSurfaceContainer"));
#pragma warning restore CA1422
        if (WindowCompat.GetInsetsController(window, window.DecorView) is { } bars)
        {
            bars.AppearanceLightStatusBars = !dark;
            bars.AppearanceLightNavigationBars = !dark;
        }

        var indicator = ColorStateList.ValueOf(Role("MdSecondaryContainer"));
        foreach (var navigation in Descendants<BottomNavigationView>(window.DecorView))
        {
            navigation.ItemActiveIndicatorColor = indicator;
        }
    }

    private static IEnumerable<T> Descendants<T>(AView view) where T : AView
    {
        if (view is T match)
        {
            yield return match;
        }
        if (view is AViewGroup group)
        {
            for (var i = 0; i < group.ChildCount; i++)
            {
                if (group.GetChildAt(i) is { } child)
                {
                    foreach (var found in Descendants<T>(child))
                    {
                        yield return found;
                    }
                }
            }
        }
    }
}
