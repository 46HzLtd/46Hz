using System.Text.Json;
using System.Text.Json.Serialization;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Core.Discovery;

/// <summary>The remembered server (IPreferences, no credentials): directory entries keep their id, names and
/// region; manual entries have no id or region unless the server reported one.</summary>
public sealed record SavedServer
{
    /// <summary>Directory id (<c>null</c> for a manual server whose health reported no <c>serverId</c>).</summary>
    public string? Id { get; init; }

    public required ServerOrigin Origin { get; init; }

    /// <summary>Name in the locale it was picked in (manual servers: the host).</summary>
    public required string Name { get; init; }

    /// <summary>All known translations of the name (re-localize on a locale switch).</summary>
    public IReadOnlyDictionary<string, string> Names { get; init; } = new Dictionary<string, string>(StringComparer.Ordinal);

    /// <summary>Crisis-resource boundary; <c>null</c> for manual servers.</summary>
    public CrisisRegion? Region { get; init; }

    /// <summary>Added through "add server manually" (health check accepts any <c>serverId</c>).</summary>
    public bool IsManual { get; init; }

    public DateTimeOffset SavedAt { get; init; }

    /// <summary>The name for <paramref name="locale"/>, else ko_KR, else <see cref="Name"/>.</summary>
    public string NameFor(string? locale) =>
        locale is not null && Names.TryGetValue(locale, out var name) ? name
        : Names.TryGetValue("ko_KR", out var korean) ? korean
        : Name;

    public bool Equals(SavedServer? other) =>
        other is not null && Id == other.Id && Origin == other.Origin && IsManual == other.IsManual;

    public override int GetHashCode() => HashCode.Combine(Id, Origin, IsManual);

    internal string ToJson() => JsonSerializer.Serialize(new SavedServerWire
    {
        Id = Id,
        Url = Origin.Value,
        Name = Name,
        Names = new Dictionary<string, string>(Names, StringComparer.Ordinal),
        Region = Region switch
        {
            CrisisRegion.Kr => "KR",
            CrisisRegion.Cn => "CN",
            _ => null,
        },
        Manual = IsManual,
        SavedAt = SavedAt,
    }, DiscoveryJsonContext.Default.SavedServerWire);

    internal static SavedServer? FromJson(string? json)
    {
        if (string.IsNullOrWhiteSpace(json))
        {
            return null;
        }
        try
        {
            var wire = JsonSerializer.Deserialize(json, DiscoveryJsonContext.Default.SavedServerWire);
            if (wire is null || !ServerOrigin.TryParse(wire.Url, out var origin, out _) || string.IsNullOrEmpty(wire.Name))
            {
                return null;
            }
            if (wire.Id is not null && !IndexerClient.IsValidServerId(wire.Id))
            {
                return null;
            }
            return new SavedServer
            {
                Id = wire.Id,
                Origin = origin,
                Name = wire.Name,
                Names = wire.Names is { } names ? new Dictionary<string, string>(names, StringComparer.Ordinal) : new Dictionary<string, string>(StringComparer.Ordinal),
                Region = wire.Region switch
                {
                    "KR" => CrisisRegion.Kr,
                    "CN" => CrisisRegion.Cn,
                    _ => null,
                },
                IsManual = wire.Manual,
                SavedAt = wire.SavedAt,
            };
        }
        catch (JsonException)
        {
            return null;
        }
    }
}

internal sealed class SavedServerWire
{
    [JsonPropertyName("id")] public string? Id { get; set; }
    [JsonPropertyName("url")] public string? Url { get; set; }
    [JsonPropertyName("name")] public string? Name { get; set; }
    [JsonPropertyName("names")] public Dictionary<string, string>? Names { get; set; }
    [JsonPropertyName("region")] public string? Region { get; set; }
    [JsonPropertyName("manual")] public bool Manual { get; set; }
    [JsonPropertyName("savedAt")] public DateTimeOffset SavedAt { get; set; }
}
