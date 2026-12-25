using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Hz46.WinUI.Controls;

/// <summary>
/// Repaints an InfoBar, or the InfoBars of a page, after a change of theme. An InfoBar takes its colours from the visual
/// state of its severity, and that state keeps the brushes of the theme it was entered in: a warning opened in the dark
/// theme stayed dark under the light theme's dark text. Entering the state again takes the brushes of the theme shown now.
/// </summary>
public static class InfoBarTheme
{
    public static void Follow(FrameworkElement root)
    {
        ArgumentNullException.ThrowIfNull(root);
        var painted = ElementTheme.Default;
        void Repaint()
        {
            if (root.ActualTheme == painted)
            {
                return;
            }
            painted = root.ActualTheme;
            foreach (var bar in InfoBarsIn(root))
            {
                var severity = bar.Severity;
                bar.Severity = severity == InfoBarSeverity.Informational ? InfoBarSeverity.Success : InfoBarSeverity.Informational;
                bar.Severity = severity;
            }
        }
        root.ActualThemeChanged += (_, _) => Repaint();
        // A page kept out of sight learns the theme when it comes back.
        root.Loaded += (_, _) => Repaint();
    }

    private static IEnumerable<InfoBar> InfoBarsIn(DependencyObject element)
    {
        if (element is InfoBar self)
        {
            yield return self;
        }
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(element); i++)
        {
            foreach (var bar in InfoBarsIn(VisualTreeHelper.GetChild(element, i)))
            {
                yield return bar;
            }
        }
    }
}
