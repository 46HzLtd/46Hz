using System.Diagnostics;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.Windows.Storage.Pickers;

namespace Hz46.Unseal.Services;

/// <summary>
/// The Windows App SDK pickers (they work in an unpackaged app). Key files are picked from "This PC" (the USB stick or
/// CD), with every file shown: the representative's file may be named anything.
/// </summary>
public sealed class WindowPickers : IUnsealPickers
{
    private readonly Func<Window?> _window;
    private readonly UnsealText _text;

    public WindowPickers(Func<Window?> window, UnsealText text)
    {
        _window = window ?? throw new ArgumentNullException(nameof(window));
        _text = text ?? throw new ArgumentNullException(nameof(text));
    }

    public async Task<string?> PickFileAsync(PickedFile kind)
    {
        if (_window() is not { } window)
        {
            return null;
        }
        var picker = new FileOpenPicker(window.AppWindow.Id)
        {
            SuggestedStartLocation = PickerLocationId.ComputerFolder,
            ViewMode = PickerViewMode.List,
            Title = kind switch
            {
                PickedFile.SecretKey => _text.KeyPickSecret,
                PickedFile.SignerKey => _text.KeyPickSigner,
                _ => _text.BundlePick,
            },
        };
        if (kind == PickedFile.Bundle)
        {
            picker.FileTypeFilter.Add(".json");
        }
        picker.FileTypeFilter.Add("*");
        var result = await picker.PickSingleFileAsync();
        return result?.Path;
    }

    /// <summary>
    /// A result folder starts in Documents; a key folder starts at "This PC", where the USB drives are (the picker's
    /// "New folder" makes the empty folder hz-unseal writes into).
    /// </summary>
    public async Task<string?> PickFolderAsync(PickedFolder kind)
    {
        if (_window() is not { } window)
        {
            return null;
        }
        var picker = new FolderPicker(window.AppWindow.Id)
        {
            SuggestedStartLocation = kind == PickedFolder.Results ? PickerLocationId.DocumentsLibrary : PickerLocationId.ComputerFolder,
            Title = kind switch
            {
                PickedFolder.KeyDrive => _text.CreateFolderLabel,
                PickedFolder.BackupDrive => _text.CreateBackupFolderLabel,
                _ => _text.CheckChangeFolder,
            },
        };
        var result = await picker.PickSingleFolderAsync();
        return result?.Path;
    }
}

/// <summary>
/// Confirmations as ContentDialogs (one at a time per window). The default button is the cancel button: Enter never
/// wipes a session by accident.
/// </summary>
public sealed class DialogService : IUnsealDialogs
{
    private readonly SemaphoreSlim _gate = new(1, 1);

    public async Task<bool> ConfirmAsync(string title, string message, string accept, string cancel) =>
        await ShowAsync(title, message, accept, cancel) == ContentDialogResult.Primary;

    public async Task AlertAsync(string title, string message, string close) =>
        await ShowAsync(title, message, primary: null, close);

    private async Task<ContentDialogResult> ShowAsync(string title, string message, string? primary, string close)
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
                Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true },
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
                button.MinHeight = (double)Application.Current.Resources["UnsealTouchTargetMin"];
            }
            RaiseButtonHeights(child);
        }
    }
}

/// <summary>Opens a folder in Explorer.</summary>
public sealed class ExplorerShellLauncher : IShellLauncher
{
    public void OpenFolder(string path)
    {
        if (string.IsNullOrWhiteSpace(path) || !Directory.Exists(path))
        {
            return;
        }
        try
        {
            var explorer = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
            var start = new ProcessStartInfo(explorer) { UseShellExecute = false };
            start.ArgumentList.Add(path);
            using var _ = Process.Start(start);
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            // The path is on screen and can be copied.
        }
    }
}

/// <summary>
/// The command line: <c>--tools-dir</c> (where hz-unseal.exe is), <c>--temp-root</c> (where an older version's
/// leftover folders are looked for), <c>--documents-dir</c> (under which result folders are suggested) and <c>--lang</c>
/// (ko_KR, en_US or zh_CN). The UI check uses them to keep a run apart from the representative's own; nothing else is
/// read, and nothing is saved.
/// </summary>
public sealed record UnsealStartupOptions(string? ToolsDirectory, string? TemporaryRoot, string? DocumentsDirectory, string? Locale)
{
    public static UnsealStartupOptions Parse(IReadOnlyList<string> args)
    {
        ArgumentNullException.ThrowIfNull(args);
        string? Value(string name)
        {
            for (var i = 0; i < args.Count - 1; i++)
            {
                if (string.Equals(args[i], name, StringComparison.Ordinal) && args[i + 1].Length > 0)
                {
                    return args[i + 1];
                }
            }
            return null;
        }
        return new UnsealStartupOptions(Value("--tools-dir"), Value("--temp-root"), Value("--documents-dir"), Value("--lang"));
    }
}
