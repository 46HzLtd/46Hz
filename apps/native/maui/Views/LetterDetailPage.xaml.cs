using System.ComponentModel;
using Hz46.Core.Generated;
using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class LetterDetailPage : HzPage
{
    private readonly LetterDetailViewModel _viewModel;

    public LetterDetailPage(LetterDetailViewModel viewModel)
        : base(viewModel)
    {
        _viewModel = viewModel;
        InitializeComponent();
        // Page and view model are both transient and live together.
        _viewModel.PropertyChanged += OnViewModelPropertyChanged;
    }

    private void OnReplyTypeChecked(object? sender, CheckedChangedEventArgs e)
    {
        if (e.Value && sender is BindableObject { BindingContext: OptionItem<ReplyType> option } && !option.IsSelected)
        {
            _viewModel.SelectReplyTypeCommand.Execute(option);
        }
    }

    private void OnCancelRetainedDeleteClicked(object? sender, EventArgs e)
    {
        Dispatcher.Dispatch(() =>
        {
            if (IsShowing && DeleteLetterButton.IsVisible)
            {
                DeleteLetterButton.Focus();
            }
        });
    }

    /// <summary>
    /// The comment form's error is a plain label, which TalkBack does not read by itself: say it once, while this page
    /// shows (a slow answer can arrive after the user went to another screen), after the current turn like the notice;
    /// when a troubling letter's delete-retention confirmation card opens, announce and scroll it into view.
    /// </summary>
    private void OnViewModelPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(LetterDetailViewModel.CommentErrorKey) && _viewModel.CommentErrorText is { Length: > 0 })
        {
            Dispatcher.Dispatch(() =>
            {
                if (IsShowing && _viewModel.CommentErrorText is { Length: > 0 } text)
                {
                    SemanticScreenReader.Default.Announce(text);
                }
            });
            return;
        }
        if (e.PropertyName == nameof(LetterDetailViewModel.IsConfirmingRetainedDelete) && _viewModel.IsConfirmingRetainedDelete)
        {
            Dispatcher.Dispatch(() => _ = FocusRetainedDeleteCardAsync());
        }
    }

    private async Task FocusRetainedDeleteCardAsync()
    {
        if (!IsShowing || !_viewModel.IsConfirmingRetainedDelete)
        {
            return;
        }
        SemanticScreenReader.Default.Announce(_viewModel.DeleteConfirmTitle);
        try
        {
            await PageScrollView.ScrollToAsync(RetainedDeleteCard, ScrollToPosition.MakeVisible, animated: false);
        }
        catch (Exception ex) when (ex is ObjectDisposedException or InvalidOperationException)
        {
        }
        if (IsShowing && _viewModel.IsConfirmingRetainedDelete)
        {
            CancelRetainedDeleteButton.Focus();
        }
    }
}
