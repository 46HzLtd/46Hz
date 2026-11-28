using Hz46.Unseal.Core.ViewModels;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Hz46.Unseal.Services;

/// <summary>Functions for <c>x:Bind</c> (no converters to register). Colours come from the theme (high contrast keeps working).</summary>
public static class Bind
{
    public static Visibility VisibleIf(bool value) => value ? Visibility.Visible : Visibility.Collapsed;

    public static Visibility CollapsedIf(bool value) => value ? Visibility.Collapsed : Visibility.Visible;

    public static Visibility VisibleIfText(string? value) => string.IsNullOrEmpty(value) ? Visibility.Collapsed : Visibility.Visible;

    public static bool Not(bool value) => !value;

    public static bool Both(bool first, bool second) => first && second;

    /// <summary>The accent style for the action the screen waits for, the default style once it is done.</summary>
    public static Style PrimaryIf(bool primary) =>
        (Style)Application.Current.Resources[primary ? "UnsealAccentButtonStyle" : "UnsealDefaultButtonStyle"];

    /// <summary>The accent style until <paramref name="done"/>.</summary>
    public static Style PrimaryUnless(bool done) => PrimaryIf(!done);

    public static InfoBarSeverity Severity(NoticeSeverity severity) => severity switch
    {
        NoticeSeverity.Success => InfoBarSeverity.Success,
        NoticeSeverity.Warning => InfoBarSeverity.Warning,
        NoticeSeverity.Error => InfoBarSeverity.Error,
        _ => InfoBarSeverity.Informational,
    };

    /// <summary>A tool's state on the start screen: a check, a cross, or nothing while it is being checked.</summary>
    public static string ToolGlyph(ToolState state) => state switch
    {
        ToolState.Ready => "",
        ToolState.Checking => string.Empty,
        _ => "",
    };

    public static Brush ToolBrush(ToolState state) => state switch
    {
        ToolState.Ready => Lookup("SystemFillColorSuccessBrush"),
        ToolState.Checking => Lookup("TextFillColorSecondaryBrush"),
        _ => Lookup("SystemFillColorCriticalBrush"),
    };

    public static string NetworkGlyph(bool online) => online ? "" : "";

    public static Brush NetworkBrush(bool online) => Lookup(online ? "SystemFillColorCautionBrush" : "SystemFillColorSuccessBrush");

    /// <summary>Whether the chosen key opens a bundle item: a check, a warning (another key), a cross (before the reset).</summary>
    public static string KeyMatchGlyph(ItemKeyMatch match) => match switch
    {
        ItemKeyMatch.ThisKey => "",
        ItemKeyMatch.OtherKey => "",
        _ => "",
    };

    public static Brush KeyMatchBrush(ItemKeyMatch match) => match switch
    {
        ItemKeyMatch.ThisKey => Lookup("SystemFillColorSuccessBrush"),
        ItemKeyMatch.OtherKey => Lookup("SystemFillColorCautionBrush"),
        _ => Lookup("SystemFillColorCriticalBrush"),
    };

    public static string MatchGlyph(bool matches) => matches ? "" : "";

    public static Brush MatchBrush(bool matches) => Lookup(matches ? "SystemFillColorSuccessBrush" : "SystemFillColorCriticalBrush");

    /// <summary>The step bar's circle: accent for the current step, success for a done one, an outline ahead.</summary>
    public static Brush StepFill(StepState state) => state switch
    {
        StepState.Current => Lookup("AccentFillColorDefaultBrush"),
        StepState.Done => Lookup("SystemFillColorSuccessBrush"),
        _ => new SolidColorBrush(Microsoft.UI.Colors.Transparent),
    };

    public static Brush StepStroke(StepState state) => state switch
    {
        StepState.Upcoming => Lookup("ControlStrongStrokeColorDefaultBrush"),
        _ => new SolidColorBrush(Microsoft.UI.Colors.Transparent),
    };

    public static Brush StepInk(StepState state) => state switch
    {
        StepState.Upcoming => Lookup("TextFillColorSecondaryBrush"),
        _ => Lookup("TextOnAccentFillColorPrimaryBrush"),
    };

    public static Brush StepText(StepState state) => Lookup(state == StepState.Upcoming ? "TextFillColorSecondaryBrush" : "TextFillColorPrimaryBrush");

    public static Windows.UI.Text.FontWeight StepWeight(bool current) => current ? FontWeights.SemiBold : FontWeights.Normal;

    private static Brush Lookup(string key) =>
        Application.Current.Resources.TryGetValue(key, out var value) && value is Brush brush
            ? brush
            : new SolidColorBrush(Microsoft.UI.Colors.Gray);
}
