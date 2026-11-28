using Hz46.Mgr.Core.Processes;

namespace Hz46.Mgr.Core.Cli;

/// <summary>
/// The result of one of the few commands that print plain text instead of a JSON document (hz-server's
/// <c>service install</c> refuses <c>--json</c>, and <c>seal-signing-key</c> prints only the new key's fingerprint). Exit 0
/// is success; standard output is then the command's answer and standard error carries its notes and
/// <c>warning: …</c> lines. Neither command ever prints a secret.
/// </summary>
public sealed class CliTextResult
{
    private CliTextResult(CliOutcome outcome, int exitCode, string output, string? message, IReadOnlyList<string> warnings)
    {
        Outcome = outcome;
        ExitCode = exitCode;
        Output = output;
        Message = message;
        Warnings = warnings;
    }

    /// <summary><see cref="CliOutcome.Success"/>, <see cref="CliOutcome.Failure"/>, <see cref="CliOutcome.Usage"/>,
    /// <see cref="CliOutcome.ToolMissing"/>, <see cref="CliOutcome.StartFailed"/> or <see cref="CliOutcome.TimedOut"/>.</summary>
    public CliOutcome Outcome { get; }

    public int ExitCode { get; }

    /// <summary>Standard output, trimmed (the fingerprint of a new signing key, what an install did).</summary>
    public string Output { get; }

    /// <summary>
    /// On failure: what went wrong (standard error without the program prefix and the usage block). On success: the
    /// command's notes from standard error other than its warnings, or <c>null</c>.
    /// </summary>
    public string? Message { get; }

    /// <summary>The <c>warning: …</c> lines of standard error, without the prefix (an install can succeed with warnings).</summary>
    public IReadOnlyList<string> Warnings { get; }

    public bool IsSuccess => Outcome == CliOutcome.Success;

    /// <summary>The first line of <see cref="Output"/>, or an empty string.</summary>
    public string FirstLine
    {
        get
        {
            var newline = Output.IndexOf('\n', StringComparison.Ordinal);
            return (newline < 0 ? Output : Output[..newline]).Trim();
        }
    }

    public static CliTextResult Missing(string message) => new(CliOutcome.ToolMissing, -1, string.Empty, message, []);

    /// <summary>Interprets a finished run of a plain-text command.</summary>
    public static CliTextResult From(ProcessResult result, string programName)
    {
        ArgumentNullException.ThrowIfNull(result);
        if (result.FailedToStart)
        {
            return new(CliOutcome.StartFailed, result.ExitCode, string.Empty, result.StandardError.Trim(), []);
        }
        if (result.TimedOut)
        {
            return new(CliOutcome.TimedOut, result.ExitCode, string.Empty, null, []);
        }
        var output = result.StandardOutput.Replace("\r\n", "\n", StringComparison.Ordinal).Trim();
        var (notes, warnings) = Split(result.StandardError);
        if (result.ExitCode == 0)
        {
            return new(CliOutcome.Success, 0, output, notes.Count == 0 ? null : string.Join('\n', notes), warnings);
        }
        var message = CliErrorText.From(result.StandardError, programName);
        return new(result.ExitCode == 2 ? CliOutcome.Usage : CliOutcome.Failure, result.ExitCode, output, message, warnings);
    }

    /// <summary>Standard error as notes and warnings (the <c>warning: </c> prefix removed; blank lines dropped).</summary>
    private static (List<string> Notes, List<string> Warnings) Split(string standardError)
    {
        var notes = new List<string>();
        var warnings = new List<string>();
        if (string.IsNullOrWhiteSpace(standardError))
        {
            return (notes, warnings);
        }
        const string WarningPrefix = "warning: ";
        foreach (var raw in standardError.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n'))
        {
            var line = raw.Trim();
            if (line.Length == 0)
            {
                continue;
            }
            if (line.StartsWith(WarningPrefix, StringComparison.OrdinalIgnoreCase))
            {
                warnings.Add(line[WarningPrefix.Length..].Trim());
            }
            else
            {
                notes.Add(line);
            }
        }
        return (notes, warnings);
    }
}
