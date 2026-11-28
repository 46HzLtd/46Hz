using Hz46.Mgr.Core.Logs;
using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Hz46.Mgr.Services;

/// <summary>Functions for <c>x:Bind</c> (no converters to register).</summary>
public static class Bind
{
    public static InfoBarSeverity Severity(NoticeSeverity severity) => severity switch
    {
        NoticeSeverity.Success => InfoBarSeverity.Success,
        NoticeSeverity.Warning => InfoBarSeverity.Warning,
        NoticeSeverity.Error => InfoBarSeverity.Error,
        _ => InfoBarSeverity.Informational,
    };

    public static Visibility VisibleIf(bool value) => value ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>Both are true (a control that needs its own condition and an idle page).</summary>
    public static bool Both(bool first, bool second) => first && second;

    public static Visibility CollapsedIf(bool value) => value ? Visibility.Collapsed : Visibility.Visible;

    public static Visibility VisibleIfText(string? value) => string.IsNullOrEmpty(value) ? Visibility.Collapsed : Visibility.Visible;

    /// <summary>A tooltip only where there is something to say.</summary>
    public static object? TipOrNull(string? value) => string.IsNullOrEmpty(value) ? null : value;

    /// <summary>The colour of a log level, from the theme's status brushes (so high contrast keeps working).</summary>
    public static Brush LevelBrush(LogLevel level)
    {
        var key = level switch
        {
            LogLevel.Error => "SystemFillColorCriticalBrush",
            LogLevel.Warn => "SystemFillColorCautionBrush",
            LogLevel.Info => "TextFillColorPrimaryBrush",
            _ => "TextFillColorSecondaryBrush",
        };
        return Lookup(key) ?? Lookup("TextFillColorPrimaryBrush") ?? new SolidColorBrush(Microsoft.UI.Colors.Gray);
    }

    /// <summary>The colour of a finding on a settings card or a key's state (theme status brushes).</summary>
    public static Brush SeverityBrush(NoticeSeverity severity)
    {
        var key = severity switch
        {
            NoticeSeverity.Error => "SystemFillColorCriticalBrush",
            NoticeSeverity.Warning => "SystemFillColorCautionBrush",
            NoticeSeverity.Success => "SystemFillColorSuccessBrush",
            _ => "TextFillColorSecondaryBrush",
        };
        return Lookup(key) ?? Lookup("TextFillColorPrimaryBrush") ?? new SolidColorBrush(Microsoft.UI.Colors.Gray);
    }

    /// <summary>A problem in the caution colour, otherwise the secondary text colour.</summary>
    public static Brush ProblemBrush(bool problem) => SeverityBrush(problem ? NoticeSeverity.Warning : NoticeSeverity.Informational);

    /// <summary>The colour of a line of a configuration difference.</summary>
    public static Brush DiffBrush(DiffLineKind kind)
    {
        var key = kind switch
        {
            DiffLineKind.Added => "SystemFillColorSuccessBrush",
            DiffLineKind.Removed => "SystemFillColorCriticalBrush",
            DiffLineKind.Hunk => "TextFillColorSecondaryBrush",
            _ => "TextFillColorPrimaryBrush",
        };
        return Lookup(key) ?? Lookup("TextFillColorPrimaryBrush") ?? new SolidColorBrush(Microsoft.UI.Colors.Gray);
    }

    /// <summary>File headings of a difference in semibold.</summary>
    public static Windows.UI.Text.FontWeight DiffWeight(DiffLineKind kind) =>
        kind == DiffLineKind.File ? Microsoft.UI.Text.FontWeights.SemiBold : Microsoft.UI.Text.FontWeights.Normal;

    private static Brush? Lookup(string key) =>
        Application.Current.Resources.TryGetValue(key, out var value) && value is Brush brush ? brush : null;
}
