using System.Text.Json;
using Hz46.Core.Generated;
using Hz46.Core.Safety;

namespace Hz46.Tests.Safety;

/// <summary>
/// OfflineSafetyPreview on every vector of shared/fixtures/offline-safety-vectors.json — the same file
/// crates/hz-ai/tests/shared_vectors.rs asserts against hz-ai, so both ports stay identical.
/// </summary>
public sealed class SharedVectorTests
{
    private static readonly Lazy<IReadOnlyDictionary<string, Vector>> Vectors = new(Load);

    public sealed record Vector(string Id, string Text, string Language, IReadOnlyList<string> ExpectPii,
        string ExpectRisk, string ExpectRedacted);

    public static string FixturePath => Path.Combine(AppContext.BaseDirectory, "Fixtures", "offline-safety-vectors.json");

    public static TheoryData<string> VectorIds()
    {
        var data = new TheoryData<string>();
        foreach (var id in Vectors.Value.Keys)
        {
            data.Add(id);
        }
        return data;
    }

    private static IReadOnlyDictionary<string, Vector> Load()
    {
        using var stream = File.OpenRead(FixturePath);
        using var document = JsonDocument.Parse(stream);
        var vectors = new Dictionary<string, Vector>(StringComparer.Ordinal);
        foreach (var element in document.RootElement.GetProperty("vectors").EnumerateArray())
        {
            var vector = new Vector(
                element.GetProperty("id").GetString()!,
                element.GetProperty("text").GetString()!,
                element.GetProperty("language").GetString()!,
                [.. element.GetProperty("expectPii").EnumerateArray().Select(e => e.GetString()!)],
                element.GetProperty("expectRisk").GetString()!,
                element.GetProperty("expectRedacted").GetString()!);
            Assert.True(vectors.TryAdd(vector.Id, vector), $"duplicate vector id {vector.Id}");
        }
        return vectors;
    }

    private static string Wire(RiskLevel level) => level switch
    {
        RiskLevel.Normal => "NORMAL",
        RiskLevel.Sensitive => "SENSITIVE",
        RiskLevel.High => "HIGH",
        RiskLevel.Blocked => "BLOCKED",
        _ => throw new ArgumentOutOfRangeException(nameof(level)),
    };

    [Theory]
    [MemberData(nameof(VectorIds))]
    public void Preview_matches_the_shared_vector(string id)
    {
        var vector = Vectors.Value[id];
        var assessment = new OfflineSafetyPreview().Assess(vector.Text, vector.Language);

        Assert.Equal(vector.ExpectRedacted, assessment.RedactedText);
        Assert.Equal(vector.ExpectPii, assessment.Anonymization.FlaggedTerms);
        Assert.Equal(vector.ExpectRisk, Wire(assessment.Risk));
        Assert.Equal(vector.ExpectPii.Count, assessment.PiiCategories.Count);
    }

    [Fact]
    public void Vector_file_is_large_and_covers_every_rule_family_and_category()
    {
        var vectors = Vectors.Value.Values.ToList();
        Assert.True(vectors.Count >= 60, $"only {vectors.Count} vectors");
        foreach (var family in new[]
                 {
                     "phone.", "email.", "rrn.", "national-id.", "card.", "account.", "messenger.", "name.", "address.",
                     "benign.", "risk.high.", "risk.threat.", "risk.sensitive.", "risk.normal.",
                 })
        {
            Assert.Contains(vectors, v => v.Id.StartsWith(family, StringComparison.Ordinal));
        }
        foreach (var category in Enum.GetValues<PiiCategory>())
        {
            var wire = PiiCategories.WireName(category);
            Assert.Contains(vectors, v => v.ExpectPii.Contains(wire));
        }
        // Only a person rejects a letter: no vector is BLOCKED.
        Assert.DoesNotContain(vectors, v => v.ExpectRisk == "BLOCKED");
        foreach (var level in new[] { "NORMAL", "SENSITIVE", "HIGH" })
        {
            Assert.Contains(vectors, v => v.ExpectRisk == level);
        }
        foreach (var language in new[] { "ko_KR", "en_US", "zh_CN" })
        {
            Assert.Contains(vectors, v => v.Language == language);
        }
    }
}
