using Microsoft.Maui.Handlers;
using Microsoft.Maui.Platform;

namespace Hz46.Maui;

/// <summary>
/// Pull to refresh: MAUI exposes only the arrow color (RefreshView.RefreshColor, the primary role in Material3.xaml);
/// the native disk behind it stays white in both themes. This gives the disk the Material 3 container role of the
/// current theme. It runs with every RefreshColor update, and that color is an AppThemeBinding, so a theme switch
/// repaints the disk too.
/// </summary>
internal static class RefreshIndicatorTheme
{
    public static void Register()
    {
        RefreshViewHandler.Mapper.AppendToMapping(nameof(IRefreshView.RefreshColor), (handler, _) =>
        {
            var dark = Application.Current?.RequestedTheme == AppTheme.Dark;
            if (Application.Current?.Resources.TryGetValue(dark ? "MdSurfaceContainerHighDark" : "MdSurfaceContainerHighLight", out var value) == true
                && value is Color container)
            {
                handler.PlatformView.SetProgressBackgroundColorSchemeColor(container.ToPlatform());
            }
        });
    }
}
