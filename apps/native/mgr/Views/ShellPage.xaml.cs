using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Animation;

namespace Hz46.Mgr.Views;

/// <summary>The shell: a left <see cref="NavigationView"/> whose items name the pages (<see cref="MgrPages"/>).</summary>
public sealed partial class ShellPage : Page
{
    /// <summary>The page type of each navigation item's tag.</summary>
    private static readonly Dictionary<string, Type> PageTypes = new(StringComparer.Ordinal)
    {
        [MgrPages.Overview] = typeof(OverviewPage),
        [MgrPages.Settings] = typeof(SettingsPage),
        [MgrPages.Staff] = typeof(StaffPage),
        [MgrPages.Seal] = typeof(SealPage),
        [MgrPages.History] = typeof(HistoryPage),
        [MgrPages.Logs] = typeof(LogsPage),
        [MgrPages.Indexer] = typeof(IndexerPage),
        [MgrPages.Setup] = typeof(SetupPage),
    };

    public ShellPage()
    {
        InitializeComponent();
        Loaded += OnLoaded;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        Loaded -= OnLoaded;
        App.GetService<ShellNavigator>().Attach(NavigateTo);
        if (ContentFrame.Content is null)
        {
            NavigateTo(MgrPages.Overview);
        }
    }

    /// <summary>Opens or closes the pane (the title bar's pane toggle).</summary>
    public void TogglePane() => NavView.IsPaneOpen = !NavView.IsPaneOpen;

    /// <summary>Selects the page's item, which shows the page.</summary>
    public void NavigateTo(string page)
    {
        var item = NavView.MenuItems.Concat(NavView.FooterMenuItems)
            .OfType<NavigationViewItem>()
            .FirstOrDefault(i => i.Tag as string == page);
        if (item is null)
        {
            return;
        }
        if (ReferenceEquals(NavView.SelectedItem, item))
        {
            Show(page);
        }
        else
        {
            NavView.SelectedItem = item;
        }
    }

    private void NavView_SelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (args.SelectedItemContainer?.Tag is string page)
        {
            Show(page);
        }
    }

    private void Show(string page)
    {
        if (PageTypes.TryGetValue(page, out var type) && ContentFrame.SourcePageType != type)
        {
            ContentFrame.Navigate(type, null, new EntranceNavigationTransitionInfo());
        }
    }
}
