using System.Buffers;
using System.Collections.Concurrent;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Tests.E2E;

/// <summary>JSON metadata for the staff calls of the live runs (the app's own context has none: it calls no staff route).</summary>
[JsonSourceGenerationOptions(JsonSerializerDefaults.Web)]
[JsonSerializable(typeof(EnrollOptionsRequest))]
[JsonSerializable(typeof(EnrollRequest))]
[JsonSerializable(typeof(PasskeyCreationOptions))]
[JsonSerializable(typeof(ModerateRequest))]
internal sealed partial class E2EStaffJsonContext : JsonSerializerContext;

/// <summary>
/// The staff side of the live runs. The apps hold no staff sign-in (staff sign in with a passkey in the server's web
/// console, which Settings opens in the system browser), so the runs approve letters and replies through the staff API
/// directly: a software passkey (<see cref="SoftPasskey"/>) is enrolled for the development moderator with its public
/// enrollment words (<c>HZ46_E2E_MODERATOR_PASSPHRASE</c>, by default <c>local dev moderator</c>; a development server
/// never uses them up), and the enrollment's staff token signs the calls. One enrollment per server and test process,
/// shared by every live test (two <c>admin_login</c> requests: the options and the enrollment). Nothing here logs the
/// words or the token.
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

    /// <summary>The development moderator, signed in on <paramref name="origin"/> (enrolled once per test process).</summary>
    public static async Task<E2EStaff> SignInAsync(ServerOrigin origin, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        var token = await Tokens.GetOrAdd(origin.Value, _ => new Lazy<Task<string>>(() => EnrollAsync(origin))).Value.WaitAsync(ct);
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
    /// <c>POST /admin/enroll/options</c> with the words, a software passkey for the creation options, then
    /// <c>POST /admin/enroll</c>: the staff token a native client gets back (<c>X-Hz-Client: maui</c>).
    /// </summary>
    private static async Task<string> EnrollAsync(ServerOrigin origin)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(60));
        var words = Environment.GetEnvironmentVariable("HZ46_E2E_MODERATOR_PASSPHRASE") ?? "local dev moderator";
        PasskeyCreationOptions options;
        using (var request = Request(origin, HttpMethod.Post, "/api/v1/admin/enroll/options",
                   Json(new EnrollOptionsRequest { Passphrase = words }, E2EStaffJsonContext.Default.EnrollOptionsRequest)))
        using (var document = await SendAsync(request, timeout.Token))
        {
            options = document.Deserialize(E2EStaffJsonContext.Default.PasskeyCreationOptions)
                ?? throw new InvalidOperationException("enroll/options: no creation options");
        }
        var rpId = options.Rp?.Id ?? throw new InvalidOperationException("enroll/options: no relying party id");
        // The page origin the browser would report: a development server accepts any localhost origin; a server with
        // its own relying party lists its origins in HZ_WEBAUTHN_ORIGINS, which HZ46_E2E_STAFF_ORIGIN then names.
        var pageOrigin = Environment.GetEnvironmentVariable("HZ46_E2E_STAFF_ORIGIN") ?? "http://" + rpId;
        var credential = SoftPasskey.Register(options, pageOrigin);
        using (var request = Request(origin, HttpMethod.Post, "/api/v1/admin/enroll",
                   Json(new EnrollRequest { Passphrase = words, Credential = credential, Nickname = "E2E" }, E2EStaffJsonContext.Default.EnrollRequest)))
        using (var document = await SendAsync(request, timeout.Token))
        {
            var token = document.RootElement.TryGetProperty("staffToken", out var value) ? value.GetString() : null;
            return SessionStore.IsWellFormedToken(token) ? token! : throw new InvalidOperationException("enroll: no staff token for a native client");
        }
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

/// <summary>
/// A software passkey for the live runs: what a browser's <c>navigator.credentials.create()</c> returns for a
/// discoverable ES256 credential with user verification and attestation <c>none</c>, built by hand (WebAuthn L3
/// section 6.5: authenticator data with the attested credential data, the COSE key and the attestation object in CTAP2
/// canonical CBOR). The private key is thrown away: the enrollment itself signs the holder in, and nothing asserts.
/// </summary>
internal static class SoftPasskey
{
    private const byte FlagUserPresent = 0x01;
    private const byte FlagUserVerified = 0x04;
    private const byte FlagAttestedCredential = 0x40;

