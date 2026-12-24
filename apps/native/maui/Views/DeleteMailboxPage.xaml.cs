using System.ComponentModel;
using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

/// <summary>Deleting the whole letterbox (route <c>delete-mailbox</c>, pushed from Settings and "My records").</summary>
public partial class DeleteMailboxPage : HzPage
{
    private readonly DeleteMailboxViewModel _viewModel;

    public DeleteMailboxPage(DeleteMailboxViewModel viewModel)
        : base(viewModel)
    {
        _viewModel = viewModel;
        InitializeComponent();
        // Page and view model are both transient and live together.
        _viewModel.PropertyChanged += OnViewModelPropertyChanged;
    }

    private void OnAcceptLabelTapped(object? sender, TappedEventArgs e) => _viewModel.HasAccepted = !_viewModel.HasAccepted;

    /// <summary>The errors are plain labels, which TalkBack does not read by itself: say each once, while this page
    /// shows, after the current turn like a notice.</summary>
    private void OnViewModelPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(DeleteMailboxViewModel.ErrorText) || !_viewModel.HasError)
        {
            return;
        }
        Dispatcher.Dispatch(() =>
        {
            if (IsShowing && _viewModel.ErrorText is { Length: > 0 } text)
            {
                SemanticScreenReader.Default.Announce(text);
            }
        });
    }
}
