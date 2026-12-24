using System.ComponentModel;
using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.WinUI.Controls;

/// <summary>The consent asked again (<see cref="ConsentViewModel"/>), shown by <see cref="Services.DialogService"/>.</summary>
public sealed partial class ConsentPanel : UserControl
{
    public ConsentPanel(ConsentViewModel viewModel)
    {
        Vm = viewModel;
        InitializeComponent();
        Loaded += (_, _) => Vm.PropertyChanged += OnViewModelChanged;
        Unloaded += (_, _) => Vm.PropertyChanged -= OnViewModelChanged;
    }

    /// <summary>The support resources were asked for: they open once the dialog is gone.</summary>
    public event EventHandler? ExitRequested;

    public ConsentViewModel Vm { get; }

    public Localization.Strings Strings => App.Strings;

    /// <summary>A refused consent is said below a long text, which may be scrolled away from it.</summary>
    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(ConsentViewModel.HasError) && Vm is { HasError: true, IsAsking: true })
        {
            DispatcherQueue.TryEnqueue(() => RefusedBar.StartBringIntoView());
        }
    }

    private void Exit_Click(object sender, RoutedEventArgs e) => ExitRequested?.Invoke(this, EventArgs.Empty);
}
