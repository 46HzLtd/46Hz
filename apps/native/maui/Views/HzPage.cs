using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.Maui.Localization;
using Hz46.Maui.Services;

namespace Hz46.Maui.Views;

/// <summary>
/// Base page: binds its view model, forwards Shell query parameters and the appearing / disappearing lifecycle, and
/// keeps crisis support one tap away from every screen: the navigation bar's EXIT tab on the signed-in screens, and
/// a compact EXIT button in the top app bar on the screens without the navigation bar (server picker, onboarding,
/// code recovery). The top app bar shows no title text: every page opens with its own headline (the Title style),
/// so the title is never shown twice.
/// </summary>
public abstract class HzPage : ContentPage, IQueryAttributable
{
    private readonly ViewModelBase _viewModel;
    private readonly Button? _exitShortcut;

    /// <summary>Whether the page is showing (between appearing and disappearing).</summary>
    private bool _appearing;

    /// <summary>Whether the page is showing: a page says nothing to TalkBack while another screen is in front.</summary>
    protected bool IsShowing => _appearing;

    /// <summary>Counts the changes of the view model's notice text; the notice is said once per change.</summary>
    private int _noticeGeneration;

    /// <summary>The change last said (-1 at first, so a notice the page first appears with is said; a page that appears
    /// again, a tab coming back, says only a notice that changed while it was away).</summary>
    private int _announcedGeneration = -1;

    private bool _noticeQueued;

    protected HzPage(ViewModelBase viewModel, bool exitShortcut = true)
    {
        _viewModel = viewModel ?? throw new ArgumentNullException(nameof(viewModel));
        BindingContext = viewModel;
        FollowNotice(viewModel, new WeakReference<HzPage>(this));
        var bar = new Grid { Padding = new Thickness(0, 0, 12, 0) };
        if (exitShortcut)
        {
            _exitShortcut = new Button
            {
                Command = new Command(() => _ = Handler?.MauiContext?.Services.GetService<INavigator>()?.GoToAsync(AppRoutes.Exit)),
                HorizontalOptions = LayoutOptions.End,
                VerticalOptions = LayoutOptions.Center,
                IsVisible = false,
            };
            _exitShortcut.SetDynamicResource(StyleProperty, "ExitPillButton");
            _exitShortcut.SetBinding(Button.TextProperty, new TranslateExtension { Key = LocaleKeys.NavExit }.ProvideValue(null!));
            _exitShortcut.SetBinding(SemanticProperties.DescriptionProperty, new TranslateExtension { Key = LocaleKeys.HomeCrisisButton }.ProvideValue(null!));
            bar.Children.Add(_exitShortcut);
        }
        Shell.SetTitleView(this, bar);
    }

    public void ApplyQueryAttributes(IDictionary<string, object> query)
    {
        ArgumentNullException.ThrowIfNull(query);
        _viewModel.ApplyParameters(new Dictionary<string, object>(query));
    }

    protected override async void OnAppearing()
    {
        base.OnAppearing();
        var inTabs = Shell.Current?.CurrentItem is TabBar;
        if (_exitShortcut is not null)
        {
            // Inside the main tab bar the EXIT tab is on screen; elsewhere the shortcut is the way to crisis support.
            _exitShortcut.IsVisible = !inTabs;
        }
        // A tab's root page has nothing to put in the top app bar (no back arrow, no shortcut): hide the empty bar and
        // give the headline the room the bar had.
        var hideBar = inTabs && Navigation.NavigationStack.Count <= 1;
        Shell.SetNavBarIsVisible(this, !hideBar);
        Padding = hideBar ? new Thickness(0, 32, 0, 0) : new Thickness(0);
        AppTrace.Write("appearing " + GetType().Name);
        _appearing = true;
        AnnounceNoticeSoon();
        try
        {
            await _viewModel.OnAppearingAsync();
        }
        catch (Exception ex) when (ex is InvalidOperationException or OperationCanceledException or HttpRequestException)
        {
            // The view model surfaces its own errors; a failed refresh must not take the page down.
            AppTrace.Write("appearing-failed " + ex.GetType().Name);
        }
    }

    protected override void OnDisappearing()
    {
        base.OnDisappearing();
        _appearing = false;
        _viewModel.OnDisappearing();
    }

    /// <summary>
    /// Follows the view model's notice for the page's whole life (the view model is the page's own): a notice that
    /// changes while the page is away is said when it appears again. Weakly, as LocalizedObject subscribes: a view model
    /// kept alive by something else for a while (the composer's lease timer) must not keep a popped page alive with it.
    /// Static, so the handler's closure holds no reference to the page (a lambda in the constructor that uses
    /// <c>this</c> would put the page into the same closure).
    /// </summary>
    private static void FollowNotice(ViewModelBase viewModel, WeakReference<HzPage> page)
    {
        System.ComponentModel.PropertyChangedEventHandler? handler = null;
        handler = (sender, e) =>
        {
            if (page.TryGetTarget(out var target))
            {
                target.OnViewModelChanged(sender, e);
            }
            else
            {
                viewModel.PropertyChanged -= handler;
            }
        };
        viewModel.PropertyChanged += handler;
    }

    private void OnViewModelChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(ViewModelBase.NoticeText))
        {
            _noticeGeneration++;
            AnnounceNoticeSoon();
        }
    }

    /// <summary>
    /// Has TalkBack say the page's notice (the banner is a plain label, which says nothing by itself) when the page
    /// appears with one and whenever the view model shows a new one while it shows. A view model never announces its
    /// notice itself, so it is heard once; the clear-then-set of ViewModelBase.ShowNotice is said once, with the final
    /// text.
    /// </summary>
    private void AnnounceNoticeSoon()
    {
        if (_noticeQueued)
        {
            return;
        }
        _noticeQueued = true;
        Dispatcher.Dispatch(() =>
        {
            _noticeQueued = false;
            if (!_appearing || _announcedGeneration == _noticeGeneration || _viewModel.NoticeText is not { Length: > 0 } text)
            {
                return;
            }
            _announcedGeneration = _noticeGeneration;
            SemanticScreenReader.Default.Announce(text);
        });
    }
}
