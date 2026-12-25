using Hz46.Core.ViewModels;
using Hz46.WinUI.Controls;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Animation;

namespace Hz46.WinUI.Views;

/// <summary>
/// The signed-in shell. Choosing a navigation item goes to that section's root (the navigator clears the content
/// frame), except EXIT, which is laid over the page in use; the selected item follows the page shown, including after
/// going back. The offline banner follows the session router.
/// </summary>
public sealed partial class ShellPage : HzPage
{
    private readonly WinUiNavigator _navigator = App.GetService<WinUiNavigator>();
    private bool _syncingSelection;

    public ShellPage()
    {
        InitializeComponent();
        InfoBarTheme.Follow(OfflineBar);
        Exit = new ExitCover(ContentHost, ExitHost);
        ExitItem.Icon = ExitGlyph.Create(20);
        ContentHost.Navigated += (_, e) =>
        {
            SelectSection(WinUiNavigator.SectionOf(e.SourcePageType));
            ContentNavigated?.Invoke(this, EventArgs.Empty);
            if (_offlineToSay && e.Content is FrameworkElement page)
            {
                // Said once the new screen has arrived (its title is said when it loads), behind it.
                void OnPageLoaded(object sender, RoutedEventArgs args)
                {
                    page.Loaded -= OnPageLoaded;
                    DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, SayPendingOffline);
                }
                page.Loaded += OnPageLoaded;
            }
        };
        NavView.DisplayModeChanged += (_, _) => ContentNavigated?.Invoke(this, EventArgs.Empty);
        // The session router outlives the shell (a new shell after signing in again): follow it while loaded.
        Loaded += (_, _) =>
        {
            Session.PropertyChanged += Session_PropertyChanged;
            if (Session.IsOffline)
            {
                SayOfflineSoon();
            }
        };
        Unloaded += (_, _) =>
        {
            Session.PropertyChanged -= Session_PropertyChanged;
            _offlineTimer?.Stop();
            _offlineToSay = false;
        };
    }

    /// <summary>The offline notice is waiting to be said (see <see cref="SayOfflineSoon"/>).</summary>
    private bool _offlineToSay;

    /// <summary>Says a waiting offline notice when no navigation follows (held here, so it lives until it ticks).</summary>
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? _offlineTimer;

    /// <summary>
    /// The offline banner stays open and only shows or hides, like the screens' notices: an InfoBar created open (the
    /// shell made while already offline) never announced itself, and the inbox leaves its own keepsake-copy notice to
    /// this banner, so a screen reader was never told the list is the keepsake copy. The shell says it instead, when it
    /// loads offline and whenever the session goes offline.
    /// </summary>
    private void Session_PropertyChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(AppShellViewModel.IsOffline) && Session.IsOffline)
        {
            SayOfflineSoon();
        }
    }

    /// <summary>
    /// Says the offline notice after the screen the session is taking the user to has arrived: going offline is
    /// followed by a navigation (to the inbox's keepsake copy) whose focus move and title would otherwise cut it off.
    /// It waits for the content frame's next page to load; when no navigation follows, it is said a moment later.
    /// </summary>
    private void SayOfflineSoon()
    {
        if (_offlineToSay)
        {
            return;
        }
        _offlineToSay = true;
        if (_offlineTimer is null)
        {
            _offlineTimer = DispatcherQueue.CreateTimer();
            _offlineTimer.Interval = TimeSpan.FromSeconds(1.5);
            _offlineTimer.IsRepeating = false;
            _offlineTimer.Tick += (_, _) => SayPendingOffline();
        }
        _offlineTimer.Start();
    }

    private void SayPendingOffline()
    {
        _offlineTimer?.Stop();
        if (!_offlineToSay)
        {
            return;
        }
        _offlineToSay = false;
        if (Session.IsOffline && IsLoaded)
        {
            (App.GetService<IAccessibility>() as WinUiAccessibility)?.AnnounceNotice(Strings.VaultOfflineNotice);
        }
    }

    /// <summary>
    /// Whether the pane shows its EXIT item, so the title bar needs no EXIT of its own: in every pane mode but the
    /// folded-away Minimal one of a narrow window.
    /// </summary>
    public bool ShowsExitItem => NavView.DisplayMode != NavigationViewDisplayMode.Minimal;

    /// <summary>The session router: signed-in and offline state.</summary>
    public AppShellViewModel Session { get; } = App.GetService<AppShellViewModel>();

    public Frame ContentFrame => ContentHost;

    /// <summary>EXIT over the content frame's page.</summary>
    internal ExitCover Exit { get; }

    /// <summary>After every navigation of the content frame, and when the pane changes mode (the window updates its
    /// back and EXIT buttons).</summary>
    public event EventHandler? ContentNavigated;

    /// <summary>Shows a section's root page and forgets the screens of the previous flow.</summary>
    public void ShowSection(string route, Type page, IReadOnlyDictionary<string, object> parameters)
    {
        ContentHost.Navigate(page, parameters, new EntranceNavigationTransitionInfo());
        ContentHost.BackStack.Clear();
        SelectSection(route);
    }

    /// <summary>Pushes a screen (back returns to the current one).</summary>
    public void Push(Type page, IReadOnlyDictionary<string, object> parameters) =>
        ContentHost.Navigate(page, parameters, new DrillInNavigationTransitionInfo());

    /// <summary>EXIT opened over the page, or closed: the pane shows where the user is.</summary>
    internal void SelectCurrentSection() => SelectSection(WinUiNavigator.SectionOf(Exit.Page?.GetType()));

    public void TogglePane() => NavView.IsPaneOpen = !NavView.IsPaneOpen;

    private void SelectSection(string? route)
    {
        _syncingSelection = true;
        try
        {
            NavView.SelectedItem = route is null
                ? null
                : NavView.MenuItems.Concat(NavView.FooterMenuItems).OfType<NavigationViewItem>().FirstOrDefault(i => (string)i.Tag == route);
        }
        finally
        {
            _syncingSelection = false;
        }
    }

    private void NavView_SelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (_syncingSelection || args.SelectedItem is not NavigationViewItem { Tag: string route })
        {
            return;
        }
        if (!Exit.IsOpen && WinUiNavigator.SectionOf(ContentHost.Content?.GetType()) == route && !ContentHost.CanGoBack)
        {
            return;
        }
        _ = _navigator.OpenSectionAsync(route);
    }
}
