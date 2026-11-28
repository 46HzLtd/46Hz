using System.Collections.Frozen;
using System.Diagnostics.CodeAnalysis;
using System.Text.Json;

namespace Hz46.Core.I18n;

/// <summary>
/// The shared UI copy: <c>shared/locales/{ko_KR,en_US,zh_CN}.json</c>, embedded (linked, never copied) into
/// Hz46.Core as <c>Hz46.Core.Locales.&lt;locale&gt;.json</c>. Lookup and placeholder rules are the web
/// translator's (<c>apps/web/lib/i18n/translator.ts</c>) and hz-core's <c>i18n::translate</c>.
/// </summary>
public sealed class LocaleCatalog
{
    /// <summary>The reference locale and the fallback for a key missing from another locale.</summary>
    public const string DefaultLocale = "ko_KR";

    /// <summary>Renders every key as itself (web parity; never offered to non-staff users).</summary>
    public const string DebugLocale = "debug";

    private const string ResourcePrefix = "Hz46.Core.Locales.";

    private static readonly Lazy<LocaleCatalog> EmbeddedCatalog =
        new(LoadEmbedded, LazyThreadSafetyMode.ExecutionAndPublication);

    private readonly FrozenDictionary<string, FrozenDictionary<string, string>> _dictionaries;

    private LocaleCatalog(FrozenDictionary<string, FrozenDictionary<string, string>> dictionaries)
    {
        _dictionaries = dictionaries;
    }

    /// <summary>The supported locales in display order.</summary>
    public static IReadOnlyList<string> SupportedLocales { get; } = ["ko_KR", "en_US", "zh_CN"];

    /// <summary>The catalog embedded in this assembly (loaded once).</summary>
    public static LocaleCatalog Embedded => EmbeddedCatalog.Value;

    /// <summary>Builds a catalog from in-memory dictionaries (tests).</summary>
    public static LocaleCatalog FromDictionaries(IReadOnlyDictionary<string, IReadOnlyDictionary<string, string>> dictionaries)
    {
        ArgumentNullException.ThrowIfNull(dictionaries);
        return new LocaleCatalog(dictionaries.ToFrozenDictionary(
            pair => pair.Key,
            pair => pair.Value.ToFrozenDictionary(StringComparer.Ordinal),
            StringComparer.Ordinal));
    }

    /// <summary>Parses one flat <c>{"dotted.key": "text"}</c> locale document.</summary>
    public static IReadOnlyDictionary<string, string> ParseLocaleJson(Stream utf8Json)
    {
        ArgumentNullException.ThrowIfNull(utf8Json);
        using var document = JsonDocument.Parse(utf8Json);
        if (document.RootElement.ValueKind != JsonValueKind.Object)
        {
            throw new FormatException("A locale file must be a JSON object.");
        }
        var values = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var property in document.RootElement.EnumerateObject())
        {
            if (property.Value.ValueKind != JsonValueKind.String)
            {
                throw new FormatException($"Locale key {property.Name} is not a string.");
            }
            values[property.Name] = property.Value.GetString()!;
        }
        return values;
    }

    private static LocaleCatalog LoadEmbedded()
    {
        var assembly = typeof(LocaleCatalog).Assembly;
        var dictionaries = new Dictionary<string, IReadOnlyDictionary<string, string>>(StringComparer.Ordinal);
        foreach (var locale in SupportedLocales)
        {
            using var stream = assembly.GetManifestResourceStream(ResourcePrefix + locale + ".json")
                ?? throw new InvalidOperationException($"Embedded locale {locale} is missing from {assembly.GetName().Name}.");
            dictionaries[locale] = ParseLocaleJson(stream);
        }
        return FromDictionaries(dictionaries);
    }

    /// <summary>Whether <paramref name="locale"/> is one of <see cref="SupportedLocales"/>.</summary>
    public static bool IsSupported([NotNullWhen(true)] string? locale) =>
        locale is not null && SupportedLocales.Contains(locale, StringComparer.Ordinal);

    /// <summary>Web <c>normalizeLocale</c>: <c>debug</c> stays, a supported locale stays, anything else →
    /// <see cref="DefaultLocale"/>.</summary>
    public static string NormalizeLocale(string? value) =>
        value == DebugLocale ? DebugLocale : IsSupported(value) ? value : DefaultLocale;

    /// <summary>The keys of <paramref name="locale"/> (empty for an unknown locale).</summary>
    public IReadOnlyCollection<string> GetKeys(string locale) =>
        _dictionaries.TryGetValue(locale, out var dictionary) ? dictionary.Keys : [];

    /// <summary>The raw template of <paramref name="key"/> in exactly <paramref name="locale"/> (no fallback).</summary>
    public bool TryGetTemplate(string locale, string key, [NotNullWhen(true)] out string? template)
    {
        template = null;
        return _dictionaries.TryGetValue(locale, out var dictionary) && dictionary.TryGetValue(key, out template);
    }

    /// <summary>True when every supported locale defines <paramref name="key"/>.</summary>
    public bool HasKey(string key) => SupportedLocales.All(locale => TryGetTemplate(locale, key, out _));

    /// <summary>
    /// Web <c>translate</c>: <c>debug</c> → the key; otherwise the template of the locale, else of
    /// <see cref="DefaultLocale"/>, else the key itself; then each replacement, in order, replaces every literal
    /// <c>{name}</c> occurrence in the text so far (the web's <c>replaceAll</c> chain; unknown placeholders stay).
    /// </summary>
    public string Translate(string locale, string key, IEnumerable<KeyValuePair<string, string>>? replacements = null)
    {
        ArgumentNullException.ThrowIfNull(key);
        if (locale == DebugLocale)
        {
            return key;
        }
        var text = TryGetTemplate(locale, key, out var template) || TryGetTemplate(DefaultLocale, key, out template)
            ? template
            : key;
        if (replacements is null)
        {
            return text;
        }
        foreach (var (name, value) in replacements)
        {
            text = text.Replace("{" + name + "}", value ?? string.Empty, StringComparison.Ordinal);
        }
        return text;
    }
}
