using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class ReplyComposerPage : HzPage
{
    public ReplyComposerPage(ReplyComposerViewModel viewModel)
        : base(viewModel)
    {
        InitializeComponent();
    }
}
