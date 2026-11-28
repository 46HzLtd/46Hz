using Android.App;
using Android.Views;
using AView = Android.Views.View;

namespace Hz46.Maui;

/// <summary>
/// Keeps the Shell content flush with the tab bar. MAUI 11 lays the content out above the bottom tabs with a fixed
/// bottom margin, the standard Material 3 bar height (<c>m3_bottom_nav_min_height</c>, 80dp; TabbedViewManager
/// .SetTabLayout), and pads the content by the navigation bar inset. The Expressive bar of themes.xml is 64dp and grows
/// with the font scale, so the fixed margin left a 16dp strip above the bar (and would hide content under a taller
/// bar). After every layout pass this sets the margin so the content ends where the bar starts. MAUI 10 needed none of
/// this (the bar and the content shared a LinearLayout).
/// Re-check when Microsoft.Maui.Controls is upgraded: if MAUI sizes the margin from the bar itself, remove this.
/// </summary>
internal static class BottomBarContentFit
{
    public static void Attach(Activity activity)
    {
        if (activity.Window?.DecorView is not { } root || root.ViewTreeObserver is not { } observer)
        {
            return;
        }
        observer.GlobalLayout += (_, _) => Fit(root);
    }

    private static void Fit(AView root)
    {
        // MAUI's ids (navigationlayout.xml). The content can outlive a tab bar: a Shell item without tabs (servers,
        // onboarding) leaves the bottom tabs slot empty, and then the content reaches the bottom.
        if (root.FindViewById(Resource.Id.navigationlayout_content) is not { LayoutParameters: ViewGroup.MarginLayoutParams layout } content)
        {
            return;
        }
        var bar = root.FindViewById(Resource.Id.navigationlayout_bottomtabs);

        // The bar sits at the bottom and includes the navigation bar inset, which MAUI also pads the content by: the
        // content's padded area then ends exactly at the bar's top edge.
        var wanted = bar is { Visibility: ViewStates.Visible, Height: > 0 } ? Math.Max(0, bar.Height - content.PaddingBottom) : 0;
        if (layout.BottomMargin != wanted)
        {
            layout.BottomMargin = wanted;
            content.LayoutParameters = layout;
        }
    }
}
