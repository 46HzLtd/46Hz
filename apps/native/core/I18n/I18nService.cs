using System.ComponentModel;
using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using Hz46.Core.Safety;
using Hz46.Core.Session;

namespace Hz46.Core.I18n;

/// <summary>The UI locale changed (old and new locale ids).</summary>
public sealed class LocaleChangedEventArgs(string previousLocale, string locale) : EventArgs
{
    public string PreviousLocale { get; } = previousLocale;

    public string Locale { get; } = locale;
}

/// <summary>
/// Translator for the native client. <c>this[key]</c> is bindable: switching <see cref="CurrentLocale"/> raises
/// <see cref="PropertyChanged"/> for the indexer (<c>Item</c> for MAUI bindings, <c>Item[]</c> for WPF-style
/// listeners), so every <c>{i18n:Translate Key=…}</c> binding updates instantly. The locale is persisted in
/// <see cref="IPreferences"/>; the signed-in layer listens to <see cref="LocaleChanged"/> and sends
/// <c>PATCH /api/v1/session/preferences</c> (this service has no network dependency).
/// Missing keys render as the key itself (web parity).
/// </summary>
public sealed partial class I18nService : INotifyPropertyChanged
{
    /// <summary>Preference key holding the chosen locale id.</summary>
    public const string PreferenceKey = "hz46.locale";

    /// <summary>Indexer name MAUI bindings listen for.</summary>
    public const string IndexerPropertyName = "Item";

    /// <summary>Indexer name WPF-style bindings listen for.</summary>
    public const string IndexerPropertyNameWithBrackets = "Item[]";

    private readonly IPreferences? _preferences;
    private string _locale;

