using System.Net;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;
using Hz46.Tests.Api;

namespace Hz46.Tests.Discovery;

public sealed class ServerSelectionServiceTests
{
    private static SignatureFixture F => SignatureFixture.Instance;

    private static readonly ServerOrigin Seoul = ServerOrigin.Parse("https://seoul.46hz.kr");

    /// <summary>Health answers per host: (status, serverId, service) or null = connection refused.</summary>
    private sealed class World
    {
        public Dictionary<string, (string Status, string? ServerId, string Service)?> Health { get; } = new(StringComparer.Ordinal);

        public Func<HttpRequestMessage, HttpResponseMessage> Indexer { get; set; } =
            _ => Responses.Bytes(HttpStatusCode.OK, F.Servers.Body, ("X-Hz-Signature", F.Servers.Header));

        public FakeHttpHandler IndexerHandler { get; }

        public FakeHttpHandler HealthHandler { get; }

        public InMemoryPreferences Preferences { get; } = new();

        public ActiveServerContext Active { get; } = new();

        public ServerSelectionService Service { get; }

        public World()
        {
            IndexerHandler = new FakeHttpHandler(request => Indexer(request));
            HealthHandler = new FakeHttpHandler(request =>
            {
                Assert.Equal("/api/v1/health", request.RequestUri!.AbsolutePath);
                var authority = request.RequestUri.GetComponents(UriComponents.SchemeAndServer, UriFormat.UriEscaped);
                if (!Health.TryGetValue(authority, out var answer) || answer is null)
                {
                    throw new HttpRequestException("connection refused");
                }
                var (status, serverId, service) = answer.Value;
                var id = serverId is null ? "null" : $"\"{serverId}\"";
                return Responses.Json(HttpStatusCode.OK,
                    $$"""{"status":"{{status}}","service":"{{service}}","serverId":{{id}},"version":"1.0.0","dbEngine":"embedded","schemaVersion":2,"uptimeSeconds":5}""");
            });
            var options = new DiscoveryOptions
            {
                IndexerUrls = [ServerOrigin.Parse("https://indexer.example.com")],
                PinnedKeys = [F.Pinned],
            };
            var clock = new ManualTimeProvider(SignatureFixture.DirectoryGeneratedAt.AddMinutes(1));
            Service = new ServerSelectionService(
                new IndexerClient(new HttpClient(IndexerHandler), options, clock),
                new ServerHealthClient(new HttpClient(HealthHandler), options),
                Preferences,
                Active,
                clock);
        }

        public void Save(SavedServer server) =>
            Preferences.Set(ServerSelectionService.SavedServerPreferenceKey, server.ToJson());
    }

    private static SavedServer SavedSeoul(string url = "https://seoul.46hz.kr", bool manual = false, string? id = "kr-seoul-1") => new()
    {
        Id = id,
        Origin = ServerOrigin.Parse(url),
        Name = "서울 1",
        Names = new Dictionary<string, string> { ["ko_KR"] = "서울 1", ["en_US"] = "Seoul 1" },
        Region = CrisisRegion.Kr,
        IsManual = manual,
    };

    [Fact]
    public async Task Healthy_saved_server_connects_without_contacting_the_indexer()
    {
        var world = new World();
        world.Save(SavedSeoul());
        world.Health["https://seoul.46hz.kr"] = ("ok", "kr-seoul-1", "46hz-server");

        var result = await world.Service.StartAsync("ko_KR");

        Assert.True(result.IsConnected);
        Assert.Equal(Seoul, result.Connected!.Origin);
        Assert.Equal(Seoul, world.Active.Origin);
        Assert.Empty(world.IndexerHandler.Requests);
        Assert.Equal("Seoul 1", result.Connected.NameFor("en_US"));
        var health = Assert.Single(world.HealthHandler.Requests);
        Assert.Equal("maui", health.Header("X-Hz-Client"));
    }

