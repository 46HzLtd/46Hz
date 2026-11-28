using System.ComponentModel;
using System.Globalization;
using System.Text.RegularExpressions;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;

namespace Hz46.Tests.I18n;

public sealed partial class I18nServiceTests
{
    private static readonly string[] Locales = ["ko_KR", "en_US", "zh_CN"];

    [GeneratedRegex(@"\{[A-Za-z0-9_]+\}")]
    private static partial Regex Placeholder();

    [GeneratedRegex(@"Translate Key=([A-Za-z0-9_.\-]+)")]
    private static partial Regex XamlTranslateKey();

    private static LocaleCatalog Tiny() => LocaleCatalog.FromDictionaries(new Dictionary<string, IReadOnlyDictionary<string, string>>
    {
        ["ko_KR"] = new Dictionary<string, string>
        {
            ["greet"] = "안녕하세요, {name}님",
            ["only.ko"] = "한국어만",
            ["count"] = "{count}개 중 {count}",
        },
        ["en_US"] = new Dictionary<string, string> { ["greet"] = "Hello, {name}", ["count"] = "{count} of {total}" },
        ["zh_CN"] = new Dictionary<string, string> { ["greet"] = "你好，{name}" },
    });

    [Fact]
    public void Every_locale_key_constant_resolves_in_all_three_locales()
    {
        var catalog = LocaleCatalog.Embedded;
        Assert.Equal(LocaleKeys.Count, LocaleKeys.All.Count);
        foreach (var locale in Locales)
        {
            var missing = LocaleKeys.All.Where(key => !catalog.TryGetTemplate(locale, key, out var text) || string.IsNullOrWhiteSpace(text)).ToList();
            Assert.True(missing.Count == 0, $"{locale} lacks {string.Join(", ", missing.Take(10))}");
            Assert.Equal(LocaleKeys.Count, catalog.GetKeys(locale).Count);
            var service = new I18nService(catalog: catalog) { CurrentLocale = locale };
            Assert.All(LocaleKeys.All, key => Assert.NotEqual(key, service[key]));
        }
    }

    [Fact]
    public void Every_key_uses_the_same_placeholders_in_every_locale()
    {
        var catalog = LocaleCatalog.Embedded;
        foreach (var key in LocaleKeys.All)
        {
            catalog.TryGetTemplate("ko_KR", key, out var reference);
            var expected = Placeholder().Matches(reference!).Select(m => m.Value).ToHashSet();
            foreach (var locale in Locales.Skip(1))
            {
                catalog.TryGetTemplate(locale, key, out var text);
                Assert.True(expected.SetEquals(Placeholder().Matches(text!).Select(m => m.Value)), $"{locale} {key}");
            }
        }
    }

    [Fact]
    public void Xaml_translate_bindings_only_use_keys_without_placeholders()
    {
        // {i18n:Translate Key=…} cannot fill {placeholders}: copy that takes values is bound to a view-model property
        // that formats it (for example the reply caps and the claim lease from the server).
        var app = Path.Combine(RepoRoot(), "apps", "native", "maui");
        string[] skipped = [$"{Path.DirectorySeparatorChar}bin{Path.DirectorySeparatorChar}", $"{Path.DirectorySeparatorChar}obj{Path.DirectorySeparatorChar}"];
        var uses = Directory.EnumerateFiles(app, "*.xaml", SearchOption.AllDirectories)
            .Where(path => !skipped.Any(part => path.Contains(part, StringComparison.Ordinal)))
            .SelectMany(path => XamlTranslateKey().Matches(File.ReadAllText(path)).Select(m => (File: Path.GetFileName(path), Key: m.Groups[1].Value)))
            .ToList();
        Assert.NotEmpty(uses);
        var offenders = uses
            .Where(use => !LocaleCatalog.Embedded.TryGetTemplate("ko_KR", use.Key, out var text) || Placeholder().IsMatch(text!))
            .Select(use => $"{use.File}: {use.Key}")
            .ToList();
        Assert.Empty(offenders);
    }

