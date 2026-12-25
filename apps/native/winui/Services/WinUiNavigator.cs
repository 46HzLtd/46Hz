using Hz46.Core.ViewModels;
using Hz46.WinUI.Views;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;

namespace Hz46.WinUI.Services;

/// <summary>
/// <see cref="INavigator"/> over two frames:
/// <list type="bullet">
/// <item>the window's root frame: startup, server picker, onboarding and recovery (no navigation pane);</item>
/// <item>the shell page's content frame: the sections (inbox, write, reply pool, EXIT, settings) and the screens pushed
/// on them.</item>
/// </list>
/// Going to a section's root clears the content frame, so no screen of another flow stays behind (the MAUI Write tab
/// kept a submitted letter's review screen). While the inbox shows its list and detail side by side, a letter opens in
/// its detail pane instead of as a screen of its own. EXIT is laid over the screen in use, wherever it is opened from, so
/// nothing typed there is lost (<see cref="ExitCover"/>); it is a section root only where the screen before it is over (a
/// letter or reply routed to support, a suspended letterbox). Only the person closes it: what the screens underneath ask
/// for meanwhile (a reply that was sent, an ended session) waits until then. Every navigation runs as its own UI-thread
/// step, in call order, so a page that navigates while it appears never re-enters a frame mid-navigation.
/// </summary>
public sealed class WinUiNavigator : INavigator
{
    private static readonly IReadOnlyDictionary<string, object> NoParameters = new Dictionary<string, object>();

    private DispatcherQueue? _queue;
    private bool _asksConsent;
    private Frame? _root;

    /// <summary>EXIT over the screens before a session; the shell page has its own.</summary>
    private ExitCover? _rootExit;

    /// <summary>What the screens under EXIT asked for while it was open, in order.</summary>
    private readonly List<Waiting> _waiting = [];

    /// <summary>A navigation that waits for EXIT to close.</summary>
    private sealed record Waiting(string Route, bool ToRoot, Action Go)
    {
        /// <summary>The session is over or changes: this comes before anywhere else the person wants to go.</summary>
        public bool LeavesShell => ToRoot && Route is AppRoutes.Startup or AppRoutes.ServerPicker or AppRoutes.Onboarding;
    }

    /// <summary>After every navigation in either frame (the window updates its back button and EXIT button).</summary>
    public event EventHandler? Navigated;

    public void Attach(Frame root, Frame rootExit, DispatcherQueue queue)
    {
        _root = root;
        _rootExit = new ExitCover(root, rootExit);
        _queue = queue;
        root.Navigated += (_, _) =>
        {
            if (Shell is { } shell)
            {
                shell.ContentNavigated -= OnContentNavigated;
                shell.ContentNavigated += OnContentNavigated;
            }
            Navigated?.Invoke(this, EventArgs.Empty);
        };
    }

    internal ShellPage? Shell => _root?.Content as ShellPage;

    /// <summary>EXIT over the screen in use: the shell's, else the one of the screens before a session.</summary>
    private ExitCover? Exit => Shell?.Exit ?? _rootExit;

    public bool CanGoBack => Exit is { IsOpen: true } || (Shell?.ContentFrame.CanGoBack ?? false) || (_root?.CanGoBack ?? false);

    /// <summary>The page the user sees: EXIT while it is open, else the shell's current page or the root frame's.</summary>
    public Type? CurrentPageType => CurrentPage?.GetType();

    public Task GoToAsync(string route, IReadOnlyDictionary<string, object>? parameters = null) =>
        RunAsync(() => Push(route, parameters ?? NoParameters), "push " + route, new Waiting(route, false, () => Push(route, parameters ?? NoParameters)));

    public Task GoToRootAsync(string route, IReadOnlyDictionary<string, object>? parameters = null) =>
        RunAsync(() => Root(route, parameters ?? NoParameters), "root " + route, new Waiting(route, true, () => Root(route, parameters ?? NoParameters)));

