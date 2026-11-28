using Hz46.Core.ViewModels;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.WinUI.Views;

/// <summary>Splash while the saved server is health-checked (or the directory fetched); starts the session routing. The
/// navigator runs each navigation as its own UI step, so no settle delay is needed (MAUI Shell needed one).</summary>
public sealed partial class StartupPage : HzPage
{
    private readonly AppShellViewModel _shell = App.GetService<AppShellViewModel>();
    private bool _started;

    public StartupPage() => InitializeComponent();

    protected override async void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        if (_started)
        {
            return;
        }
        _started = true;
        try
        {
            await _shell.StartAsync();
        }
        catch (Exception ex) when (ex is InvalidOperationException or ArgumentException)
        {
            AppTrace.Write("startup-failed " + AppTrace.Describe(ex));
        }
    }
}
