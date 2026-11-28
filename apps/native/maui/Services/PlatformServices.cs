using CommunityToolkit.Maui.Storage;
using Hz46.Core.Session;
using Hz46.Core.Vault;
using Hz46.Core.ViewModels;
using IPreferences = Hz46.Core.Session.IPreferences;

namespace Hz46.Maui.Services;

/// <summary><see cref="ISecureStore"/> over MAUI <c>SecureStorage</c> (Keychain / Android Keystore / DPAPI).</summary>
public sealed class MauiSecureStore : ISecureStore
{
    public Task<string?> GetAsync(string key, CancellationToken cancellationToken = default) =>
        SecureStorage.Default.GetAsync(key);

    public Task SetAsync(string key, string value, CancellationToken cancellationToken = default) =>
        SecureStorage.Default.SetAsync(key, value);

    public Task<bool> RemoveAsync(string key, CancellationToken cancellationToken = default) =>
        Task.FromResult(SecureStorage.Default.Remove(key));
}

/// <summary><see cref="IPreferences"/> over MAUI <c>Preferences</c> (non-secret values only).</summary>
public sealed class MauiPreferences : IPreferences
{
    private const string SharedName = "hz46";

    public string? Get(string key) => Microsoft.Maui.Storage.Preferences.Default.Get<string?>(key, null, SharedName);

    public void Set(string key, string value) => Microsoft.Maui.Storage.Preferences.Default.Set(key, value, SharedName);

    public void Remove(string key) => Microsoft.Maui.Storage.Preferences.Default.Remove(key, SharedName);
}

public sealed class MauiMainThread : IMainThread
{
    public void BeginInvoke(Action action) => MainThread.BeginInvokeOnMainThread(action);
}

/// <summary>
/// Clipboard. Everything this app copies is private (migration codes, letter text), so on Android the clip is marked
/// sensitive: Android 13+ then masks it in the "copied" preview and keyboard suggestions.
/// </summary>
public sealed class MauiClipboard : Hz46.Core.ViewModels.IClipboard
{
#if ANDROID
    // ClipDescription.EXTRA_IS_SENSITIVE (API 33); the key is honored from Android 13 and harmless before.
    private const string ExtraIsSensitive = "android.content.extra.IS_SENSITIVE";

    public Task SetTextAsync(string text) => MainThread.InvokeOnMainThreadAsync(() =>
    {
        if (Android.App.Application.Context.GetSystemService(Android.Content.Context.ClipboardService) is not Android.Content.ClipboardManager clipboard)
        {
            return Clipboard.Default.SetTextAsync(text);
        }
        if (Android.Content.ClipData.NewPlainText(string.Empty, text) is not { } clip)
        {
            return Clipboard.Default.SetTextAsync(text);
        }
        if (clip.Description is { } description)
        {
            var extras = new Android.OS.PersistableBundle();
            extras.PutBoolean(ExtraIsSensitive, true);
            description.Extras = extras;
        }
        clipboard.PrimaryClip = clip;
        return Task.CompletedTask;
    });
#else
    public Task SetTextAsync(string text) => Clipboard.Default.SetTextAsync(text);
#endif

    public Task<string?> GetTextAsync() => Clipboard.Default.HasText ? Clipboard.Default.GetTextAsync() : Task.FromResult<string?>(null);
}

public sealed class MauiPhoneDialer : Hz46.Core.ViewModels.IPhoneDialer
{
    public bool IsSupported => PhoneDialer.Default.IsSupported;

    public void Open(string number) => PhoneDialer.Default.Open(number);
}

/// <summary>
/// Web pages in the system browser: a Custom Tab on Android where a browser offers one (the browser's own window
/// otherwise), never a web view inside the app. Only the active server's own pages reach it (its privacy policy).
/// </summary>
public sealed class MauiExternalBrowser : IExternalBrowser
{
    public async Task<bool> OpenAsync(Uri uri)
    {
        ArgumentNullException.ThrowIfNull(uri);
        try
        {
            return await MainThread.InvokeOnMainThreadAsync(() => Browser.Default.OpenAsync(uri, BrowserLaunchMode.SystemPreferred));
        }
#pragma warning disable CA1031 // No browser (or none the platform can reach) is reported as false; the screen says so.
        catch (Exception)
#pragma warning restore CA1031
        {
            return false;
        }
    }
}

