using System.Net;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Session;
using Microsoft.Extensions.DependencyInjection;

namespace Hz46.Tests.Api;

public sealed class NetworkingRegistrationTests
{
    [Fact]
    public void Every_networking_service_resolves_as_a_singleton()
    {
        var services = new ServiceCollection();
        services.AddSingleton<ISecureStore, InMemorySecureStore>();
        services.AddSingleton<IPreferences, InMemoryPreferences>();
        services.AddHzNetworking();
        using var provider = services.BuildServiceProvider(new ServiceProviderOptions { ValidateOnBuild = true, ValidateScopes = true });

        Assert.Same(provider.GetRequiredService<HzApiClient>(), provider.GetRequiredService<HzApiClient>());
        Assert.NotNull(provider.GetRequiredService<HzSseClient>());
        Assert.NotNull(provider.GetRequiredService<ServerSelectionService>());
        Assert.NotNull(provider.GetRequiredService<IndexerClient>());
        Assert.NotNull(provider.GetRequiredService<ServerHealthClient>());
        Assert.Same(provider.GetRequiredService<SessionStore>(), provider.GetRequiredService<SessionStore>());
        var options = provider.GetRequiredService<DiscoveryOptions>();
        Assert.Equal(DiscoveryOptions.FromBuild().IndexerUrls, options.IndexerUrls);
    }

    [Fact]
    public void Explicit_discovery_options_win()
    {
        var custom = new DiscoveryOptions { IndexerUrls = [ServerOrigin.Parse("https://indexer.test.example")] };
        var services = new ServiceCollection();
        services.AddSingleton<ISecureStore, InMemorySecureStore>();
        services.AddSingleton<IPreferences, InMemoryPreferences>();
        services.AddHzNetworking(custom);
        using var provider = services.BuildServiceProvider();
        Assert.Same(custom, provider.GetRequiredService<DiscoveryOptions>());
        Assert.Same(custom, provider.GetRequiredService<IndexerClient>().Options);
    }

    [Fact]
    public void The_apps_identity_reaches_the_api_client()
    {
        var identity = ClientIdentity.ForWinui("1.0.0", "LENOVO", "21AH", new Version(10, 0, 26100));
        var services = new ServiceCollection();
        services.AddSingleton<ISecureStore, InMemorySecureStore>();
        services.AddSingleton<IPreferences, InMemoryPreferences>();
        services.AddHzNetworking(identity: identity);
        using var provider = services.BuildServiceProvider();
        Assert.Same(identity, provider.GetRequiredService<ClientIdentity>());
        Assert.Same(identity, provider.GetRequiredService<HzApiClient>().Identity);
    }

    [Fact]
    public async Task Indexers_and_health_checks_get_the_app_but_never_the_device()
    {
        var identity = ClientIdentity.ForWinui("1.0.0", "LENOVO", "21AH", new Version(10, 0, 26100));
        var handler = new FakeHttpHandler(_ => new HttpResponseMessage(HttpStatusCode.ServiceUnavailable));
        var options = new DiscoveryOptions
        {
            IndexerUrls = [ServerOrigin.Parse("https://indexer.test.example")],
            PinnedKeys = [Discovery.SignatureFixture.Instance.Pinned],
        };
        var indexer = new IndexerClient(new HttpClient(handler), options, identity: identity);
        var health = new ServerHealthClient(new HttpClient(handler), options, identity);

        await Assert.ThrowsAnyAsync<Exception>(() => indexer.GetServersAsync("ko_KR"));
        await health.CheckAsync(ServerOrigin.Parse("https://server.test.example"), null);

        Assert.Equal(2, handler.Requests.Count);
        Assert.All(handler.Requests, r =>
        {
            Assert.Equal("winui", r.Header("X-Hz-Client"));
            Assert.StartsWith("46Hz-WinUI/1.0.0", r.Header("User-Agent"));
            Assert.DoesNotContain("LENOVO", r.Header("User-Agent"));
            Assert.Null(r.Header("X-Hz-Device-Model"));
            Assert.Null(r.Header("X-Hz-Device-OS"));
        });
    }

    [Fact]
    public async Task Event_stream_ends_quietly_without_an_active_server()
    {
        var handler = new FakeHttpHandler(_ => new HttpResponseMessage(HttpStatusCode.OK));
        var client = new HzSseClient(new HttpClient(handler), new ActiveServerContext(), new SessionStore(new InMemorySecureStore()));
        var events = new List<HzEvent>();
        await foreach (var hzEvent in client.ReadEventsAsync())
        {
            events.Add(hzEvent);
        }
        Assert.Empty(events);
        Assert.Empty(handler.Requests);
    }
}
