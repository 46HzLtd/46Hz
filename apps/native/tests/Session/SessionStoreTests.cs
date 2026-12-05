using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Tests.Session;

public sealed class SessionStoreTests
{
    private static readonly ServerOrigin A = ServerOrigin.Parse("https://a.example.com");
    private static readonly ServerOrigin B = ServerOrigin.Parse("https://b.example.com");

    [Fact]
    public async Task Tokens_are_kept_per_origin_in_the_secure_store()
    {
        var secure = new InMemorySecureStore();
        var store = new SessionStore(secure);
        var changes = new List<ServerOrigin>();
        store.SessionChanged += (_, e) => changes.Add(e.Origin);

        await store.SetTokenAsync(A, "token-a");
        await store.SetTokenAsync(B, "token-b");
        Assert.Equal("token-a", await store.GetTokenAsync(A));
        Assert.Equal("token-b", await store.GetTokenAsync(B));
        Assert.Equal([A, B], changes);

        // Storage keys are opaque (no URL text) and distinct per origin.
        Assert.All(secure.Keys, key => Assert.DoesNotContain("example", key, StringComparison.Ordinal));
        Assert.NotEqual(SessionStore.TokenKey(A), SessionStore.TokenKey(B));
        Assert.Equal(SessionStore.TokenKey(A), SessionStore.TokenKey(ServerOrigin.Parse("HTTPS://A.example.com:443/")));

        Assert.True(await store.ClearTokenAsync(A));
        Assert.Null(await store.GetTokenAsync(A));
        Assert.Equal("token-b", await store.GetTokenAsync(B));
        Assert.False(await store.ClearTokenAsync(A));
        Assert.Equal([A, B, A], changes);

        await Assert.ThrowsAsync<ArgumentException>(() => store.SetTokenAsync(A, "has space"));
        await Assert.ThrowsAsync<ArgumentException>(() => store.SetTokenAsync(A, "line\nbreak"));
        await Assert.ThrowsAsync<ArgumentException>(() => store.SetTokenAsync(A, ""));
    }

    [Fact]
    public async Task Unauthenticated_clears_only_the_token_that_was_used()
    {
        var store = new SessionStore(new InMemorySecureStore());
        var expired = 0;
        store.SessionExpired += (_, e) =>
        {
            Assert.Equal(A, e.Origin);
            expired++;
        };
        await store.SetTokenAsync(A, "old");
        await store.SetTokenAsync(A, "new");

        // A late 401 for the replaced token must not wipe the new session.
        await store.HandleUnauthenticatedAsync(A, "old");
        Assert.Equal("new", await store.GetTokenAsync(A));
        Assert.Equal(0, expired);

        await store.HandleUnauthenticatedAsync(A, "new");
        Assert.Null(await store.GetTokenAsync(A));
        Assert.Equal(1, expired);

        // Without any token the app still learns that it must onboard / recover.
        await store.HandleUnauthenticatedAsync(A, null);
        Assert.Equal(2, expired);
    }

    [Fact]
    public void The_store_holds_no_staff_credential()
    {
        // Staff sign in with their three words in the server's web console, in the system browser: the apps keep no staff token.
        var members = typeof(SessionStore).GetMembers().Select(m => m.Name);
        Assert.DoesNotContain(members, name => name.Contains("Staff", StringComparison.Ordinal));
    }

    [Fact]
    public async Task Migration_codes_are_opt_in_and_per_origin()
    {
        var store = new SessionStore(new InMemorySecureStore());
        Assert.Null(await store.GetMigrationCodeAsync(A));
        await store.SaveMigrationCodeAsync(A, " 46HZ-ABCD-EFGH ");
        Assert.Equal("46HZ-ABCD-EFGH", await store.GetMigrationCodeAsync(A));
        Assert.Null(await store.GetMigrationCodeAsync(B));
        Assert.True(await store.RemoveMigrationCodeAsync(A));
        Assert.NotEqual(SessionStore.MigrationCodeKey(A), SessionStore.TokenKey(A));
    }

