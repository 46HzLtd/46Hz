using System.ComponentModel;
using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Hz46.WinUI.Views;

/// <summary>Reply pool (section <c>pool</c>, design spec 8.3.7 (9)); the view model is Hz46.Core's
/// <see cref="ReplyPoolViewModel"/>. The page keeps its reading column in place and moves keyboard focus on when Retry
/// hides the error bar.</summary>
public sealed partial class ReplyPoolPage : HzPage
{
    private bool _focusInError;

    public ReplyPoolPage()
    {
        Target = Vm;
        InitializeComponent();
        ListScroller.SizeChanged += (_, _) => FitListColumn();
        // The page is cached: it follows the view model while it is shown and lets go when it is left.
        Loaded += (_, _) =>
        {
            Vm.PropertyChanging -= OnViewModelChanging;
            Vm.PropertyChanged -= OnViewModelChanged;
            Vm.PropertyChanging += OnViewModelChanging;
            Vm.PropertyChanged += OnViewModelChanged;
        };
        Unloaded += (_, _) =>
        {
            Vm.PropertyChanging -= OnViewModelChanging;
            Vm.PropertyChanged -= OnViewModelChanged;
        };
    }

    public ReplyPoolViewModel Vm { get; } = App.GetService<ReplyPoolViewModel>();

    /// <summary>
    /// Gives the capped list column the width it is laid out at, as <see cref="HzPage"/> does for a page that is one
    /// scroller: with a short list the column's desired width is narrower than its cap and the scroller drew it off to
    /// the right, clipped.
    /// </summary>
    private void FitListColumn() =>
        ListColumn.Width = ListScroller.ActualWidth > 0 ? Math.Min(ListScroller.ActualWidth, ListColumn.MaxWidth) : double.NaN;

    /// <summary>Notes, before a refresh clears the error, whether keyboard focus is on the error bar's Retry.</summary>
    private void OnViewModelChanging(object? sender, PropertyChangingEventArgs e)
    {
        if (e.PropertyName == nameof(ReplyPoolViewModel.ErrorKey))
        {
            _focusInError = HasFocusWithin(ErrorBar);
        }
    }

    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(ReplyPoolViewModel.HasError) || Vm.HasError || !_focusInError)
        {
            return;
        }
        _focusInError = false;
        // Retry hid the bar under the focus. Refresh takes it now and keeps it while the list reloads (it runs its
        // command on click and is never disabled). Should Refresh refuse it (moved into the command bar's overflow in a
        // narrow window), the first card's Reply button takes it.
        if (!RefreshButton.Focus(FocusState.Programmatic))
        {
            MoveFocusSoon(FirstReplyButton());
        }
    }

    /// <summary>The first card's Reply button, created if the list has not laid that card out.</summary>
    private Button? FirstReplyButton() =>
        LetterList.ItemsSourceView is { Count: > 0 } ? FindButton(LetterList.GetOrCreateElement(0)) : null;

    private static Button? FindButton(DependencyObject? element)
    {
        if (element is Button button)
        {
            return button;
        }
        if (element is null)
        {
            return null;
        }
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(element); i++)
        {
            if (FindButton(VisualTreeHelper.GetChild(element, i)) is { } found)
            {
                return found;
            }
        }
        return null;
    }

    private void Reply_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is PoolLetterItemViewModel letter)
        {
            Run(Vm.OpenCommand, letter);
        }
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => Run(Vm.RefreshCommand, null);
}
