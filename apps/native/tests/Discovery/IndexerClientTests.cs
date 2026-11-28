using System.Net;
using System.Text;
using System.Text.Json;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;
using Hz46.Tests.Api;

namespace Hz46.Tests.Discovery;

public sealed class IndexerClientTests
{
    private static SignatureFixture F => SignatureFixture.Instance;

    private static readonly ServerOrigin Indexer = ServerOrigin.Parse("https://indexer.example.com");

    private static DiscoveryOptions Pinned(params ServerOrigin[] indexers) => new()
    {
        IndexerUrls = indexers.Length == 0 ? [Indexer] : indexers,
        PinnedKeys = [F.Pinned],
    };

    private static (IndexerClient Client, FakeHttpHandler Handler) Create(
        Func<HttpRequestMessage, HttpResponseMessage> respond,
        DiscoveryOptions? options = null,
        DateTimeOffset? now = null)
    {
        var handler = new FakeHttpHandler(respond);
        var clock = new ManualTimeProvider(now ?? SignatureFixture.DirectoryGeneratedAt.AddMinutes(1));
        return (new IndexerClient(new HttpClient(handler), options ?? Pinned(), clock), handler);
    }

    private static HttpResponseMessage Signed(SignatureFixture.SignedResponse response, string? header = null, byte[]? body = null) =>
        Responses.Bytes((HttpStatusCode)response.Status, body ?? response.Body, ("X-Hz-Signature", header ?? response.Header));

    [Fact]
    public async Task Verified_directory_is_parsed_in_delivered_order()
    {
        var (client, handler) = Create(_ => Signed(F.Servers));
        var directory = await client.GetServersAsync("en_US");

        var request = Assert.Single(handler.Requests);
        Assert.Equal(HttpMethod.Get, request.Method);
        Assert.Equal("https://indexer.example.com/api/v1/servers?locale=en_US", request.Uri.ToString());
        Assert.Equal(F.KeyId, directory.KeyId);
        Assert.Equal("46hz-indexer", directory.IndexerName);
        Assert.Equal("en_US", directory.Locale);
        Assert.Equal(30, directory.TtlSeconds);
        Assert.Equal(SignatureFixture.DirectoryGeneratedAt, directory.GeneratedAt);
        Assert.Equal(["kr-seoul-1", "cn-shanghai-1", "kr-daegu-1"], directory.Servers.Select(s => s.Id));

        var seoul = directory.Servers[0];
        Assert.Equal("Seoul 1", seoul.Name);
        Assert.Equal("서울 1", seoul.Names["ko_KR"]);
        Assert.Equal("Primary server.", seoul.Description);
        Assert.Equal("https://seoul.46hz.kr", seoul.Origin.Value);
        Assert.Equal(CrisisRegion.Kr, seoul.Region);
        Assert.Equal(ServerStatus.Online, seoul.Status);
        Assert.Equal(42, seoul.LatencyMs);
        Assert.Equal(["official"], seoul.Tags);
        Assert.True(seoul.IsSelectable);

        var shanghai = directory.Servers[1];
        Assert.Equal(CrisisRegion.Cn, shanghai.Region);
        Assert.Equal(ServerStatus.Degraded, shanghai.Status);
        Assert.True(shanghai.IsSelectable);

        var daegu = directory.Servers[2];
        Assert.Equal(ServerStatus.Offline, daegu.Status);
        Assert.Null(daegu.LatencyMs);
        Assert.False(daegu.IsSelectable);
        Assert.Equal("https://daegu.example.com:8443", daegu.Origin.Value);
    }

    [Fact]
    public async Task Unsigned_tampered_or_wrongly_signed_directories_are_untrusted()
    {
        await AssertUntrusted(_ => Responses.Bytes(HttpStatusCode.OK, F.Servers.Body), IndexerSignatureError.Missing);

        var tampered = Encoding.UTF8.GetBytes(Encoding.UTF8.GetString(F.Servers.Body).Replace("https://seoul.46hz.kr", "https://evil.example.com", StringComparison.Ordinal));
        await AssertUntrusted(_ => Signed(F.Servers, body: tampered), IndexerSignatureError.Mismatch);

        await AssertUntrusted(_ => Signed(F.Servers, header: F.Server.Header), IndexerSignatureError.Mismatch);
        await AssertUntrusted(_ => Signed(F.Servers, header: "keyid=x; alg=ed25519"), IndexerSignatureError.Malformed);

        var (impostor, _) = Create(_ => Signed(F.Servers), new DiscoveryOptions { IndexerUrls = [Indexer], PinnedKeys = [F.Impostor] });
        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => impostor.GetServersAsync("en_US"));
        Assert.Equal(DiscoveryFailure.Untrusted, ex.Failure);
        Assert.Equal(IndexerSignatureError.Mismatch, ex.SignatureError);

