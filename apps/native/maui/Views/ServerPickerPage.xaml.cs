using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class ServerPickerPage : HzPage
{
    private readonly INavigator _navigator;

    public ServerPickerPage(ServerPickerViewModel viewModel, INavigator navigator)
        : base(viewModel)
    {
        _navigator = navigator;
        InitializeComponent();
    }

    private void OnExitClicked(object? sender, EventArgs e) => _ = _navigator.GoToAsync(AppRoutes.Exit);
}
