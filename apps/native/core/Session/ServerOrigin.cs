using System.Diagnostics.CodeAnalysis;
using System.Net;
using System.Security.Cryptography;
using System.Text;

namespace Hz46.Core.Session;

/// <summary>Why a server URL was refused (manual entry or a directory entry).</summary>
public enum ServerUrlError
{
    None,
    Empty,
    NotAbsolute,
    UnsupportedScheme,
    HasCredentials,
    HasPath,
    HasQueryOrFragment,
    /// <summary>
    /// <c>http://</c> to a host that is not loopback, or in a build that does not allow loopback http
    /// (<see cref="BuildFlavor.AllowsLoopbackHttp"/>).
    /// </summary>
    InsecureTransport,
}

/// <summary>
/// A normalized http(s) origin (<c>scheme://host[:port]</c>, lower-case, default port omitted), the identity
/// of a 46Hz server on this device: session tokens, migration codes and the active server are keyed by it.
/// Mirrors the indexer's servers-file rule (origin only: no path, query, fragment or credentials).
/// </summary>
public sealed class ServerOrigin : IEquatable<ServerOrigin>
{
    private ServerOrigin(Uri uri, string value)
    {
        Uri = uri;
        Value = value;
    }

    /// <summary><c>https://seoul.46hz.kr</c>, <c>http://127.0.0.1:8080</c>.</summary>
    public string Value { get; }

    /// <summary>The origin as an absolute URI ending in <c>/</c> (usable as a base address).</summary>
    public Uri Uri { get; }

    public bool IsHttps => Uri.Scheme == Uri.UriSchemeHttps;

    public bool IsLoopback => Uri.IsLoopback || (IPAddress.TryParse(Uri.DnsSafeHost, out var ip) && IPAddress.IsLoopback(ip));

    /// <summary>
    /// Whether this build may talk to the origin: https always; plain http only for loopback hosts and only in
    /// builds that allow it (<see cref="BuildFlavor.AllowsLoopbackHttp"/>: debug builds and phone test builds).
    /// </summary>
    public bool IsAllowedTransport => IsHttps || (BuildFlavor.AllowsLoopbackHttp && IsLoopback);

    /// <summary>Stable, storage-safe identifier of the origin (hex of SHA-256, 32 chars).</summary>
    public string StorageId
    {
        get
        {
            Span<byte> digest = stackalloc byte[SHA256.HashSizeInBytes];
            SHA256.HashData(Encoding.UTF8.GetBytes(Value), digest);
            return Convert.ToHexStringLower(digest[..16]);
        }
    }

    /// <summary>An absolute URI for <paramref name="pathAndQuery"/> (which must start with <c>/</c>).</summary>
    public Uri Combine(string pathAndQuery)
    {
        if (!pathAndQuery.StartsWith('/'))
        {
            throw new ArgumentException("Path must start with '/'.", nameof(pathAndQuery));
        }
        return new Uri(Value + pathAndQuery, UriKind.Absolute);
    }

    /// <summary>
    /// Parses an http(s) origin. A single trailing <c>/</c> is accepted; anything else after the authority is
    /// refused. Transport policy (<see cref="IsAllowedTransport"/>) is checked separately.
    /// </summary>
    public static bool TryParse(string? text, [NotNullWhen(true)] out ServerOrigin? origin, out ServerUrlError error)
    {
        origin = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            error = ServerUrlError.Empty;
            return false;
        }
        var trimmed = text.Trim();
        if (!Uri.TryCreate(trimmed, UriKind.Absolute, out var uri) || string.IsNullOrEmpty(uri.Host))
        {
            error = ServerUrlError.NotAbsolute;
            return false;
        }
        if (uri.Scheme != Uri.UriSchemeHttps && uri.Scheme != Uri.UriSchemeHttp)
        {
            error = ServerUrlError.UnsupportedScheme;
            return false;
        }
        if (!string.IsNullOrEmpty(uri.UserInfo) || trimmed.Contains('@', StringComparison.Ordinal))
        {
            error = ServerUrlError.HasCredentials;
            return false;
        }
        if (!string.IsNullOrEmpty(uri.Query) || !string.IsNullOrEmpty(uri.Fragment)
            || trimmed.Contains('?', StringComparison.Ordinal) || trimmed.Contains('#', StringComparison.Ordinal))
        {
            error = ServerUrlError.HasQueryOrFragment;
            return false;
        }
        if (uri.AbsolutePath != "/")
        {
            error = ServerUrlError.HasPath;
            return false;
        }
        var value = uri.GetComponents(UriComponents.SchemeAndServer, UriFormat.UriEscaped).ToLowerInvariant();
        origin = new ServerOrigin(new Uri(value + "/", UriKind.Absolute), value);
        error = ServerUrlError.None;
        return true;
    }

    /// <summary>Like <see cref="TryParse"/>, throwing <see cref="FormatException"/> on failure.</summary>
    public static ServerOrigin Parse(string text) =>
        TryParse(text, out var origin, out var error)
            ? origin
            : throw new FormatException($"Not a server origin ({error}).");

    public bool Equals(ServerOrigin? other) => other is not null && string.Equals(Value, other.Value, StringComparison.Ordinal);

    public override bool Equals(object? obj) => Equals(obj as ServerOrigin);

    public override int GetHashCode() => StringComparer.Ordinal.GetHashCode(Value);

    public override string ToString() => Value;

    public static bool operator ==(ServerOrigin? left, ServerOrigin? right) => Equals(left, right);

    public static bool operator !=(ServerOrigin? left, ServerOrigin? right) => !Equals(left, right);
}

/// <summary>Compile-time build flavor of Hz46.Core.</summary>
public static class BuildFlavor
{
    /// <summary><c>true</c> when Hz46.Core was compiled with <c>DEBUG</c> (tests and local development).</summary>
    public static bool IsDebug { get; } =
#if DEBUG
        true;
#else
        false;
#endif

    /// <summary>
    /// <c>true</c> when this build may use plain http to loopback hosts (127.0.0.1, ::1, localhost). MSBuild
    /// property <c>HzAllowLoopbackHttp</c> (see Hz46.Core.csproj): on in Debug, off otherwise; a Release test
    /// build for a phone that runs hz-server and hz-indexer itself turns it on. Store builds never do.
    /// </summary>
    public static bool AllowsLoopbackHttp { get; } =
#if HZ_ALLOW_LOOPBACK_HTTP
        true;
#else
        false;
#endif
}
