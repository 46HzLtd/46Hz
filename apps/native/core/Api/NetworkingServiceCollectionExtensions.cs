using Hz46.Core.Discovery;
using Hz46.Core.Session;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.DependencyInjection.Extensions;

namespace Hz46.Core.Api;

/// <summary>DI registration of discovery, session and API clients. The app registers its platform
/// <see cref="ISecureStore"/> and <see cref="IPreferences"/> implementations.</summary>
public static class NetworkingServiceCollectionExtensions
{
    public const string IndexerHttpClientName = "hz-indexer";
    public const string HealthHttpClientName = "hz-health";
    public const string ApiHttpClientName = "hz-api";
    public const string EventsHttpClientName = "hz-events";

    /// <summary>
    /// Registers <see cref="DiscoveryOptions"/> (compiled-in unless <paramref name="discovery"/> is given),
    /// <see cref="ActiveServerContext"/>, <see cref="SessionStore"/>, <see cref="IndexerClient"/>,
    /// <see cref="ServerHealthClient"/>, <see cref="ServerSelectionService"/>, <see cref="HzApiClient"/> (with the
    /// <see cref="HzResilience"/> pipeline; its <see cref="HzResilienceOptions"/>, <paramref name="resilience"/> or the
    /// defaults, also set the client's request deadline) and <see cref="HzSseClient"/> (no
    /// timeout, no resilience), all with the app's <see cref="ClientIdentity"/> (<paramref name="identity"/>, else
    /// one without device details). Redirects are never followed (an origin answers for itself).
    /// </summary>
    public static IServiceCollection AddHzNetworking(
        this IServiceCollection services,
        DiscoveryOptions? discovery = null,
        HzResilienceOptions? resilience = null,
        HzSseOptions? events = null,
        ClientIdentity? identity = null)
    {
        ArgumentNullException.ThrowIfNull(services);
        services.TryAddSingleton(TimeProvider.System);
        services.TryAddSingleton(discovery ?? DiscoveryOptions.FromBuild());
        services.TryAddSingleton(events ?? new HzSseOptions());
        services.TryAddSingleton(resilience ?? new HzResilienceOptions());
        services.TryAddSingleton(identity ?? ClientIdentity.Unknown());
        services.TryAddSingleton<ActiveServerContext>();
        services.TryAddSingleton<SessionStore>();

        static HttpMessageHandler NoRedirects() => new HttpClientHandler { AllowAutoRedirect = false };

        services.AddHttpClient(IndexerHttpClientName, c => c.Timeout = Timeout.InfiniteTimeSpan)
            .ConfigurePrimaryHttpMessageHandler(NoRedirects);
        services.AddHttpClient(HealthHttpClientName, c => c.Timeout = Timeout.InfiniteTimeSpan)
            .ConfigurePrimaryHttpMessageHandler(NoRedirects);
        services.AddHttpClient(ApiHttpClientName, c => c.Timeout = Timeout.InfiniteTimeSpan)
            .ConfigurePrimaryHttpMessageHandler(NoRedirects)
            .AddResilienceHandler(HzResilience.PipelineName, (builder, context) =>
                HzResilience.Configure(builder, context.ServiceProvider.GetRequiredService<HzResilienceOptions>()));
        services.AddHttpClient(EventsHttpClientName, c => c.Timeout = Timeout.InfiniteTimeSpan)
            .ConfigurePrimaryHttpMessageHandler(NoRedirects);

        services.TryAddSingleton(sp => new IndexerClient(
            Client(sp, IndexerHttpClientName), sp.GetRequiredService<DiscoveryOptions>(), sp.GetRequiredService<TimeProvider>(),
            sp.GetRequiredService<ClientIdentity>()));
        services.TryAddSingleton(sp => new ServerHealthClient(
            Client(sp, HealthHttpClientName), sp.GetRequiredService<DiscoveryOptions>(), sp.GetRequiredService<ClientIdentity>()));
        services.TryAddSingleton(sp => new ServerSelectionService(
            sp.GetRequiredService<IndexerClient>(), sp.GetRequiredService<ServerHealthClient>(),
            sp.GetRequiredService<IPreferences>(), sp.GetRequiredService<ActiveServerContext>(), sp.GetRequiredService<TimeProvider>()));
        services.TryAddSingleton(sp => new HzApiClient(
            Client(sp, ApiHttpClientName), sp.GetRequiredService<ActiveServerContext>(), sp.GetRequiredService<SessionStore>(),
            sp.GetRequiredService<TimeProvider>(), sp.GetRequiredService<ClientIdentity>(), sp.GetRequiredService<HzResilienceOptions>()));
        services.TryAddSingleton(sp => new HzSseClient(
            Client(sp, EventsHttpClientName), sp.GetRequiredService<ActiveServerContext>(), sp.GetRequiredService<SessionStore>(),
            sp.GetRequiredService<HzSseOptions>(), sp.GetRequiredService<TimeProvider>(), identity: sp.GetRequiredService<ClientIdentity>()));
        return services;
    }

    private static HttpClient Client(IServiceProvider services, string name) =>
        services.GetRequiredService<IHttpClientFactory>().CreateClient(name);
}
