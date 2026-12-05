using System.Collections.Concurrent;
using System.Net.Http.Headers;
using System.Text.Json;
using System.Text.Json.Serialization;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Tests.E2E;

/// <summary>JSON metadata for the staff calls of the live runs (the app's own context has none: it calls no staff route).</summary>
[JsonSourceGenerationOptions(JsonSerializerDefaults.Web)]
[JsonSerializable(typeof(AdminLoginRequest))]
[JsonSerializable(typeof(ModerateRequest))]
internal sealed partial class E2EStaffJsonContext : JsonSerializerContext;

/// <summary>
/// The staff side of the live runs. The apps hold no staff sign-in (staff sign in with their three words in the server's
/// web console, which Settings opens in the system browser), so the runs approve letters and replies through the staff
/// API directly: the development moderator signs in with its public words (<c>HZ46_E2E_MODERATOR_PASSPHRASE</c>, by
/// default <c>local dev moderator</c>), and the returned staff token signs the calls. One sign-in per server and test
/// process, shared by every live test. Nothing here logs the words or the token.
/// </summary>
internal sealed class E2EStaff
{
    private const string StaffTokenHeaderName = "X-Hz-Staff-Token";

    private static readonly ConcurrentDictionary<string, Lazy<Task<string>>> Tokens = new(StringComparer.Ordinal);
    private static readonly HttpClient Http = new(new HttpClientHandler { AllowAutoRedirect = false }) { Timeout = TimeSpan.FromSeconds(30) };
    private static readonly ClientIdentity Identity = ClientIdentity.Unknown();

    private readonly ServerOrigin _origin;
    private readonly string _token;

    private E2EStaff(ServerOrigin origin, string token)
    {
        _origin = origin;
        _token = token;
    }

    /// <summary>The development moderator, signed in on <paramref name="origin"/> (once per test process).</summary>
    public static async Task<E2EStaff> SignInAsync(ServerOrigin origin, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        var token = await Tokens.GetOrAdd(origin.Value, _ => new Lazy<Task<string>>(() => LoginAsync(origin))).Value.WaitAsync(ct);
        return new E2EStaff(origin, token);
    }

    /// <summary>The ids of the letters waiting for a decision (<c>GET /admin/letters?status=PENDING</c>).</summary>
    public async Task<IReadOnlyList<string>> PendingLetterIdsAsync(CancellationToken ct = default)
    {
        using var request = Request(HttpMethod.Get, "/api/v1/admin/letters?status=PENDING&sort=asc&pageSize=50");
        using var document = await SendAsync(request, ct);
        return [.. document.RootElement.GetProperty("items").EnumerateArray().Select(item => item.GetProperty("id").GetString()!)];
    }

    /// <summary>Approves a held letter at NORMAL risk, so the reply pool offers it.</summary>
    public Task ApproveLetterAsync(string letterId, CancellationToken ct = default) =>
        ModerateAsync(new ModerateRequest { TargetType = "LETTER", TargetId = letterId, Status = "APPROVED", RiskLevel = RiskLevel.Normal }, ct);

    /// <summary>Approves a submitted reply, so it is delivered.</summary>
    public Task ApproveReplyAsync(string replyId, CancellationToken ct = default) =>
        ModerateAsync(new ModerateRequest { TargetType = "REPLY", TargetId = replyId, Status = "APPROVED" }, ct);

    private async Task ModerateAsync(ModerateRequest body, CancellationToken ct)
    {
        using var request = Request(HttpMethod.Post, "/api/v1/admin/moderate", Json(body, E2EStaffJsonContext.Default.ModerateRequest));
        (await SendAsync(request, ct)).Dispose();
    }

    private HttpRequestMessage Request(HttpMethod method, string path, HttpContent? content = null)
    {
        var request = Request(_origin, method, path, content);
        request.Headers.TryAddWithoutValidation(StaffTokenHeaderName, _token);
        return request;
    }

    /// <summary>
    /// <c>POST /admin/login</c> with the three words: returns the staff token a native client gets back
    /// (<c>X-Hz-Client: maui</c>).
    /// </summary>
    private static async Task<string> LoginAsync(ServerOrigin origin)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(60));
        var words = Environment.GetEnvironmentVariable("HZ46_E2E_MODERATOR_PASSPHRASE") ?? "local dev moderator";
        using var request = Request(origin, HttpMethod.Post, "/api/v1/admin/login",
            Json(new AdminLoginRequest { Passphrase = words }, E2EStaffJsonContext.Default.AdminLoginRequest));
        using var document = await SendAsync(request, timeout.Token);
        var token = document.RootElement.TryGetProperty("staffToken", out var value) ? value.GetString() : null;
        return SessionStore.IsWellFormedToken(token) ? token! : throw new InvalidOperationException("login: no staff token for a native client");
    }

    private static HttpRequestMessage Request(ServerOrigin origin, HttpMethod method, string path, HttpContent? content = null)
    {
        var request = new HttpRequestMessage(method, origin.Combine(path)) { Content = content };
        request.Headers.Accept.Add(new MediaTypeWithQualityHeaderValue("application/json"));
        Identity.Apply(request);
        return request;
    }

    private static ByteArrayContent Json<T>(T body, System.Text.Json.Serialization.Metadata.JsonTypeInfo<T> info)
    {
        var content = new ByteArrayContent(JsonSerializer.SerializeToUtf8Bytes(body, info));
        content.Headers.ContentType = new MediaTypeHeaderValue("application/json") { CharSet = "utf-8" };
        return content;
    }

    /// <summary>The 2xx JSON answer; any other status throws with the method, path and the server's error body (which
    /// never holds the words or a token).</summary>
    private static async Task<JsonDocument> SendAsync(HttpRequestMessage request, CancellationToken ct)
    {
        using var response = await Http.SendAsync(request, ct);
        var body = await response.Content.ReadAsStringAsync(ct);
        if (!response.IsSuccessStatusCode)
        {
            throw new InvalidOperationException(
                $"{request.Method} {request.RequestUri!.AbsolutePath}: HTTP {(int)response.StatusCode} {body}");
        }
        return JsonDocument.Parse(body.Length == 0 ? "{}" : body);
    }
}
