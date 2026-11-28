using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>The Overview page (logic in <see cref="OverviewViewModel"/>).</summary>
public sealed partial class OverviewPage : Page
{
    public OverviewPage()
    {
        ViewModel = App.GetService<OverviewViewModel>();
        InitializeComponent();
    }

    public OverviewViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        _ = ViewModel.OnAppearingAsync();
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        ViewModel.OnDisappearing();
        base.OnNavigatedFrom(e);
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);

    private void Start_Click(object sender, RoutedEventArgs e) => _ = ViewModel.StartServiceCommand.ExecuteAsync(null);

    private void Stop_Click(object sender, RoutedEventArgs e) => _ = ViewModel.StopServiceCommand.ExecuteAsync(null);

    private void Restart_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RestartServiceCommand.ExecuteAsync(null);

    private void OpenConsole_Click(object sender, RoutedEventArgs e) => ViewModel.OpenConsoleCommand.Execute(null);

    private void OpenLogs_Click(object sender, RoutedEventArgs e) => ViewModel.OpenLogsCommand.Execute(null);

    private void OpenIndexer_Click(object sender, RoutedEventArgs e) => ViewModel.OpenIndexerCommand.Execute(null);

    private void UseEnvFile_Click(object sender, RoutedEventArgs e) => _ = ViewModel.UseEnvFileCommand.ExecuteAsync(null);

    private void UseServiceEnvFile_Click(object sender, RoutedEventArgs e) => _ = ViewModel.UseServiceEnvFileCommand.ExecuteAsync(null);

    private void StartTrial_Click(object sender, RoutedEventArgs e) => _ = ViewModel.StartTrialCommand.ExecuteAsync(null);

    private void StopTrial_Click(object sender, RoutedEventArgs e) => _ = ViewModel.StopTrialCommand.ExecuteAsync(null);

    private void ViewTrialOutput_Click(object sender, RoutedEventArgs e)
    {
        App.GetService<LogsViewModel>().Select(LogSource.Trial);
        App.GetService<IMgrNavigator>().Navigate(MgrPages.Logs);
    }
}
