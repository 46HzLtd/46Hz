using System.Globalization;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>How the screens show times and fingerprints.</summary>
public static class Display
{
    public const string None = "-";

    /// <summary>An RFC 3339 time from hz-unseal in this PC's time zone, <c>yyyy-MM-dd HH:mm</c>.</summary>
    public static string Time(string? rfc3339)
    {
        if (string.IsNullOrWhiteSpace(rfc3339)
            || !DateTimeOffset.TryParse(rfc3339, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at))
        {
            return string.IsNullOrWhiteSpace(rfc3339) ? None : rfc3339;
        }
        return Time(at);
    }

    public static string Time(DateTimeOffset at) => at.ToLocalTime().ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture);

    public static string Date(DateTimeOffset at) => at.ToLocalTime().ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);

    /// <summary>An RFC 3339 time from hz-unseal, or <c>null</c> when there is none or it does not read.</summary>
    public static DateTimeOffset? Parse(string? rfc3339) =>
        !string.IsNullOrWhiteSpace(rfc3339)
        && DateTimeOffset.TryParse(rfc3339, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)
            ? at
            : null;

    /// <summary>A fingerprint in blocks of four, as hz-unseal and the paper card show it.</summary>
    public static string Fingerprint(string? fingerprint) =>
        string.IsNullOrWhiteSpace(fingerprint) ? None : Group(fingerprint);

    /// <summary>
    /// Hex in blocks of four, upper case; a 64-digit (SHA-256, v4) fingerprint gets a double space in the middle
    /// (8 + 8 blocks), matching hz-unseal's <c>fingerprint.txt</c>, and a 40-digit fingerprint splits 5 + 5.
    /// </summary>
    public static string Group(string fingerprint)
    {
        ArgumentNullException.ThrowIfNull(fingerprint);
        var hex = fingerprint.Replace(" ", string.Empty, StringComparison.Ordinal).ToUpperInvariant();
        var blocks = Enumerable.Range(0, (hex.Length + 3) / 4).Select(i => hex.Substring(i * 4, Math.Min(4, hex.Length - i * 4))).ToList();
        if (blocks.Count == 16)
        {
            return string.Join(' ', blocks.Take(8)) + "  " + string.Join(' ', blocks.Skip(8));
        }
        if (blocks.Count == 10)
        {
            return string.Join(' ', blocks.Take(5)) + "  " + string.Join(' ', blocks.Skip(5));
        }
        return string.Join(' ', blocks);
    }

    /// <summary>A folder name from text the user did not type (a document number): no path characters, not empty.</summary>
    public static string SafeFolderName(string value, string fallback)
    {
        ArgumentNullException.ThrowIfNull(value);
        var invalid = Path.GetInvalidFileNameChars();
        var cleaned = new string(value.Select(c => invalid.Contains(c) || char.IsControl(c) ? '_' : c).ToArray()).Trim().Trim('.');
        if (cleaned.Length > 80)
        {
            cleaned = cleaned[..80].Trim();
        }
        return cleaned.Length == 0 ? fallback : cleaned;
    }
}
