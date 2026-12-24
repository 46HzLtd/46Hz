using System.ComponentModel;
using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;

namespace Hz46.WinUI.Views;

/// <summary>Deleting the whole letterbox (route <c>delete-mailbox</c>, pushed from Settings and "My records"); the view
/// model is Hz46.Core's <see cref="DeleteMailboxViewModel"/>. The page only moves keyboard focus on when Retry hides the
/// error bar under it.</summary>
public sealed partial class DeleteMailboxPage : HzPage
{
    private bool _retried;

    public DeleteMailboxPage()
    {
        Target = Vm;
        InitializeComponent();
        Loaded += (_, _) => Vm.PropertyChanged += OnViewModelChanged;
        Unloaded += (_, _) => Vm.PropertyChanged -= OnViewModelChanged;
    }

    public DeleteMailboxViewModel Vm { get; } = App.GetService<DeleteMailboxViewModel>();

    private void Retry_Click(object sender, RoutedEventArgs e) => _retried = true;

    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(DeleteMailboxViewModel.HasLoaded) && Vm.HasLoaded && _retried)
        {
            _retried = false;
            // The first control after what goes and what stays: not the tick box, past what was not read yet.
            MoveFocusSoon(PrivacyButton);
        }
    }
}