    [Fact]
    public void Embedded_resources_are_the_linked_shared_locale_files()
    {
        var repoLocales = Path.Combine(RepoRoot(), "shared", "locales");
        foreach (var locale in Locales)
        {
            using var stream = File.OpenRead(Path.Combine(repoLocales, locale + ".json"));
            var onDisk = LocaleCatalog.ParseLocaleJson(stream);
            Assert.Equal(onDisk.Count, LocaleCatalog.Embedded.GetKeys(locale).Count);
            foreach (var (key, value) in onDisk)
            {
                Assert.True(LocaleCatalog.Embedded.TryGetTemplate(locale, key, out var embedded));
                Assert.Equal(value, embedded);
            }
        }
    }

    [Fact]
    public void Translate_falls_back_to_korean_then_to_the_key()
    {
        var catalog = Tiny();
        Assert.Equal("한국어만", catalog.Translate("en_US", "only.ko"));
        Assert.Equal("missing.key", catalog.Translate("en_US", "missing.key"));
        Assert.Equal("greet", catalog.Translate(LocaleCatalog.DebugLocale, "greet"));
        Assert.Equal("안녕하세요, {name}님", catalog.Translate("fr_FR", "greet"));
        var service = new I18nService(catalog: catalog, systemCulture: CultureInfo.GetCultureInfo("en-US"));
        Assert.Equal("missing.key", service["missing.key"]);
    }

    [Fact]
    public void Format_replaces_placeholders_like_the_web_translator()
    {
        var service = new I18nService(catalog: Tiny(), systemCulture: CultureInfo.GetCultureInfo("ko-KR"));
        Assert.Equal("안녕하세요, 하늘님", service.Format("greet", ("name", "하늘")));
        // Every occurrence is replaced; unknown names are ignored; unreplaced placeholders stay.
        Assert.Equal("3개 중 3", service.Format("count", ("count", 3), ("unused", "x")));
        service.CurrentLocale = "en_US";
        Assert.Equal("1234 of {total}", service.Format("count", ("count", 1234)));
        // Sequential: a value containing a later placeholder is itself replaced (JS replaceAll chain).
        KeyValuePair<string, string>[] chained = [new("count", "{total}"), new("total", "9")];
        Assert.Equal("9 of 9", service.Format("count", chained));
        Assert.Equal("Hello, ", service.Format("greet", ("name", null)));
        // Real keys with placeholders.
        Assert.Equal("12 / 40자 이상",
            new I18nService(systemCulture: CultureInfo.GetCultureInfo("ko-KR")).Format(LocaleKeys.WriteCounter, ("current", 12), ("min", 40)));
    }

    [Fact]
    public void Switching_the_locale_notifies_indexer_bindings_and_persists_it()
    {
        var preferences = new InMemoryPreferences();
        var service = new I18nService(preferences, systemCulture: CultureInfo.GetCultureInfo("ko-KR"));
        Assert.Equal("ko_KR", service.CurrentLocale);
        var korean = service[LocaleKeys.ResourcesTitle];

        var changed = new List<string?>();
        LocaleChangedEventArgs? localeChanged = null;
        service.PropertyChanged += (_, e) => changed.Add(e.PropertyName);
        service.LocaleChanged += (_, e) => localeChanged = e;

        Assert.True(service.SetLocale("en_US"));
        Assert.Equal("en_US", service.CurrentLocale);
        Assert.NotEqual(korean, service[LocaleKeys.ResourcesTitle]);
        Assert.Contains(I18nService.IndexerPropertyName, changed);
        Assert.Contains(I18nService.IndexerPropertyNameWithBrackets, changed);
        Assert.Contains(nameof(I18nService.CurrentLocale), changed);
        Assert.Equal("en-US", service.Culture.Name);
        Assert.Equal(("ko_KR", "en_US"), (localeChanged!.PreviousLocale, localeChanged.Locale));
        Assert.Equal("en_US", preferences.Get(I18nService.PreferenceKey));

        changed.Clear();
        Assert.False(service.SetLocale("en_US"));
        Assert.Empty(changed);

        // Unsupported values (including the staff-only debug locale) select the default.
        service.CurrentLocale = "debug";
        Assert.Equal("ko_KR", service.CurrentLocale);
        service.CurrentLocale = "zh_CN";

        var restored = new I18nService(preferences, systemCulture: CultureInfo.GetCultureInfo("en-US"));
        Assert.Equal("zh_CN", restored.CurrentLocale);
    }

