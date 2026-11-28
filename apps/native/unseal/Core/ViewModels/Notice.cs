using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>How serious a notice is; the values match WinUI's <c>InfoBarSeverity</c>.</summary>
public enum NoticeSeverity
{
    Informational = 0,
    Success = 1,
    Warning = 2,
    Error = 3,
}

/// <summary>
/// One notice, shown as an <c>InfoBar</c>: the app's own words (title and message) and, behind "Details", the English
/// words of hz-unseal. Neither ever holds key material, a passphrase or an opened value (hz-unseal prints none).
/// </summary>
public sealed class Notice
{
    public Notice(NoticeSeverity severity, string title, string? message = null, string? details = null)
    {
        Severity = severity;
        Title = title ?? string.Empty;
        Message = message ?? string.Empty;
        Details = string.IsNullOrWhiteSpace(details) ? null : details.Trim();
    }

    public NoticeSeverity Severity { get; }

    public string Title { get; }

    public string Message { get; }

    public string? Details { get; }

    public bool HasDetails => Details is not null;

    /// <summary>The title and the message, for a screen reader.</summary>
    public string AccessibleText => Message.Length == 0 ? Title : Title + " " + Message;

    public override string ToString() => $"{Severity}: {Title} {Message}";
}

/// <summary>The notices for what went wrong, in the app's words.</summary>
public static class Notices
{
    /// <summary>A failed hz-unseal command: the code's text, the file at fault, hz-unseal's sentence as details.</summary>
    public static Notice For<T>(UnsealText text, UnsealResult<T> result)
        where T : class
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(result);
        return result.Outcome switch
        {
            UnsealOutcome.ToolMissing => new Notice(NoticeSeverity.Error, text.HomeUnsealMissing),
            UnsealOutcome.TimedOut => new Notice(NoticeSeverity.Error, text.ErrorTimedOut),
            UnsealOutcome.InvalidOutput => new Notice(NoticeSeverity.Error, text.ErrorInvalidOutput, details: result.Detail),
            UnsealOutcome.StartFailed => new Notice(NoticeSeverity.Error, text.ErrorUnknown, details: result.Detail),
            _ => new Notice(
                NoticeSeverity.Error,
                text.ForCode("unseal.error.", result.Error?.Code, UnsealKeys.ErrorUnknown),
                result.Error?.Path is { Length: > 0 } path ? text.Format(UnsealKeys.ErrorFile, ("path", path)) : null,
                result.Error?.Message),
        };
    }
}
