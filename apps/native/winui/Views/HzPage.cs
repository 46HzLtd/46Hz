using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Localization;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.WinUI.Views;

/// <summary>
/// Base of every page: exposes <see cref="Strings"/> for x:Bind, hands navigation parameters to the view model and
/// forwards the appearing / disappearing lifecycle (as the MAUI HzPage does), and writes the "appearing" trace line the
/// launch check looks for.
/// </summary>
public abstract partial class HzPage : Page
{
    private static readonly IReadOnlyDictionary<string, object> NoParameters = new Dictionary<string, object>();

    /// <summary>Whether this is its frame's current page (between arriving and leaving).</summary>
    private bool _current;

    /// <summary>Counts the changes of the view model's notice text; the notice is said once per change.</summary>
    private int _noticeGeneration;

    /// <summary>The change last said (-1 at first, so a notice the page first arrives with is said once it has loaded;
    /// a cached page coming back says only a notice that changed while it was away).</summary>
    private int _announcedGeneration = -1;

    private bool _noticeQueued;

    /// <summary>Whether this page follows its view model's notice (for the page's whole life: the view model is the
    /// page's own, so a change made while the page is away is said when it comes back).</summary>
    private bool _watchingNotice;

    /// <summary>What the page has to say while it is out of sight (the last of it): said when it is in front again.</summary>
    private Action? _unsaid;

    protected HzPage()
    {
        Loaded += OnFirstLoaded;
        Loaded += (_, _) => AnnounceNoticeSoon();
    }

    /// <summary>Every locale key as a bindable property.</summary>
    public Strings Strings => App.Strings;

    /// <summary>The page's view model, when it has one.</summary>
    protected INavigationTarget? Target { get; set; }

    /// <summary>
    /// Keeps a page column (a MaxWidth-capped panel that is the ScrollViewer's content) the width it is laid out at.
    /// Layout centres the capped column in the viewport, but the ScrollViewer also centres the content's visual by its
    /// desired width (its extent): with short content that is narrower than the column, so the two centrings differ
    /// and the column rendered off to the right, clipped. An explicit width equal to the arranged one keeps the extent
    /// and the layout in step; the width follows the viewport and the column's MaxWidth (ReviewDiffPage changes it).
    /// </summary>
    private void OnFirstLoaded(object sender, RoutedEventArgs e)
    {
        Loaded -= OnFirstLoaded;
        if (Content is not ScrollViewer { Content: FrameworkElement column } scroller || double.IsInfinity(column.MaxWidth))
        {
            return;
        }
        void Sync() => column.Width = scroller.ActualWidth > 0 ? Math.Min(scroller.ActualWidth, column.MaxWidth) : double.NaN;
        scroller.SizeChanged += (_, _) => Sync();
        column.RegisterPropertyChangedCallback(MaxWidthProperty, (_, _) => Sync());
        Sync();
    }