    public Task GoBackAsync() => RunAsync(Back, "back", new Waiting("back", false, Back));

    /// <summary>The title bar's Back: closes EXIT, else leaves the screen.</summary>
    public Task LeaveScreenAsync() => RunAsync(() =>
    {
        if (Exit is { IsOpen: true } exit)
        {
            CloseExit(exit, null);
        }
        else
        {
            Back();
        }
    }, "leave");

    /// <summary>A navigation item was chosen: EXIT over the screen in use, the section EXIT was opened from (back to what
    /// was being read or written there), or another section's root.</summary>
    public Task OpenSectionAsync(string route) => RunAsync(() =>
    {
        if (route == AppRoutes.Exit)
        {
            Push(route, NoParameters);
        }
        else if (Exit is { IsOpen: true } exit)
        {
            CloseExit(exit, route);
        }
        else
        {
            Root(route, NoParameters);
        }
    }, "section " + route);

    /// <summary>The page type registered for <paramref name="route"/>; <c>null</c> for screens of later phases.</summary>
    public static Type? PageFor(string route) => route switch
    {
        AppRoutes.Startup => typeof(StartupPage),
        AppRoutes.ServerPicker => typeof(ServerPickerPage),
        AppRoutes.Onboarding => typeof(OnboardingPage),
        AppRoutes.Recovery => typeof(MigrationRecoveryPage),
        AppRoutes.Inbox => typeof(InboxPage),
        AppRoutes.Letter => typeof(LetterDetailPage),
        AppRoutes.Write => typeof(WriteLetterPage),
        AppRoutes.Review => typeof(ReviewDiffPage),
        AppRoutes.Pool => typeof(ReplyPoolPage),
        AppRoutes.Composer => typeof(ReplyComposerPage),
        AppRoutes.Exit => typeof(ExitSupportPage),
        AppRoutes.Settings => typeof(SettingsPage),
        AppRoutes.Records => typeof(MyRecordsPage),
        AppRoutes.DeleteMailbox => typeof(DeleteMailboxPage),
        _ => null,
    };

    /// <summary>The section a page belongs to (selects its navigation item).</summary>
    public static string? SectionOf(Type? page) => page?.Name switch
    {
        nameof(InboxPage) or nameof(LetterDetailPage) => AppRoutes.Inbox,
        nameof(WriteLetterPage) or nameof(ReviewDiffPage) => AppRoutes.Write,
        nameof(ReplyPoolPage) or nameof(ReplyComposerPage) => AppRoutes.Pool,
        nameof(ExitSupportPage) => AppRoutes.Exit,
        nameof(SettingsPage) or nameof(MyRecordsPage) or nameof(DeleteMailboxPage) => AppRoutes.Settings,
        _ => null,
    };

    private void Root(string route, IReadOnlyDictionary<string, object> parameters)
    {
        if (_root is null)
        {
            return;
        }
        _waiting.Clear();
        Exit?.Close(returning: false);
        if (route is AppRoutes.Startup or AppRoutes.ServerPicker or AppRoutes.Onboarding)
        {
            _root.Navigate(PageFor(route)!, parameters, new EntranceNavigationTransitionInfo());
            _root.BackStack.Clear();
            return;
        }
        if (PageFor(route) is not { } page)
        {
            AppTrace.Write("route-missing " + route);
            return;
        }
        EnsureShell().ShowSection(route, page, parameters);
    }

