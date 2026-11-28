using Hz46.Core.Discovery;

namespace Hz46.Tests.Discovery;

/// <summary>Parity with hz_indexer::signing::verify_signature over the shared fixture.</summary>
public sealed class IndexerSignatureTests
{
    private static SignatureFixture F => SignatureFixture.Instance;

    private static string Sig(SignatureFixture.SignedResponse response) =>
        IndexerSignature.ParseHeader(response.Header).Signature is var bytes ? IndexerSignature.EncodeBase64UrlNoPad(bytes) : "";

    [Fact]
    public void Fixture_responses_verify_with_the_pinned_key()
    {
        Assert.Equal(3, F.Responses.Count);
        foreach (var response in F.Responses)
        {
            Assert.Equal(F.KeyId, IndexerSignature.Verify(IndexerSignature.DecodePublicKey(F.PublicKey), response.Body, response.Header));
            Assert.Equal(F.KeyId, IndexerSignature.VerifyPinned([F.Pinned], response.Body, response.Header));
        }
    }

    [Fact]
    public void Tampered_bodies_are_rejected()
    {
        foreach (var response in F.Responses)
        {
            foreach (var index in new[] { 0, response.Body.Length / 2, response.Body.Length - 1 })
            {
                var tampered = (byte[])response.Body.Clone();
                tampered[index] ^= 0x01;
                AssertError(IndexerSignatureError.Mismatch, () => IndexerSignature.VerifyPinned([F.Pinned], tampered, response.Header));
            }
            byte[] extended = [.. response.Body, (byte)'\n'];
            AssertError(IndexerSignatureError.Mismatch, () => IndexerSignature.VerifyPinned([F.Pinned], extended, response.Header));
            AssertError(IndexerSignatureError.Mismatch, () => IndexerSignature.VerifyPinned([F.Pinned], [], response.Header));
        }
    }

    [Fact]
    public void Wrong_key_and_unknown_key_id_are_rejected()
    {
        var body = F.Servers.Body;
        AssertError(IndexerSignatureError.Mismatch, () => IndexerSignature.VerifyPinned([F.Impostor], body, F.Servers.Header));
        AssertError(IndexerSignatureError.UnknownKey,
            () => IndexerSignature.VerifyPinned([new PinnedIndexerKey(F.OtherKeyId, IndexerSignature.DecodePublicKey(F.OtherPublicKey))], body, F.Servers.Header));
        AssertError(IndexerSignatureError.Missing, () => IndexerSignature.VerifyPinned([F.Pinned], body, null));
        AssertError(IndexerSignatureError.InvalidPublicKey, () => IndexerSignature.Verify(new byte[31], body, F.Servers.Header));
        AssertError(IndexerSignatureError.InvalidPublicKey, () => IndexerSignature.DecodePublicKey("not-a-key"));
        // Several pinned keys (rotation): selected by id.
        Assert.Equal(F.KeyId, IndexerSignature.VerifyPinned(
            [new PinnedIndexerKey("old-key", IndexerSignature.DecodePublicKey(F.OtherPublicKey)), F.Pinned], body, F.Servers.Header));
    }

    [Fact]
    public void Tampered_headers_are_rejected()
    {
        var response = F.Servers;
        var signature = IndexerSignature.ParseHeader(response.Header).Signature;
        var flipped = (byte[])signature.Clone();
        flipped[10] ^= 0x04;
        AssertError(IndexerSignatureError.Mismatch, () => IndexerSignature.VerifyPinned([F.Pinned], response.Body,
            $"keyid={F.KeyId}; alg=ed25519; sig={IndexerSignature.EncodeBase64UrlNoPad(flipped)}"));
        // A signature is bound to its own body.
        AssertError(IndexerSignatureError.Mismatch, () => IndexerSignature.VerifyPinned([F.Pinned], F.Servers.Body, F.Server.Header));
        // Renaming the key id does not help.
        AssertError(IndexerSignatureError.UnknownKey, () => IndexerSignature.VerifyPinned([F.Pinned], response.Body,
            response.Header.Replace($"keyid={F.KeyId}", "keyid=other", StringComparison.Ordinal)));
        // Non-canonical base64 (non-zero unused trailing bits) is malformed, like Rust's URL_SAFE_NO_PAD.
        var sig = Sig(response);
        var last = sig[^1];
        var noncanonical = sig[..^1] + (last == 'A' ? 'B' : (char)(last + 1));
        AssertError(IndexerSignatureError.Malformed, () => IndexerSignature.ParseHeader($"keyid=k1; alg=ed25519; sig={noncanonical}"));
    }

