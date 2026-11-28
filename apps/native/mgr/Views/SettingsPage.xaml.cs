using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>The Settings page (logic in <see cref="SettingsViewModel"/>).</summary>
public sealed partial class SettingsPage : Page
{
    public SettingsPage()
    {
        ViewModel = App.GetService<SettingsViewModel>();
        InitializeComponent();
    }

    public SettingsViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        _ = ViewModel.OnAppearingAsync();
    }

    private void Save_Click(object sender, RoutedEventArgs e) => _ = ViewModel.SaveCommand.ExecuteAsync(null);

    private void Check_Click(object sender, RoutedEventArgs e) => _ = ViewModel.CheckCommand.ExecuteAsync(null);

    private void Discard_Click(object sender, RoutedEventArgs e) => ViewModel.DiscardCommand.Execute(null);

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);

    private void Restart_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RestartServiceCommand.ExecuteAsync(null);

    private void OpenSetup_Click(object sender, RoutedEventArgs e) => ViewModel.OpenSetupCommand.Execute(null);
}
