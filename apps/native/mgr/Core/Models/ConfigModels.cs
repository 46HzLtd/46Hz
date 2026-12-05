namespace Hz46.Mgr.Core.Models;

// `hz-server config …` (crates/hz-server/src/config_cli.rs, crates/hz-server/src/env_vars.rs) and the configuration
// history both programs keep (crates/hz-platform/src/config_history).

/// <summary>One environment variable of <c>config describe</c> (<c>EnvVar</c>): the settings page is built from these.</summary>
public sealed class EnvVarDescription
{
    public string Name { get; init; } = string.Empty;

    /// <summary><c>server</c>, <c>secrets</c>, <c>storage</c>, <c>paths</c>, <c>seal</c>, <c>proxy</c>,
    /// <c>mcp</c>, <c>ai</c>, <c>logging</c>, <c>retired</c> (a newer server may add more).</summary>
    public string Group { get; init; } = string.Empty;

    /// <summary><c>text</c> | <c>path</c> | <c>secret</c> | <c>bool</c> | <c>choice</c> | <c>number</c> | <c>list</c>.</summary>
    public string Kind { get; init; } = string.Empty;

    /// <summary>Write-only: its value is never shown, only whether it is set.</summary>
    public bool Secret { get; init; }

    public bool RequiredInProduction { get; init; }

    /// <summary>The value used when it is unset; <c>null</c>: off, empty or computed.</summary>
    public string? Default { get; init; }

    public IReadOnlyList<string> Choices { get; init; } = [];

    /// <summary>Read only by the command line tools (changing it needs no restart).</summary>
    public bool ToolsOnly { get; init; }

    public bool Retired { get; init; }

    /// <summary>English operator text from hz-server.</summary>
    public string Description { get; init; } = string.Empty;

    /// <summary>
    /// <c>config generate-secret</c> can make it. hz-server 1.0 does not print this field; <c>null</c> then falls back to
    /// <see cref="GeneratedSecrets.Known"/> (the list hz-server's <c>GENERATED_SECRETS</c> holds).
    /// </summary>
    public bool? Generatable { get; init; }

    /// <summary>The settings page offers "Generate" for it.</summary>
    public bool CanGenerate => Generatable ?? GeneratedSecrets.Known.Contains(Name);

    public EnvVarKind KindValue => Kind switch
    {
        "text" => EnvVarKind.Text,
        "path" => EnvVarKind.Path,
        "secret" => EnvVarKind.Secret,
        "bool" => EnvVarKind.Bool,
        "choice" => EnvVarKind.Choice,
        "number" => EnvVarKind.Number,
        "list" => EnvVarKind.List,
        // A kind a newer server added: edited as plain text, and as a secret when it says so.
        _ => Secret ? EnvVarKind.Secret : EnvVarKind.Text,
    };
}

/// <summary>
/// The secrets <c>hz-server config generate-secret</c> makes itself (crates/hz-server/src/env_vars.rs,
/// <c>GENERATED_SECRETS</c>). Used only when <c>config describe</c> does not say it per variable; a name hz-server does
/// not accept is refused by hz-server with its own message.
/// </summary>
public static class GeneratedSecrets
{
    public const string SessionSecret = "HZ_SESSION_SECRET";
    public const string MigrationCodePepper = "HZ_MIGRATION_CODE_PEPPER";
    public const string SettingsEncryptionKey = "HZ_SETTINGS_ENCRYPTION_KEY";
    public const string PendingTextKey = "HZ_PENDING_TEXT_KEY";
    public const string McpToken = "HZ_MCP_TOKEN";

    public static IReadOnlySet<string> Known { get; } =
        new HashSet<string>(StringComparer.Ordinal) { SessionSecret, MigrationCodePepper, SettingsEncryptionKey, PendingTextKey, McpToken };
}

public enum EnvVarKind
{
    Text,
    Path,
    Secret,
    Bool,
    Choice,
    Number,
    List,
}

/// <summary>What <c>hz-server config describe --json</c> prints.</summary>
public sealed class DescribeReport
{
    public string Program { get; init; } = string.Empty;

    public string Version { get; init; } = string.Empty;

    public IReadOnlyList<EnvVarDescription> Variables { get; init; } = [];
}

/// <summary>One variable of <c>config show</c> (<c>ShownVariable</c>): a secret's value is always <c>null</c>.</summary>
public sealed class ShownVariable
{
    public string Name { get; init; } = string.Empty;

    /// <summary>It is in the file with a non-empty value.</summary>
    public bool Set { get; init; }

    /// <summary>The value; always <c>null</c> for a secret or an unknown variable.</summary>
    public string? Value { get; init; }

    public bool Secret { get; init; }

    /// <summary>hz-server reads it (it is in <c>config describe</c>).</summary>
    public bool Known { get; init; }
}