    [Theory]
    [InlineData("ko-KR", "ko_KR")]
    [InlineData("en-GB", "en_US")]
    [InlineData("zh-TW", "zh_CN")]
    [InlineData("zh-Hans-CN", "zh_CN")]
    [InlineData("ja-JP", "ko_KR")]
    [InlineData("", "ko_KR")]
    public void First_launch_locale_follows_the_device_culture(string culture, string expected)
    {
        var service = new I18nService(new InMemoryPreferences(), systemCulture: CultureInfo.GetCultureInfo(culture));
        Assert.Equal(expected, service.CurrentLocale);
    }

    [Theory]
    [InlineData(null, "ko_KR")]
    [InlineData("", "ko_KR")]
    [InlineData("en-US,en;q=0.9", "en_US")]
    [InlineData("zh-TW,zh;q=0.9,en;q=0.5", "zh_CN")]
    [InlineData("ja-JP,ja;q=0.9,en;q=0.8,ko;q=0.7", "en_US")]
    [InlineData("ja-JP,ko;q=0.9,en;q=0.8", "ko_KR")]
    [InlineData("fr;q=0.9,en;q=0", "ko_KR")]
    [InlineData("en;q=0.5,zh;q=0.5", "en_US")]
    [InlineData("en;q=0.4,zh;q=0.8", "zh_CN")]
    [InlineData("*,de", "ko_KR")]
    [InlineData("en;q=abc,zh;q=0.9", "en_US")]
    [InlineData("de;q=2,zh;q=0.9", "zh_CN")]
    public void Accept_language_resolution_matches_the_web(string? header, string expected) =>
        Assert.Equal(expected, I18nService.ResolveFromAcceptLanguage(header));

    [Fact]
    public void Tags_and_tone_flags_translate_with_the_web_slug_rules()
    {
        var service = new I18nService(systemCulture: CultureInfo.GetCultureInfo("ko-KR"));
        Assert.Equal(service["tag.anxious"], service.FormatTag("#Anxious"));
        Assert.Equal(service["tag.burnout"], service.FormatTag("##burnout "));
        // Web parity: /^#+/ only strips hashes at the very start, before trimming.
        Assert.Equal("##burnout", service.FormatTag("  ##burnout "));
        Assert.Equal("Something New", service.FormatTag("#Something New"));
        Assert.Equal("##", service.FormatTag("##"));
        Assert.Equal(service["flag.too_advice_heavy"], service.FormatToneFlag("too-advice heavy"));
        Assert.Equal("unknown flag", service.FormatToneFlag(" unknown flag "));
    }

    [Fact]
    public void Property_changed_raises_for_bindings_with_the_maui_indexer_name()
    {
        // MAUI binding expressions listen for "Item" (no brackets) on indexer paths.
        var service = new I18nService(systemCulture: CultureInfo.GetCultureInfo("ko-KR"));
        var names = new List<string?>();
        ((INotifyPropertyChanged)service).PropertyChanged += (_, e) => names.Add(e.PropertyName);
        service.CurrentLocale = "zh_CN";
        Assert.Equal("Item", I18nService.IndexerPropertyName);
        Assert.Contains("Item", names);
    }

    internal static string RepoRoot()
    {
        var directory = new DirectoryInfo(AppContext.BaseDirectory);
        while (directory is not null && !File.Exists(Path.Combine(directory.FullName, "Cargo.toml")))
        {
            directory = directory.Parent;
        }
        return directory?.FullName ?? throw new InvalidOperationException("Repository root not found.");
    }
}
