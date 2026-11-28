using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class ExitSupportPage : HzPage
{
    public ExitSupportPage(ExitSupportViewModel viewModel)
        : base(viewModel, exitShortcut: false)
    {
        InitializeComponent();
    }
}
