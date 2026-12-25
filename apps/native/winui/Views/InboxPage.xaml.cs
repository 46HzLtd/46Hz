using System.Collections.Specialized;
using System.ComponentModel;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media.Animation;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.WinUI.Views;

/// <summary>
/// Inbox (route <c>inbox</c>, design spec 8.3.7 (5)): the user's letters and the replies they sent, as list-details.
/// <list type="bullet">
/// <item>Two panes (content at least <see cref="TwoPaneMinWidth"/> wide): selecting a row, with the mouse or the arrow
/// keys, opens that letter in the detail pane. The navigator sends route <c>letter</c> there too.</item>
/// <item>One pane: the list alone; clicking a row or pressing Enter opens the letter as its own screen.</item>
/// </list>
/// A visit from the navigation (also after a letter was deleted) starts with an empty detail pane; coming back from a
/// letter keeps the tab and the scroll position, because the page is cached. Every visit reloads the list.
/// </summary>
public sealed partial class InboxPage : HzPage
{
    /// <summary>
    /// Content width from which the list (360) and the letter detail (at least 480) sit side by side. The default
    /// 1200 DIP window with the navigation pane open leaves about 879, so both panes show without resizing.
    /// </summary>
    private const double TwoPaneMinWidth = 840;

    /// <summary>The list's width beside the detail pane.</summary>
    private const double ListPaneWidth = 360;

    private readonly DispatcherQueueTimer _restoreTimer;
    private string? _paneLetterId;
    private bool _paneFromReplies;
    private bool _syncingSelection;

    /// <summary>Whether focus was in the error bar (on Retry) when its error cleared.</summary>
    private bool _focusInError;

    /// <summary>
    /// Set while focus should move to the list once the reload finishes: Retry closed the error bar together with
    /// itself, or the inbox came back after a letter was deleted.
    /// </summary>
    private bool _focusListWhenLoaded;

    /// <summary>Whether Refresh took focus when Retry's error bar closed under it (see Vm_PropertyChanged).</summary>
    private bool _refreshHoldsFocus;

    public InboxPage()
    {
        Target = Vm;
        InitializeComponent();
        _restoreTimer = DispatcherQueue.CreateTimer();
        _restoreTimer.Interval = TimeSpan.FromMilliseconds(150);
        _restoreTimer.IsRepeating = false;
        _restoreTimer.Tick += (_, _) => RestoreSelection();
        Vm.Letters.CollectionChanged += OnListChanged;
        Vm.SentReplies.CollectionChanged += OnListChanged;
        // The page is cached and owns its view model, so these stay subscribed for as long as the page lives.
        Vm.PropertyChanging += Vm_PropertyChanging;
        Vm.PropertyChanged += Vm_PropertyChanged;
        Vm.RefreshCommand.PropertyChanged += RefreshCommand_PropertyChanged;
    }

    public InboxViewModel Vm { get; } = App.GetService<InboxViewModel>();

    /// <summary>The session router: while its offline banner shows, the vault notice is not repeated here.</summary>
    public AppShellViewModel Session { get; } = App.GetService<AppShellViewModel>();

    /// <summary>The page says only the notice its banner shows (<see cref="HzPage.ShowsNotice"/>).</summary>
    protected override string? ShownNoticeText =>
        ShowsNotice(Vm.HasNotice, Vm.NoticeKey, Session.IsOffline) ? Vm.NoticeText : null;

    /// <summary>Whether the list and the letter detail sit side by side.</summary>
    public bool IsTwoPane { get; private set; }

    /// <summary>Opens a letter in the detail pane (two panes only).</summary>
    internal void ShowDetail(IReadOnlyDictionary<string, object> parameters)
    {
        if (!parameters.TryGetValue(NavParams.LetterId, out var value) || value is not string letterId
            || (letterId == _paneLetterId && DetailHost.Content is LetterDetailPage))
        {
            return;
        }
        _paneLetterId = letterId;
        _paneFromReplies = RepliesTab.IsSelected;
        // One selected row across both lists: the one whose letter the pane shows.
        _syncingSelection = true;
        try
        {
            (_paneFromReplies ? LettersList : RepliesList).SelectedItem = null;
        }
        finally
        {
            _syncingSelection = false;
        }
        DetailPlaceholder.Visibility = Visibility.Collapsed;
        AppTrace.Write("route pane letter");
        DetailHost.Navigate(typeof(LetterDetailPage), parameters, new EntranceNavigationTransitionInfo());
        DetailHost.BackStack.Clear();
    }

