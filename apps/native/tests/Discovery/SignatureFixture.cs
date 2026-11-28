using System.Text.Json;
using Hz46.Core.Discovery;

namespace Hz46.Tests.Discovery;

/// <summary>
/// shared/fixtures/indexer-signature.json: responses produced and signed by the real hz-indexer router
/// (crates/hz-indexer/tests/signature_fixture.rs verifies the same file with hz_indexer::signing).
/// </summary>
public sealed class SignatureFixture
{
    public sealed record SignedResponse(string Name, string Request, string Path, int Status, string Header, byte[] Body);

    private SignatureFixture(string keyId, string publicKey, string otherKeyId, string otherPublicKey, IReadOnlyList<SignedResponse> responses)
    {
        KeyId = keyId;
        PublicKey = publicKey;
        OtherKeyId = otherKeyId;
        OtherPublicKey = otherPublicKey;
        Responses = responses;
    }

    public string KeyId { get; }

    /// <summary>base64url public key of the signer.</summary>
    public string PublicKey { get; }

    public string OtherKeyId { get; }

    /// <summary>An unrelated key (wrong-key checks).</summary>
    public string OtherPublicKey { get; }

    public IReadOnlyList<SignedResponse> Responses { get; }

    public SignedResponse Servers => Responses.Single(r => r.Name == "servers");

    public SignedResponse Server => Responses.Single(r => r.Name == "server");

    public SignedResponse NotFound => Responses.Single(r => r.Name == "notFound");

    public PinnedIndexerKey Pinned => new(KeyId, IndexerSignature.DecodePublicKey(PublicKey));

    /// <summary>The wrong public key under the right key id.</summary>
    public PinnedIndexerKey Impostor => new(KeyId, IndexerSignature.DecodePublicKey(OtherPublicKey));

    /// <summary><c>generatedAt</c> of the directory responses.</summary>
    public static readonly DateTimeOffset DirectoryGeneratedAt = new(2026, 11, 3, 9, 30, 0, TimeSpan.Zero);

    public static DateTimeOffset GeneratedAtOf(byte[] body)
    {
        using var document = JsonDocument.Parse(body);
        return document.RootElement.GetProperty("generatedAt").GetDateTimeOffset();
    }

    private static readonly Lazy<SignatureFixture> Shared = new(Load);

    public static SignatureFixture Instance => Shared.Value;

    private static SignatureFixture Load()
    {
        var path = Path.Combine(AppContext.BaseDirectory, "Fixtures", "indexer-signature.json");
        using var document = JsonDocument.Parse(File.ReadAllBytes(path));
        var root = document.RootElement;
        Assert.Equal("ed25519", root.GetProperty("alg").GetString());
        var responses = root.GetProperty("responses").EnumerateArray()
            .Select(r => new SignedResponse(
                r.GetProperty("name").GetString()!,
                r.GetProperty("request").GetString()!,
                r.GetProperty("path").GetString()!,
                r.GetProperty("status").GetInt32(),
                r.GetProperty("header").GetString()!,
                Convert.FromBase64String(r.GetProperty("bodyBase64").GetString()!)))
            .ToList();
        return new SignatureFixture(
            root.GetProperty("keyId").GetString()!,
            root.GetProperty("publicKey").GetString()!,
            root.GetProperty("otherKeyId").GetString()!,
            root.GetProperty("otherPublicKey").GetString()!,
            responses);
    }
}
