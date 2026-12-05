namespace Hz46.Mgr.Core.Models;

/// <summary>Whether the server answered <c>GET /api/v1/health</c> on this machine (<c>HealthReport</c>).</summary>
public sealed class HealthReport
{
    public string Url { get; init; } = string.Empty;

    /// <summary>It answered <c>status: ok</c>.</summary>
    public bool Ok { get; init; }

    /// <summary><c>ok</c> | <c>degraded</c> (database unreachable); <c>null</c> without an answer.</summary>
    public string? Status { get; init; }

    public string? Version { get; init; }

    public string? ServerId { get; init; }

    public string? DbEngine { get; init; }

    public long? SchemaVersion { get; init; }

    public ulong? UptimeSeconds { get; init; }

    public ulong? LatencyMs { get; init; }

    /// <summary>Why there was no answer (not running, another program on the port).</summary>
    public string? Error { get; init; }

    /// <summary>The server answered at all (ok or degraded).</summary>
    public bool Answered => Status is not null;

    public bool IsDegraded => Status == "degraded";

    /// <summary>
    /// The server's own origin (<c>http://127.0.0.1:8787</c>) taken from the health URL, for the web console button;
    /// <c>null</c> when the URL is not the health endpoint.
    /// </summary>
    public string? Origin
    {
        get
        {
            const string HealthPath = "/api/v1/health";
            return Url.EndsWith(HealthPath, StringComparison.Ordinal) && Uri.TryCreate(Url, UriKind.Absolute, out _)
                ? Url[..^HealthPath.Length]
                : null;
        }
    }
}

/// <summary>One problem a check found (<c>Finding</c>): <see cref="Variable"/> names the setting to fix.</summary>
public sealed class ConfigFinding
{
    /// <summary>The variable to fix; <c>null</c> when it is about the file as a whole.</summary>
    public string? Variable { get; init; }

    /// <summary>A stable code (<c>INVALID</c>, <c>FILE_MISSING</c>, <c>SEAL_KEYS</c>, a warning code, ...).</summary>
    public string Code { get; init; } = string.Empty;

    /// <summary>English text for the operator; never a value.</summary>
    public string Message { get; init; } = string.Empty;
}

/// <summary>What <c>hz-server manage status --json</c> prints.</summary>
public sealed class ManageStatus
{
    public string Program { get; init; } = string.Empty;

    /// <summary>The version of the hz-server program next to the manager.</summary>
    public string Version { get; init; } = string.Empty;

    public ServiceStatusReport Service { get; init; } = new();

    /// <summary>The environment file used: <c>--env-file</c>, else the service's.</summary>
    public string? EnvFile { get; init; }

    /// <summary><c>production</c> | <c>development</c>; <c>null</c> when <c>HZ_ENV</c> is invalid.</summary>
    public string? Environment { get; init; }

    /// <summary>The first configuration error (all of them: <c>config check</c>).</summary>
    public ConfigFinding? ConfigError { get; init; }

    public HealthReport Health { get; init; } = new();

    /// <summary>The daily log files' folder; <c>null</c> when the server logs to standard output.</summary>
    public string? LogDir { get; init; }

    /// <summary>Today's file in it (UTC date, as the server names it).</summary>
    public string? TodayLog { get; init; }

    public string ConfigHistoryDir { get; init; } = string.Empty;

    public IReadOnlyList<string> Warnings { get; init; } = [];

    /// <summary>The running server is another version than the program next to the manager (an update before a restart).</summary>
    public bool RunningVersionDiffers => Health.Version is { } running && running != Version;
}

/// <summary>The server's own origin signing key file (<c>SealSigningKey</c>).</summary>
public sealed class SealSigningKey
{
    public string Path { get; init; } = string.Empty;

    public bool Exists { get; init; }

    /// <summary>Users other than Administrators, SYSTEM and the service can read it.</summary>
    public bool ReadableByOthers { get; init; }

    public string? Fingerprint { get; init; }
}

/// <summary>One of the representative's public keys (<c>SealPublicKey</c>).</summary>
public sealed class SealPublicKey
{
    public string Path { get; init; } = string.Empty;

    public bool Exists { get; init; }

    public string? Fingerprint { get; init; }

