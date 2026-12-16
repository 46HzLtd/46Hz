using System.Globalization;

namespace Hz46.Mgr.Core.Services;

/// <summary>
/// The manager's own English text (<c>apps/native/mgr/Strings/en-US/Resources.resw</c>, read by the app through MRT).
/// The manager is a Korean and English operator tool: it does not use <c>shared/locales</c>, and the descriptions and check
/// messages hz-server prints are shown as they come. Keys are the constants of <see cref="TextKeys"/>.
/// </summary>
public interface IMgrText
{
    string Get(string key);
}

public static class MgrTextExtensions
{
    /// <summary>A composite-format text (<c>{0}</c>, <c>{1}</c>) filled in with the invariant culture.</summary>
    public static string Format(this IMgrText text, string key, params object?[] args)
    {
        ArgumentNullException.ThrowIfNull(text);
        var template = text.Get(key);
        try
        {
            return string.Format(CultureInfo.InvariantCulture, template, args);
        }
        catch (FormatException)
        {
            // A broken resource must not end the app: show the template and the values.
            return template + " " + string.Join(", ", args);
        }
    }
}

/// <summary>Confirmation dialogs. The default button is always the cancel button: Enter never confirms by accident.</summary>
public interface IMgrDialogs
{
    Task<bool> ConfirmAsync(string title, string message, string accept, string cancel);

    Task AlertAsync(string title, string message, string close);

    /// <summary>
    /// Shows <paramref name="value"/> (a staff member's three sign-in words) once, large, in a dialog that offers no way
    /// to copy it. The caller keeps no other reference: the value is never logged, saved, put in a notice or shown again.
    /// </summary>
    Task ShowOnceAsync(string title, string message, string value, string close);
}

/// <summary>Opens folders, local addresses and the staff web console in the operator's (not elevated) shell.</summary>
public interface IShellLauncher
{
    void OpenFolder(string path);

    /// <summary>Opens an address of this machine in the default browser.</summary>
    void OpenLocalUrl(string url);

    /// <summary>Opens the staff web console (<c>https://</c>, or <c>http://</c> on this machine) in the default browser.</summary>
    void OpenConsoleUrl(string url);
}

/// <summary>Runs work on the UI thread (output of the trial run arrives on worker threads).</summary>
public interface IUiDispatcher
{
    void Post(Action action);
}

/// <summary>Moves between the shell's pages.</summary>
public interface IMgrNavigator
{
    void Navigate(string page);
}

/// <summary>The shell's page names.</summary>
public static class MgrPages
{
    public const string Overview = "overview";
    public const string Logs = "logs";
    public const string Settings = "settings";
    public const string Staff = "staff";
    public const string Seal = "seal";
    public const string History = "history";
    public const string Indexer = "indexer";
    public const string Setup = "setup";
}