    [Fact]
    public void Header_parsing_rules_mirror_the_rust_verifier()
    {
        var response = F.Servers;
        var sig = Sig(response);
        // Order, whitespace, empty parts and unknown parameters do not matter.
        foreach (var header in new[]
                 {
                     $"sig={sig};alg=ed25519;keyid={F.KeyId}",
                     $"  keyid={F.KeyId} ;  alg=ed25519 ; sig={sig} ; v=2 ;",
                 })
        {
            Assert.Equal(F.KeyId, IndexerSignature.VerifyPinned([F.Pinned], response.Body, header));
        }

        string[] malformed =
        [
            $"alg=ed25519; sig={sig}",
            "keyid=k1; sig=" + sig,
            "keyid=k1; alg=ed25519",
            $"keyid=k1; keyid=k2; alg=ed25519; sig={sig}",
            $"keyid=k1; alg=ed25519; sig={sig}; sig={sig}",
            $"keyid=k 1; alg=ed25519; sig={sig}",
            $"keyid={new string('k', 65)}; alg=ed25519; sig={sig}",
            $"keyid=k1; alg=ed25519; sig={sig}=",
            $"keyid=k1; alg=ed25519; sig={sig[..40]}",
            "keyid=k1; alg=ed25519; sig=@@@",
            $"keyid=k1; alg=ed25519; sig={sig.Replace('-', '+').Replace('_', '/')}x",
            $"keyid=k1; alg=ed25519; {sig}",
            string.Empty,
        ];
        foreach (var header in malformed)
        {
            AssertError(IndexerSignatureError.Malformed, () => IndexerSignature.ParseHeader(header));
        }
        AssertError(IndexerSignatureError.UnsupportedAlgorithm, () => IndexerSignature.ParseHeader($"keyid=k1; alg=ED25519; sig={sig}"));
        AssertError(IndexerSignatureError.UnsupportedAlgorithm, () => IndexerSignature.ParseHeader($"keyid=k1; alg=rsa; sig={sig}"));

        var parsed = IndexerSignature.ParseHeader($"keyid=a.B_c-9; alg=ed25519; sig={sig}");
        Assert.Equal("a.B_c-9", parsed.KeyId);
        Assert.Equal(IndexerSignature.SignatureLength, parsed.Signature.Length);
    }

    [Fact]
    public void Strict_base64url_decoding()
    {
        Assert.True(IndexerSignature.TryDecodeBase64UrlNoPad("", out var empty));
        Assert.Empty(empty);
        Assert.True(IndexerSignature.TryDecodeBase64UrlNoPad("_-8", out var bytes));
        Assert.Equal(new byte[] { 0xFF, 0xEF }, bytes.AsSpan(0, 2).ToArray());
        Assert.False(IndexerSignature.TryDecodeBase64UrlNoPad("A", out _));
        Assert.False(IndexerSignature.TryDecodeBase64UrlNoPad("AA==", out _));
        Assert.False(IndexerSignature.TryDecodeBase64UrlNoPad("AB", out _));
        Assert.False(IndexerSignature.TryDecodeBase64UrlNoPad("A A", out _));
        Assert.False(IndexerSignature.TryDecodeBase64UrlNoPad("a+/A", out _));
        var key = IndexerSignature.DecodePublicKey(F.PublicKey);
        Assert.Equal(F.PublicKey, IndexerSignature.EncodeBase64UrlNoPad(key));
        Assert.Equal(43, F.PublicKey.Length);
    }

