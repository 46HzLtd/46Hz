using Org.BouncyCastle.Math.EC.Rfc8032;

namespace Hz46.Core.Discovery;

/// <summary>Why an <c>X-Hz-Signature</c> was refused (mirrors <c>hz_indexer::signing::SignatureError</c>,
/// plus the client-side cases <see cref="Missing"/> and <see cref="UnknownKey"/>).</summary>
public enum IndexerSignatureError
{
    /// <summary>No (or more than one) signature header.</summary>
    Missing,
    Malformed,
    UnsupportedAlgorithm,
    InvalidPublicKey,
    /// <summary>The header's key id is not pinned by this build.</summary>
    UnknownKey,
    Mismatch,
}

public sealed class IndexerSignatureException(IndexerSignatureError error, string detail)
    : Exception($"Indexer signature rejected: {error} ({detail}).")
{
    public IndexerSignatureError Error { get; } = error;

    /// <summary>Static diagnostic text (never contains response data).</summary>
    public string Detail { get; } = detail;
}

/// <summary>Parsed <c>X-Hz-Signature</c> header.</summary>
public sealed record IndexerSignatureHeader(string KeyId, byte[] Signature);

/// <summary>An Ed25519 public key pinned by the client, selected by key id.</summary>
public sealed record PinnedIndexerKey(string KeyId, byte[] PublicKey)
{
    /// <summary>From <c>keyid:base64url</c> (the <c>HzIndexerPublicKey</c> MSBuild property format).</summary>
    public static PinnedIndexerKey Parse(string entry)
    {
        ArgumentNullException.ThrowIfNull(entry);
        var separator = entry.IndexOf(':', StringComparison.Ordinal);
        if (separator <= 0)
        {
            throw new FormatException("Pinned key must be 'keyid:base64url'.");
        }
        var keyId = entry[..separator].Trim();
        if (!IndexerSignature.IsValidKeyId(keyId))
        {
            throw new FormatException("Pinned key id must match [A-Za-z0-9._-]{1,64}.");
        }
        return new PinnedIndexerKey(keyId, IndexerSignature.DecodePublicKey(entry[(separator + 1)..]));
    }
}

/// <summary>
/// Client side of the indexer's response signing. Header grammar and checks mirror
/// <c>hz_indexer::signing::verify_signature</c> exactly: split on <c>;</c>, trim each part, skip empty parts,
/// split each part at the first <c>=</c> (none → malformed), names compared exactly after trimming, unknown
/// parameters ignored, <c>keyid</c>/<c>alg</c>/<c>sig</c> each exactly once, key id
/// <c>[A-Za-z0-9._-]{1,64}</c>, <c>alg</c> exactly <c>ed25519</c>, <c>sig</c> canonical base64url without
/// padding decoding to 64 bytes. The signature covers the exact response body bytes.
/// Ed25519 is BouncyCastle's managed RFC 8032 implementation (.NET has no Ed25519 API).
/// </summary>
public static class IndexerSignature
{
    public const string HeaderName = "X-Hz-Signature";
    public const string Algorithm = "ed25519";
    public const int PublicKeyLength = 32;
    public const int SignatureLength = 64;

    public static bool IsValidKeyId(string? keyId) =>
        keyId is { Length: >= 1 and <= 64 } && keyId.All(c => char.IsAsciiLetterOrDigit(c) || c is '.' or '_' or '-');

    public static IndexerSignatureHeader ParseHeader(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        string? keyId = null, alg = null, sig = null;
        foreach (var rawPart in value.Split(';'))
        {
            var part = rawPart.Trim();
            if (part.Length == 0)
            {
                continue;
            }
            var eq = part.IndexOf('=', StringComparison.Ordinal);
            if (eq < 0)
            {
                throw Malformed("parameter without `=`");
            }
            var name = part[..eq].Trim();
            var val = part[(eq + 1)..].Trim();
            switch (name)
            {
                case "keyid":
                    Assign(ref keyId, val);
                    break;
                case "alg":
                    Assign(ref alg, val);
                    break;
                case "sig":
                    Assign(ref sig, val);
                    break;
                default:
                    continue;
            }
        }
        if (keyId is null)
        {
            throw Malformed("missing keyid");
        }
        if (!IsValidKeyId(keyId))
        {
            throw Malformed("invalid keyid");
        }
        if (alg is null)
        {
            throw Malformed("missing alg");
        }
        if (!string.Equals(alg, Algorithm, StringComparison.Ordinal))
        {
            throw new IndexerSignatureException(IndexerSignatureError.UnsupportedAlgorithm, "unsupported algorithm");
        }
        if (sig is null)
        {
            throw Malformed("missing sig");
        }
        if (!TryDecodeBase64UrlNoPad(sig, out var bytes))
        {
            throw Malformed("sig is not base64url without padding");
        }
        if (bytes.Length != SignatureLength)
        {
            throw Malformed("sig is not 64 bytes");
        }
        return new IndexerSignatureHeader(keyId, bytes);

        static void Assign(ref string? slot, string val)
        {
            if (slot is not null)
            {
                throw Malformed("duplicate parameter");
            }
            slot = val;
        }
    }

