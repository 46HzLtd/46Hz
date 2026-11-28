using System.Collections.Frozen;
using System.ComponentModel;
using System.Globalization;
using System.Text.Json;

namespace Hz46.Unseal.Core.Localization;

/// <summary>
/// The key-PC app's text, from <c>shared/locales/{ko_KR,en_US,zh_CN}.json</c> embedded into this assembly. The
/// generated half (UnsealText.g.cs, <c>npm run codegen</c>) gives every <c>unseal.*</c> key a bindable property
/// (<c>{x:Bind Text.HomeTitle, Mode=OneWay}</c>); this half holds the lookup, <see cref="Format"/> and the change
/// notification, so the whole window re-renders in place when the language changes. Lookup and placeholder rules are
/// the web translator's and Hz46.Core's: the locale's text, else Korean, else the key; <c>{name}</c> is replaced
/// literally. Korean comes first: it is the reference locale and the fallback for any other display language.
/// </summary>
public sealed partial class UnsealText : INotifyPropertyChanged
{
    /// <summary>The reference locale and the fallback.</summary>
    public const string DefaultLocale = "ko_KR";

    private const string ResourcePrefix = "Hz46.Unseal.Core.Locales.";

    private static readonly Lazy<FrozenDictionary<string, FrozenDictionary<string, string>>> EmbeddedCatalog =
        new(LoadEmbedded, LazyThreadSafetyMode.ExecutionAndPublication);

    private readonly FrozenDictionary<string, FrozenDictionary<string, string>> _catalog;
    private string _locale;

    /// <summary>The embedded text, in <paramref name="locale"/> (else the one the system's display language suggests).</summary>
    public UnsealText(string? locale = null)
        : this(EmbeddedCatalog.Value, locale ?? LocaleFor(CultureInfo.CurrentUICulture))
    {
    }

    private UnsealText(FrozenDictionary<string, FrozenDictionary<string, string>> catalog, string locale)
    {
        _catalog = catalog;
        _locale = Normalize(locale);
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>Raised after <see cref="Locale"/> changed (view models re-read the texts they built).</summary>
    public event EventHandler? LocaleChanged;

    /// <summary>The supported locales in display order.</summary>
    public static IReadOnlyList<string> SupportedLocales { get; } = ["ko_KR", "en_US", "zh_CN"];

    public string Locale => _locale;

    /// <summary>The culture of <see cref="Locale"/>, for dates and numbers.</summary>
    public CultureInfo Culture => CultureInfo.GetCultureInfo(_locale.Replace('_', '-'));

    /// <summary>Text from in-memory dictionaries (tests).</summary>
    internal static UnsealText FromDictionaries(IReadOnlyDictionary<string, IReadOnlyDictionary<string, string>> catalog, string locale) =>
        new(catalog.ToFrozenDictionary(
            pair => pair.Key,
            pair => pair.Value.ToFrozenDictionary(StringComparer.Ordinal),
            StringComparer.Ordinal), locale);

    /// <summary>The locale a display language suggests: Korean, English or Chinese, else Korean.</summary>
    public static string LocaleFor(CultureInfo culture)
    {
        ArgumentNullException.ThrowIfNull(culture);
        return culture.TwoLetterISOLanguageName switch
        {
            "en" => "en_US",
            "zh" => "zh_CN",
            _ => DefaultLocale,
        };
    }

    /// <summary>Switches the language; <c>false</c> when it is already the one shown.</summary>
    public bool SetLocale(string? locale)
    {
        var next = Normalize(locale);
        if (next == _locale)
        {
            return false;
        }
        _locale = next;
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));
        LocaleChanged?.Invoke(this, EventArgs.Empty);
        return true;
    }

    /// <summary>The text of <paramref name="key"/>: this locale's, else Korean, else the key itself.</summary>
    public string Get(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return TryGet(_locale, key, out var text) || TryGet(DefaultLocale, key, out text) ? text : key;
    }

    /// <summary>Whether the reference locale defines <paramref name="key"/> (every locale does: codegen checks parity).</summary>
    public bool Has(string key) => TryGet(DefaultLocale, key, out _);

    /// <summary>The text of <paramref name="key"/> with each <c>{name}</c> replaced (numbers in this locale's culture).</summary>
    public string Format(string key, params (string Name, object? Value)[] values)
    {
        ArgumentNullException.ThrowIfNull(values);
        var text = Get(key);
        var culture = Culture;
        foreach (var (name, value) in values)
        {
            var shown = value switch
            {
                null => string.Empty,
                IFormattable formattable => formattable.ToString(null, culture),
                _ => value.ToString() ?? string.Empty,
            };
            text = text.Replace("{" + name + "}", shown, StringComparison.Ordinal);
        }
        return text;
    }

    /// <summary>
    /// The text for a code under <paramref name="prefix"/> (<c>unseal.error.</c> + <c>MISMATCH</c>), else
    /// <paramref name="fallbackKey"/>'s, else the code itself when no fallback is given.
    /// </summary>
    public string ForCode(string prefix, string? code, string? fallbackKey = null)
    {
        ArgumentNullException.ThrowIfNull(prefix);
        if (!string.IsNullOrEmpty(code) && Has(prefix + code))
        {
            return Get(prefix + code);
        }
        return fallbackKey is not null ? Get(fallbackKey) : code ?? string.Empty;
    }

    /// <summary>The name of a language in its own script (<c>common.lang*</c>: 한국어, English, 中文).</summary>
    public string LanguageName(string locale) => locale switch
    {
        "en_US" => Get("common.langEn"),
        "zh_CN" => Get("common.langZh"),
        _ => Get("common.langKo"),
    };

    private static string Normalize(string? locale) =>
        locale is not null && SupportedLocales.Contains(locale, StringComparer.Ordinal) ? locale : DefaultLocale;

    private bool TryGet(string locale, string key, out string text)
    {
        text = string.Empty;
        if (_catalog.TryGetValue(locale, out var dictionary) && dictionary.TryGetValue(key, out var value))
        {
            text = value;
            return true;
        }
        return false;
    }

    private static FrozenDictionary<string, FrozenDictionary<string, string>> LoadEmbedded()
    {
        var assembly = typeof(UnsealText).Assembly;
        var catalog = new Dictionary<string, FrozenDictionary<string, string>>(StringComparer.Ordinal);
        foreach (var locale in SupportedLocales)
        {
            using var stream = assembly.GetManifestResourceStream(ResourcePrefix + locale + ".json")
                ?? throw new InvalidOperationException($"Embedded locale {locale} is missing from {assembly.GetName().Name}.");
            using var document = JsonDocument.Parse(stream);
            var values = new Dictionary<string, string>(StringComparer.Ordinal);
            foreach (var property in document.RootElement.EnumerateObject())
            {
                if (property.Value.ValueKind == JsonValueKind.String)
                {
                    values[property.Name] = property.Value.GetString()!;
                }
            }
            catalog[locale] = values.ToFrozenDictionary(StringComparer.Ordinal);
        }
        return catalog.ToFrozenDictionary(StringComparer.Ordinal);
    }
}