    [Fact]
    public async Task Saved_server_health_rules()
    {
        // A degraded server (database down) is still the right server: connect.
        await Expect(("degraded", "kr-seoul-1", "46hz-server"), manual: false, connected: true);
        // serverId null is tolerated (README client flow).
        await Expect(("ok", null, "46hz-server"), manual: false, connected: true);
        // Another server answering at the saved URL.
        await Expect(("ok", "kr-busan-1", "46hz-server"), manual: false, connected: false, HealthFailure.ServerIdMismatch);
        // Manual entries accept any serverId.
        await Expect(("ok", "anything-else", "46hz-server"), manual: true, connected: true);
        // Not a 46Hz server.
        await Expect(("ok", "kr-seoul-1", "46hz-indexer"), manual: false, connected: false, HealthFailure.WrongService);
        await Expect(null, manual: false, connected: false, HealthFailure.Unreachable);

        static async Task Expect((string, string?, string)? health, bool manual, bool connected, HealthFailure? failure = null)
        {
            var world = new World();
            world.Save(SavedSeoul(manual: manual));
            world.Health["https://seoul.46hz.kr"] = health;
            var result = await world.Service.StartAsync("ko_KR");
            Assert.Equal(connected, result.IsConnected);
            if (!connected)
            {
                Assert.Equal(failure, result.Picker!.SavedServerFailure);
                Assert.NotNull(result.Picker.SavedServer);
                Assert.NotNull(result.Picker.Directory);
                Assert.Null(world.Active.Current);
            }
        }
    }

    [Fact]
    public async Task Without_a_saved_server_the_picker_gets_the_directory()
    {
        var world = new World();
        var result = await world.Service.StartAsync("en_US");
        Assert.False(result.IsConnected);
        Assert.Null(result.Picker!.SavedServer);
        Assert.Equal(3, result.Picker.Directory!.Servers.Count);
        Assert.Null(result.Picker.DirectoryFailure);
        Assert.Empty(world.HealthHandler.Requests);
        Assert.Equal("https://indexer.example.com/api/v1/servers?locale=en_US", Assert.Single(world.IndexerHandler.Requests).Uri.ToString());
    }

    [Fact]
    public async Task Directory_failure_is_reported_and_the_saved_server_is_kept()
    {
        var world = new World { Indexer = _ => throw new HttpRequestException("offline") };
        world.Save(SavedSeoul());
        var result = await world.Service.StartAsync("ko_KR");
        Assert.Equal(DiscoveryFailure.Unreachable, result.Picker!.DirectoryFailure!.Failure);
        Assert.Equal(HealthFailure.Unreachable, result.Picker.SavedServerFailure);
        Assert.NotNull(world.Service.SavedServer);

        // A single 404 never drops the saved server either.
        world.Indexer = _ => Responses.Error(HttpStatusCode.NotFound, "NOT_FOUND");
        result = await world.Service.StartAsync("ko_KR");
        Assert.NotNull(result.Picker!.DirectoryFailure);
        Assert.NotNull(world.Service.SavedServer);
    }

    [Fact]
    public async Task Saved_server_missing_from_a_fresh_verified_directory_is_forgotten_after_its_health_failed()
    {
        var world = new World();
        world.Save(SavedSeoul(url: "https://gone.example.com", id: "kr-gone-1"));
        var result = await world.Service.StartAsync("ko_KR");
        Assert.Null(result.Picker!.SavedServer);
        Assert.Null(world.Service.SavedServer);
    }

    [Fact]
    public async Task Saved_id_listed_under_a_new_url_moves_and_connects()
    {
        var world = new World();
        world.Save(SavedSeoul(url: "https://old-seoul.example.com"));
        world.Health["https://seoul.46hz.kr"] = ("ok", "kr-seoul-1", "46hz-server");

        var result = await world.Service.StartAsync("ko_KR");

        Assert.True(result.IsConnected);
        Assert.Equal(Seoul, world.Service.SavedServer!.Origin);
        Assert.Equal(Seoul, world.Active.Origin);
    }

