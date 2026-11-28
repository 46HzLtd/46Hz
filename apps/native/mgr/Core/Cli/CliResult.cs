using Hz46.Mgr.Core.Processes;

namespace Hz46.Mgr.Core.Cli;

/// <summary>How a command ended.</summary>
public enum CliOutcome
{
    /// <summary>Exit 0 with the document.</summary>
    Success,

    /// <summary>
    /// Exit 1 with the document (<c>config check</c> of an invalid configuration, an indexer write that the check
    /// refused): the document says why.
    /// </summary>
    Rejected,

    /// <summary>Exit 1 without a document: the command could not do its job (the message says why).</summary>
    Failure,

    /// <summary>Exit 2: the command was used wrongly or is not available here (no service manager, invalid name).</summary>
    Usage,

    /// <summary>The program is not next to the manager.</summary>
    ToolMissing,

    /// <summary>The program could not be started.</summary>
    StartFailed,

    /// <summary>It took longer than allowed and was ended.</summary>
    TimedOut,

    /// <summary>It printed something that is not the expected document (an older program without that command).</summary>
    InvalidOutput,
}

/// <summary>
/// The result of one <c>--json</c> command: the parsed document when there is one, and otherwise the program's own
/// English message from standard error (hz-server never prints a secret there).
/// </summary>
public sealed class CliResult<T>
    where T : class
{
    private CliResult(CliOutcome outcome, T? value, int exitCode, string? message)
    {
        Outcome = outcome;
        Value = value;
        ExitCode = exitCode;
        Message = message;
    }

    public CliOutcome Outcome { get; }

    /// <summary>The document (<see cref="CliOutcome.Success"/> and <see cref="CliOutcome.Rejected"/>).</summary>
    public T? Value { get; }

    public int ExitCode { get; }

    /// <summary>What went wrong, for the operator; <c>null</c> on success.</summary>
    public string? Message { get; }

    public bool IsSuccess => Outcome == CliOutcome.Success;

    /// <summary>A document came back (success, or a rejection that explains itself).</summary>
    public bool HasValue => Value is not null;

    public static CliResult<T> Missing(string message) => new(CliOutcome.ToolMissing, null, -1, message);

    /// <summary>Interprets a finished run: exit 0 and 1 with a JSON document, 1 and 2 with a message on standard error.</summary>
    public static CliResult<T> From(ProcessResult result, string programName)
    {
        ArgumentNullException.ThrowIfNull(result);
        if (result.FailedToStart)
        {
            return new(CliOutcome.StartFailed, null, result.ExitCode, result.StandardError.Trim());
        }
        if (result.TimedOut)
        {
            return new(CliOutcome.TimedOut, null, result.ExitCode, null);
        }
        var message = CliErrorText.From(result.StandardError, programName);
        if (result.ExitCode is 0 or 1 && result.StandardOutput.TrimStart().StartsWith('{'))
        {
            if (MgrJson.TryParse<T>(result.StandardOutput, out var value, out var parseError))
            {
                return new(result.ExitCode == 0 ? CliOutcome.Success : CliOutcome.Rejected, value, result.ExitCode,
                    result.ExitCode == 0 ? null : message);
            }
            return new(CliOutcome.InvalidOutput, null, result.ExitCode, parseError);
        }
        return result.ExitCode switch
        {
            0 => new(CliOutcome.InvalidOutput, null, 0, "the program printed no JSON document"),
            2 => new(CliOutcome.Usage, null, 2, message),
            _ => new(CliOutcome.Failure, null, result.ExitCode, message),
        };
    }
}

/// <summary>Turns a program's standard error into the message the manager shows.</summary>
public static class CliErrorText
{
    /// <summary>
    /// Drops the program prefix (<c>hz-server: </c>) and the usage block a usage error appends; keeps the rest
    /// (a failure can explain itself over several lines). Empty standard error gives <c>null</c>.
    /// </summary>
    public static string? From(string standardError, string programName)
    {
        if (string.IsNullOrWhiteSpace(standardError))
        {
            return null;
        }
        var lines = new List<string>();
        foreach (var raw in standardError.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n'))
        {
            var line = raw.TrimEnd();
            var trimmed = line.TrimStart();
            if (trimmed.StartsWith("usage:", StringComparison.OrdinalIgnoreCase))
            {
                break;
            }
            var prefix = programName + ": ";
            if (line.StartsWith(prefix, StringComparison.Ordinal))
            {
                line = line[prefix.Length..];
            }
            lines.Add(line);
        }
        var text = string.Join('\n', lines).Trim();
        return text.Length == 0 ? null : text;
    }
}
