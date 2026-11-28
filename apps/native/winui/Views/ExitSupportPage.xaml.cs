using System.Numerics;
using System.Runtime.InteropServices;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;

namespace Hz46.WinUI.Views;

/// <summary>EXIT support (section <c>exit</c>, also pushed from the title bar's EXIT button on every screen).</summary>
public sealed partial class ExitSupportPage : HzPage
{
    public ExitSupportPage()
    {
        Target = Vm;
        InitializeComponent();
        Unloaded += (_, _) => Vm.Dispose();
    }

    public ExitSupportViewModel Vm { get; } = App.GetService<ExitSupportViewModel>();

    /// <summary>The breathing ring's scale (0.7 to 1.0, smoothed by the ring's scale transition).</summary>
    public static Vector3 RingScale(double scale) => new((float)scale, (float)scale, 1f);

    private async void Call_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: HotlineItemViewModel hotline } button || !Vm.CallCommand.CanExecute(hotline))
        {
            return;
        }
        try
        {
            await Vm.CallCommand.ExecuteAsync(hotline);
        }
        catch (Exception ex) when (ex is COMException or UnauthorizedAccessException)
        {
            // The clipboard can be held by another app for a moment; nothing was copied, so nothing is said.
            AppTrace.Write("call-copy-failed " + AppTrace.Describe(ex));
            return;
        }
        // Without a tel: handler the number was copied (the view model sets the notice, which the page says).
        if (!App.GetService<IPhoneDialer>().IsSupported && Vm.NoticeKey == LocaleKeys.ResourcesNumberCopied && button.IsLoaded)
        {
            ShowCopied(button);
        }
    }

    /// <summary>
    /// "Number copied" next to the pressed number as well as in the notice at the top of the page, which is out of view
    /// from the directory further down. A transient flyout, for the eye only: it takes no focus and closes by itself
    /// (screen readers hear the notice, which the page says: HzPage.AnnounceNoticeSoon).
    /// </summary>
    private void ShowCopied(FrameworkElement button)
    {
        var flyout = new Flyout
        {
            Content = new TextBlock { Text = Vm.NoticeText, TextWrapping = TextWrapping.Wrap, MaxWidth = 320 },
            ShouldConstrainToRootBounds = true,
        };
        flyout.ShowAt(button, new FlyoutShowOptions { ShowMode = FlyoutShowMode.Transient, Placement = FlyoutPlacementMode.Top });
        var timer = DispatcherQueue.CreateTimer();
        timer.Interval = TimeSpan.FromSeconds(4);
        timer.IsRepeating = false;
        timer.Tick += (_, _) => flyout.Hide();
        timer.Start();
    }
}
