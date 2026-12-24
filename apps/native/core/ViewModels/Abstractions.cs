namespace Hz46.Core.ViewModels;

/// <summary>Route names shared by the view models and the app's Shell (pages register under these names).</summary>
public static class AppRoutes
{
    public const string Startup = "startup";
    public const string ServerPicker = "servers";
    public const string Onboarding = "onboarding";
    public const string Recovery = "recover";
    public const string Write = "write";
    public const string Review = "review";
    public const string Pool = "pool";
    public const string Composer = "compose";
    public const string Inbox = "inbox";
    public const string Letter = "letter";
    public const string Exit = "exit";
    public const string Settings = "settings";

    /// <summary>"My records", pushed from Settings.</summary>
    public const string Records = "records";

    /// <summary>Deleting the whole letterbox, pushed from Settings and "My records".</summary>
    public const string DeleteMailbox = "delete-mailbox";

    /// <summary>The consent to the processing of sensitive information, asked again: pushed on top of whatever shows.</summary>
    public const string Consent = "consent";
}

/// <summary>Navigation parameter names.</summary>
public static class NavParams
{
    /// <summary><see cref="string"/> letter id.</summary>
    public const string LetterId = "letterId";

    /// <summary><see cref="Generated.LetterDraft"/> handed from the editor to the review screen.</summary>
    public const string Draft = "draft";

    /// <summary><see cref="Discovery.ServerPickerState"/> from the startup flow.</summary>
    public const string Picker = "picker";

    /// <summary>Locale key of a notice banner to show on arrival (e.g. <c>inbox.replySubmittedSuccess</c>).</summary>
    public const string Notice = "notice";
}

/// <summary>Navigation (MAUI Shell in the app, a recorder in tests).</summary>
public interface INavigator
{
    /// <summary>Pushes <paramref name="route"/> on top of the current page.</summary>
    Task GoToAsync(string route, IReadOnlyDictionary<string, object>? parameters = null);

    /// <summary>Replaces the whole stack with the root page <paramref name="route"/> (tabs, picker, onboarding).</summary>
    Task GoToRootAsync(string route, IReadOnlyDictionary<string, object>? parameters = null);

    Task GoBackAsync();
}

/// <summary>A view model that receives navigation parameters and page lifecycle calls.</summary>
public interface INavigationTarget
{
    void ApplyParameters(IReadOnlyDictionary<string, object> parameters);

    Task OnAppearingAsync();

    void OnDisappearing();
}

/// <summary>Modal dialogs. Every string passed in is already localized.</summary>
public interface IDialogs
{
    Task AlertAsync(string title, string message, string accept);

    Task<bool> ConfirmAsync(string title, string message, string accept, string cancel);
}

public enum HapticKind
{
    /// <summary>A light tick (selection).</summary>
    Tick,
    /// <summary>A firmer confirmation (sent, approved).</summary>
    Confirm,
    /// <summary>Breathing guide: an inhale begins (a slow swell where the device can play it, else a tick).</summary>
    BreatheIn,
    /// <summary>Breathing guide: a hold begins (a soft low tick).</summary>
    BreatheHold,
    /// <summary>Breathing guide: an exhale begins (a gentle fall where the device can play it, else a tick).</summary>
    BreatheOut,
}

/// <summary>Haptic feedback; implementations do nothing when reduced motion is on or the device has no vibrator.</summary>
public interface IHaptics
{
    void Perform(HapticKind kind);
}

/// <summary>One-tap calling of the bundled hotlines (MAUI <c>PhoneDialer.Default.Open</c>).</summary>
public interface IPhoneDialer
{
    bool IsSupported { get; }

    void Open(string number);
}

/// <summary>
/// Opens a web page in the system browser (MAUI <c>Browser.Default</c>, WinUI <c>Launcher</c>). Only addresses the app
/// builds itself reach it (the active server's own pages: its privacy policy and its staff console), never one taken
/// from a letter or a server response.
/// </summary>
public interface IExternalBrowser
{
    /// <summary><c>true</c> when the page was handed to a browser; <c>false</c> when none took it. Never throws for that.</summary>
    Task<bool> OpenAsync(Uri uri);
}

public interface IClipboard
{
    Task SetTextAsync(string text);

    Task<string?> GetTextAsync();
}

/// <summary>Marshals work to the UI thread (timers and the event stream run on the thread pool).</summary>
public interface IMainThread
{
    void BeginInvoke(Action action);
}

/// <summary>Screen-reader announcements and the reduced-motion preference.</summary>
public interface IAccessibility
{
    bool PrefersReducedMotion { get; }

    /// <summary>
    /// Polite announcement (MAUI <c>SemanticScreenReader.Announce</c>). Not for a screen's notice
    /// (<see cref="ViewModelBase.NoticeKey"/>): the screen announces its own notice when it shows one.
    /// </summary>
    void Announce(string text);
}

/// <summary>App theme: <c>system</c>, <c>light</c> or <c>dark</c> (persisted by the implementation).</summary>
public interface IThemeService
{
    string Current { get; }

    void Apply(string theme);
}

/// <summary>Theme identifiers (same strings as the server's <c>theme</c> preference).</summary>
public static class ThemeIds
{
    public const string System = "system";
    public const string Light = "light";
    public const string Dark = "dark";

    public static IReadOnlyList<string> All { get; } = [System, Light, Dark];

    public static string Normalize(string? theme) => theme is Light or Dark ? theme : System;
}

/// <summary>Runs on the UI thread synchronously (tests, previews).</summary>
public sealed class ImmediateMainThread : IMainThread
{
    public void BeginInvoke(Action action)
    {
        ArgumentNullException.ThrowIfNull(action);
        action();
    }
}
