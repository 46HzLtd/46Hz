using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>The Indexer page: hz-indexer's service, signed server list and files (logic in <see cref="IndexerViewModel"/>).</summary>
public sealed partial class IndexerPage : Page
{
    public IndexerPage()
    {
        ViewModel = App.GetService<IndexerViewModel>();
        InitializeComponent();
    }

    public IndexerViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        _ = ViewModel.OnAppearingAsync();
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);

    private void Start_Click(object sender, RoutedEventArgs e) => _ = ViewModel.StartServiceCommand.ExecuteAsync(null);

    private void Stop_Click(object sender, RoutedEventArgs e) => _ = ViewModel.StopServiceCommand.ExecuteAsync(null);

    private void Restart_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RestartServiceCommand.ExecuteAsync(null);

    private void OpenLogs_Click(object sender, RoutedEventArgs e) => ViewModel.OpenLogFolderCommand.Execute(null);

    private void UseConfig_Click(object sender, RoutedEventArgs e) => _ = ViewModel.UseConfigCommand.ExecuteAsync(null);

    private void UseServiceConfig_Click(object sender, RoutedEventArgs e) => _ = ViewModel.UseServiceConfigCommand.ExecuteAsync(null);

    private void CheckIndexer_Click(object sender, RoutedEventArgs e) => _ = ViewModel.CheckIndexerCommand.ExecuteAsync(null);

    private void SaveIndexer_Click(object sender, RoutedEventArgs e) => _ = ViewModel.SaveIndexerCommand.ExecuteAsync(null);

    private void RevertIndexer_Click(object sender, RoutedEventArgs e) => ViewModel.RevertIndexerCommand.Execute(null);

    private void CheckServers_Click(object sender, RoutedEventArgs e) => _ = ViewModel.CheckServersCommand.ExecuteAsync(null);

    private void SaveServers_Click(object sender, RoutedEventArgs e) => _ = ViewModel.SaveServersCommand.ExecuteAsync(null);

    private void RevertServers_Click(object sender, RoutedEventArgs e) => ViewModel.RevertServersCommand.Execute(null);
}
