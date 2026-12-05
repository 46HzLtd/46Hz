using System.Diagnostics.CodeAnalysis;
using System.Text.Json;
using System.Text.Json.Serialization;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.Cli;

/// <summary>
/// Source-generated JSON for the command documents (no reflection, so the app stays trimmable). Property names are
/// camelCase like the Rust <c>#[serde(rename_all = "camelCase")]</c> structs; unknown properties are ignored, so a newer
/// program that adds a field still parses.
/// </summary>
[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    WriteIndented = true,
    DefaultIgnoreCondition = JsonIgnoreCondition.Never)]
[JsonSerializable(typeof(ManageStatus))]
[JsonSerializable(typeof(ServiceControlReport))]
[JsonSerializable(typeof(SealStatus))]
[JsonSerializable(typeof(OriginStatsReport))]
[JsonSerializable(typeof(BackupReport))]
[JsonSerializable(typeof(DescribeReport))]
[JsonSerializable(typeof(ShowReport))]
[JsonSerializable(typeof(CheckReport))]
[JsonSerializable(typeof(WriteReport))]
[JsonSerializable(typeof(RestoreReport))]
[JsonSerializable(typeof(HistoryReport))]
[JsonSerializable(typeof(DiffReport))]
[JsonSerializable(typeof(SnapshotReport))]
[JsonSerializable(typeof(StaffListReport))]
[JsonSerializable(typeof(StaffWordsReport))]
[JsonSerializable(typeof(StaffChangeReport))]
[JsonSerializable(typeof(IndexerStatus))]
[JsonSerializable(typeof(IndexerControlReport))]
[JsonSerializable(typeof(IndexerCheckReport))]
[JsonSerializable(typeof(IndexerWriteReport))]
[JsonSerializable(typeof(HistoryOutcome))]
[JsonSerializable(typeof(MgrPreferences))]
internal sealed partial class MgrJsonContext : JsonSerializerContext
{
}

/// <summary>Parsing helpers over <see cref="MgrJsonContext"/>.</summary>
public static class MgrJson
{
    /// <summary>
    /// Parses one document; <c>false</c> when the text is not JSON of that shape (the reason, never the text itself,
    /// goes to <paramref name="error"/>: the text could hold staff sign-in words).
    /// </summary>
    public static bool TryParse<T>(string text, [NotNullWhen(true)] out T? value, out string? error)
        where T : class
    {
        value = null;
        error = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            error = "no output";
            return false;
        }
        try
        {
            var typeInfo = (System.Text.Json.Serialization.Metadata.JsonTypeInfo<T>?)MgrJsonContext.Default.GetTypeInfo(typeof(T))
                ?? throw new NotSupportedException($"{typeof(T).Name} is not in the JSON context");
            value = JsonSerializer.Deserialize(text, typeInfo);
            if (value is null)
            {
                error = "the output is JSON null";
                return false;
            }
            return true;
        }
        catch (JsonException ex)
        {
            // The message names the position (line, byte), never the content.
            error = $"the output is not the expected JSON (line {ex.LineNumber + 1}, position {ex.BytePositionInLine})";
            return false;
        }
    }

    /// <summary>The manager's own preferences file.</summary>
    public static string Serialize(MgrPreferences preferences) =>
        JsonSerializer.Serialize(preferences, MgrJsonContext.Default.MgrPreferences);

    public static MgrPreferences? DeserializePreferences(string text)
    {
        try
        {
            return JsonSerializer.Deserialize(text, MgrJsonContext.Default.MgrPreferences);
        }
        catch (JsonException)
        {
            return null;
        }
    }

    /// <summary>
    /// The standard input of <c>config set --stdin</c> / <c>config check --stdin</c>: one object of variable names to
    /// string values, <c>null</c> to remove one. Built in memory only; the caller passes it straight to the process.
    /// </summary>
    public static string ChangesDocument(IEnumerable<KeyValuePair<string, string?>> changes)
    {
        ArgumentNullException.ThrowIfNull(changes);
        using var buffer = new MemoryStream();
        using (var writer = new Utf8JsonWriter(buffer))
        {
            writer.WriteStartObject();
            foreach (var (name, value) in changes)
            {
                if (value is null)
                {
                    writer.WriteNull(name);
                }
                else
                {
                    writer.WriteString(name, value);
                }
            }
            writer.WriteEndObject();
        }
        return System.Text.Encoding.UTF8.GetString(buffer.GetBuffer(), 0, (int)buffer.Length);
    }
}
