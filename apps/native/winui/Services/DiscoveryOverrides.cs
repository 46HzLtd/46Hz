using Hz46.Core.Discovery;

namespace Hz46.WinUI.Services;

/// <summary>
/// Discovery configuration: the compiled-in indexer URL and pinned keys (MSBuild <c>HzIndexerUrl</c> /
/// <c>HzIndexerPublicKey</c>). Debug builds also honour <c>HZ46_DEV_INDEXER_URL</c> / <c>HZ46_DEV_INDEXER_KEY</c> for
/// local end-to-end runs (scripts/verify_winui.ts), exactly as the MAUI app does.
/// </summary>
internal static class DiscoveryOverrides
{
    public static DiscoveryOptions? Resolve()
    {
#if DEBUG
        var url = Environment.GetEnvironmentVariable("HZ46_DEV_INDEXER_URL");
        var key = Environment.GetEnvironmentVariable("HZ46_DEV_INDEXER_KEY");
        if (!string.IsNullOrWhiteSpace(url))
        {
            return new DiscoveryOptions
            {
                IndexerUrls = DiscoveryOptions.ParseIndexerUrls(url),
                PinnedKeys = DiscoveryOptions.ParsePinnedKeys(key),
            };
        }
#endif
        return null;
    }
}
