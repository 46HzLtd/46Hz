using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class InboxPage : HzPage
{
    public InboxPage(InboxViewModel viewModel)
        : base(viewModel)
    {
        InitializeComponent();
    }
}
