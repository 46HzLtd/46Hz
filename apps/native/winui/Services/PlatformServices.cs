using System.Runtime.InteropServices;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Vault;
using Hz46.Core.ViewModels;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;
using Windows.UI.ViewManagement;
using DispatcherQueue = Microsoft.UI.Dispatching.DispatcherQueue;

namespace Hz46.WinUI.Services;

/// <summary>Runs work on the UI thread; directly when already there (as MAUI's BeginInvokeOnMainThread does).</summary>
public sealed class DispatcherMainThread(DispatcherQueue queue) : IMainThread
{
    public DispatcherQueue Queue { get; } = queue;

    public void BeginInvoke(Action action)
    {
        ArgumentNullException.ThrowIfNull(action);
        if (Queue.HasThreadAccess)
        {
            action();
        }
        else
        {
            Queue.TryEnqueue(() => action());
        }
    }

    /// <summary>Runs <paramref name="action"/> on the UI thread and completes when it has run.</summary>
    public Task<T> InvokeAsync<T>(Func<T> action)
    {
        if (Queue.HasThreadAccess)
        {
            return Task.FromResult(action());
        }
        var completion = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        if (!Queue.TryEnqueue(() =>
            {
                try
                {
                    completion.SetResult(action());
                }
                catch (Exception ex)
                {
                    completion.SetException(ex);
                }
            }))
        {
            completion.SetException(new InvalidOperationException("The UI thread is shutting down."));
        }
        return completion.Task;
    }
}

/// <summary>
/// Clipboard. What this app copies is mostly private (migration codes, letter text), so the content stays out of the
/// clipboard history (Win+V) and cloud clipboard sync: the Windows counterpart of Android's sensitive-clip flag.
/// </summary>
public sealed class WinUiClipboard(DispatcherMainThread mainThread) : Hz46.Core.ViewModels.IClipboard
{
    public Task SetTextAsync(string text) => mainThread.InvokeAsync(() =>
    {
        var package = new DataPackage();
        package.SetText(text);
        Clipboard.SetContentWithOptions(package, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false });
        return true;
    });

    public async Task<string?> GetTextAsync()
    {
        var content = await mainThread.InvokeAsync(Clipboard.GetContent);
        return content.Contains(StandardDataFormats.Text) ? await content.GetTextAsync() : null;
    }
}

/// <summary>
/// Hotline calls. A PC usually cannot dial: only when a <c>tel:</c> handler exists (for example a paired phone) is
/// dialing reported as supported; otherwise the view model copies the number and says so. Only the bundled KR and CN
/// numbers ever reach this class. A Debug build on a throwaway profile (<c>HZ46_DATA_DIR</c>, a test run) never hands a
/// number over: a test once brought up a paired phone's "Call 109".
/// </summary>
public sealed class WinUiPhoneDialer : Hz46.Core.ViewModels.IPhoneDialer
{
    private volatile bool _supported;

    public WinUiPhoneDialer() => _ = DetectAsync();

    public bool IsSupported => _supported;

    public void Open(string number)
    {
#if DEBUG
        if (Environment.GetEnvironmentVariable("HZ46_DATA_DIR") is { Length: > 0 })
        {
            AppTrace.Write("dial-blocked: a test run calls nobody");
            return;
        }
#endif
        _ = Launcher.LaunchUriAsync(new Uri("tel:" + number));
    }

    private async Task DetectAsync()
    {
        try
        {
            var status = await Launcher.QueryUriSupportAsync(new Uri("tel:"), LaunchQuerySupportType.Uri);
            _supported = status == LaunchQuerySupportStatus.Available;
        }
        catch (Exception ex) when (ex is COMException or UnauthorizedAccessException)
        {
            _supported = false;
        }
    }
}

