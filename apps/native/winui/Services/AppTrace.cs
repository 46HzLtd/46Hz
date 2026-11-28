using System.Diagnostics;
using System.Globalization;

namespace Hz46.WinUI.Services;

/// <summary>
/// Debug-only diagnostics for launch checks (scripts/verify_winui.ts), in the same format as the MAUI app's AppTrace:
/// when <c>HZ46_TRACE_FILE</c> is set in a Debug build, route changes, page appearances and unhandled exceptions (type
/// and stack frames only: never messages, letter text, tokens, codes or addresses) are appended to that file. Release
/// builds compile every call away.
/// </summary>
public static class AppTrace
{
    [Conditional("DEBUG")]
    public static void Write(string line)
    {
        var path = Environment.GetEnvironmentVariable("HZ46_TRACE_FILE");
        if (string.IsNullOrEmpty(path))
        {
            return;
        }
        try
        {
            File.AppendAllText(path, DateTimeOffset.UtcNow.ToString("O", CultureInfo.InvariantCulture) + " " + line + Environment.NewLine);
        }
        catch (IOException)
        {
        }
        catch (UnauthorizedAccessException)
        {
        }
    }

    [Conditional("DEBUG")]
    public static void HookUnhandledExceptions()
    {
        Write("start");
        AppDomain.CurrentDomain.UnhandledException += (_, e) => Write("unhandled " + Describe(e.ExceptionObject as Exception));
        TaskScheduler.UnobservedTaskException += (_, e) => Write("unobserved " + Describe(e.Exception.InnerException));
        if (Environment.GetEnvironmentVariable("HZ46_TRACE_FIRST_CHANCE") == "1")
        {
            AppDomain.CurrentDomain.FirstChanceException += (_, e) => Write("first-chance " + Describe(e.Exception));
        }
    }

    /// <summary>Exception type chain and stack frames (method names only, never the message, which could carry user
    /// input). A XAML parse error keeps its message: the framework writes it from the markup (file, line, property).</summary>
    public static string Describe(Exception? exception)
    {
        if (exception is null)
        {
            return "(null)";
        }
        var frames = (new StackTrace(exception, fNeedFileInfo: false).GetFrames() ?? [])
            .Take(10)
            .Select(f => f.GetMethod() is { } m ? m.DeclaringType?.Name + "." + m.Name : "?");
        var inner = exception.InnerException is { } i ? " <- " + Describe(i) : string.Empty;
        var markup = exception is Microsoft.UI.Xaml.Markup.XamlParseException ? " [" + exception.Message.ReplaceLineEndings(" ") + "]" : string.Empty;
        return exception.GetType().FullName + markup + " at " + string.Join(" / ", frames) + inner;
    }
}
