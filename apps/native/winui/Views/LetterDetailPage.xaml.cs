using System.Collections.Specialized;
using System.ComponentModel;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Controls;
using Hz46.WinUI.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.WinUI.Views;

/// <summary>
/// Letter detail (route <c>letter</c>): its own screen, or the content of the inbox's detail pane. The view model is
/// Hz46.Core's <see cref="LetterDetailViewModel"/>; this page adds the Windows parts: view-mode and reply-type selection
/// kept in step with it, the comparison as rich text, the passage selection that offers a comment, and the item buttons.
/// </summary>
public sealed partial class LetterDetailPage : HzPage
{
    /// <summary>A selected passage of this length (in UTF-16 units, as on the web) offers "comment on selection".</summary>
    private const int QuoteMinLength = 2;
    private const int QuoteMaxLength = 400;

    /// <summary>Width from which the comparison shows its two texts side by side.</summary>
    private const double CompareSideBySideMinWidth = 560;

    private bool _syncing;
    private string _selectedPassage = string.Empty;

    /// <summary>Whether focus was in the error bar (on Retry) when its error cleared.</summary>
    private bool _focusInError;

    /// <summary>Set while Retry's reload runs: focus follows to the loaded letter, or back to Retry.</summary>
    private bool _focusAfterLoad;

    /// <summary>Whether the expand button had focus when expanding started (it is disabled, then removed).</summary>
    private bool _focusOnExpand;

    /// <summary>The position of the comment deleted from its focused button, else -1.</summary>
    private int _deletedCommentIndex = -1;

    /// <summary>Guards against opening two retained-delete confirmation dialogs at once.</summary>
    private bool _confirmingDelete;