    private void Push(string route, IReadOnlyDictionary<string, object> parameters)
    {
        if (_root is null)
        {
            return;
        }
        if (route == AppRoutes.Consent)
        {
            _ = AskConsentAsync();
            return;
        }
        if (route == AppRoutes.Exit)
        {
            // Nothing is under EXIT where it is a section root: it is there already.
            if (Exit is { } exit && (exit.IsOpen || CurrentPageType != typeof(ExitSupportPage)))
            {
                exit.Open(parameters);
                Shell?.SelectCurrentSection();
            }
            return;
        }
        if (PageFor(route) is not { } page)
        {
            AppTrace.Write("route-missing " + route);
            return;
        }
        if (Shell is { } shell && route != AppRoutes.Recovery)
        {
            if (route == AppRoutes.Letter && shell.ContentFrame.Content is InboxPage { IsTwoPane: true } inbox)
            {
                inbox.ShowDetail(parameters);
                return;
            }
            shell.Push(page, parameters);
        }
        else
        {
            _root.Navigate(page, parameters, new DrillInNavigationTransitionInfo());
        }
    }

    /// <summary>
    /// The consent is a dialog here, not a screen: the content frame makes a page anew when it comes back, and what was
    /// typed on it would be gone. Whatever the server refused asks for it, which can be two requests at once: one dialog
    /// is enough. Nothing covers the helplines: a late answer after the person went there asks when they come back. The way
    /// from the dialog to the support resources keeps the page too (<see cref="ExitCover"/>).
    /// </summary>
    private async Task AskConsentAsync()
    {
        if (_asksConsent || CurrentPageType == typeof(ExitSupportPage))
        {
            return;
        }
        _asksConsent = true;
        try
        {
            var strings = App.Strings;
            var exit = await App.GetService<DialogService>().ShowConsentAsync(App.GetService<ConsentViewModel>(),
                strings.ConsentRenewTitle, strings.ConsentRenewSubmit, strings.ConsentRenewClose);
            if (exit)
            {
                await GoToAsync(AppRoutes.Exit);
            }
        }
        finally
        {
            _asksConsent = false;
        }
    }

    /// <summary>
    /// The person closes EXIT: back to the screen it was opened from, or where that screen asked to go meanwhile (the
    /// reply was sent: the inbox, which says so), or to the section they chose instead.
    /// </summary>
    private void CloseExit(ExitCover exit, string? section)
    {
        var covered = exit.Covered;
        if (section is not null && section != SectionOf(covered?.GetType())
            && !_waiting.Any(w => w.LeavesShell || (w.ToRoot && w.Route == section)))
        {
            Root(section, NoParameters);
            return;
        }
        var waiting = _waiting.ToList();
        _waiting.Clear();
        exit.Close(returning: waiting.Count == 0);
        foreach (var next in waiting)
        {
            AppTrace.Write("route after exit " + next.Route);
            next.Go();
        }
        if (waiting.Count > 0 && covered is not null && ReferenceEquals(CurrentPage, covered))
        {
            // What waited left the screen where it is (the consent's dialog, a letter beside the inbox's list).
            covered.Uncover();
        }
        Shell?.SelectCurrentSection();
    }

    private void Back()
    {
        if (Shell is { ContentFrame.CanGoBack: true } shell)
        {
            shell.ContentFrame.GoBack();
        }
        else if (_root is { CanGoBack: true } root)
        {
            root.GoBack();
        }
    }

    private ShellPage EnsureShell()
    {
        if (Shell is { } shell)
        {
            return shell;
        }
        _root!.Navigate(typeof(ShellPage), null, new DrillInNavigationTransitionInfo());
        _root.BackStack.Clear();
        return (ShellPage)_root.Content;
    }

    private void OnContentNavigated(object? sender, EventArgs e) => Navigated?.Invoke(this, EventArgs.Empty);

    private Page? CurrentPage => Exit?.Page;

    /// <summary>
    /// Whether keyboard focus goes away with the page being left: it is on that page, in the title bar (EXIT, Back) or
    /// nowhere. Focus in the navigation pane stays where it is.
    /// </summary>
    private bool FocusGoesWithThePage()
    {
        if (_root?.XamlRoot is not { } xamlRoot)
        {
            return false;
        }
        var focused = FocusManager.GetFocusedElement(xamlRoot) as DependencyObject;
        return focused is null || FocusKeeper.IsInTitleBar(focused) || IsInside(focused, CurrentPage);
    }