    /// <summary>x:Bind: an empty state shows once loading finished without items.</summary>
    public static Visibility EmptyState(bool hasItems, bool isBusy) =>
        hasItems || isBusy ? Visibility.Collapsed : Visibility.Visible;

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        if (e.NavigationMode == NavigationMode.New)
        {
            ClearDetail();
        }
        App.Strings.PropertyChanged += Strings_PropertyChanged;
        base.OnNavigatedTo(e);
        // Back after a letter was deleted: the navigator puts focus on the first control. Once the reload (started
        // above) shows what is left, focus moves to the list, or to the empty state's Write button.
        if (e.NavigationMode == NavigationMode.New
            && e.Parameter is IReadOnlyDictionary<string, object> parameters
            && parameters.TryGetValue(NavParams.Notice, out var notice) && notice is LocaleKeys.LetterDeleteSuccess or LocaleKeys.ReplyDeleted)
        {
            _focusListWhenLoaded = true;
            FocusListWhenLoaded();
        }
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        App.Strings.PropertyChanged -= Strings_PropertyChanged;
        base.OnNavigatedFrom(e);
    }

    /// <summary>The letter in the detail pane goes out of sight and comes back with the inbox.</summary>
    protected override void OnCovered()
    {
        base.OnCovered();
        (DetailHost.Content as HzPage)?.Cover();
    }

    protected override void OnUncovered()
    {
        base.OnUncovered();
        (DetailHost.Content as HzPage)?.Uncover();
    }

    private static Dictionary<string, object> LetterParameters(string letterId) => new() { [NavParams.LetterId] = letterId };

    private void RootGrid_SizeChanged(object sender, SizeChangedEventArgs e) => SetTwoPane(e.NewSize.Width >= TwoPaneMinWidth);

    private void SetTwoPane(bool twoPane)
    {
        if (twoPane == IsTwoPane)
        {
            return;
        }
        IsTwoPane = twoPane;
        ListColumn.Width = twoPane ? new GridLength(ListPaneWidth) : new GridLength(1, GridUnitType.Star);
        DetailColumn.Width = twoPane ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
        DetailPane.Visibility = twoPane ? Visibility.Visible : Visibility.Collapsed;
        // Two panes: the selected row is the letter in the pane. One pane: a row opens its letter as a screen.
        var mode = twoPane ? ListViewSelectionMode.Single : ListViewSelectionMode.None;
        _syncingSelection = true;
        try
        {
            LettersList.SelectionMode = mode;
            RepliesList.SelectionMode = mode;
        }
        finally
        {
            _syncingSelection = false;
        }
        if (!twoPane)
        {
            ClearDetail();
        }
    }

    private void ClearDetail()
    {
        _paneLetterId = null;
        DetailHost.Content = null;
        DetailHost.BackStack.Clear();
        DetailPlaceholder.Visibility = Visibility.Visible;
        _syncingSelection = true;
        try
        {
            LettersList.SelectedItem = null;
            RepliesList.SelectedItem = null;
        }
        finally
        {
            _syncingSelection = false;
        }
    }

    private void ListSelector_SelectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        // Raised while the page loads, before the panels below the selector exist.
        if (LettersPanel is null || RepliesPanel is null)
        {
            return;
        }
        var replies = sender.SelectedItem == RepliesTab;
        LettersPanel.Visibility = replies ? Visibility.Collapsed : Visibility.Visible;
        RepliesPanel.Visibility = replies ? Visibility.Visible : Visibility.Collapsed;
    }

    private void LettersList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncingSelection && IsTwoPane && LettersList.SelectedItem is InboxLetterItemViewModel letter)
        {
            ShowDetail(LetterParameters(letter.Id));
        }
    }

    private void LettersList_ItemClick(object sender, ItemClickEventArgs e)
    {
        if (!IsTwoPane && e.ClickedItem is InboxLetterItemViewModel letter)
        {
            Run(Vm.OpenLetterCommand, letter);
        }
    }

    private void RepliesList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncingSelection && IsTwoPane && RepliesList.SelectedItem is SentReplyItemViewModel reply)
        {
            ShowDetail(LetterParameters(reply.LetterId));
        }
    }

    private void RepliesList_ItemClick(object sender, ItemClickEventArgs e)
    {
        if (!IsTwoPane && e.ClickedItem is SentReplyItemViewModel reply)
        {
            Run(Vm.OpenSentReplyCommand, reply);
        }
    }

    /// <summary>Deletes a sent reply. Its row goes with the focused button, so focus moves on to the list, and the pane
    /// closes when it shows that letter, which its writer can no longer open.</summary>
    private async void DeleteReply_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: SentReplyItemViewModel reply } || !Vm.DeleteSentReplyCommand.CanExecute(reply))
        {
            return;
        }
        await Vm.DeleteSentReplyCommand.ExecuteAsync(reply);
        if (Vm.SentReplies.Any(row => row.Reply.Id == reply.Reply.Id))
        {
            return;
        }
        if (_paneLetterId == reply.LetterId)
        {
            ClearDetail();
        }
        WhenLaidOut(() =>
        {
            if (IsLoaded && FocusIsHereOrLost())
            {
                FocusList();
            }
        });
    }

    /// <summary>Adds the next older sent replies. The button moves below them (or goes, with its focus), so focus goes on
    /// to the first of them.</summary>
    private async void OlderReplies_Click(object sender, RoutedEventArgs e)
    {
        if (!Vm.ShowOlderRepliesCommand.CanExecute(null))
        {
            return;
        }
        var shown = Vm.SentReplies.Count;
        await Vm.ShowOlderRepliesCommand.ExecuteAsync(null);
        if (Vm.SentReplies.Count <= shown)
        {
            return;
        }
        var first = Vm.SentReplies[shown];
        RepliesList.ScrollIntoView(first);
        WhenLaidOut(() =>
        {
            if (IsLoaded && FocusIsHereOrLost() && RepliesList.ContainerFromItem(first) is ListViewItem row)
            {
                row.Focus(FocusState.Programmatic);
            }
        });
    }

    private void OnListChanged(object? sender, NotifyCollectionChangedEventArgs e)
    {
        if (IsTwoPane && _paneLetterId is not null)
        {
            _restoreTimer.Start();
        }
    }

    /// <summary>After the list reloads (every visit, F5, a delivered reply), selects the pane letter's row again.</summary>
    private void RestoreSelection()
    {
        if (!IsTwoPane || _paneLetterId is not { } letterId)
        {
            return;
        }
        var list = _paneFromReplies ? RepliesList : LettersList;
        object? row = _paneFromReplies
            ? Vm.SentReplies.FirstOrDefault(r => r.LetterId == letterId)
            : Vm.Letters.FirstOrDefault(l => l.Id == letterId);
        if (row is null || list.SelectedItem == row)
        {
            return;
        }
        _syncingSelection = true;
        try
        {
            list.SelectedItem = row;
        }
        finally
        {
            _syncingSelection = false;
        }
    }

    // ---- keeping focus when Retry's error bar closes under it ----

    private void Refresh_Click(object sender, RoutedEventArgs e) => Run(Vm.RefreshCommand, null);

    /// <summary>Ctrl+N.</summary>
    private void Write_Invoked(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args) => RunShortcut(args, Vm.WriteCommand);

    private void Vm_PropertyChanging(object? sender, PropertyChangingEventArgs e)
    {
        if (e.PropertyName == nameof(InboxViewModel.ErrorKey))
        {
            _focusInError = Vm.HasError && HasFocusWithin(ErrorBar);
        }
    }

    private void Vm_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(InboxViewModel.ErrorKey) when _focusInError && !Vm.HasError:
                // Retry started a reload, which closed the error bar together with the focused button. Refresh (always
                // enabled) holds focus meanwhile; the list takes it once loaded if the user left it there.
                _focusInError = false;
                _focusListWhenLoaded = true;
                _refreshHoldsFocus = RefreshButton.Focus(FocusState.Programmatic);
                break;
            case nameof(InboxViewModel.IsBusy):
                FocusListWhenLoaded();
                break;
        }
    }

    private void RefreshCommand_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(Vm.RefreshCommand.IsRunning))
        {
            FocusListWhenLoaded();
        }
    }

    /// <summary>
    /// Once the reload has finished (not busy, Retry's command done), moves focus to the shown list's selected or first
    /// row, else its empty state's button, or back to Retry if the reload failed again. Retry's error bar closed with the
    /// focused button, and the rows a failed load left empty only exist once the reload has filled them, so focus can
    /// only go to them afterwards (an ordinary refresh updates rows in place and keeps focus on its own).
    /// </summary>
    private void FocusListWhenLoaded()
    {
        if (!_focusListWhenLoaded || Vm.IsBusy || Vm.RefreshCommand.IsRunning)
        {
            return;
        }
        _focusListWhenLoaded = false;
        var afterRetry = _refreshHoldsFocus;
        _refreshHoldsFocus = false;
        WhenLaidOut(() =>
        {
            // After Retry: only if focus is still on Refresh, where the closing error bar put it (or lost). After a
            // deletion: anywhere on the page, where the navigator put it on arrival.
            if (!IsLoaded || (afterRetry ? !(HasFocusWithin(RefreshButton) || FocusIsLost()) : !FocusIsHereOrLost()))
            {
                return;
            }
            if (Vm.HasError)
            {
                MoveFocusSoon(RetryButton);
                return;
            }
            FocusList();
        });
    }

    /// <summary>
    /// Moves focus to the shown list's selected or first row, else its empty state's button. Also used by the letter in
    /// the detail pane when it has nothing left to focus (the letter turned out to be gone).
    /// </summary>
    internal void FocusList()
    {
        var replies = RepliesTab.IsSelected;
        var list = replies ? RepliesList : LettersList;
        var hasRows = replies ? Vm.HasSentReplies : Vm.HasLetters;
        var row = !hasRows ? null : list.SelectedItem is { } selected ? list.ContainerFromItem(selected) : list.ContainerFromIndex(0);
        MoveFocusSoon(row as Control, hasRows ? list : null, replies ? EmptyRepliesBrowseButton : EmptyWriteButton);
    }

    /// <summary>Runs <paramref name="action"/> after the next layout pass, when rows and controls just shown exist.</summary>
    private void WhenLaidOut(Action action)
    {
        void OnLayoutUpdated(object? sender, object e)
        {
            LayoutUpdated -= OnLayoutUpdated;
            action();
        }
        LayoutUpdated += OnLayoutUpdated;
        InvalidateArrange();
    }

    /// <summary>
    /// Whether focus is on this page, nowhere, or in the title bar (where WinUI puts a lost focus): the user has not
    /// taken it elsewhere, such as to the navigation pane, while the list reloaded.
    /// </summary>
    private bool FocusIsHereOrLost()
    {
        if (!IsLoaded || XamlRoot is not { } root)
        {
            return false;
        }
        var focused = FocusManager.GetFocusedElement(root) as DependencyObject;
        return focused is null || FocusKeeper.IsInTitleBar(focused) || HasFocusWithin(this);
    }

    // ---- row names ----

    // Rows are announced by what they show (the data items have no text of their own): a letter by status, date,
    // excerpt, tags, reply count and the vault badge; a sent reply by status, date, the letter it answered, excerpt.
    private void LettersList_ContainerContentChanging(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (!args.InRecycleQueue && args.Item is InboxLetterItemViewModel letter)
        {
            AutomationProperties.SetName(args.ItemContainer, Describe(letter));
        }
    }

    private void RepliesList_ContainerContentChanging(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (!args.InRecycleQueue && args.Item is SentReplyItemViewModel reply)
        {
            AutomationProperties.SetName(args.ItemContainer, Describe(reply));
        }
    }

    private static string Describe(InboxLetterItemViewModel letter) => JoinShown(
        letter.StatusText,
        letter.DateText,
        letter.Excerpt,
        letter.TagsText,
        letter.ShowsReplyCount ? letter.ReplyCountText : null,
        letter.IsFromVault ? App.Strings.VaultKeptBadge : null);

    private static string Describe(SentReplyItemViewModel reply) =>
        JoinShown(reply.StatusText, reply.DateText, reply.ContextText, reply.Excerpt);

    /// <summary>A row's parts in reading order, leaving out those it does not show (empty).</summary>
    private static string JoinShown(params string?[] parts) => string.Join(", ", parts.Where(part => !string.IsNullOrEmpty(part)));

    private void Strings_PropertyChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        foreach (var letter in Vm.Letters)
        {
            if (LettersList.ContainerFromItem(letter) is DependencyObject container)
            {
                AutomationProperties.SetName(container, Describe(letter));
            }
        }
        foreach (var reply in Vm.SentReplies)
        {
            if (RepliesList.ContainerFromItem(reply) is DependencyObject container)
            {
                AutomationProperties.SetName(container, Describe(reply));
            }
        }
    }
}