    [Theory]
    [InlineData("https://seoul.46hz.kr", "https://seoul.46hz.kr")]
    [InlineData("HTTPS://Seoul.46hz.kr:443/", "https://seoul.46hz.kr")]
    [InlineData("https://seoul.46hz.kr:8443", "https://seoul.46hz.kr:8443")]
    [InlineData("http://127.0.0.1:4000/", "http://127.0.0.1:4000")]
    [InlineData("http://[::1]:4000", "http://[::1]:4000")]
    public void Origins_are_normalized(string input, string expected)
    {
        Assert.True(ServerOrigin.TryParse(input, out var origin, out var error));
        Assert.Equal(ServerUrlError.None, error);
        Assert.Equal(expected, origin.Value);
        Assert.Equal(expected + "/", origin.Uri.ToString());
        Assert.Equal(expected + "/api/v1/health", origin.Combine("/api/v1/health").ToString());
    }

    [Theory]
    [InlineData("", ServerUrlError.Empty)]
    [InlineData("seoul.46hz.kr", ServerUrlError.NotAbsolute)]
    [InlineData("ftp://seoul.46hz.kr", ServerUrlError.UnsupportedScheme)]
    [InlineData("https://u:p@seoul.46hz.kr", ServerUrlError.HasCredentials)]
    [InlineData("https://seoul.46hz.kr/api", ServerUrlError.HasPath)]
    [InlineData("https://seoul.46hz.kr/?x=1", ServerUrlError.HasQueryOrFragment)]
    [InlineData("https://seoul.46hz.kr/#x", ServerUrlError.HasQueryOrFragment)]
    public void Non_origins_are_refused(string input, ServerUrlError expected)
    {
        Assert.False(ServerOrigin.TryParse(input, out _, out var error));
        Assert.Equal(expected, error);
    }

    [Fact]
    public void Transport_policy()
    {
        Assert.True(ServerOrigin.Parse("https://seoul.46hz.kr").IsAllowedTransport);
        Assert.False(ServerOrigin.Parse("http://seoul.46hz.kr").IsAllowedTransport);
        Assert.Equal(BuildFlavor.AllowsLoopbackHttp, ServerOrigin.Parse("http://127.0.0.1:1").IsAllowedTransport);
        Assert.Equal(BuildFlavor.AllowsLoopbackHttp, ServerOrigin.Parse("http://localhost:1").IsAllowedTransport);
        Assert.Equal(BuildFlavor.AllowsLoopbackHttp, ServerOrigin.Parse("http://[::1]:1").IsAllowedTransport);
        // Loopback http never extends to other hosts, whatever the build allows.
        Assert.False(ServerOrigin.Parse("http://10.0.2.2:4646").IsAllowedTransport);
        Assert.False(ServerOrigin.Parse("http://192.168.0.10:4646").IsAllowedTransport);
    }

    [Fact]
    public void Saved_server_round_trips_through_preferences_json()
    {
        var server = new SavedServer
        {
            Id = "kr-seoul-1",
            Origin = ServerOrigin.Parse("https://seoul.46hz.kr"),
            Name = "Seoul 1",
            Names = new Dictionary<string, string> { ["ko_KR"] = "서울 1", ["zh_CN"] = "首尔 1" },
            Region = CrisisRegion.Kr,
            SavedAt = new DateTimeOffset(2026, 11, 3, 0, 0, 0, TimeSpan.Zero),
        };
        var copy = SavedServer.FromJson(server.ToJson())!;
        Assert.Equal(server, copy);
        Assert.Equal("서울 1", copy.NameFor("ko_KR"));
        Assert.Equal("首尔 1", copy.NameFor("zh_CN"));
        Assert.Equal("서울 1", copy.NameFor("en_US"));
        Assert.Equal(CrisisRegion.Kr, copy.Region);
        Assert.Equal(server.SavedAt, copy.SavedAt);
        Assert.False(copy.IsManual);
        Assert.Null(SavedServer.FromJson("{not json"));
        Assert.Null(SavedServer.FromJson("""{"url":"https://x.example.com/path","name":"x"}"""));
        Assert.Null(SavedServer.FromJson(null));
    }

    [Fact]
    public void Active_server_changes_are_announced()
    {
        var active = new ActiveServerContext();
        var events = new List<ActiveServerChangedEventArgs>();
        active.Changed += (_, e) => events.Add(e);
        Assert.Throws<InvalidOperationException>(() => active.RequireOrigin());
        var seoul = new SavedServer { Id = "kr-seoul-1", Origin = A, Name = "A" };
        active.Connect(seoul);
        active.Connect(seoul with { Name = "renamed" });
        active.Disconnect();
        active.Disconnect();
        Assert.Equal(2, events.Count);
        Assert.Equal(A, events[0].Current!.Origin);
        Assert.Null(events[1].Current);
    }
}