    protected override async void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        AppTrace.Write("appearing " + GetType().Name);
        if (Target is not { } target)
        {
            return;
        }
        _current = true;
        _unsaid = null;
        if (!_watchingNotice && target is ViewModelBase viewModel)
        {
            viewModel.PropertyChanged += OnTargetChanged;
            _watchingNotice = true;
        }
        var parameters = e.Parameter as IReadOnlyDictionary<string, object> ?? NoParameters;
        if (e.NavigationMode != NavigationMode.New && parameters.ContainsKey(NavParams.Notice))
        {
            // Back or Forward hands the page the parameters it first arrived with: their notice ("letter sent") belonged
            // to that arrival, and showing it again would also replace a newer one ("a new reply arrived").
            parameters = parameters.Where(p => p.Key != NavParams.Notice).ToDictionary(p => p.Key, p => p.Value);
        }
        target.ApplyParameters(parameters);
        await AppearAsync(target);
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        base.OnNavigatedFrom(e);
        Leave();
    }

    private async Task AppearAsync(INavigationTarget target)
    {
        try
        {
            await target.OnAppearingAsync();
        }
        catch (Exception ex) when (ex is InvalidOperationException or OperationCanceledException or HttpRequestException)
        {
            AppTrace.Write("appearing-failed " + GetType().Name + " " + AppTrace.Describe(ex));
        }
    }

    /// <summary>The page is left.</summary>
    internal void Leave()
    {
        _current = false;
        Target?.OnDisappearing();
    }

    /// <summary>EXIT was laid over this page (<see cref="ExitCover"/>), which stays as it is out of sight.</summary>
    internal void Cover()
    {
        _current = false;
        OnCovered();
    }

    /// <summary>EXIT over this page closed: the same page is in front again.</summary>
    internal async void Uncover()
    {
        if (_current)
        {
            return;
        }
        AppTrace.Write("returned " + GetType().Name);
        OnUncovered();
        if (Target is not { } target)
        {
            return;
        }
        _current = true;
        // What changed meanwhile is said now, behind the screen's title or the control focus goes back to.
        AnnounceNoticeSoon();
        if (_unsaid is { } say)
        {
            _unsaid = null;
            DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => SayInFront(say));
        }
        await AppearAsync(target);
    }

    /// <summary>What the page does when EXIT covers it: as when it is left, but a page can keep what must not be lost.</summary>
    protected virtual void OnCovered() => Target?.OnDisappearing();

    protected virtual void OnUncovered()
    {
    }

    /// <summary>
    /// Says something of this page to a screen reader while it is in front; under EXIT it waits until the page is back. A
    /// transfer code or a lost reservation must not be read out over the helplines.
    /// </summary>
    protected void SayInFront(Action say)
    {
        ArgumentNullException.ThrowIfNull(say);
        if (_current)
        {
            say();
        }
        else
        {
            _unsaid = say;
        }
    }

    protected void Say(string text) => SayInFront(() => App.GetService<IAccessibility>().Announce(text));

    // ---- the screen's notice, said once ----

    /// <summary>
    /// The notice this page shows now, which is what it says (the view model's notice; a page that leaves a notice out
    /// of its banner, as the inbox does with the vault notice while the shell's offline banner says the same, overrides
    /// this to match).
    /// </summary>
    protected virtual string? ShownNoticeText => (Target as ViewModelBase)?.NoticeText;

    private void OnTargetChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(ViewModelBase.NoticeText))
        {
            _noticeGeneration++;
            AnnounceNoticeSoon();
        }
    }

    /// <summary>
    /// Says the page's notice when it is new: on arrival (once loaded, after the screen's title, which the navigator
    /// announces first) and whenever the view model shows one while the page is current. The notice InfoBars never
    /// announce themselves (IsOpen stays true, only Visibility follows the notice): an InfoBar opening raised its own
    /// notification, but only once its automation peer existed, with the message it had at that moment (the clear-then-set
    /// of ShowNotice left it empty on some pages), and a "closed" notification before every repeated notice. Changes
    /// within one turn (ShowNotice clears, then sets) are said once, with the final text.
    /// </summary>
    private void AnnounceNoticeSoon()
    {
        if (_noticeQueued)
        {
            return;
        }
        _noticeQueued = true;
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            _noticeQueued = false;
            if (!_current || !IsLoaded || _announcedGeneration == _noticeGeneration || ShownNoticeText is not { Length: > 0 } text)
            {
                return;
            }
            _announcedGeneration = _noticeGeneration;
            (App.GetService<IAccessibility>() as WinUiAccessibility)?.AnnounceNotice(text);
        });
    }

    /// <summary>x:Bind helpers: visibility from a flag, inverted, or from text.</summary>
    public static Visibility Shown(bool value) => value ? Visibility.Visible : Visibility.Collapsed;

    public static Visibility Hidden(bool value) => value ? Visibility.Collapsed : Visibility.Visible;

    public static Visibility HasText(string? value) => string.IsNullOrEmpty(value) ? Visibility.Collapsed : Visibility.Visible;

    public static bool Not(bool value) => !value;

    /// <summary>Whether keyboard focus is on <paramref name="container"/> or inside it.</summary>
    protected static bool HasFocusWithin(UIElement container)
    {
        if (container.XamlRoot is not { } root)
        {
            return false;
        }
        var focused = FocusManager.GetFocusedElement(root) as DependencyObject;
        while (focused is not null)
        {
            if (ReferenceEquals(focused, container))
            {
                return true;
            }
            focused = VisualTreeHelper.GetParent(focused);
        }
        return false;
    }

    /// <summary>
    /// Whether keyboard focus is inside <paramref name="container"/>, nowhere, or in the title bar (where WinUI puts a
    /// lost focus): the user has not taken it elsewhere, so moving it on within the container keeps their place.
    /// </summary>
    protected static bool FocusIsWithinOrLost(UIElement container)
    {
        if (container.XamlRoot is not { } root || FocusManager.GetFocusedElement(root) is not DependencyObject focused)
        {
            return true;
        }
        return Services.FocusKeeper.IsInTitleBar(focused) || HasFocusWithin(container);
    }

    /// <summary>Whether keyboard focus is nowhere or in the title bar (where WinUI puts a lost focus).</summary>
    protected bool FocusIsLost() =>
        XamlRoot is not { } root || FocusManager.GetFocusedElement(root) is not DependencyObject focused
        || Services.FocusKeeper.IsInTitleBar(focused);

    /// <summary>
    /// Moves focus to the first of <paramref name="targets"/> that takes it. Used when the control that had focus
    /// collapses, so a keyboard or screen-reader user keeps their place instead of landing wherever WinUI puts a lost
    /// focus (the title bar). A control inside a panel that has just become visible is not loaded yet and refuses focus:
    /// it gets focus when it loads, if that happens within a moment.
    /// </summary>
    protected void MoveFocusSoon(params Control?[] targets) => DispatcherQueue.TryEnqueue(() =>
    {
        foreach (var target in targets)
        {
            if (target is null)
            {
                continue;
            }
            if (!target.IsLoaded && target.Visibility == Visibility.Visible)
            {
                var requested = Environment.TickCount64;
                void OnLoaded(object sender, RoutedEventArgs e)
                {
                    target.Loaded -= OnLoaded;
                    if (Environment.TickCount64 - requested < 2000)
                    {
                        target.Focus(FocusState.Programmatic);
                    }
                }
                target.Loaded += OnLoaded;
                return;
            }
            if (target.Focus(FocusState.Programmatic))
            {
                return;
            }
        }
    });

    /// <summary>
    /// Has a screen reader read <paramref name="element"/> (a polite live region) once it shows: setting
    /// AutomationProperties.LiveSetting alone announces nothing, the LiveRegionChanged event does.
    /// </summary>
    protected void AnnounceWhenShown(FrameworkElement element) => SayInFront(() => DispatcherQueue.TryEnqueue(() =>
    {
        var peer = FrameworkElementAutomationPeer.FromElement(element) ?? FrameworkElementAutomationPeer.CreatePeerForElement(element);
        peer?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
    }));

    /// <summary>Runs a command from an item button or a list click, unless it is still running (a double click).</summary>
    protected static void Run(System.Windows.Input.ICommand command, object? parameter)
    {
        if (command.CanExecute(parameter))
        {
            command.Execute(parameter);
        }
    }

    /// <summary>
    /// Runs a command from the page's keyboard shortcut, only while the page is in front: under EXIT it is hidden but still
    /// there, and Ctrl+Enter must not send a letter nobody sees.
    /// </summary>
    protected void RunShortcut(KeyboardAcceleratorInvokedEventArgs args, System.Windows.Input.ICommand command)
    {
        ArgumentNullException.ThrowIfNull(args);
        args.Handled = true;
        if (_current)
        {
            Run(command, null);
        }
    }

    /// <summary>
    /// Whether a screen shows its view model's notice. The vault notice is left out while the shell's offline banner
    /// says the same thing, so it never appears twice.
    /// </summary>
    public static bool ShowsNotice(bool hasNotice, string? noticeKey, bool shellOffline) =>
        hasNotice && !(shellOffline && noticeKey == LocaleKeys.VaultOfflineNotice);

    /// <summary>
    /// <see cref="ShowsNotice"/> for the notice InfoBar's Visibility, which alone shows and hides it (its IsOpen stays
    /// true, so it never announces itself: the page says the notice, see AnnounceNoticeSoon).
    /// </summary>
    public static Visibility NoticeVisibility(bool hasNotice, string? noticeKey, bool shellOffline) =>
        Shown(ShowsNotice(hasNotice, noticeKey, shellOffline));
}
