using System.Text.Json.Serialization;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Core.Discovery;

/// <summary>Probe status published by the indexer.</summary>
public enum ServerStatus
{
    Online,
    Degraded,
    Offline,
}

/// <summary>One 46Hz server as listed by a verified directory (sorted as delivered: ONLINE by latency, DEGRADED,
/// OFFLINE).</summary>
public sealed record ServerDirectoryEntry
{
    public required string Id { get; init; }

    /// <summary>Friendly name already localized by the indexer (requested locale → ko_KR).</summary>
    public required string Name { get; init; }

    /// <summary>Every configured translation (<c>ko_KR</c> always present).</summary>
    public required IReadOnlyDictionary<string, string> Names { get; init; }

    public string? Description { get; init; }

    public required ServerOrigin Origin { get; init; }

    /// <summary>Crisis-resource boundary of the server (KR or CN hotlines only).</summary>
    public required CrisisRegion Region { get; init; }

    public required ServerStatus Status { get; init; }

    public long? LatencyMs { get; init; }

    public string? Version { get; init; }

    public string? DbEngine { get; init; }

    public long? SchemaVersion { get; init; }

    public bool? ServerIdMatches { get; init; }

    public IReadOnlyList<string> Tags { get; init; } = [];

    public DateTimeOffset? LastCheckedAt { get; init; }

    public DateTimeOffset? LastOnlineAt { get; init; }

    /// <summary>OFFLINE entries are shown but cannot be picked.</summary>
    public bool IsSelectable => Status != ServerStatus.Offline;
}

/// <summary>A verified <c>GET /api/v1/servers</c> answer.</summary>
public sealed record ServerDirectory
{
    public required string IndexerName { get; init; }

    public required string IndexerVersion { get; init; }

    public required DateTimeOffset GeneratedAt { get; init; }

    public required int TtlSeconds { get; init; }

    /// <summary>Locale the indexer resolved for <see cref="ServerDirectoryEntry.Name"/>.</summary>
    public required string Locale { get; init; }

    public required IReadOnlyList<ServerDirectoryEntry> Servers { get; init; }

    /// <summary>Key id that signed the directory; <c>null</c> only for an accepted unsigned directory (debug).</summary>
    public string? KeyId { get; init; }

    /// <summary>Where the directory came from.</summary>
    public required ServerOrigin Indexer { get; init; }

    public ServerDirectoryEntry? Find(string id) =>
        Servers.FirstOrDefault(s => string.Equals(s.Id, id, StringComparison.Ordinal));
}

// ---- Wire shapes (crates/hz-indexer/src/api.rs). Tolerant on purpose: unknown fields are ignored and entries
// that do not validate are dropped instead of failing the whole (signed) directory. ----

internal sealed class IndexerInfoWire
{
    [JsonPropertyName("name")] public string? Name { get; set; }
    [JsonPropertyName("version")] public string? Version { get; set; }
}

internal sealed class IndexerServerWire
{
    [JsonPropertyName("id")] public string? Id { get; set; }
    [JsonPropertyName("name")] public string? Name { get; set; }
    [JsonPropertyName("names")] public Dictionary<string, string>? Names { get; set; }
    [JsonPropertyName("description")] public string? Description { get; set; }
    [JsonPropertyName("url")] public string? Url { get; set; }
    [JsonPropertyName("region")] public string? Region { get; set; }
    [JsonPropertyName("tags")] public List<string>? Tags { get; set; }
    [JsonPropertyName("status")] public string? Status { get; set; }
    [JsonPropertyName("latencyMs")] public long? LatencyMs { get; set; }
    [JsonPropertyName("version")] public string? Version { get; set; }
    [JsonPropertyName("dbEngine")] public string? DbEngine { get; set; }
    [JsonPropertyName("schemaVersion")] public long? SchemaVersion { get; set; }
    [JsonPropertyName("serverIdMatches")] public bool? ServerIdMatches { get; set; }
    [JsonPropertyName("lastCheckedAt")] public DateTimeOffset? LastCheckedAt { get; set; }
    [JsonPropertyName("lastOnlineAt")] public DateTimeOffset? LastOnlineAt { get; set; }
}

internal sealed class IndexerServersWire
{
    [JsonPropertyName("indexer")] public IndexerInfoWire? Indexer { get; set; }
    [JsonPropertyName("generatedAt")] public DateTimeOffset? GeneratedAt { get; set; }
    [JsonPropertyName("ttlSeconds")] public long? TtlSeconds { get; set; }
    [JsonPropertyName("locale")] public string? Locale { get; set; }
    [JsonPropertyName("servers")] public List<IndexerServerWire>? Servers { get; set; }
    [JsonPropertyName("server")] public IndexerServerWire? Server { get; set; }
}

internal sealed class IndexerErrorDetailWire
{
    [JsonPropertyName("code")] public string? Code { get; set; }
}

internal sealed class IndexerErrorWire
{
    [JsonPropertyName("error")] public IndexerErrorDetailWire? Error { get; set; }
    [JsonPropertyName("path")] public string? Path { get; set; }
    [JsonPropertyName("generatedAt")] public DateTimeOffset? GeneratedAt { get; set; }
}

/// <summary><c>GET {server}/api/v1/health</c> (tolerant subset of the generated <c>HealthResponse</c>).</summary>
internal sealed class ServerHealthWire
{
    [JsonPropertyName("status")] public string? Status { get; set; }
    [JsonPropertyName("service")] public string? Service { get; set; }
    [JsonPropertyName("serverId")] public string? ServerId { get; set; }
    [JsonPropertyName("version")] public string? Version { get; set; }
    [JsonPropertyName("dbEngine")] public string? DbEngine { get; set; }
    [JsonPropertyName("schemaVersion")] public long? SchemaVersion { get; set; }
}
