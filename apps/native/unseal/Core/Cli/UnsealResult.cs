using Hz46.Unseal.Core.Processes;

namespace Hz46.Unseal.Core.Cli;

/// <summary>How an hz-unseal command ended.</summary>
public enum UnsealOutcome
{
    /// <summary><c>"ok": true</c>, exit 0.</summary>
    Success,

    /// <summary><c>"ok": false</c> with an error code (exit 1, or 2 for a usage error).</summary>
    Failed,

    /// <summary>hz-unseal.exe is not where the app looks.</summary>
    ToolMissing,

    /// <summary>It could not be started.</summary>
    StartFailed,

    /// <summary>It took longer than allowed and was ended.</summary>
    TimedOut,

    /// <summary>It printed something that is not an <c>hz-unseal-v3</c> envelope (an hz-unseal of another kit).</summary>
    InvalidOutput,
}

/// <summary>The result of one <c>hz-unseal --json</c> command.</summary>
public sealed class UnsealResult<T>
    where T : class
{
    private UnsealResult(UnsealOutcome outcome, T? value, UnsealError? error, string? version, IReadOnlyList<string> warnings, string? detail)
    {
        Outcome = outcome;
        Value = value;
        Error = error;
        Version = version;
        Warnings = warnings;
        Detail = detail;
    }

    public UnsealOutcome Outcome { get; }

    /// <summary>The facts; on <see cref="UnsealOutcome.Failed"/>, what hz-unseal still reported (may be <c>null</c>).</summary>
    public T? Value { get; }

    /// <summary>The error of a <see cref="UnsealOutcome.Failed"/> command.</summary>
    public UnsealError? Error { get; }

    /// <summary>hz-unseal's version, from the envelope.</summary>
    public string? Version { get; }

    public IReadOnlyList<string> Warnings { get; }

    /// <summary>For the other outcomes: why (a start failure's reason, a parse error's position). Never key material.</summary>
    public string? Detail { get; }

    public bool IsSuccess => Outcome == UnsealOutcome.Success && Value is not null;

    public static UnsealResult<T> Missing() => new(UnsealOutcome.ToolMissing, null, null, null, [], null);

    /// <summary>
    /// A call the app refused before running hz-unseal, with the code hz-unseal would have given (a passphrase with a
    /// line break, which standard input cannot carry as one line). <paramref name="message"/> never holds the input.
    /// </summary>
    public static UnsealResult<T> Refused(string code, string message)
    {
        ArgumentException.ThrowIfNullOrEmpty(code);
        return new(UnsealOutcome.Failed, null, new UnsealError { Code = code, Message = message ?? string.Empty }, null, [], null);
    }

    public static UnsealResult<T> From(ProcessResult run)
    {
        ArgumentNullException.ThrowIfNull(run);
        if (run.FailedToStart)
        {
            return new(UnsealOutcome.StartFailed, null, null, null, [], run.StandardError.Trim());
        }
        if (run.TimedOut)
        {
            return new(UnsealOutcome.TimedOut, null, null, null, [], null);
        }
        if (!UnsealJson.TryParse<T>(run.StandardOutput, out var envelope, out var parseError))
        {
            return Invalid(parseError);
        }
        if (envelope.Schema != UnsealJson.Schema)
        {
            return Invalid($"schema {envelope.Schema ?? "(none)"}, not {UnsealJson.Schema}");
        }
        var warnings = envelope.Warnings ?? [];
        if (envelope.Ok && run.ExitCode == 0 && envelope.Result is not null)
        {
            return new(UnsealOutcome.Success, envelope.Result, null, envelope.Version, warnings, null);
        }
        if (!envelope.Ok && run.ExitCode is 1 or 2 && envelope.Error is { Code.Length: > 0 } error)
        {
            return new(UnsealOutcome.Failed, envelope.Result, error, envelope.Version, warnings, null);
        }
        return Invalid($"ok {envelope.Ok} with exit code {run.ExitCode}");
    }

    private static UnsealResult<T> Invalid(string? why) => new(UnsealOutcome.InvalidOutput, null, null, null, [], why);
}