/// <summary>What <c>hz-server config show --json</c> prints.</summary>
public sealed class ShowReport
{
    public string EnvFile { get; init; } = string.Empty;

    public IReadOnlyList<ShownVariable> Variables { get; init; } = [];
}

/// <summary>What <c>hz-server config check --json</c> prints (exit 1 when <see cref="Valid"/> is false).</summary>
public sealed class CheckReport
{
    public string EnvFile { get; init; } = string.Empty;

    public string? Environment { get; init; }

    /// <summary>No error: the service would start with this configuration.</summary>
    public bool Valid { get; init; }

    /// <summary>The server stops at the first error of its own validation: fix it and check again for the next one.</summary>
    public IReadOnlyList<ConfigFinding> Errors { get; init; } = [];

    public IReadOnlyList<ConfigFinding> Warnings { get; init; } = [];

    /// <summary>The variables <c>--stdin</c> changed (names only).</summary>
    public IReadOnlyList<string> Proposed { get; init; } = [];
}

/// <summary>What <c>config set</c> and <c>config generate-secret</c> print (and the flattened part of <c>config restore</c>).</summary>
public class WriteReport
{
    public string EnvFile { get; init; } = string.Empty;

    /// <summary>The variables whose value changed (names only).</summary>
    public IReadOnlyList<string> Changed { get; init; } = [];

    /// <summary>The file was rewritten.</summary>
    public bool Written { get; init; }

    /// <summary>A running service picks the change up only after a restart.</summary>
    public bool RestartRequired { get; init; }

    /// <summary>What the change means beyond itself (a replaced session secret signs every staff member out, ...).</summary>
    public IReadOnlyList<string> Warnings { get; init; } = [];

    /// <summary>The configuration after the change.</summary>
    public CheckReport Check { get; init; } = new();

    public HistoryOutcome History { get; init; } = new();
}

/// <summary>What <c>config restore --json</c> prints: what came back, plus the flattened <see cref="WriteReport"/>.</summary>
public sealed class RestoreReport : WriteReport
{
    public string Record { get; init; } = string.Empty;

    public IReadOnlyList<string> RestoredVariables { get; init; } = [];

    public IReadOnlyList<string> RemovedVariables { get; init; } = [];

    /// <summary>Secrets whose fingerprint differs from the record: they keep their current value (never restored).</summary>
    public IReadOnlyList<string> SecretsNotRestored { get; init; } = [];

    public bool SettingsFileRestored { get; init; }
}

/// <summary>One record of the configuration history (<c>HistoryEntry</c>).</summary>
public sealed class HistoryEntry
{
    public string Id { get; init; } = string.Empty;

    public string ShortId { get; init; } = string.Empty;

    /// <summary>The record before it; <c>null</c> for the first one.</summary>
    public string? Parent { get; init; }

    /// <summary>RFC 3339 UTC.</summary>
    public string RecordedAt { get; init; } = string.Empty;

    /// <summary>The Windows account that made the change.</summary>
    public string User { get; init; } = string.Empty;

    public string Source { get; init; } = string.Empty;

    public string Summary { get; init; } = string.Empty;

    public IReadOnlyList<string> ChangedFiles { get; init; } = [];

    /// <summary>Names of the settings that changed (never values).</summary>
    public IReadOnlyList<string> ChangedVariables { get; init; } = [];
}

/// <summary>What <c>config history --json</c> prints (both programs).</summary>
public sealed class HistoryReport
{
    public string HistoryDir { get; init; } = string.Empty;

    /// <summary>The repository exists (the first recording creates it).</summary>
    public bool Exists { get; init; }

    /// <summary>Newest first.</summary>
    public IReadOnlyList<HistoryEntry> Entries { get; init; } = [];
}

/// <summary>One line of a hunk: <c>context</c> | <c>added</c> | <c>removed</c>.</summary>
public sealed class DiffLine
{
    public string Kind { get; init; } = string.Empty;

    public string Text { get; init; } = string.Empty;
}

/// <summary>A run of changes with up to three unchanged lines around it (1-based line numbers).</summary>
public sealed class DiffHunk
{
    public int OldStart { get; init; }

    public int OldLines { get; init; }

    public int NewStart { get; init; }

    public int NewLines { get; init; }

    public IReadOnlyList<DiffLine> Lines { get; init; } = [];
}

/// <summary>One file of a record compared with the record before it: <c>added</c> | <c>removed</c> | <c>modified</c>.</summary>
public sealed class FileDiff
{
    public string File { get; init; } = string.Empty;

    public string Change { get; init; } = string.Empty;

    public IReadOnlyList<DiffHunk> Hunks { get; init; } = [];
}

/// <summary>What <c>config diff --json</c> prints (both programs).</summary>
public sealed class DiffReport
{
    public string HistoryDir { get; init; } = string.Empty;

    public HistoryEntry Entry { get; init; } = new();

    public IReadOnlyList<FileDiff> Files { get; init; } = [];
}