    /// <summary>
    /// Puts focus on the new screen's first control once it has loaded (unless the page placed it itself) and announces
    /// the screen's title, so a keyboard or screen-reader user arrives on the new screen instead of the title bar. Back
    /// from EXIT, it goes to <paramref name="lastUsed"/>, where the person was (the text box, with its caret).
    /// </summary>
    private void FocusNewScreenWhenLoaded(Control? lastUsed)
    {
        if (CurrentPage is not { } page)
        {
            return;
        }
        void FocusNow()
        {
            if (page.XamlRoot is not { } xamlRoot)
            {
                return;
            }
            var focused = FocusManager.GetFocusedElement(xamlRoot) as DependencyObject;
            if (focused is not null && IsInside(focused, page))
            {
                return;
            }
            if (lastUsed is not null && IsInside(lastUsed, page) && lastUsed.Focus(FocusState.Programmatic))
            {
                // Its place says where the person is again.
            }
            else if (FocusManager.FindFirstFocusableElement(page) is { } first)
            {
                _ = FocusManager.TryFocusAsync(first, FocusState.Programmatic);
            }
            if (FindHeading(page) is { Length: > 0 } title)
            {
                App.GetService<IAccessibility>().Announce(title);
            }
        }
        if (page.IsLoaded)
        {
            _queue?.TryEnqueue(FocusNow);
            return;
        }
        void OnLoaded(object sender, RoutedEventArgs e)
        {
            page.Loaded -= OnLoaded;
            FocusNow();
        }
        page.Loaded += OnLoaded;
    }

    private static bool IsInside(DependencyObject element, DependencyObject? container)
    {
        for (var current = element; current is not null && container is not null; current = VisualTreeHelper.GetParent(current))
        {
            if (ReferenceEquals(current, container))
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>The text of the page's first level-1 heading (its title), if it shows one.</summary>
    private static string? FindHeading(DependencyObject parent)
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = VisualTreeHelper.GetChild(parent, i);
            if (child is TextBlock { Visibility: Visibility.Visible } text
                && AutomationProperties.GetHeadingLevel(text) == AutomationHeadingLevel.Level1)
            {
                return text.Text;
            }
            if (child is UIElement { Visibility: Visibility.Collapsed })
            {
                continue;
            }
            if (FindHeading(child) is { } found)
            {
                return found;
            }
        }
        return null;
    }

    /// <param name="navigate">The step.</param>
    /// <param name="trace">Its name in the trace.</param>
    /// <param name="waiting">What to keep for later when a screen asks for it while EXIT is open; <c>null</c> for what the
    /// person does. The ways to EXIT itself never wait: they bring their own notice.</param>
    private Task RunAsync(Action navigate, string trace, Waiting? waiting = null)
    {
        var completion = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        if (_queue is null || !_queue.TryEnqueue(() =>
            {
                if (waiting is not null && waiting.Route != AppRoutes.Exit && Exit is { IsOpen: true })
                {
                    _waiting.Add(waiting);
                    AppTrace.Write("route waits for exit to close: " + trace);
                    completion.SetResult();
                    return;
                }
                try
                {
                    var focusFollows = FocusGoesWithThePage();
                    var exit = Exit is { IsOpen: true } open ? open : null;
                    navigate();
                    if (focusFollows)
                    {
                        FocusNewScreenWhenLoaded(exit is { IsOpen: false } ? exit.LastUsed : null);
                    }
                    AppTrace.Write("route " + trace);
                }
                catch (Exception ex)
                {
                    AppTrace.Write("route-failed " + trace + " " + AppTrace.Describe(ex));
                }
                // Once more after the back stacks were cleared (the frames' own events fire mid-navigation).
                Navigated?.Invoke(this, EventArgs.Empty);
                completion.SetResult();
            }))
        {
            completion.SetResult();
        }
        return completion.Task;
    }
}
