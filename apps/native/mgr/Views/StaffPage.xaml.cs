using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>The Staff page (logic in <see cref="StaffViewModel"/>).</summary>
public sealed partial class StaffPage : Page
{
    public StaffPage()
    {
        ViewModel = App.GetService<StaffViewModel>();
        InitializeComponent();
    }

    public StaffViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        _ = ViewModel.OnAppearingAsync();
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);

    private void Add_Click(object sender, RoutedEventArgs e) => _ = ViewModel.AddCommand.ExecuteAsync(null);
}