    /// <summary>Decodes a pinned base64url (no padding) 32-byte Ed25519 public key.</summary>
    public static byte[] DecodePublicKey(string base64Url)
    {
        ArgumentNullException.ThrowIfNull(base64Url);
        if (!TryDecodeBase64UrlNoPad(base64Url.Trim(), out var bytes) || bytes.Length != PublicKeyLength)
        {
            throw new IndexerSignatureException(IndexerSignatureError.InvalidPublicKey, "public key must be 32 raw Ed25519 bytes (base64url)");
        }
        return bytes;
    }

    /// <summary>
    /// Verifies <paramref name="header"/> over the exact <paramref name="body"/> bytes with a raw 32-byte public
    /// key and returns the header's key id (callers pinning several keys select by id first:
    /// <see cref="VerifyPinned"/>).
    /// </summary>
    public static string Verify(ReadOnlySpan<byte> publicKey, ReadOnlySpan<byte> body, string header)
    {
        if (publicKey.Length != PublicKeyLength)
        {
            throw new IndexerSignatureException(IndexerSignatureError.InvalidPublicKey, "public key must be 32 bytes");
        }
        var parsed = ParseHeader(header);
        if (!VerifyRaw(publicKey, body, parsed.Signature))
        {
            throw new IndexerSignatureException(IndexerSignatureError.Mismatch, "signature does not match the body and public key");
        }
        return parsed.KeyId;
    }

    /// <summary>Selects the pinned key named by the header's key id, then verifies.</summary>
    public static string VerifyPinned(IReadOnlyList<PinnedIndexerKey> pinnedKeys, ReadOnlySpan<byte> body, string? header)
    {
        ArgumentNullException.ThrowIfNull(pinnedKeys);
        if (header is null)
        {
            throw new IndexerSignatureException(IndexerSignatureError.Missing, "unsigned response");
        }
        var parsed = ParseHeader(header);
        PinnedIndexerKey? key = null;
        foreach (var candidate in pinnedKeys)
        {
            if (string.Equals(candidate.KeyId, parsed.KeyId, StringComparison.Ordinal))
            {
                key = candidate;
                break;
            }
        }
        if (key is null)
        {
            throw new IndexerSignatureException(IndexerSignatureError.UnknownKey, "key id is not pinned");
        }
        if (key.PublicKey.Length != PublicKeyLength)
        {
            throw new IndexerSignatureException(IndexerSignatureError.InvalidPublicKey, "public key must be 32 bytes");
        }
        if (!VerifyRaw(key.PublicKey, body, parsed.Signature))
        {
            throw new IndexerSignatureException(IndexerSignatureError.Mismatch, "signature does not match the body and public key");
        }
        return parsed.KeyId;
    }

    private static bool VerifyRaw(ReadOnlySpan<byte> publicKey, ReadOnlySpan<byte> body, byte[] signature)
    {
        try
        {
            var message = body.ToArray();
            return Ed25519.Verify(signature, 0, publicKey.ToArray(), 0, message, 0, message.Length);
        }
        catch (ArgumentException)
        {
            return false;
        }
    }

    private static IndexerSignatureException Malformed(string detail) =>
        new(IndexerSignatureError.Malformed, detail);

    /// <summary>
    /// Strict RFC 4648 §5 decoding without padding, like Rust's <c>base64::URL_SAFE_NO_PAD</c>: only
    /// <c>A-Z a-z 0-9 - _</c>, no <c>=</c>, no whitespace, length mod 4 ≠ 1, unused trailing bits zero.
    /// </summary>
    public static bool TryDecodeBase64UrlNoPad(string text, out byte[] bytes)
    {
        bytes = [];
        if (text.Length % 4 == 1)
        {
            return false;
        }
        var output = new byte[text.Length * 3 / 4];
        var outIndex = 0;
        var buffer = 0;
        var bits = 0;
        foreach (var c in text)
        {
            int value = c switch
            {
                >= 'A' and <= 'Z' => c - 'A',
                >= 'a' and <= 'z' => c - 'a' + 26,
                >= '0' and <= '9' => c - '0' + 52,
                '-' => 62,
                '_' => 63,
                _ => -1,
            };
            if (value < 0)
            {
                return false;
            }
            buffer = (buffer << 6) | value;
            bits += 6;
            if (bits >= 8)
            {
                bits -= 8;
                output[outIndex++] = (byte)(buffer >> bits);
                buffer &= (1 << bits) - 1;
            }
        }
        if (buffer != 0)
        {
            // Non-canonical encoding: the unused trailing bits must be zero.
            return false;
        }
        bytes = outIndex == output.Length ? output : output[..outIndex];
        return true;
    }

    /// <summary>base64url without padding (diagnostics and tests).</summary>
    public static string EncodeBase64UrlNoPad(ReadOnlySpan<byte> data) =>
        Convert.ToBase64String(data).TrimEnd('=').Replace('+', '-').Replace('/', '_');
}
