using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace Hz46.WinUI.Views;

/// <summary>Server picker (route <c>servers</c>). The crisis button of the MAUI page is the title bar's EXIT.</summary>
public sealed partial class ServerPickerPage : HzPage
{
    public ServerPickerPage()
    {
        Target = Vm;
        InitializeComponent();
    }

    public ServerPickerViewModel Vm { get; } = App.GetService<ServerPickerViewModel>();

    private void Connect_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is ServerItemViewModel server)
        {
            Vm.SelectCommand.Execute(server);
        }
    }

    private void ManualUrl_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter && Vm.AddManualCommand.CanExecute(null))
        {
            Vm.AddManualCommand.Execute(null);
            e.Handled = true;
        }
    }
}