    [Fact]
    public void Pinned_key_specs_parse_like_the_msbuild_property()
    {
        var keys = DiscoveryOptions.ParsePinnedKeys($"{F.KeyId}:{F.PublicKey}|{F.OtherKeyId}:{F.OtherPublicKey}");
        Assert.Equal([F.KeyId, F.OtherKeyId], keys.Select(k => k.KeyId));
        Assert.Equal(2, DiscoveryOptions.ParsePinnedKeys($" {F.KeyId}:{F.PublicKey}  {F.OtherKeyId}:{F.OtherPublicKey} ").Count);
        Assert.Empty(DiscoveryOptions.ParsePinnedKeys(""));
        Assert.Throws<FormatException>(() => DiscoveryOptions.ParsePinnedKeys($"{F.KeyId}:{F.PublicKey}|{F.KeyId}:{F.OtherPublicKey}"));
        Assert.Throws<FormatException>(() => DiscoveryOptions.ParsePinnedKeys(F.PublicKey));
        Assert.Throws<FormatException>(() => DiscoveryOptions.ParsePinnedKeys($"bad id:{F.PublicKey}"));
        Assert.Throws<IndexerSignatureException>(() => DiscoveryOptions.ParsePinnedKeys("k1:AAAA"));

        var urls = DiscoveryOptions.ParseIndexerUrls("https://a.example.com|HTTPS://B.example.com:443/");
        Assert.Equal(["https://a.example.com", "https://b.example.com"], urls.Select(u => u.Value));
        Assert.Throws<FormatException>(() => DiscoveryOptions.ParseIndexerUrls("https://a.example.com/path"));
        Assert.Equal(DiscoveryOptions.DefaultIndexerUrl, DiscoveryOptions.ParseIndexerUrls("").Single().Value);
    }

    [Fact]
    public void Compiled_in_defaults_come_from_msbuild()
    {
        var options = DiscoveryOptions.FromBuild();
        Assert.Equal(DiscoveryOptions.ParseIndexerUrls(BuildDiscoveryConstants.IndexerUrl), options.IndexerUrls);
        Assert.Equal(DiscoveryOptions.ParsePinnedKeys(BuildDiscoveryConstants.IndexerPublicKeys).Select(k => k.KeyId), options.PinnedKeys.Select(k => k.KeyId));
        if (BuildDiscoveryConstants.IndexerUrl == DiscoveryOptions.DefaultIndexerUrl
            && BuildDiscoveryConstants.IndexerPublicKeys.StartsWith("ed25519-18434b526e865c6c:", StringComparison.Ordinal))
        {
            // Shipped defaults: the production indexer and the public half of its signing key (Hz46.Core.csproj), so a
            // build made without -p overrides lists the production servers instead of refusing every directory.
            Assert.Equal("ed25519-18434b526e865c6c", Assert.Single(options.PinnedKeys).KeyId);
        }
        Assert.False(options.UnsignedDirectoryAccepted);
        Assert.False(new DiscoveryOptions { AllowUnsignedDirectory = true, PinnedKeys = [F.Pinned] }.UnsignedDirectoryAccepted);
        Assert.Equal(Hz46.Core.Session.BuildFlavor.IsDebug, new DiscoveryOptions { AllowUnsignedDirectory = true }.UnsignedDirectoryAccepted);
        Assert.Equal(TimeSpan.FromMinutes(10), options.MaxDirectoryAge);
        Assert.Equal(TimeSpan.FromMinutes(2), options.MaxFutureSkew);
        Assert.Equal(TimeSpan.FromSeconds(5), options.HealthTimeout);
    }

    private static void AssertError(IndexerSignatureError expected, Action action)
    {
        var ex = Assert.Throws<IndexerSignatureException>(action);
        Assert.Equal(expected, ex.Error);
    }

    private static void AssertError(IndexerSignatureError expected, Func<object> action) => AssertError(expected, () => { _ = action(); });
}