    /// <param name="preferences">Where the chosen locale is persisted (optional in tests).</param>
    /// <param name="catalog">The locale dictionaries (default: the embedded shared/locales).</param>
    /// <param name="systemCulture">Used for the first launch when nothing is persisted (default: the current UI culture).</param>
    public I18nService(IPreferences? preferences = null, LocaleCatalog? catalog = null, CultureInfo? systemCulture = null)
    {
        _preferences = preferences;
        Catalog = catalog ?? LocaleCatalog.Embedded;
        var saved = preferences?.Get(PreferenceKey);
        _locale = LocaleCatalog.IsSupported(saved)
            ? saved
            : ResolveFromCulture(systemCulture ?? CultureInfo.CurrentUICulture);
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>Raised after <see cref="CurrentLocale"/> changed (persisted already).</summary>
    public event EventHandler<LocaleChangedEventArgs>? LocaleChanged;

    public LocaleCatalog Catalog { get; }

    /// <summary>The supported locale ids in display order.</summary>
    public static IReadOnlyList<string> SupportedLocales => LocaleCatalog.SupportedLocales;

    /// <summary>
    /// <c>ko_KR</c>, <c>en_US</c> or <c>zh_CN</c>. Setting an unsupported value selects
    /// <see cref="LocaleCatalog.DefaultLocale"/> (the web's <c>normalizeLocale</c>; the staff-only <c>debug</c>
    /// locale does not exist in the native client).
    /// </summary>
    public string CurrentLocale
    {
        get => _locale;
        set => SetLocale(value);
    }

    /// <summary>Culture matching <see cref="CurrentLocale"/> (dates, numbers).</summary>
    public CultureInfo Culture => CultureFor(_locale);

    /// <summary>The translation of <paramref name="key"/> in <see cref="CurrentLocale"/>.</summary>
    public string this[string key] => Translate(key);

    /// <summary>Switches the locale; returns <c>true</c> when it changed.</summary>
    public bool SetLocale(string? locale)
    {
        var next = LocaleCatalog.IsSupported(locale) ? locale : LocaleCatalog.DefaultLocale;
        var previous = _locale;
        if (string.Equals(previous, next, StringComparison.Ordinal))
        {
            return false;
        }
        _locale = next;
        _preferences?.Set(PreferenceKey, next);
        OnPropertyChanged(nameof(CurrentLocale));
        OnPropertyChanged(nameof(Culture));
        OnPropertyChanged(IndexerPropertyName);
        OnPropertyChanged(IndexerPropertyNameWithBrackets);
        LocaleChanged?.Invoke(this, new LocaleChangedEventArgs(previous, next));
        return true;
    }

    public string Translate(string key) => Catalog.Translate(_locale, key);

    /// <summary>Translation with <c>{name}</c> placeholders (web <c>t(key, {name: value})</c>). Values are
    /// rendered with <see cref="Culture"/>.</summary>
    public string Format(string key, params (string Name, object? Value)[] replacements) =>
        Catalog.Translate(_locale, key, replacements.Select(r =>
            new KeyValuePair<string, string>(r.Name, Convert.ToString(r.Value, Culture) ?? string.Empty)));

    /// <summary>Translation with <c>{name}</c> placeholders, applied in enumeration order.</summary>
    public string Format(string key, IEnumerable<KeyValuePair<string, string>> replacements) =>
        Catalog.Translate(_locale, key, replacements);

    /// <summary>Web <c>formatTag</c>: <c>tag.&lt;slug&gt;</c> translation, else the cleaned tag.</summary>
    public string FormatTag(string tag) => FormatPrefixed(tag, "tag.", stripHashes: true);

    /// <summary>Web <c>formatToneFlag</c>: <c>flag.&lt;slug&gt;</c> translation, else the cleaned flag.</summary>
    public string FormatToneFlag(string flag) => FormatPrefixed(flag, "flag.", stripHashes: false);

    private string FormatPrefixed(string value, string prefix, bool stripHashes)
    {
        ArgumentNullException.ThrowIfNull(value);
        var clean = JsTrim(stripHashes ? value.TrimStart('#') : value);
        if (clean.Length == 0)
        {
            return value;
        }
        var key = prefix + Slug(clean);
        var translated = Translate(key);
        return translated != key ? translated : clean;
    }

    /// <summary><c>clean.toLowerCase().replace(/[\s-]+/g, "_")</c>.</summary>
    private static string Slug(string clean)
    {
        var lower = clean.ToLowerInvariant();
        var output = new StringBuilder(lower.Length);
        var inRun = false;
        foreach (var c in lower)
        {
            if (c == '-' || JsRegex.IsJsWhitespace(c))
            {
                if (!inRun)
                {
                    output.Append('_');
                    inRun = true;
                }
            }
            else
            {
                output.Append(c);
                inRun = false;
            }
        }
        return output.ToString();
    }

    private static string JsTrim(string value)
    {
        var start = 0;
        var end = value.Length;
        while (start < end && JsRegex.IsJsWhitespace(value[start]))
        {
            start++;
        }
        while (end > start && JsRegex.IsJsWhitespace(value[end - 1]))
        {
            end--;
        }
        return value[start..end];
    }

    /// <summary>The .NET culture for a locale id (<c>ko_KR</c> → <c>ko-KR</c>).</summary>
    public static CultureInfo CultureFor(string locale) =>
        CultureInfo.GetCultureInfo(LocaleCatalog.IsSupported(locale) ? locale.Replace('_', '-') : "ko-KR");

    /// <summary>First-launch locale from the device culture: <c>ko</c> / <c>en</c> / <c>zh</c> → that locale,
    /// anything else → <see cref="LocaleCatalog.DefaultLocale"/>.</summary>
    public static string ResolveFromCulture(CultureInfo culture)
    {
        ArgumentNullException.ThrowIfNull(culture);
        var language = culture.TwoLetterISOLanguageName.ToLowerInvariant();
        return language switch
        {
            "ko" => "ko_KR",
            "en" => "en_US",
            "zh" => "zh_CN",
            _ => LocaleCatalog.DefaultLocale,
        };
    }

    /// <summary>
    /// Web <c>resolveLocaleFromAcceptLanguage</c>: q-sorted (stable) language tags; the first entry's primary
    /// subtag ko/en/zh wins; otherwise the first supported entry in preference order; else the default.
    /// </summary>
    public static string ResolveFromAcceptLanguage(string? acceptLanguage)
    {
        if (string.IsNullOrEmpty(acceptLanguage))
        {
            return LocaleCatalog.DefaultLocale;
        }
        var entries = new List<(string Primary, double Q, int Index)>();
        var parts = acceptLanguage.Split(',');
        for (var i = 0; i < parts.Length; i++)
        {
            var part = parts[i].Trim();
            if (part.Length == 0)
            {
                continue;
            }
            var pieces = part.Split(';');
            var tag = pieces[0].Trim().ToLowerInvariant();
            if (tag.Length == 0 || tag == "*")
            {
                continue;
            }
            var q = 1.0;
            foreach (var parameter in pieces.Skip(1))
            {
                var trimmed = parameter.Trim();
                if (trimmed.StartsWith("q=", StringComparison.Ordinal) && TryParseJsFloat(trimmed[2..], out var parsed))
                {
                    q = Math.Clamp(parsed, 0, 1);
                }
            }
            if (q > 0)
            {
                entries.Add((tag.Split('-')[0], q, i));
            }
        }
        if (entries.Count == 0)
        {
            return LocaleCatalog.DefaultLocale;
        }
        var ordered = entries.OrderByDescending(e => e.Q).ThenBy(e => e.Index).ToList();
        foreach (var entry in ordered)
        {
            var mapped = entry.Primary switch
            {
                "ko" => "ko_KR",
                "en" => "en_US",
                "zh" => "zh_CN",
                _ => null,
            };
            if (mapped is not null)
            {
                return mapped;
            }
        }
        return LocaleCatalog.DefaultLocale;
    }

    /// <summary>JS <c>parseFloat</c> on the longest numeric prefix (NaN → false).</summary>
    private static bool TryParseJsFloat(string text, out double value)
    {
        var match = JsFloatPrefix().Match(text);
        if (match.Success && match.Length > 0)
        {
            return double.TryParse(match.Value, NumberStyles.Float, CultureInfo.InvariantCulture, out value);
        }
        value = double.NaN;
        return false;
    }

    [GeneratedRegex(@"^\s*[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?", RegexOptions.CultureInvariant)]
    private static partial Regex JsFloatPrefix();

    private void OnPropertyChanged(string propertyName) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(propertyName));
}
