using System.Text.Json;
using Hz46.Core.Generated;

namespace Hz46.Core.Api;

/// <summary>Transport-level failure (no usable HTTP answer). The UI shows <c>error.INTERNAL</c> for these, like the
/// web client (status 0 → INTERNAL).</summary>
public enum ApiTransportFailure
{
    Unreachable,
    Timeout,
    /// <summary>The circuit breaker is open after repeated failures; calls fail fast for a short while.</summary>
    CircuitOpen,
    /// <summary>A 2xx answer that is not the expected JSON.</summary>
    InvalidResponse,
}

/// <summary>
/// A failed API call. <see cref="Code"/> is the server's stable error code (generated enum); users only ever see
/// the <see cref="LocaleKey"/> (<c>error.&lt;CODE&gt;</c>) translation, never server prose. Transport failures have
/// <see cref="Status"/> 0, <see cref="Code"/> <see cref="ErrorCode.Internal"/> and <see cref="Transport"/> set.
/// <see cref="Code"/> is never <see cref="ErrorCode.Unrecognized"/> (a code a newer server sent that this build does
/// not know): such a code follows the status, like a missing one.
/// </summary>
public sealed class ApiException : Exception
{
    public ApiException(
        ErrorCode code,
        int status,
        IReadOnlyList<FieldError>? fields = null,
        TimeSpan? retryAfter = null,
        ApiTransportFailure? transport = null,
        Exception? inner = null)
        : base($"API error {WireName(Known(code, status))} (HTTP {status}).", inner)
    {
        Code = Known(code, status);
        Status = status;
        Fields = fields ?? [];
        RetryAfter = retryAfter;
        Transport = transport;
    }

    public ErrorCode Code { get; }

    /// <summary>HTTP status, or 0 when no answer was received.</summary>
    public int Status { get; }

    /// <summary>Field errors (<c>VALIDATION_FAILED</c> only): <c>{field, code}</c>.</summary>
    public IReadOnlyList<FieldError> Fields { get; }

    /// <summary><c>Retry-After</c> of a <c>RATE_LIMITED</c> (or 503) answer.</summary>
    public TimeSpan? RetryAfter { get; }

    public ApiTransportFailure? Transport { get; }

    public bool IsTransportFailure => Transport is not null;

    /// <summary>The locale key to show: <c>error.&lt;CODE&gt;</c> (present in every locale).</summary>
    public string LocaleKey => LocaleKeyFor(Code);

    public static ApiException ForTransport(ApiTransportFailure failure, Exception? inner = null, int status = 0) =>
        new(ErrorCode.Internal, status, transport: failure, inner: inner);

    /// <summary><c>UNAUTHENTICATED</c>, <c>LOCKED_BY_ANOTHER</c>, … <see cref="ErrorCode.Unrecognized"/> has no wire
    /// name: serializing it throws a <see cref="JsonException"/>.</summary>
    public static string WireName(ErrorCode code) =>
        JsonSerializer.Serialize(code, HzJsonContext.Default.ErrorCode).Trim('"');

    /// <summary><c>error.&lt;CODE&gt;</c>.</summary>
    public static string LocaleKeyFor(ErrorCode code) => "error." + WireName(code);

    /// <summary>
    /// Maps a non-2xx answer: <c>{"error":{"code","fields"?}}</c> plus <c>Retry-After</c>. Without a readable body
    /// (or with a code this client does not know) the code follows the status: ≥ 500 → INTERNAL, 401 →
    /// UNAUTHENTICATED, 404 → NOT_FOUND, 429 → RATE_LIMITED, else BAD_REQUEST. A body whose code this client does not
    /// know still provides its field errors.
    /// </summary>
    public static async Task<ApiException> FromResponseAsync(HttpResponseMessage response, TimeProvider? timeProvider = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(response);
        var status = (int)response.StatusCode;
        var retryAfter = Discovery.IndexerClient.RetryAfterOf(response, timeProvider);
        ErrorBody? body = null;
        try
        {
            var bytes = await Discovery.IndexerClient.ReadCappedAsync(response.Content, MaxErrorBodyBytes, cancellationToken).ConfigureAwait(false);
            if (bytes.Length > 0)
            {
                body = JsonSerializer.Deserialize(bytes, HzJsonContext.Default.ErrorBody);
            }
        }
        catch (Exception ex) when (ex is JsonException or InvalidDataException || TransportErrors.IsTransport(ex))
        {
            body = null;
        }
        // A code this client does not know reads as ErrorCode.Unrecognized, which the constructor maps like a missing one.
        return new ApiException(body?.Error.Code ?? ForStatus(status), status, body?.Error.Fields, retryAfter);
    }

    private static ErrorCode Known(ErrorCode code, int status) => code == ErrorCode.Unrecognized ? ForStatus(status) : code;

    private static ErrorCode ForStatus(int status) => status >= 500 ? ErrorCode.Internal : status switch
    {
        401 => ErrorCode.Unauthenticated,
        404 => ErrorCode.NotFound,
        429 => ErrorCode.RateLimited,
        _ => ErrorCode.BadRequest,
    };

    private const int MaxErrorBodyBytes = 64 * 1024;
}