    /// <summary>RFC 3339 UTC; <c>null</c> when it never expires (or did not load).</summary>
    public string? ExpiresAt { get; init; }

    public bool ExpiresSoon { get; init; }
}

/// <summary>What <c>hz-server seal status --json</c> prints: fingerprints and expiry only (it opens nothing).</summary>
public sealed class SealStatus
{
    public string? EnvFile { get; init; }

    public string? Environment { get; init; }

    /// <summary><c>HZ_SEAL_SIGNING_KEY</c> or <c>HZ_SEAL_PUBLIC_KEYS</c> is set.</summary>
    public bool Configured { get; init; }

    /// <summary>The keys load as a starting server loads them.</summary>
    public bool Ok { get; init; }

    public SealSigningKey? SigningKey { get; init; }

    public IReadOnlyList<SealPublicKey> PublicKeys { get; init; } = [];

    public string? Error { get; init; }

    public IReadOnlyList<string> Warnings { get; init; } = [];
}

/// <summary>How many origin records are in one seal state (<c>StateCount</c>).</summary>
public sealed class OriginStateCount
{
    /// <summary><c>SEALED</c> | <c>NO_KEY</c> | <c>NO_ADDRESS</c> | <c>FAILED</c>.</summary>
    public string SealState { get; init; } = string.Empty;

    public long Last24Hours { get; init; }

    public long Last30Days { get; init; }

    public long AllTime { get; init; }
}

/// <summary>One key origins are sealed to (<c>RecipientKey</c>).</summary>
public sealed class OriginRecipientKey
{
    public string Fingerprint { get; init; } = string.Empty;

    public string? ExpiresAt { get; init; }

    public bool ExpiresSoon { get; init; }
}

/// <summary>The keys the server seals with (<c>SealKeysReport</c>).</summary>
public sealed class OriginSealKeys
{
    public string SignerFingerprint { get; init; } = string.Empty;

    public IReadOnlyList<OriginRecipientKey> Recipients { get; init; } = [];
}

/// <summary>Counts of submissions waiting for local PII masking (zero text, counts only).</summary>
public sealed class PendingMaskingSummary
{
    public long Letters { get; init; }

    public long Replies { get; init; }

    public long Comments { get; init; }

    public long Total { get; init; }
}

/// <summary>
/// What <c>hz-server origin stats --json</c> prints: counts per seal state, never a record, an id or an address.
/// </summary>
public sealed class OriginStatsReport
{
    public string GeneratedAt { get; init; } = string.Empty;

    /// <summary>The live <c>originRetentionMonths</c>.</summary>
    public uint RetentionMonths { get; init; }

    /// <summary>One entry per seal state, zeros included.</summary>
    public IReadOnlyList<OriginStateCount> Counts { get; init; } = [];

    public string? NewestFailedAt { get; init; }

    /// <summary><c>null</c> when no keys are configured (then <see cref="SealError"/> is <c>null</c> too) or they did not load.</summary>
    public OriginSealKeys? Seal { get; init; }

    public string? SealError { get; init; }

    /// <summary>Submissions waiting for local PII masking (absent on older servers).</summary>
    public PendingMaskingSummary? PendingMasking { get; init; }

    public const string Sealed = "SEALED";
    public const string NoKey = "NO_KEY";
    public const string NoAddress = "NO_ADDRESS";
    public const string Failed = "FAILED";

    /// <summary>The counts of one state (zeros when the program did not list it).</summary>
    public OriginStateCount CountOf(string sealState) =>
        Counts.FirstOrDefault(c => c.SealState == sealState) ?? new OriginStateCount { SealState = sealState };
}

/// <summary>What <c>hz-server backup --json</c> prints.</summary>
public sealed class BackupReport
{
    public string Engine { get; init; } = string.Empty;

    public string Path { get; init; } = string.Empty;

    public string FileName { get; init; } = string.Empty;

    public ulong Bytes { get; init; }

    public string Sha256 { get; init; } = string.Empty;

    public string ChecksumPath { get; init; } = string.Empty;

    public long SchemaVersion { get; init; }

    public string CreatedAt { get; init; } = string.Empty;

    public string Integrity { get; init; } = string.Empty;

    public IReadOnlyList<string> Warnings { get; init; } = [];
}