/// <summary>
/// Web pages in the default browser (Windows' handler for the page's scheme), never a web view inside the app. Only the
/// active server's own pages reach it (its privacy policy).
/// </summary>
public sealed class WinUiExternalBrowser : IExternalBrowser
{
    public async Task<bool> OpenAsync(Uri uri)
    {
        ArgumentNullException.ThrowIfNull(uri);
        try
        {
            return await Launcher.LaunchUriAsync(uri);
        }
        catch (Exception ex) when (ex is COMException or UnauthorizedAccessException or ArgumentException or InvalidOperationException)
        {
            AppTrace.Write("browser-launch-failed " + AppTrace.Describe(ex));
            return false;
        }
    }
}

/// <summary>A PC has no vibrator: the breathing guide relies on its visual and screen-reader cues.</summary>
public sealed class NoHaptics : IHaptics
{
    public void Perform(HapticKind kind)
    {
    }
}

/// <summary>Screen-reader announcements (UI Automation notifications) and the Windows "animation effects" setting.</summary>
public sealed class WinUiAccessibility(DispatcherMainThread mainThread) : IAccessibility
{
    private readonly UISettings _settings = new();

    public bool PrefersReducedMotion
    {
        get
        {
            try
            {
                return !_settings.AnimationsEnabled;
            }
            catch (COMException)
            {
                return false;
            }
        }
    }

    /// <summary>
    /// Raises a UI Automation notification. It has to come from an element with an automation peer: the window's root
    /// grid has none (panels get no peer), so announcements raised there were dropped. The focused element is used, else
    /// the title bar, which always has one.
    /// </summary>
    public void Announce(string text) => Raise(text, AutomationNotificationProcessing.MostRecent, "hz46-announce");

    /// <summary>
    /// A screen's notice (HzPage): its own activity, read after whatever is being said (the screen's title on arrival),
    /// where an announcement under the same activity would cut that off. The notice InfoBars never announce themselves
    /// (they stay open and only show or hide), so this is the one time a notice is heard.
    /// </summary>
    public void AnnounceNotice(string text) => Raise(text, AutomationNotificationProcessing.CurrentThenMostRecent, "hz46-notice");

    private void Raise(string text, AutomationNotificationProcessing processing, string activityId)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            return;
        }
        mainThread.BeginInvoke(() =>
        {
            if (App.MainWindow is not { Content: FrameworkElement { XamlRoot: { } xamlRoot } } window)
            {
                return;
            }
            var peer = PeerOf(FocusManager.GetFocusedElement(xamlRoot) as UIElement) ?? PeerOf(window.AnnouncementSource);
            if (peer is null)
            {
                AppTrace.Write("announce-no-peer");
                return;
            }
            peer.RaiseNotificationEvent(AutomationNotificationKind.Other, processing, text, activityId);
        });
    }

    private static AutomationPeer? PeerOf(UIElement? element) =>
        element is null ? null : FrameworkElementAutomationPeer.FromElement(element) ?? FrameworkElementAutomationPeer.CreatePeerForElement(element);
}

/// <summary>Vault export through the Windows App SDK save picker (Markdown file).</summary>
public sealed class WinUiKeepsakeFileSaver(I18nService i18n) : IKeepsakeFileSaver
{
    public async Task<bool> SaveAsync(string suggestedFileName, string contentType, Stream content, CancellationToken cancellationToken = default)
    {
        if (App.MainWindow is not { } window)
        {
            return false;
        }
        var extension = Path.GetExtension(suggestedFileName) is { Length: > 0 } ext ? ext : ".md";
        var picker = new Microsoft.Windows.Storage.Pickers.FileSavePicker(window.AppWindow.Id)
        {
            SuggestedFileName = Path.GetFileNameWithoutExtension(suggestedFileName),
            DefaultFileExtension = extension,
        };
        picker.FileTypeChoices.Add(i18n[LocaleKeys.VaultTitle], [extension]);
        var result = await picker.PickSaveFileAsync();
        if (result is null || string.IsNullOrEmpty(result.Path))
        {
            return false;
        }
        await using var file = File.Create(result.Path);
        await content.CopyToAsync(file, cancellationToken);
        return true;
    }
}
