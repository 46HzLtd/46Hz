using System.ComponentModel;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Controls;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.WinUI.Views;

/// <summary>
/// Review before sending (route <c>review</c>, design spec 8.3.7 (8)). The view model is Hz46.Core's
/// <see cref="ReviewDiffViewModel"/>; this page adds the view-mode selection kept in step with it, the comparison as
/// rich text, the column width that follows the mode, and keeps keyboard focus in place when the focused control
/// collapses.
/// </summary>
public sealed partial class ReviewDiffPage : HzPage
{
    private const double CompareColumnWidth = 960;
    private const double ReadingColumnWidth = 760;

    /// <summary>Width from which the comparison shows its two texts side by side.</summary>
    private const double CompareSideBySideMinWidth = 560;

    private bool _syncing;
    private bool _focusOnResetEdits;
    private bool _focusInDraft;

    public ReviewDiffPage()
    {
        Target = Vm;
        InitializeComponent();
        Vm.PropertyChanging += Vm_PropertyChanging;
        Vm.PropertyChanged += Vm_PropertyChanged;
        Loaded += (_, _) =>
        {
            ShowViewMode();
            RenderComparison();
        };
        Unloaded += (_, _) =>
        {
            Vm.PropertyChanging -= Vm_PropertyChanging;
            Vm.PropertyChanged -= Vm_PropertyChanged;
        };
        ActualThemeChanged += (_, _) => DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, RenderComparison);
    }

    public ReviewDiffViewModel Vm { get; } = App.GetService<ReviewDiffViewModel>();

    public static Visibility HasItems(IReadOnlyList<string>? items) =>
        items is { Count: > 0 } ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>Notes, before a change collapses a control, whether that control holds keyboard focus.</summary>
    private void Vm_PropertyChanging(object? sender, PropertyChangingEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(ReviewDiffViewModel.ProcessedText):
                // Restoring the tidied version hides its own button (IsEdited follows ProcessedText).
                _focusOnResetEdits = HasFocusWithin(ResetEditsButton);
                break;
            case nameof(ReviewDiffViewModel.Draft):
                // A draft the server no longer has (DRAFT_NOT_FOUND) hides the whole draft panel.
                _focusInDraft = HasFocusWithin(DraftPanel);
                break;
        }
    }

    private void Vm_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(ReviewDiffViewModel.RawSegments):
            case nameof(ReviewDiffViewModel.ProcessedSegments):
                RenderComparison();
                break;
            case nameof(ReviewDiffViewModel.ViewMode):
                ShowViewMode();
                break;
            case nameof(ReviewDiffViewModel.IsEdited) when !Vm.IsEdited && _focusOnResetEdits:
                // Back to the restored text.
                _focusOnResetEdits = false;
                MoveFocusSoon(ProcessedBox);
                break;
            case nameof(ReviewDiffViewModel.HasDraft) when !Vm.HasDraft && _focusInDraft:
                // On to the way back to the editor, in the card that replaces the draft.
                _focusInDraft = false;
                MoveFocusSoon(BackToWriteButton);
                break;
        }
    }

    // ---- view modes ----

    private void ShowViewMode()
    {
        Column.MaxWidth = Vm.IsCompareMode ? CompareColumnWidth : ReadingColumnWidth;
        _syncing = true;
        try
        {
            ViewModeBar.SelectedItem = Vm.ViewMode switch
            {
                ReviewViewMode.Processed => ProcessedModeItem,
                ReviewViewMode.Raw => RawModeItem,
                _ => CompareModeItem,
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
        var mode = item == ProcessedModeItem ? ReviewViewMode.Processed : item == RawModeItem ? ReviewViewMode.Raw : ReviewViewMode.Compare;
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

    /// <summary>Ctrl+Enter in the editor submits (the multi-line box takes Enter itself; see WriteLetterPage).</summary>
    private void ProcessedBox_PreviewKeyDown(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        if (KeyChords.IsControlEnter(e))
        {
            e.Handled = true;
            Run(Vm.ConfirmCommand, null);
        }
    }

    /// <summary>Ctrl+Enter elsewhere on the page.</summary>
    private void Confirm_Invoked(Microsoft.UI.Xaml.Input.KeyboardAccelerator sender, Microsoft.UI.Xaml.Input.KeyboardAcceleratorInvokedEventArgs args) =>
        RunShortcut(args, Vm.ConfirmCommand);

    private void BackToWrite_Click(object sender, RoutedEventArgs e) => _ = App.GetService<INavigator>().GoToRootAsync(AppRoutes.Write);
}