    [Fact]
    public async Task Picking_a_server_checks_health_then_saves_and_connects()
    {
        var world = new World();
        var directory = (await world.Service.StartAsync("en_US")).Picker!.Directory!;
        world.Health["https://seoul.46hz.kr"] = ("ok", "kr-seoul-1", "46hz-server");

        var offline = await world.Service.SelectAsync(directory.Find("kr-daegu-1")!);
        Assert.Equal(ServerConnectFailure.Offline, offline.Failure);
        Assert.Empty(world.HealthHandler.Requests);

        var unreachable = await world.Service.SelectAsync(directory.Find("cn-shanghai-1")!);
        Assert.Equal(ServerConnectFailure.HealthCheckFailed, unreachable.Failure);
        Assert.Null(world.Service.SavedServer);

        var picked = await world.Service.SelectAsync(directory.Find("kr-seoul-1")!);
        Assert.True(picked.Succeeded);
        var saved = world.Service.SavedServer!;
        Assert.Equal("kr-seoul-1", saved.Id);
        Assert.Equal(Seoul, saved.Origin);
        Assert.Equal(CrisisRegion.Kr, saved.Region);
        Assert.Equal("Seoul 1", saved.Name);
        Assert.Equal("서울 1", saved.NameFor("ko_KR"));
        Assert.False(saved.IsManual);
        Assert.Equal(Seoul, world.Active.Origin);

        // Next launch: straight to the saved server.
        var relaunch = await world.Service.StartAsync("en_US");
        Assert.True(relaunch.IsConnected);
        Assert.Single(world.IndexerHandler.Requests);

        world.Service.Forget();
        Assert.Null(world.Service.SavedServer);
        Assert.Null(world.Active.Current);
    }

    [Fact]
    public async Task Manual_servers_are_https_origins_health_checked_and_saved_as_manual()
    {
        var world = new World();
        world.Health["https://my.example.org"] = ("ok", null, "46hz-server");
        world.Health["https://other.example.org"] = ("ok", "x", "something-else");

        Assert.Equal(ServerUrlError.InsecureTransport, (await world.Service.AddManualServerAsync("http://my.example.org")).UrlError);
        Assert.Equal(ServerUrlError.HasPath, (await world.Service.AddManualServerAsync("https://my.example.org/api")).UrlError);
        Assert.Equal(ServerUrlError.HasQueryOrFragment, (await world.Service.AddManualServerAsync("https://my.example.org/?a=1")).UrlError);
        Assert.Equal(ServerUrlError.HasCredentials, (await world.Service.AddManualServerAsync("https://user:pw@my.example.org")).UrlError);
        Assert.Equal(ServerUrlError.UnsupportedScheme, (await world.Service.AddManualServerAsync("ftp://my.example.org")).UrlError);
        Assert.Equal(ServerUrlError.Empty, (await world.Service.AddManualServerAsync("  ")).UrlError);
        Assert.Empty(world.HealthHandler.Requests);

        var wrong = await world.Service.AddManualServerAsync("other.example.org");
        Assert.Equal(HealthFailure.WrongService, wrong.HealthFailure);

        var added = await world.Service.AddManualServerAsync("  MY.example.org/ ");
        Assert.True(added.Succeeded);
        var saved = world.Service.SavedServer!;
        Assert.True(saved.IsManual);
        Assert.Null(saved.Id);
        Assert.Null(saved.Region);
        Assert.Equal("https://my.example.org", saved.Origin.Value);
        Assert.Equal(saved.Origin, world.Active.Origin);
    }

    [Fact]
    public void Loopback_http_needs_a_build_that_allows_it()
    {
        Assert.Equal(BuildFlavor.AllowsLoopbackHttp, ServerSelectionService.TryNormalizeManualUrl("http://127.0.0.1:8080", out _, out _));
        Assert.Equal(BuildFlavor.AllowsLoopbackHttp, ServerSelectionService.TryNormalizeManualUrl("http://localhost:8080", out _, out _));
        Assert.Equal(BuildFlavor.AllowsLoopbackHttp, ServerSelectionService.TryNormalizeManualUrl("http://[::1]:8080", out _, out var loopbackError));
        Assert.Equal(BuildFlavor.AllowsLoopbackHttp ? ServerUrlError.None : ServerUrlError.InsecureTransport, loopbackError);
        Assert.False(ServerSelectionService.TryNormalizeManualUrl("http://192.168.0.10", out _, out var error));
        Assert.Equal(ServerUrlError.InsecureTransport, error);
    }
}
