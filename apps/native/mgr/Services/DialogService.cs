using Hz46.Mgr.Core.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace Hz46.Mgr.Services;

/// <summary>
/// <see cref="IMgrDialogs"/> as ContentDialogs. WinUI allows one open dialog per window, so calls queue up. Every
/// confirmation guards something that interrupts the service or cannot be undone, so the default button is the cancel
/// button: Enter never confirms by accident.
/// </summary>
public sealed class DialogService : IMgrDialogs
{
    private readonly SemaphoreSlim _gate = new(1, 1);

    public async Task<bool> ConfirmAsync(string title, string message, string accept, string cancel) =>
        await ShowAsync(title, Message(message), primary: accept, close: cancel) == ContentDialogResult.Primary;

    public async Task AlertAsync(string title, string message, string close) =>
        await ShowAsync(title, Message(message), primary: null, close: close);

    /// <summary>A dialog with custom content.</summary>
    public async Task<bool> ShowContentAsync(string title, UIElement content, string? primary, string close) =>
        await ShowAsync(title, content, primary, close) == ContentDialogResult.Primary;

    /// <summary>
    /// Enrollment words, once: large and fixed-width so they are easy to write down, and not selectable, so they never pass
    /// through the clipboard (or its history). Only the dialog's text block holds them, and it is gone once it closes.
    /// </summary>
    public async Task ShowOnceAsync(string title, string message, string value, string close)
    {
        var panel = new StackPanel { Spacing = 16 };
        panel.Children.Add(Message(message));
        panel.Children.Add(new TextBlock
        {
            Text = value,
            FontSize = 28,
            FontFamily = (FontFamily)Application.Current.Resources["MgrCodeFontFamily"],
            HorizontalAlignment = HorizontalAlignment.Center,
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = false,
        });
        await ShowAsync(title, panel, primary: null, close: close);
    }

    private static TextBlock Message(string message) => new()
    {
        Text = message,
        TextWrapping = TextWrapping.Wrap,
        IsTextSelectionEnabled = true,
    };

    private async Task<ContentDialogResult> ShowAsync(string title, UIElement content, string? primary, string close)
    {
        if (App.MainWindow?.Content is not FrameworkElement { XamlRoot: { } xamlRoot } root)
        {
            return ContentDialogResult.None;
        }
        await _gate.WaitAsync();
        try
        {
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
            var opener = FocusManager.GetFocusedElement(xamlRoot) as Control;
            var result = await dialog.ShowAsync();
            opener?.Focus(FocusState.Programmatic);
            return result;
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>KWCAG 2.2: the dialog's buttons are 32 px tall and its template reads no height resource.</summary>
    private static void RaiseButtonHeights(DependencyObject parent)
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = VisualTreeHelper.GetChild(parent, i);
            if (child is Button { Name: "PrimaryButton" or "SecondaryButton" or "CloseButton" } button)
            {
                button.MinHeight = (double)Application.Current.Resources["MgrTouchTargetMin"];
            }
            RaiseButtonHeights(child);
        }
    }
}
