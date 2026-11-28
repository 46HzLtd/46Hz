using System.ComponentModel;
using Hz46.Mgr.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.Mgr.Views;

/// <summary>The Logs page (logic in <see cref="LogsViewModel"/>). While following, it keeps the newest line in view.</summary>
public sealed partial class LogsPage : Page
{
    public LogsPage()
    {
        ViewModel = App.GetService<LogsViewModel>();
        InitializeComponent();
    }

    public LogsViewModel ViewModel { get; }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        ViewModel.PropertyChanged += OnViewModelChanged;
        _ = ViewModel.OnAppearingAsync();
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        ViewModel.PropertyChanged -= OnViewModelChanged;
        ViewModel.OnDisappearing();
        base.OnNavigatedFrom(e);
    }

    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(LogsViewModel.Lines) && ViewModel.IsFollowing && ViewModel.Lines.Count > 0)
        {
            // After the list has laid out the new items.
            DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
            {
                if (ViewModel.Lines.Count > 0)
                {
                    LogList.ScrollIntoView(ViewModel.Lines[^1], ScrollIntoViewAlignment.Leading);
                }
            });
        }
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => _ = ViewModel.RefreshCommand.ExecuteAsync(null);

    private void OpenFolder_Click(object sender, RoutedEventArgs e) => ViewModel.OpenFolderCommand.Execute(null);
}
