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
    }

    private void OnAcceptLabelTapped(object? sender, TappedEventArgs e) => _viewModel.HasAccepted = !_viewModel.HasAccepted;
}
