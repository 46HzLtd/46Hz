using System.ComponentModel;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.WinUI.Views;

/// <summary>
/// Review before sending (route <c>review</c>, design spec 8.3.7 (8)). The view model is Hz46.Core's
/// <see cref="ReviewDiffViewModel"/>; this page keeps keyboard focus in place when the focused control collapses.
/// </summary>
public sealed partial class ReviewDiffPage : HzPage
{
    private bool _focusOnResetEdits;
    private bool _focusInDraft;

    public ReviewDiffPage()
    {
        Target = Vm;
        InitializeComponent();
        Vm.PropertyChanging += Vm_PropertyChanging;
        Vm.PropertyChanged += Vm_PropertyChanged;
        Unloaded += (_, _) =>
        {
            Vm.PropertyChanging -= Vm_PropertyChanging;
            Vm.PropertyChanged -= Vm_PropertyChanged;
        };
    }

    public ReviewDiffViewModel Vm { get; } = App.GetService<ReviewDiffViewModel>();

    public static Visibility HasItems(IReadOnlyList<string>? items) =>
        items is { Count: > 0 } ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>Notes, before a change collapses a control, whether that control holds keyboard focus.</summary>
    private void Vm_PropertyChanging(object? sender, PropertyChangingEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(ReviewDiffViewModel.ProcessedText):
                // Restoring the tidied version hides its own button (IsEdited follows ProcessedText).
                _focusOnResetEdits = HasFocusWithin(ResetEditsButton);
                break;
            case nameof(ReviewDiffViewModel.Draft):
                // A draft the server no longer has (DRAFT_NOT_FOUND) hides the whole draft panel.
                _focusInDraft = HasFocusWithin(DraftPanel);
                break;
        }
    }

    private void Vm_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(ReviewDiffViewModel.IsEdited) when !Vm.IsEdited && _focusOnResetEdits:
                // Back to the restored text.
                _focusOnResetEdits = false;
                MoveFocusSoon(ProcessedBox);
                break;
            case nameof(ReviewDiffViewModel.HasDraft) when !Vm.HasDraft && _focusInDraft:
                // On to the way back to the editor, in the card that replaces the draft.
                _focusInDraft = false;
                MoveFocusSoon(BackToWriteButton);
                break;
        }
    }

    /// <summary>Ctrl+Enter in the editor submits (the multi-line box takes Enter itself; see WriteLetterPage).</summary>
    private void ProcessedBox_PreviewKeyDown(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        if (KeyChords.IsControlEnter(e))
        {
            e.Handled = true;
            Run(Vm.ConfirmCommand, null);
        }
    }

    /// <summary>Ctrl+Enter elsewhere on the page.</summary>
    private void Confirm_Invoked(Microsoft.UI.Xaml.Input.KeyboardAccelerator sender, Microsoft.UI.Xaml.Input.KeyboardAcceleratorInvokedEventArgs args) =>
        RunShortcut(args, Vm.ConfirmCommand);

    private void BackToWrite_Click(object sender, RoutedEventArgs e) => _ = App.GetService<INavigator>().GoToRootAsync(AppRoutes.Write);
}
