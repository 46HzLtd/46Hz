using Hz46.Core.Session;
using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;

namespace Hz46.WinUI.Services;

/// <summary>
/// Theme (system, light or dark), persisted in preferences (same key as the MAUI app) and applied to the window's
/// root element. Dialogs take the root's actual theme when they open, and the window repaints its caption buttons
/// when the theme changes.
/// </summary>
public sealed class ThemeService(IPreferences preferences) : IThemeService
{
    public const string PreferenceKey = "hz46.theme";

    public string Current => ThemeIds.Normalize(preferences.Get(PreferenceKey));

    public void Apply(string theme)
    {
        var normalized = ThemeIds.Normalize(theme);
        preferences.Set(PreferenceKey, normalized);
        ApplyToWindow(normalized);
    }

    public void ApplyToWindow(string theme)
    {
        if (App.MainWindow?.Content is FrameworkElement root)
        {
            root.RequestedTheme = theme switch
            {
                ThemeIds.Light => ElementTheme.Light,
                ThemeIds.Dark => ElementTheme.Dark,
                _ => ElementTheme.Default,
            };
        }
    }
}
