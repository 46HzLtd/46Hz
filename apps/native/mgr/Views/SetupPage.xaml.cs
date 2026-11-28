using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>The first-run setup (logic in <see cref="SetupViewModel"/>).</summary>
public sealed partial class SetupPage : Page
{
    public SetupPage()
    {
        ViewModel = App.GetService<SetupViewModel>();
        InitializeComponent();
    }

    public SetupViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        _ = ViewModel.OnAppearingAsync();
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);

    private void CreateEnvFile_Click(object sender, RoutedEventArgs e) => _ = ViewModel.CreateEnvFileCommand.ExecuteAsync(null);

    private void CreateSigningKey_Click(object sender, RoutedEventArgs e) => _ = ViewModel.CreateSigningKeyCommand.ExecuteAsync(null);

    private void ImportKeys_Click(object sender, RoutedEventArgs e) => _ = ViewModel.ImportPublicKeysCommand.ExecuteAsync(null);

    private void SaveAddress_Click(object sender, RoutedEventArgs e) => _ = ViewModel.SaveAddressCommand.ExecuteAsync(null);

    private void InstallService_Click(object sender, RoutedEventArgs e) => _ = ViewModel.InstallServiceCommand.ExecuteAsync(null);

    private void StartService_Click(object sender, RoutedEventArgs e) => _ = ViewModel.StartServiceCommand.ExecuteAsync(null);

    private void CreateAdmin_Click(object sender, RoutedEventArgs e) => _ = ViewModel.CreateAdminCommand.ExecuteAsync(null);

    private void OpenConsole_Click(object sender, RoutedEventArgs e) => ViewModel.OpenConsoleCommand.Execute(null);

    private void OpenOverview_Click(object sender, RoutedEventArgs e) => ViewModel.OpenOverviewCommand.Execute(null);

    private void Back_Click(object sender, RoutedEventArgs e) => ViewModel.BackCommand.Execute(null);

    private void Next_Click(object sender, RoutedEventArgs e) => ViewModel.NextCommand.Execute(null);
}
