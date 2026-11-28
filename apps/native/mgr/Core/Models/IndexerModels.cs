using System.Text.Json;

namespace Hz46.Mgr.Core.Models;

// `hz-indexer … --json` (crates/hz-indexer/src/manage.rs). The history and diff documents have the server's shapes
// (HistoryReport, DiffReport, HistoryOutcome).

/// <summary>One problem the indexer's check found (<c>IndexerFinding</c>).</summary>
public sealed class IndexerFinding
{
    /// <summary>The <c>indexer.toml</c> key, when there is one.</summary>
    public string? Key { get; init; }

    /// <summary><c>CONFIG</c> | <c>SERVERS</c> | <c>SIGNING</c> | <c>SIGNING_KEY_READABLE</c> | <c>NO_SIGNING</c>.</summary>
    public string Code { get; init; } = string.Empty;

    public string Message { get; init; } = string.Empty;
}

public sealed class IndexerServersSummary
{
    public string File { get; init; } = string.Empty;

    public bool Ok { get; init; }

    public int Count { get; init; }

    public int Enabled { get; init; }
}

public sealed class IndexerSigningSummary
{
    /// <summary><c>signing_key_file</c> is set.</summary>
    public bool Enabled { get; init; }

    public bool Ok { get; init; }

    public string? KeyId { get; init; }

    /// <summary>The base64url public key the native clients pin (public, not a secret).</summary>
    public string? PublicKey { get; init; }
}

/// <summary>What <c>hz-indexer config check --json</c> prints (exit 1 when invalid).</summary>
public sealed class IndexerCheckReport
{
    /// <summary>The config file; <c>null</c> when it is missing and built-in defaults apply.</summary>
    public string? Config { get; init; }

    public bool Valid { get; init; }

    public string? Bind { get; init; }

    public IndexerServersSummary? Servers { get; init; }

    public IndexerSigningSummary? Signing { get; init; }

    public IReadOnlyList<IndexerFinding> Errors { get; init; } = [];

    public IReadOnlyList<IndexerFinding> Warnings { get; init; } = [];
}

/// <summary>What <c>hz-indexer config write</c> and <c>config restore --json</c> print.</summary>
public sealed class IndexerWriteReport
{
    /// <summary>The files written (absolute paths); empty on a dry run, a refusal or when nothing changed.</summary>
    public IReadOnlyList<string> Written { get; init; } = [];

    public bool DryRun { get; init; }

    /// <summary>A running service reads <c>indexer.toml</c> only at start; the servers file is reloaded while it runs.</summary>
    public bool RestartRequired { get; init; }

    public IndexerCheckReport Check { get; init; } = new();

    public HistoryOutcome? History { get; init; }
}

/// <summary>Whether the indexer answered on this machine (<c>IndexerHealth</c>).</summary>
public sealed class IndexerHealth
{
    public string Url { get; init; } = string.Empty;

    /// <summary>It answered <c>status: ok</c> (the first probe round finished).</summary>
    public bool Ok { get; init; }

    public int? HttpStatus { get; init; }

    /// <summary>The health document as the indexer sent it; read it through <see cref="ReadBody"/>.</summary>
    public JsonElement? Body { get; init; }

    public string? Error { get; init; }

    /// <summary>The health document's known fields, leniently (a field of an unexpected type reads as absent).</summary>
    public IndexerHealthBody? ReadBody() => Body is { ValueKind: JsonValueKind.Object } body ? IndexerHealthBody.From(body) : null;
}

/// <summary>The indexer's <c>GET /api/v1/health</c> document.</summary>
public sealed class IndexerHealthBody
{
    /// <summary><c>ok</c> | <c>starting</c>.</summary>
    public string? Status { get; init; }

    public string? Service { get; init; }

    public string? Name { get; init; }

    public string? Version { get; init; }

    public bool Ready { get; init; }

    public ulong? UptimeSeconds { get; init; }

    /// <summary>When the signed server list was last built (RFC 3339).</summary>
    public string? GeneratedAt { get; init; }

    public int ServersTotal { get; init; }

    public int ServersOnline { get; init; }

    public int ServersDegraded { get; init; }

    public int ServersOffline { get; init; }

    public bool Signing { get; init; }

    public string? KeyId { get; init; }

    public static IndexerHealthBody From(JsonElement body)
    {
        var servers = Property(body, "servers") is { ValueKind: JsonValueKind.Object } s ? s : (JsonElement?)null;
        return new IndexerHealthBody
        {
            Status = Text(body, "status"),
            Service = Text(body, "service"),
            Name = Text(body, "name"),
            Version = Text(body, "version"),
            Ready = Flag(body, "ready"),
            UptimeSeconds = Property(body, "uptimeSeconds") is { ValueKind: JsonValueKind.Number } u && u.TryGetUInt64(out var up) ? up : null,
            GeneratedAt = Text(body, "generatedAt"),
            ServersTotal = servers is { } a ? Count(a, "total") : 0,
            ServersOnline = servers is { } b ? Count(b, "online") : 0,
            ServersDegraded = servers is { } c ? Count(c, "degraded") : 0,
            ServersOffline = servers is { } d ? Count(d, "offline") : 0,
            Signing = Flag(body, "signing"),
            KeyId = Text(body, "keyId"),
        };
    }

    private static JsonElement? Property(JsonElement element, string name) =>
        element.TryGetProperty(name, out var value) ? value : null;

    private static string? Text(JsonElement element, string name) =>
        Property(element, name) is { ValueKind: JsonValueKind.String } value ? value.GetString() : null;

    private static bool Flag(JsonElement element, string name) =>
        Property(element, name) is { ValueKind: JsonValueKind.True };

    private static int Count(JsonElement element, string name) =>
        Property(element, name) is { ValueKind: JsonValueKind.Number } value && value.TryGetInt32(out var n) ? n : 0;
}

/// <summary>What <c>hz-indexer manage status --json</c> prints.</summary>
public sealed class IndexerStatus
{
    public string Program { get; init; } = string.Empty;

    public string Version { get; init; } = string.Empty;

    public ServiceStatusReport Service { get; init; } = new();

    /// <summary>The config file the service uses (or would use).</summary>
    public string Config { get; init; } = string.Empty;

    public bool ConfigExists { get; init; }

    public string? ConfigError { get; init; }

    public string? Bind { get; init; }

    /// <summary><c>null</c> when the config could not be read (no address to ask).</summary>
    public IndexerHealth? Health { get; init; }

    public string? LogDir { get; init; }

    public string? TodayLog { get; init; }

    public string ConfigHistoryDir { get; init; } = string.Empty;

    public IReadOnlyList<string> Warnings { get; init; } = [];
}

/// <summary>What <c>hz-indexer service start|stop|restart|status --json</c> prints.</summary>
public sealed class IndexerControlReport
{
    public string Action { get; init; } = string.Empty;

    public ServiceStatusReport Service { get; init; } = new();

    /// <summary>The configuration recorded before a start (<c>start</c>, <c>restart</c>).</summary>
    public HistoryOutcome? Snapshot { get; init; }
}

/// <summary>Which indexer file <c>config write</c> replaces.</summary>
public enum IndexerConfigFile
{
    Indexer,
    Servers,
}
