using Hz46.Core.ViewModels;
using Hz46.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace Hz46.WinUI.Services;

/// <summary>
/// <see cref="IDialogs"/> as ContentDialogs, plus the app's other dialogs (<see cref="ShowDocumentAsync"/>). WinUI
/// allows one open dialog per window, so calls queue up. Every confirm in the app guards something that cannot be
/// undone (delete, erase, sign out everywhere, a new transfer code), so the default button is the cancel button: Enter
/// never confirms by accident.
/// </summary>
public sealed class DialogService : IDialogs
{
    private readonly SemaphoreSlim _gate = new(1, 1);

    public async Task AlertAsync(string title, string message, string accept) =>
        await ShowAsync(title, Message(message), primary: null, close: accept);

    public async Task<bool> ConfirmAsync(string title, string message, string accept, string cancel) =>
        await ShowAsync(title, Message(message), primary: accept, close: cancel) == ContentDialogResult.Primary;

    /// <summary>Structured confirmation dialog whose body is custom XAML content; the default button stays cancel.</summary>
    public async Task<bool> ConfirmContentAsync(string title, UIElement content, string accept, string cancel) =>
        await ShowAsync(title, content, primary: accept, close: cancel) == ContentDialogResult.Primary;

    /// <summary>A long plain-text document (a licence, the open-source notices): selectable, scrolling, fixed-width.</summary>
    public async Task ShowDocumentAsync(string title, string text, string close) =>
        await ShowAsync(title, new ScrollViewer
        {
            Content = new TextBlock
            {
                Text = text,
                TextWrapping = TextWrapping.Wrap,
                IsTextSelectionEnabled = true,
                FontFamily = (FontFamily)Application.Current.Resources["HzCodeFontFamily"],
                FontSize = 13,
            },
        }, primary: null, close: close);

    /// <summary>
    /// The consent asked again, over the page something was being written on: the page and what was typed stay as they are
    /// (a screen pushed over it would make the frame drop them). "Consent" waits for the server's answer and closes the
    /// dialog only when it was taken. Returns whether the person asked for the support resources instead.
    /// </summary>
    public async Task<bool> ShowConsentAsync(ConsentViewModel viewModel, string title, string agree, string close)
    {
        ArgumentNullException.ThrowIfNull(viewModel);
        var panel = new ConsentPanel(viewModel);
        var exit = false;
        void Prepare(ContentDialog dialog)
        {
            void Follow() => dialog.IsPrimaryButtonEnabled = viewModel is { IsAsking: true, IsBusy: false };
            Follow();
            viewModel.PropertyChanged += (_, _) => Follow();
            panel.ExitRequested += (_, _) =>
            {
                exit = true;
                dialog.Hide();
            };
            dialog.PrimaryButtonClick += async (_, e) =>
            {
                var deferral = e.GetDeferral();
                await viewModel.AgreeCommand.ExecuteAsync(null);
                e.Cancel = !viewModel.IsDone;
                deferral.Complete();
            };
            dialog.Opened += async (_, _) => await viewModel.OnAppearingAsync();
        }
        await ShowAsync(title, panel, primary: agree, close: close, Prepare);
        return exit;
    }

    private static TextBlock Message(string message) => new() { Text = message, TextWrapping = TextWrapping.Wrap };

    private async Task<ContentDialogResult> ShowAsync(string title, UIElement content, string? primary, string close,
        Action<ContentDialog>? prepare = null)
    {
        if (App.MainWindow?.Content is not FrameworkElement { XamlRoot: { } xamlRoot } root)
        {
            return ContentDialogResult.None;
        }
        await _gate.WaitAsync();
        try
        {
            // The default (cancel) button keeps the Fluent accent emphasis.
            var dialog = new ContentDialog
            {
                XamlRoot = xamlRoot,
                Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"],
                RequestedTheme = root.ActualTheme,
                Title = title,
                Content = content,
                CloseButtonText = close,
                DefaultButton = ContentDialogButton.Close,
            };
            if (primary is not null)
            {
                dialog.PrimaryButtonText = primary;
            }
            dialog.Opened += (_, _) => RaiseButtonHeights(dialog);
            prepare?.Invoke(dialog);
            // A closing dialog gives focus back to the control that opened it, but a command button is disabled while
            // its command waits on the dialog, so focus fell to the title bar instead: it comes back once the command
            // finishes.
            var opener = FocusManager.GetFocusedElement(xamlRoot) as Control;
            var result = await dialog.ShowAsync();
            FocusKeeper.ReturnWhenEnabled(opener);
            return result;
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>
    /// KWCAG 2.2: the dialog's buttons are 32 px tall and its template reads no height resource. A local MinHeight on the
    /// template's buttons survives the accent style the default button gets from the template's visual states. The
    /// template styles its buttons itself, so they miss the app's wrapping labels too (two half-width columns cut a long
    /// label at a large text size): a local template selector gives them wrapping text.
    /// </summary>
    private static void RaiseButtonHeights(DependencyObject parent)
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = VisualTreeHelper.GetChild(parent, i);
            if (child is Button { Name: "PrimaryButton" or "SecondaryButton" or "CloseButton" } button)
            {
                button.MinHeight = (double)Application.Current.Resources["HzTouchTargetMin"];
                button.ContentTemplateSelector = (DataTemplateSelector)Application.Current.Resources["HzWrappingTextSelector"];
            }
            RaiseButtonHeights(child);
        }
    }
}