/// <summary>
/// Gentle haptics; nothing when the device cannot vibrate or the user prefers reduced motion. On Android 12+ the
/// breathing guide gets its own primitives (BreathingHaptics); elsewhere every cue is a tick or a long press.
/// </summary>
public sealed class MauiHaptics(IAccessibility accessibility) : IHaptics
{
    public void Perform(HapticKind kind)
    {
        if (accessibility.PrefersReducedMotion)
        {
            return;
        }
#if ANDROID
        if (BreathingHaptics.TryPerform(kind))
        {
            return;
        }
#endif
        if (!HapticFeedback.Default.IsSupported)
        {
            return;
        }
        try
        {
            HapticFeedback.Default.Perform(kind == HapticKind.Confirm ? HapticFeedbackType.LongPress : HapticFeedbackType.Click);
        }
        catch (FeatureNotSupportedException)
        {
        }
    }
}

/// <summary>Screen-reader announcements and the OS "reduce motion / animations off" setting.</summary>
public sealed class MauiAccessibility : IAccessibility
{
    public bool PrefersReducedMotion
    {
        get
        {
#if ANDROID
            var resolver = Android.App.Application.Context.ContentResolver;
            return resolver is not null
                && Android.Provider.Settings.Global.GetFloat(resolver, Android.Provider.Settings.Global.AnimatorDurationScale, 1f) == 0f;
#else
            return false;
#endif
        }
    }

    public void Announce(string text)
    {
        if (!string.IsNullOrWhiteSpace(text))
        {
            MainThread.BeginInvokeOnMainThread(() => SemanticScreenReader.Default.Announce(text));
        }
    }
}

/// <summary>Theme (system / light / dark), persisted in preferences and applied to the running app.</summary>
public sealed class MauiThemeService(IPreferences preferences) : IThemeService
{
    public const string PreferenceKey = "hz46.theme";

    public string Current => ThemeIds.Normalize(preferences.Get(PreferenceKey));

    public void Apply(string theme)
    {
        var normalized = ThemeIds.Normalize(theme);
        preferences.Set(PreferenceKey, normalized);
        ApplyToApp(normalized);
    }

    public void ApplyToApp(string theme)
    {
        if (Application.Current is { } app)
        {
            app.UserAppTheme = theme switch
            {
                ThemeIds.Light => AppTheme.Light,
                ThemeIds.Dark => AppTheme.Dark,
                _ => AppTheme.Unspecified,
            };
        }
    }
}

/// <summary>Modal dialogs on the current page.</summary>
public sealed class MauiDialogs : IDialogs
{
    private static Page? CurrentPage => Shell.Current?.CurrentPage ?? Application.Current?.Windows.FirstOrDefault()?.Page;

    public Task AlertAsync(string title, string message, string accept) =>
        CurrentPage is { } page ? page.DisplayAlertAsync(title, message, accept) : Task.CompletedTask;

    public Task<bool> ConfirmAsync(string title, string message, string accept, string cancel) =>
        CurrentPage is { } page ? page.DisplayAlertAsync(title, message, accept, cancel) : Task.FromResult(false);
}

/// <summary>Vault export through the platform "save as" picker (CommunityToolkit FileSaver).</summary>
public sealed class MauiKeepsakeFileSaver : IKeepsakeFileSaver
{
    public async Task<bool> SaveAsync(string suggestedFileName, string contentType, Stream content, CancellationToken cancellationToken = default)
    {
        var result = await FileSaver.Default.SaveAsync(suggestedFileName, content, cancellationToken);
        return result.IsSuccessful;
    }
}
