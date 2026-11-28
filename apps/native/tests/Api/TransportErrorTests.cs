using System.Net;
using Hz46.Core.Discovery;
using Hz46.Core.Session;
using Hz46.Tests.Discovery;

namespace Hz46.Tests.Api;

/// <summary>
/// Up to .NET 10, Android's <c>AndroidMessageHandler</c> threw <see cref="WebException"/>, not
/// <see cref="HttpRequestException"/>, for some broken connections ("unexpected end of stream on ..."). Seen on the
/// emulator: the server picker's retry crashed the app when the tunnel to the server accepted the connection and
/// dropped it. Since .NET 11 it wraps them in <see cref="HttpRequestException"/> (the WebException, or the Java
/// exception for DNS failures, inside). Every network path must read both shapes as an unreachable server.
/// </summary>
public sealed class TransportErrorTests
{
    private static readonly ServerOrigin Seoul = ServerOrigin.Parse("https://seoul.46hz.kr");

    private static WebException Broken() => new("unexpected end of stream on com.android.okhttp.Address@1b96478b");

    [Fact]
    public async Task The_health_check_reads_a_broken_connection_as_unreachable()
    {
        var health = new ServerHealthClient(new HttpClient(new FakeHttpHandler(_ => throw Broken())), new DiscoveryOptions());

        var result = await health.CheckAsync(Seoul, "kr-seoul-1");

        Assert.False(result.Succeeded);
        Assert.Equal(HealthFailure.Unreachable, result.Failure);
    }

    /// <summary>What <c>AndroidMessageHandler</c> throws since .NET 11 (dotnet/android#11682): connect failures keep
    /// the WebException inside, DNS failures and connect timeouts the Java exception (an IOException here).</summary>
    internal static Exception[] AndroidNet11Failures() =>
    [
        new HttpRequestException("connection failure", new WebException("failed to connect", WebExceptionStatus.ConnectFailure)),
        new HttpRequestException("unable to resolve host", new IOException("Unable to resolve host \"seoul.46hz.kr\"")),
    ];

    [Fact]
    public async Task The_health_check_reads_androids_wrapped_failures_as_unreachable()
    {
        foreach (var failure in AndroidNet11Failures())
        {
            var health = new ServerHealthClient(new HttpClient(new FakeHttpHandler(_ => throw failure)), new DiscoveryOptions());

            var result = await health.CheckAsync(Seoul, "kr-seoul-1");

            Assert.False(result.Succeeded);
            Assert.Equal(HealthFailure.Unreachable, result.Failure);
        }
    }

    [Fact]
    public async Task The_directory_fails_over_from_a_broken_indexer()
    {
        var fixture = SignatureFixture.Instance;
        var backup = ServerOrigin.Parse("https://backup.example.com");
        var handler = new FakeHttpHandler(request => request.RequestUri!.Host == "indexer.example.com"
            ? throw Broken()
            : Responses.Bytes(HttpStatusCode.OK, fixture.Servers.Body, ("X-Hz-Signature", fixture.Servers.Header)));
        var options = new DiscoveryOptions
        {
            IndexerUrls = [ServerOrigin.Parse("https://indexer.example.com"), backup],
            PinnedKeys = [fixture.Pinned],
        };
        var client = new IndexerClient(new HttpClient(handler), options,
            new ManualTimeProvider(SignatureFixture.DirectoryGeneratedAt.AddMinutes(1)));

        var directory = await client.GetServersAsync("en_US");

        Assert.Equal(backup, directory.Indexer);
        Assert.Equal(2, handler.Requests.Count);
    }
}