    public static PasskeyRegistration Register(PasskeyCreationOptions options, string pageOrigin)
    {
        ArgumentNullException.ThrowIfNull(options);
        var rpId = options.Rp?.Id ?? throw new ArgumentException("no relying party id", nameof(options));
        var challenge = options.Challenge ?? throw new ArgumentException("no challenge", nameof(options));
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        var point = key.ExportParameters(includePrivateParameters: false).Q;
        var credentialId = RandomNumberGenerator.GetBytes(16);

        var cose = new Cbor()
            .Map(5)
            .Int(1).Int(2) // kty: EC2
            .Int(3).Int(-7) // alg: ES256
            .Int(-1).Int(1) // crv: P-256
            .Int(-2).Bytes(point.X!)
            .Int(-3).Bytes(point.Y!)
            .ToArray();
        var authenticatorData = new List<byte>();
        authenticatorData.AddRange(SHA256.HashData(Encoding.UTF8.GetBytes(rpId)));
        authenticatorData.Add(FlagUserPresent | FlagUserVerified | FlagAttestedCredential);
        authenticatorData.AddRange(new byte[4]); // signature counter 0
        authenticatorData.AddRange(new byte[16]); // AAGUID: none
        authenticatorData.Add((byte)(credentialId.Length >> 8));
        authenticatorData.Add((byte)credentialId.Length);
        authenticatorData.AddRange(credentialId);
        authenticatorData.AddRange(cose);
        var attestationObject = new Cbor()
            .Map(3)
            .Text("fmt").Text("none")
            .Text("attStmt").Map(0)
            .Text("authData").Bytes([.. authenticatorData])
            .ToArray();
        var clientData = new ArrayBufferWriter<byte>();
        using (var writer = new Utf8JsonWriter(clientData))
        {
            writer.WriteStartObject();
            writer.WriteString("type", "webauthn.create");
            writer.WriteString("challenge", challenge);
            writer.WriteString("origin", pageOrigin);
            writer.WriteBoolean("crossOrigin", false);
            writer.WriteEndObject();
        }
        var id = Base64Url(credentialId);
        return new PasskeyRegistration
        {
            Id = id,
            RawId = id,
            Type = "public-key",
            Response = new PasskeyAttestationResponse
            {
                AttestationObject = Base64Url(attestationObject),
                ClientDataJSON = Base64Url(clientData.WrittenSpan.ToArray()),
            },
        };
    }

    private static string Base64Url(byte[] bytes) => Convert.ToBase64String(bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_');

    /// <summary>The few CBOR items a registration needs, in the shortest encoding.</summary>
    private sealed class Cbor
    {
        private readonly List<byte> _bytes = [];

        public Cbor Int(long value) => value >= 0 ? Head(0, (ulong)value) : Head(1, (ulong)(-1 - value));

        public Cbor Bytes(byte[] value)
        {
            Head(2, (ulong)value.Length);
            _bytes.AddRange(value);
            return this;
        }

        public Cbor Text(string value)
        {
            var utf8 = Encoding.UTF8.GetBytes(value);
            Head(3, (ulong)utf8.Length);
            _bytes.AddRange(utf8);
            return this;
        }

        public Cbor Map(int pairs) => Head(5, (ulong)pairs);

        public byte[] ToArray() => [.. _bytes];

        private Cbor Head(byte major, ulong argument)
        {
            var type = (byte)(major << 5);
            if (argument < 24)
            {
                _bytes.Add((byte)(type | argument));
            }
            else if (argument <= byte.MaxValue)
            {
                _bytes.Add((byte)(type | 24));
                _bytes.Add((byte)argument);
            }
            else if (argument <= ushort.MaxValue)
            {
                _bytes.Add((byte)(type | 25));
                _bytes.Add((byte)(argument >> 8));
                _bytes.Add((byte)argument);
            }
            else
            {
                _bytes.Add((byte)(type | 26));
                for (var shift = 24; shift >= 0; shift -= 8)
                {
                    _bytes.Add((byte)(argument >> shift));
                }
            }
            return this;
        }
    }
}