    public LetterDetailPage()
    {
        Target = Vm;
        InitializeComponent();
        // The page owns its view model (one per page), so these stay subscribed for as long as the page lives.
        Vm.PropertyChanging += Vm_PropertyChanging;
        Vm.PropertyChanged += Vm_PropertyChanged;
        Vm.LoadCommand.PropertyChanged += LoadCommand_PropertyChanged;
        Vm.ExpandCommand.PropertyChanged += ExpandCommand_PropertyChanged;
        Vm.Comments.CollectionChanged += Comments_CollectionChanged;
        // The probe's theme brush updates with the theme; render after it did.
        ActualThemeChanged += (_, _) => DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, RenderComparison);
    }

    public LetterDetailViewModel Vm { get; } = App.GetService<LetterDetailViewModel>();

    /// <summary>The session router: while its offline banner shows, the vault notice is not repeated here.</summary>
    public AppShellViewModel Session { get; } = App.GetService<AppShellViewModel>();

    /// <summary>x:Bind: copy, delete and the reply type are for the author, and need the server.</summary>
    public static Visibility ShowsAuthorCommands(bool isAuthor, bool isOffline) =>
        isAuthor && !isOffline ? Visibility.Visible : Visibility.Collapsed;

    public static Visibility HasItems(IReadOnlyList<string>? items) =>
        items is { Count: > 0 } ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>
    /// x:Bind: the label of a reply's or comment's one keep button, which follows the item (two buttons swapped by
    /// IsKept took focus away with the pressed one). A language switch refreshes the item, which reads it again.
    /// </summary>
    public static string KeepLabel(bool isKept) => isKept ? App.Strings.VaultUnkeep : App.Strings.VaultKeep;

    /// <summary>x:Bind: help text naming the reply a box or button belongs to (every reply repeats the same labels).</summary>
    public static string ReplyContext(string badge, string date) => string.Join(", ", badge, date);

    /// <summary>Whether the page is the inbox's detail pane (set on arrival, before the bindings first update).</summary>
    public bool InPane { get; private set; }

    /// <summary>
    /// x:Bind: the page's notice (<see cref="HzPage.ShowsNotice"/>), except "a new reply arrived" in the inbox's detail
    /// pane: the inbox right beside it shows that notice too, and a screen reader would hear it twice.
    /// </summary>
    public static bool ShowsOwnNotice(bool hasNotice, string? noticeKey, bool shellOffline, bool inPane) =>
        ShowsNotice(hasNotice, noticeKey, shellOffline) && !(inPane && noticeKey == LocaleKeys.LetterNewReplyArrived);

    public static Visibility OwnNoticeVisibility(bool hasNotice, string? noticeKey, bool shellOffline, bool inPane) =>
        Shown(ShowsOwnNotice(hasNotice, noticeKey, shellOffline, inPane));

    /// <summary>
    /// The page says only the notice its banner shows (<see cref="ShowsOwnNotice"/>), and in the inbox's detail pane not
    /// the keepsake-copy notice while the inbox beside it already says its list is the keepsake copy: every letter
    /// selected there (each a new page) would say it again.
    /// </summary>
    protected override string? ShownNoticeText =>
        !ShowsOwnNotice(Vm.HasNotice, Vm.NoticeKey, Session.IsOffline, InPane) ? null
        : InPane && Vm.NoticeKey == LocaleKeys.VaultOfflineNotice && OwningInbox()?.Vm.IsOffline == true ? null
        : Vm.NoticeText;

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        // In the inbox's detail pane the list is right beside it: no way back is needed.
        InPane = Frame is { } frame && frame != App.GetService<WinUiNavigator>().Shell?.ContentFrame;
        BackToInboxButton.Visibility = InPane ? Visibility.Collapsed : Visibility.Visible;
        base.OnNavigatedTo(e);
    }

    /// <summary>Notes, before a change hides a control, whether that control holds keyboard focus.</summary>
    private void Vm_PropertyChanging(object? sender, PropertyChangingEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(LetterDetailViewModel.ErrorKey):
                _focusInError = Vm.HasError && HasFocusWithin(ErrorBar);
                break;
            case nameof(LetterDetailViewModel.CanExpand):
                _focusOnExpand |= HasFocusWithin(ExpandButton);
                break;
        }
    }

    private void Vm_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(LetterDetailViewModel.RawSegments):
            case nameof(LetterDetailViewModel.ProcessedSegments):
                RenderComparison();
                break;
            case nameof(LetterDetailViewModel.ViewMode):
                ShowViewMode();
                break;
            case nameof(LetterDetailViewModel.SelectedReplyType):
                ShowReplyType();
                break;
            case nameof(LetterDetailViewModel.ProcessedText):
            case nameof(LetterDetailViewModel.IsOffline):
            case nameof(LetterDetailViewModel.IsMasked):
                HideQuoteBar();
                break;
            case nameof(LetterDetailViewModel.ErrorKey) when _focusInError && !Vm.HasError:
                // Retry started a reload, which closed the error bar together with the focused button.
                _focusInError = false;
                _focusAfterLoad = true;
                break;
            case nameof(LetterDetailViewModel.IsLoaded) when Vm.IsLoaded && _focusAfterLoad:
                _focusAfterLoad = false;
                FocusFirstControlWhenLaidOut();
                break;
            case nameof(LetterDetailViewModel.CanExpand) when !Vm.CanExpand && _focusOnExpand:
                // Expanded: the button is gone. Focus moves on to the next control, the chosen reply type, unless the
                // user went elsewhere while it expanded and reloaded (the command is still running here, so the focus
                // keeper still knows where it put focus).
                _focusOnExpand = false;
                // Focus can also still be on the button itself (a reload, not the user's expand, removed it).
                if (HasFocusWithin(ExpandButton) || FocusKeeper.IsUntouched(ExpandButton))
                {
                    FocusKeeper.Release(ExpandButton);
                    MoveFocusSoon(ReplyTypeChoices.ContainerFromIndex(Math.Max(ReplyTypeChoices.SelectedIndex, 0)) as Control, ReplyTypeChoices,
                        FocusManager.FindFirstFocusableElement(this) as Control);
                }
                break;
        }
        if (e.PropertyName is nameof(LetterDetailViewModel.IsAuthor) or nameof(LetterDetailViewModel.IsOffline))
        {
            ShowAuthorCommandsColumn();
        }
    }

    /// <summary>The author commands get half the header while they show; a reader's title keeps the whole row.</summary>
    private void ShowAuthorCommandsColumn() => AuthorCommandsColumn.Width =
        ShowsAuthorCommands(Vm.IsAuthor, Vm.IsOffline) == Visibility.Visible ? new GridLength(1, GridUnitType.Star) : new GridLength(0);

    // ---- keeping focus when a control it is on goes away ----

    /// <summary>Retry's reload ended without a letter: focus goes back to Retry (it failed again) or to the way back to
    /// the inbox (the letter is gone; in the inbox's detail pane, where that button is hidden and the page has nothing
    /// else to focus, to the inbox list beside it). A loaded letter took focus already (<see cref="Vm_PropertyChanged"/>).</summary>
    private void LoadCommand_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(Vm.LoadCommand.IsRunning) || Vm.LoadCommand.IsRunning || !_focusAfterLoad)
        {
            return;
        }
        _focusAfterLoad = false;
        WhenLaidOut(() =>
        {
            if (!FocusIsHereOrLost())
            {
                return;
            }
            if (Vm.IsNotFound && !Vm.HasError && InPane && OwningInbox() is { } inbox)
            {
                inbox.FocusList();
                return;
            }
            MoveFocusSoon(Vm.HasError ? RetryButton : null, Vm.IsNotFound ? BackToInboxButton : null,
                FocusManager.FindFirstFocusableElement(this) as Control);
        });
    }

    /// <summary>Expanding disables its button while it runs (focus steps back to the control before it) and removes it
    /// once the letter has reloaded: note when it starts whether the button had focus.</summary>
    private void ExpandCommand_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(Vm.ExpandCommand.IsRunning))
        {
            _focusOnExpand = Vm.ExpandCommand.IsRunning && HasFocusWithin(ExpandButton);
        }
    }

    /// <summary>The inbox page whose detail pane holds this page.</summary>
    private InboxPage? OwningInbox()
    {
        for (var current = VisualTreeHelper.GetParent(this); current is not null; current = VisualTreeHelper.GetParent(current))
        {
            if (current is InboxPage inbox)
            {
                return inbox;
            }
        }
        return null;
    }

    /// <summary>After Retry loaded the letter, focus goes to the screen's first control, as on arriving.</summary>
    private void FocusFirstControlWhenLaidOut() => WhenLaidOut(() =>
    {
        if (FocusIsHereOrLost() && FocusManager.FindFirstFocusableElement(this) is { } first)
        {
            _ = FocusManager.TryFocusAsync(first, FocusState.Programmatic);
        }
    });

    /// <summary>
    /// A comment deleted from its focused button leaves together with the button: focus moves to the comment taking its
    /// place (the one before, if it was the last), or to the comment box when none is left.
    /// </summary>
    private void Comments_CollectionChanged(object? sender, NotifyCollectionChangedEventArgs e)
    {
        if (e.Action != NotifyCollectionChangedAction.Remove || e.OldStartingIndex != _deletedCommentIndex)
        {
            return;
        }
        _deletedCommentIndex = -1;
        // Only if focus is still on the deleted comment (or nowhere): the user may have gone on to write a new comment
        // while the request ran. This handler runs before the repeater's (the page subscribed first), so the removed
        // card is still realized here.
        if (CommentsRepeater.TryGetElement(e.OldStartingIndex) is { } removed ? !HasFocusWithin(removed) : !FocusIsLost())
        {
            return;
        }
        if (Vm.Comments.Count == 0)
        {
            MoveFocusSoon(CommentBox);
            return;
        }
        var index = Math.Min(e.OldStartingIndex, Vm.Comments.Count - 1);
        DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () =>
            MoveFocusSoon(CommentsRepeater.TryGetElement(index) is { } card ? FirstButton(card) : null, CommentBox));
    }

    /// <summary>Runs <paramref name="action"/> after the next layout pass, when controls just shown exist.</summary>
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
    /// taken it elsewhere while the letter reloaded.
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

    /// <summary>The root of the item template <paramref name="element"/> belongs to (the repeater's child).</summary>
    private static DependencyObject ItemRoot(DependencyObject element)
    {
        var current = element;
        while (VisualTreeHelper.GetParent(current) is { } parent and not ItemsRepeater)
        {
            current = parent;
        }
        return current;
    }

    private static Control? FindNamed(DependencyObject parent, string name)
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = VisualTreeHelper.GetChild(parent, i);
            if (child is Control control && control.Name == name)
            {
                return control;
            }
            if (FindNamed(child, name) is { } found)
            {
                return found;
            }
        }
        return null;
    }

    private static Button? FirstButton(DependencyObject parent)
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = VisualTreeHelper.GetChild(parent, i);
            if (child is Button { Visibility: Visibility.Visible } button)
            {
                return button;
            }
            if (FirstButton(child) is { } found)
            {
                return found;
            }
        }
        return null;
    }

    // ---- view modes ----

    private void ShowViewMode()
    {
        _syncing = true;
        try
        {
            ViewModeBar.SelectedItem = Vm.ViewMode switch
            {
                LetterViewMode.Raw => RawModeItem,
                LetterViewMode.Compare => CompareModeItem,
                _ => ProcessedModeItem,
            };
        }
        finally
        {
            _syncing = false;
        }
    }

    private void ViewModeBar_SelectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        if (_syncing || sender.SelectedItem is not { } item)
        {
            return;
        }
        var mode = item == RawModeItem ? LetterViewMode.Raw : item == CompareModeItem ? LetterViewMode.Compare : LetterViewMode.Processed;
        if (mode != Vm.ViewMode)
        {
            Vm.SetViewModeCommand.Execute(mode);
        }
    }

    // ---- comparison ----

    private void RenderComparison()
    {
        var changedInk = DiffText.ChangedInk(ChangedInkProbe.Foreground);
        DiffText.Fill(RawDiff, Vm.RawSegments, changedInk);
        DiffText.Fill(ProcessedDiff, Vm.ProcessedSegments, changedInk);
    }

    private void CompareGrid_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        var sideBySide = e.NewSize.Width >= CompareSideBySideMinWidth;
        CompareRightColumn.Width = sideBySide ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
        CompareGrid.ColumnSpacing = sideBySide ? 12 : 0;
        Grid.SetColumn(ProcessedDiffCard, sideBySide ? 1 : 0);
        Grid.SetRow(ProcessedDiffCard, sideBySide ? 0 : 1);
    }

    // ---- desired reply type ----

    private void ShowReplyType()
    {
        _syncing = true;
        try
        {
            ReplyTypeChoices.SelectedItem = Vm.SelectedReplyType;
        }
        finally
        {
            _syncing = false;
        }
    }

    private void ReplyTypeChoices_Loaded(object sender, RoutedEventArgs e) => ShowReplyType();

    private void ReplyTypeChoices_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncing && ReplyTypeChoices.SelectedItem is OptionItem<ReplyType> option && option != Vm.SelectedReplyType)
        {
            Vm.SelectReplyTypeCommand.Execute(option);
        }
    }

    // ---- comment on a selected passage ----

    // A quoted passage must be taken from the same text the server validates.
    private void TranslationToggle_Click(object sender, RoutedEventArgs e) => HideQuoteBar();

    private void LetterBody_SelectionChanged(object sender, RoutedEventArgs e)
    {
        var passage = LetterBody.SelectedText?.Trim() ?? string.Empty;
        if (passage.Length == 0)
        {
            // Clicking the button below clears the selection: keep the offer until another passage is chosen.
            return;
        }
        if (Vm.ShowsComments && !Vm.IsOffline && Vm.Translation?.ShowingTranslation != true
            && passage.Length is >= QuoteMinLength and <= QuoteMaxLength)
        {
            _selectedPassage = passage;
            QuotePreview.Text = "“" + passage + "”";
            QuoteBar.Visibility = Visibility.Visible;
        }
        else
        {
            HideQuoteBar();
        }
    }

    private void CommentOnSelection_Click(object sender, RoutedEventArgs e)
    {
        Vm.NewCommentQuote = _selectedPassage;
        HideQuoteBar();
        CommentForm.StartBringIntoView();
        CommentBox.Focus(FocusState.Programmatic);
    }

    private void HideQuoteBar()
    {
        _selectedPassage = string.Empty;
        QuoteBar.Visibility = Visibility.Collapsed;
    }

    // ---- item buttons ----

    /// <summary>
    /// Saving hides the reply's feedback boxes together with this button: when focus was among them, it moves on to the
    /// same reply's keep button.
    /// </summary>
    private async void SendFeedback_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: ReplyItemViewModel reply } button || !Vm.SendFeedbackCommand.CanExecute(reply))
        {
            return;
        }
        var boxes = VisualTreeHelper.GetParent(button) as UIElement ?? button;
        var focusInBoxes = false;
        void OnChanging(object? s, PropertyChangingEventArgs args)
        {
            if (args.PropertyName == nameof(ReplyItemViewModel.FeedbackGiven))
            {
                focusInBoxes = HasFocusWithin(boxes);
            }
        }
        void OnChanged(object? s, PropertyChangedEventArgs args)
        {
            // The button's card still shows this reply (a reload meanwhile would have rebuilt the cards).
            if (args.PropertyName == nameof(ReplyItemViewModel.FeedbackGiven) && reply.FeedbackGiven && focusInBoxes
                && ReferenceEquals(button.Tag, reply))
            {
                MoveFocusSoon(FindNamed(ItemRoot(button), "KeepReplyButton"));
            }
        }
        reply.PropertyChanging += OnChanging;
        reply.PropertyChanged += OnChanged;
        try
        {
            await Vm.SendFeedbackCommand.ExecuteAsync(reply);
        }
        finally
        {
            reply.PropertyChanging -= OnChanging;
            reply.PropertyChanged -= OnChanged;
        }
    }

    private void ToggleKeepReply_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is ReplyItemViewModel reply)
        {
            Run(Vm.ToggleKeepReplyCommand, reply);
        }
    }

    private void DeleteReply_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is ReplyItemViewModel reply)
        {
            // The inbox opens after a deletion: its page moves focus to the list.
            Run(Vm.DeleteReplyCommand, reply);
        }
    }

    private void ToggleKeepComment_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is CommentItemViewModel comment)
        {
            Run(Vm.ToggleKeepCommentCommand, comment);
        }
    }

    private void DeleteComment_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: CommentItemViewModel comment } button)
        {
            // The comment leaves with this button: Comments_CollectionChanged moves focus on once it is gone.
            _deletedCommentIndex = HasFocusWithin(button) ? Vm.Comments.IndexOf(comment) : -1;
            Run(Vm.DeleteCommentCommand, comment);
        }
    }

    private async void DeleteLetter_Click(object sender, RoutedEventArgs e)
    {
        if (!Vm.IsAuthor || Vm.IsOffline)
        {
            return;
        }
        if (!Vm.IsRetainedOnDelete)
        {
            Run(Vm.DeleteLetterCommand, null);
            return;
        }
        if (_confirmingDelete || !Vm.ConfirmRetainedDeleteCommand.CanExecute(null))
        {
            return;
        }
        _confirmingDelete = true;
        try
        {
            await Vm.PrepareRetainedDeleteNoticeAsync();
            if (!IsLoaded || !Vm.IsAuthor || Vm.IsOffline)
            {
                return;
            }
            var confirmed = await App.GetService<DialogService>().ConfirmContentAsync(
                App.Strings.LetterDeleteRetainedTitle,
                BuildRetainedDeleteDialogContent(),
                App.Strings.LetterDeleteConfirmButton,
                App.Strings.CommonCancel);
            if (confirmed && Vm.ConfirmRetainedDeleteCommand.CanExecute(null))
            {
                await Vm.ConfirmRetainedDeleteCommand.ExecuteAsync(null);
            }
        }
        finally
        {
            _confirmingDelete = false;
        }
    }

    private ScrollViewer BuildRetainedDeleteDialogContent()
    {
        var details = new StackPanel { Spacing = 6 };
        if (Vm.RetainedReasonText is { Length: > 0 } reason)
        {
            details.Children.Add(new TextBlock
            {
                Text = reason,
                Style = (Style)Application.Current.Resources["HzStrongTextStyle"],
                TextWrapping = TextWrapping.Wrap,
            });
        }
        if (Vm.RetainedUntilText is { Length: > 0 } until)
        {
            details.Children.Add(new TextBlock
            {
                Text = until,
                Style = (Style)Application.Current.Resources["HzBodyTextStyle"],
                TextWrapping = TextWrapping.Wrap,
            });
        }
        if (Vm.RetainedAppealText is { Length: > 0 } appeal)
        {
            details.Children.Add(new TextBlock
            {
                Text = appeal,
                Style = (Style)Application.Current.Resources["HzSecondaryTextStyle"],
                TextWrapping = TextWrapping.Wrap,
                IsTextSelectionEnabled = true,
            });
        }

        var panel = new StackPanel { Spacing = 12 };
        panel.Children.Add(new TextBlock
        {
            Text = App.Strings.LetterDeleteRetainedDesc,
            Style = (Style)Application.Current.Resources["HzBodyTextStyle"],
            TextWrapping = TextWrapping.Wrap,
        });
        panel.Children.Add(new Border
        {
            Style = (Style)Application.Current.Resources["HzCardStyle"],
            Child = details,
        });
        return new ScrollViewer
        {
            Content = panel,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        };
    }

    private void OpenExit_Click(object sender, RoutedEventArgs e) => _ = App.GetService<INavigator>().GoToAsync(AppRoutes.Exit);
}