        // Two signature headers are ambiguous.
        await AssertUntrusted(_ =>
        {
            var response = Signed(F.Servers);
            response.Headers.TryAddWithoutValidation("X-Hz-Signature", F.Servers.Header);
            return response;
        }, IndexerSignatureError.Missing);

        static async Task AssertUntrusted(Func<HttpRequestMessage, HttpResponseMessage> respond, IndexerSignatureError error)
        {
            var (client, _) = Create(respond);
            var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("en_US"));
            Assert.Equal(DiscoveryFailure.Untrusted, ex.Failure);
            Assert.Equal(error, ex.SignatureError);
            Assert.False(ex.Authoritative);
        }
    }

    [Fact]
    public async Task Stale_and_future_directories_are_rejected()
    {
        var generated = SignatureFixture.DirectoryGeneratedAt;
        foreach (var (now, ok) in new[]
                 {
                     (generated.AddMinutes(10), true),
                     (generated.AddMinutes(10).AddSeconds(1), false),
                     (generated.AddMinutes(-2), true),
                     (generated.AddMinutes(-2).AddSeconds(-1), false),
                 })
        {
            var (client, _) = Create(_ => Signed(F.Servers), now: now);
            if (ok)
            {
                Assert.Equal(3, (await client.GetServersAsync("en_US")).Servers.Count);
            }
            else
            {
                var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("en_US"));
                Assert.Equal(DiscoveryFailure.Stale, ex.Failure);
            }
        }
    }

    [Fact]
    public async Task Single_server_lookup_checks_the_id()
    {
        var (client, handler) = Create(_ => Signed(F.Server));
        var entry = await client.GetServerAsync("kr-seoul-1", "ko_KR");
        Assert.Equal("서울 1", entry.Name);
        Assert.Equal("https://indexer.example.com/api/v1/servers/kr-seoul-1?locale=ko_KR", handler.Requests[0].Uri.ToString());

        // A validly signed answer for another server is a mismatch (substituted response).
        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServerAsync("kr-busan-1", "ko_KR"));
        Assert.Equal(DiscoveryFailure.Mismatch, ex.Failure);
        await Assert.ThrowsAsync<ArgumentException>(() => client.GetServerAsync("../servers", "ko_KR"));
    }

    [Fact]
    public async Task Signed_errors_are_authoritative_only_for_their_path_and_time()
    {
        var notFoundAt = SignatureFixture.GeneratedAtOf(F.NotFound.Body);
        var (client, _) = Create(_ => Signed(F.NotFound), now: notFoundAt.AddSeconds(5));
        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServerAsync("kr-jeju-1", "ko_KR"));
        Assert.Equal(DiscoveryFailure.NotFound, ex.Failure);
        Assert.True(ex.Authoritative);
        Assert.Equal(404, ex.HttpStatus);

        // Replayed for another id: bound to another path.
        ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServerAsync("kr-seoul-1", "ko_KR"));
        Assert.Equal(DiscoveryFailure.Mismatch, ex.Failure);
        Assert.False(ex.Authoritative);

        // Replayed later: stale.
        (client, _) = Create(_ => Signed(F.NotFound), now: notFoundAt.AddMinutes(11));
        ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServerAsync("kr-jeju-1", "ko_KR"));
        Assert.Equal(DiscoveryFailure.Stale, ex.Failure);
        Assert.False(ex.Authoritative);

        // Unsigned errors are never authoritative.
        (client, _) = Create(_ => Responses.Bytes(HttpStatusCode.NotFound, F.NotFound.Body), now: notFoundAt);
        ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServerAsync("kr-jeju-1", "ko_KR"));
        Assert.Equal(DiscoveryFailure.NotFound, ex.Failure);
        Assert.False(ex.Authoritative);
    }

    [Fact]
    public async Task Rate_limits_and_not_ready_carry_retry_after()
    {
        var (client, _) = Create(_ => Responses.Json((HttpStatusCode)429, """{"error":{"code":"RATE_LIMITED"}}""", ("Retry-After", "7")));
        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("ko_KR"));
        Assert.Equal(DiscoveryFailure.RateLimited, ex.Failure);
        Assert.Equal(TimeSpan.FromSeconds(7), ex.RetryAfter);
        Assert.False(ex.Authoritative);

        (client, _) = Create(_ => Responses.Json(HttpStatusCode.ServiceUnavailable, """{"error":{"code":"NOT_READY"}}""", ("Retry-After", "1")));
        ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("ko_KR"));
        Assert.Equal(DiscoveryFailure.NotReady, ex.Failure);
        Assert.Equal(TimeSpan.FromSeconds(1), ex.RetryAfter);
    }

    [Fact]
    public async Task Unreachable_indexer_fails_over_to_the_next_one()
    {
        var backup = ServerOrigin.Parse("https://backup.example.com");
        var (client, handler) = Create(request => request.RequestUri!.Host == "indexer.example.com"
            ? throw new HttpRequestException("connection refused")
            : Signed(F.Servers), Pinned(Indexer, backup));
        var directory = await client.GetServersAsync("en_US");
        Assert.Equal(backup, directory.Indexer);
        Assert.Equal(2, handler.Requests.Count);

        (client, _) = Create(_ => throw new HttpRequestException("down"));
        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("en_US"));
        Assert.Equal(DiscoveryFailure.Unreachable, ex.Failure);
    }

    [Fact]
    public async Task Without_a_pinned_key_only_debug_builds_may_accept_unsigned_directories()
    {
        var (client, handler) = Create(_ => Responses.Bytes(HttpStatusCode.OK, F.Servers.Body), new DiscoveryOptions { IndexerUrls = [Indexer] });
        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("en_US"));
        Assert.Equal(DiscoveryFailure.NotConfigured, ex.Failure);
        Assert.Empty(handler.Requests);

        (client, _) = Create(_ => Responses.Bytes(HttpStatusCode.OK, F.Servers.Body),
            new DiscoveryOptions { IndexerUrls = [Indexer], AllowUnsignedDirectory = true });
        if (BuildFlavor.IsDebug)
        {
            var directory = await client.GetServersAsync("en_US");
            Assert.Null(directory.KeyId);
            Assert.Equal(3, directory.Servers.Count);
        }
        else
        {
            ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("en_US"));
            Assert.Equal(DiscoveryFailure.NotConfigured, ex.Failure);
        }
    }

    [Fact]
    public async Task A_directory_with_a_property_sent_twice_is_refused()
    {
        // Only one copy of each field may count (serde in hz-indexer refuses duplicates too): the discovery JSON
        // contract refuses a second copy in every build...
        var json = $$"""
            {"indexer":{"name":"i","version":"1"},"generatedAt":"{{SignatureFixture.DirectoryGeneratedAt:O}}","ttlSeconds":30,"ttlSeconds":86400,"locale":"ko_KR","servers":[]}
            """;
        Assert.Throws<JsonException>(() => JsonSerializer.Deserialize(json, DiscoveryJsonContext.Default.IndexerServersWire));
        Assert.NotNull(JsonSerializer.Deserialize(json.Replace("\"ttlSeconds\":86400,", "", StringComparison.Ordinal),
            DiscoveryJsonContext.Default.IndexerServersWire));

        // ...and the client reports it as an invalid answer. Unsigned directories are read only by debug builds
        // (Release refuses them before parsing, see the test above).
        if (!BuildFlavor.IsDebug)
        {
            return;
        }
        var (client, _) = Create(_ => Responses.Json(HttpStatusCode.OK, json),
            new DiscoveryOptions { IndexerUrls = [Indexer], AllowUnsignedDirectory = true });

        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("ko_KR"));

        Assert.Equal(DiscoveryFailure.InvalidResponse, ex.Failure);
    }

    [Fact]
    public async Task Malformed_entries_are_dropped_and_oversized_bodies_refused()
    {
        var json = $$"""
            {"indexer":{"name":"i","version":"1"},"generatedAt":"{{SignatureFixture.DirectoryGeneratedAt:O}}","ttlSeconds":30,"locale":"ko_KR","servers":[
              {"id":"ok-1","name":"A","names":{"ko_KR":"A"},"url":"https://a.example.com","region":"KR","tags":[],"status":"ONLINE","latencyMs":1},
              {"id":"Bad Id","name":"B","url":"https://b.example.com","region":"KR","status":"ONLINE"},
              {"id":"jp-1","name":"C","url":"https://c.example.com","region":"JP","status":"ONLINE"},
              {"id":"path-1","name":"D","url":"https://d.example.com/x","region":"KR","status":"ONLINE"},
              {"id":"new-1","name":"E","url":"https://e.example.com","region":"CN","status":"MAINTENANCE"},
              {"id":"ok-1","name":"dup","url":"https://f.example.com","region":"KR","status":"ONLINE"}
            ]}
            """;
        var (client, _) = Create(_ => Responses.Json(HttpStatusCode.OK, json),
            new DiscoveryOptions { IndexerUrls = [Indexer], AllowUnsignedDirectory = true });
        if (BuildFlavor.IsDebug)
        {
            var directory = await client.GetServersAsync("ko_KR");
            Assert.Equal(["ok-1"], directory.Servers.Select(s => s.Id));
        }

        (client, _) = Create(_ => Signed(F.Servers), new DiscoveryOptions { IndexerUrls = [Indexer], PinnedKeys = [F.Pinned], MaxResponseBytes = 100 });
        var ex = await Assert.ThrowsAsync<DiscoveryException>(() => client.GetServersAsync("en_US"));
        Assert.Equal(DiscoveryFailure.InvalidResponse, ex.Failure);
    }
}
