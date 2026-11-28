using System.ComponentModel;
using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;

namespace Hz46.WinUI.Views;

/// <summary>"My records" (route <c>records</c>, pushed from Settings); the view model is Hz46.Core's
/// <see cref="MyRecordsViewModel"/>. The page only moves keyboard focus on when Retry hides the error bar.</summary>
public sealed partial class MyRecordsPage : HzPage
{
    private bool _focusInError;

    public MyRecordsPage()
    {
        Target = Vm;
        InitializeComponent();
        // The page is cached: it follows the view model while it is shown and lets go when it is left.
        Loaded += (_, _) =>
        {
            Vm.PropertyChanging -= OnViewModelChanging;
            Vm.PropertyChanged -= OnViewModelChanged;
            Vm.PropertyChanging += OnViewModelChanging;
            Vm.PropertyChanged += OnViewModelChanged;
        };
        Unloaded += (_, _) =>
        {
            Vm.PropertyChanging -= OnViewModelChanging;
            Vm.PropertyChanged -= OnViewModelChanged;
        };
    }

    public MyRecordsViewModel Vm { get; } = App.GetService<MyRecordsViewModel>();

    /// <summary>Notes, before a reload clears the error, whether keyboard focus is on the error bar's Retry.</summary>
    private void OnViewModelChanging(object? sender, PropertyChangingEventArgs e)
    {
        if (e.PropertyName == nameof(MyRecordsViewModel.ErrorKey))
        {
            _focusInError = HasFocusWithin(ErrorBar);
        }
    }

    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(MyRecordsViewModel.HasError) || Vm.HasError || !_focusInError)
        {
            return;
        }
        _focusInError = false;
        // Retry hid the bar under the focus. Refresh takes it now and keeps it while the records reload (it runs its
        // command on click and is never disabled). Should Refresh refuse it (moved into the command bar's overflow in a
        // narrow window), the way to the letterbox takes it once the records show.
        if (!RefreshButton.Focus(FocusState.Programmatic))
        {
            MoveFocusSoon(LetterboxButton);
        }
    }

    private void OpenLetter_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is MyOriginRecordItemViewModel record)
        {
            Run(Vm.OpenLetterCommand, record);
        }
    }

    private void Refresh_Click(object sender, RoutedEventArgs e) => Run(Vm.RefreshCommand, null);
}
