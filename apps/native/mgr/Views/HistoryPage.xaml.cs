using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>Configuration history (logic in <see cref="HistoryViewModel"/>).</summary>
public sealed partial class HistoryPage : Page
{
    public HistoryPage()
    {
        ViewModel = App.GetService<HistoryViewModel>();
        InitializeComponent();
    }

    public HistoryViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        _ = ViewModel.OnAppearingAsync();
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);

    private void Snapshot_Click(object sender, RoutedEventArgs e) => _ = ViewModel.SnapshotCommand.ExecuteAsync(null);

    private void Restore_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RestoreCommand.ExecuteAsync(null);
}
