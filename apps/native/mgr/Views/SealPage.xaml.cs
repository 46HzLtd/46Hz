using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>Seal and records (logic in <see cref="SealViewModel"/>). It shows; it never opens a seal.</summary>
public sealed partial class SealPage : Page
{
    public SealPage()
    {
        ViewModel = App.GetService<SealViewModel>();
        InitializeComponent();
    }

    public SealViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        _ = ViewModel.OnAppearingAsync();
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);
}
