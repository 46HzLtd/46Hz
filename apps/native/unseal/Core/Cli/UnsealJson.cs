using System.Diagnostics.CodeAnalysis;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.Json.Serialization.Metadata;

namespace Hz46.Unseal.Core.Cli;

/// <summary>Source-generated JSON for the hz-unseal envelopes (no reflection, so the app stays trimmable).</summary>
[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase)]
[JsonSerializable(typeof(UnsealEnvelope<UnsealEmpty>))]
[JsonSerializable(typeof(UnsealEnvelope<KeyCheckResult>))]
[JsonSerializable(typeof(UnsealEnvelope<SignerCheckResult>))]
[JsonSerializable(typeof(UnsealEnvelope<SecretKeyInfo>))]
[JsonSerializable(typeof(UnsealEnvelope<GenerateResult>))]
[JsonSerializable(typeof(UnsealEnvelope<PracticeResult>))]
[JsonSerializable(typeof(UnsealEnvelope<BackupResult>))]
[JsonSerializable(typeof(UnsealEnvelope<BundleInfoResult>))]
[JsonSerializable(typeof(UnsealEnvelope<OpenBundleResult>))]
[JsonSerializable(typeof(UnsealEnvelope<SelfTestResult>))]
internal sealed partial class UnsealJsonContext : JsonSerializerContext
{
}

public static class UnsealJson
{
    /// <summary>
    /// The <c>schema</c> this app reads; another one is an hz-unseal from an incompatible kit (older kits before the
    /// pure post-quantum v4 seal fail loudly here).
    /// </summary>
    public const string Schema = "hz-unseal-v3";

    /// <summary>
    /// Parses one envelope; <c>false</c> when the text is not JSON of that shape (the reason, with its position only,
    /// goes to <paramref name="error"/>).
    /// </summary>
    public static bool TryParse<T>(string text, [NotNullWhen(true)] out UnsealEnvelope<T>? envelope, out string? error)
        where T : class
    {
        envelope = null;
        error = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            error = "no output";
            return false;
        }
        try
        {
            var typeInfo = (JsonTypeInfo<UnsealEnvelope<T>>?)UnsealJsonContext.Default.GetTypeInfo(typeof(UnsealEnvelope<T>))
                ?? throw new NotSupportedException($"{typeof(T).Name} is not in the JSON context");
            envelope = JsonSerializer.Deserialize(text, typeInfo);
            if (envelope is null)
            {
                error = "the output is JSON null";
                return false;
            }
            return true;
        }
        catch (JsonException ex)
        {
            error = $"the output is not the expected JSON (line {ex.LineNumber + 1}, position {ex.BytePositionInLine})";
            envelope = null;
            return false;
        }
    }
}
