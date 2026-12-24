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
/// <item>the window's root frame: startup, server picker, onboarding and recovery (no navigation pane), plus EXIT
/// pushed before sign-in;</item>
/// <item>the shell page's content frame: the sections (inbox, write, reply pool, EXIT, settings) and the screens pushed
/// on them.</item>
/// </list>
/// Going to a section's root clears the content frame, so no screen of another flow stays behind (the MAUI Write tab
/// kept a submitted letter's review screen). While the inbox shows its list and detail side by side, a letter opens in
/// its detail pane instead of as a screen of its own. Every navigation runs as its own UI-thread step, in call order, so
/// a page that navigates while it appears never re-enters a frame mid-navigation.
/// </summary>
public sealed class WinUiNavigator : INavigator
{
    private static readonly IReadOnlyDictionary<string, object> NoParameters = new Dictionary<string, object>();

    private DispatcherQueue? _queue;
    private bool _asksConsent;
    private Frame? _root;

    /// <summary>After every navigation in either frame (the window updates its back button and EXIT button).</summary>
    public event EventHandler? Navigated;

    public void Attach(Frame root, DispatcherQueue queue)
    {
        _root = root;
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

    public bool CanGoBack => (Shell?.ContentFrame.CanGoBack ?? false) || (_root?.CanGoBack ?? false);

    /// <summary>The page the user sees: the shell's current page, else the root frame's.</summary>
    public Type? CurrentPageType => Shell is { } shell ? shell.ContentFrame.Content?.GetType() : _root?.Content?.GetType();

    public Task GoToAsync(string route, IReadOnlyDictionary<string, object>? parameters = null) =>
        RunAsync(() => Push(route, parameters ?? NoParameters), "push " + route);

    public Task GoToRootAsync(string route, IReadOnlyDictionary<string, object>? parameters = null) =>
        RunAsync(() => Root(route, parameters ?? NoParameters), "root " + route);

    public Task GoBackAsync() => RunAsync(Back, "back");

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
    /// typed on it would be gone. Whatever the server refused asks for it, which can be two requests at once, or a late
    /// answer after the person went to the support resources: one dialog is enough, and nothing covers the helplines.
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

    private void Back()    {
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

    /// <summary>The page the user sees: the shell's current page, else the root frame's.</summary>
    private Page? CurrentPage => Shell is { } shell ? shell.ContentFrame.Content as Page : _root?.Content as Page;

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
    /// the screen's title, so a keyboard or screen-reader user arrives on the new screen instead of the title bar.
    /// </summary>
    private void FocusNewScreenWhenLoaded()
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
            if (FocusManager.FindFirstFocusableElement(page) is { } first)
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

    private Task RunAsync(Action navigate, string trace)
    {
        var completion = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        if (_queue is null || !_queue.TryEnqueue(() =>
            {
                try
                {
                    var focusFollows = FocusGoesWithThePage();
                    navigate();
                    if (focusFollows)
                    {
                        FocusNewScreenWhenLoaded();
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
