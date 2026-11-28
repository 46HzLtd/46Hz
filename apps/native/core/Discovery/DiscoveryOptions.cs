using Hz46.Core.Session;

namespace Hz46.Core.Discovery;

/// <summary>
/// Where the server directory comes from and how it is trusted. The defaults are compiled in from MSBuild
/// (<c>-p:HzIndexerUrl=…</c>, <c>-p:HzIndexerPublicKey=keyid:base64url</c>, see Hz46.Core.csproj).
/// </summary>
public sealed class DiscoveryOptions
{
    /// <summary>Placeholder production indexer used when the build does not override it.</summary>
    public const string DefaultIndexerUrl = "https://indexer.46hz.kr";

    // The production indexer's public key is pinned by default in Hz46.Core.csproj (HzIndexerPublicKey); a build
    // for another indexer passes -p:HzIndexerPublicKey=<key id>:<base64url public key printed by `hz-indexer keygen`>
    // (several keys for rotation: separate entries with '|'). Without a pinned key every directory is refused,
    // except in debug builds that set AllowUnsignedDirectory (tests and local development only).

    /// <summary>Indexer base URLs (origins), tried in order.</summary>
    public IReadOnlyList<ServerOrigin> IndexerUrls { get; init; } = [ServerOrigin.Parse(DefaultIndexerUrl)];

    /// <summary>Pinned Ed25519 keys; a directory must be signed by one of them (selected by key id).</summary>
    public IReadOnlyList<PinnedIndexerKey> PinnedKeys { get; init; } = [];

    /// <summary>
    /// Accept unsigned directories when no key is pinned. Honored only in debug builds
    /// (<see cref="BuildFlavor.IsDebug"/>); ignored whenever a key is pinned.
    /// </summary>
    public bool AllowUnsignedDirectory { get; init; }

    /// <summary>Directories (and signed errors) older than this are replays: refused.</summary>
    public TimeSpan MaxDirectoryAge { get; init; } = TimeSpan.FromMinutes(10);

    /// <summary><c>generatedAt</c> further in the future than this is refused.</summary>
    public TimeSpan MaxFutureSkew { get; init; } = TimeSpan.FromMinutes(2);

    /// <summary>Timeout of one indexer request.</summary>
    public TimeSpan IndexerTimeout { get; init; } = TimeSpan.FromSeconds(10);

    /// <summary>Timeout of <c>GET {server}/api/v1/health</c>.</summary>
    public TimeSpan HealthTimeout { get; init; } = TimeSpan.FromSeconds(5);

    /// <summary>Largest indexer response read (the servers file is capped at 1000 servers).</summary>
    public int MaxResponseBytes { get; init; } = 4 * 1024 * 1024;

    /// <summary>Whether unsigned directories are accepted with these options in this build.</summary>
    public bool UnsignedDirectoryAccepted => PinnedKeys.Count == 0 && AllowUnsignedDirectory && BuildFlavor.IsDebug;

    /// <summary>The compiled-in configuration (MSBuild <c>HzIndexerUrl</c> / <c>HzIndexerPublicKey</c>).</summary>
    public static DiscoveryOptions FromBuild() => new()
    {
        IndexerUrls = ParseIndexerUrls(BuildDiscoveryConstants.IndexerUrl),
        PinnedKeys = ParsePinnedKeys(BuildDiscoveryConstants.IndexerPublicKeys),
    };

    /// <summary>Indexer origins separated by <c>|</c>, <c>,</c>, <c>;</c> or whitespace.</summary>
    public static IReadOnlyList<ServerOrigin> ParseIndexerUrls(string? spec)
    {
        var urls = new List<ServerOrigin>();
        foreach (var entry in Split(spec))
        {
            if (!ServerOrigin.TryParse(entry, out var origin, out var error))
            {
                throw new FormatException($"Indexer URL is not an http(s) origin ({error}).");
            }
            if (!urls.Contains(origin))
            {
                urls.Add(origin);
            }
        }
        return urls.Count > 0 ? urls : [ServerOrigin.Parse(DefaultIndexerUrl)];
    }

    /// <summary><c>keyid:base64url</c> entries separated by <c>|</c>, <c>,</c>, <c>;</c> or whitespace.</summary>
    public static IReadOnlyList<PinnedIndexerKey> ParsePinnedKeys(string? spec)
    {
        var keys = new List<PinnedIndexerKey>();
        foreach (var entry in Split(spec))
        {
            var key = PinnedIndexerKey.Parse(entry);
            if (keys.Exists(k => string.Equals(k.KeyId, key.KeyId, StringComparison.Ordinal)))
            {
                throw new FormatException("Duplicate pinned key id.");
            }
            keys.Add(key);
        }
        return keys;
    }

    private static string[] Split(string? spec) =>
        string.IsNullOrWhiteSpace(spec)
            ? []
            : spec.Split(['|', ',', ';', ' ', '\t', '\r', '\n'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
}
