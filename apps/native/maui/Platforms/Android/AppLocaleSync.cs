using Android.App;
using Android.Content;
using Android.OS;
using Hz46.Core.I18n;

namespace Hz46.Maui;

/// <summary>
/// Per-app language (Android 13+, API 33): the app's language picker and the system one (Settings, Apps, 46Hz,
/// Language; listed through res/xml/locales_config.xml) stay in step. A language chosen in the system settings wins at
/// start and while running (MainActivity handles the locale change without being recreated); a language chosen in the
/// app is handed to the system. Android 9 to 12 keep the in-app setting only.
/// </summary>
internal static class AppLocaleSync
{
    // App locale id, BCP 47 tag for the system, language subtag it is matched by.
    private static readonly (string Id, string Tag, string Language)[] Locales =
    [
        ("ko_KR", "ko-KR", "ko"),
        ("en_US", "en-US", "en"),
        ("zh_CN", "zh-CN", "zh"),
    ];

    private static I18nService? _i18n;

    public static void Initialize(I18nService i18n)
    {
        if (!OperatingSystem.IsAndroidVersionAtLeast(33) || _i18n is not null)
        {
            return;
        }
        _i18n = i18n;
        if (FromSystem() is { } chosen)
        {
            i18n.SetLocale(chosen);
        }
        else
        {
            ToSystem(i18n.CurrentLocale);
        }
        i18n.LocaleChanged += (_, e) => ToSystem(e.Locale);
    }

    /// <summary>The configuration changed (MainActivity): adopt a language picked in the system settings.</summary>
    public static void OnConfigurationChanged()
    {
        if (_i18n is { } i18n && FromSystem() is { } chosen && chosen != i18n.CurrentLocale)
        {
            i18n.SetLocale(chosen);
        }
    }

    private static LocaleManager? Manager =>
        OperatingSystem.IsAndroidVersionAtLeast(33)
            ? Android.App.Application.Context.GetSystemService(Context.LocaleService) as LocaleManager
            : null;

    private static string? FromSystem()
    {
        if (!OperatingSystem.IsAndroidVersionAtLeast(33) || Manager?.ApplicationLocales is not { IsEmpty: false } list)
        {
            return null;
        }
        var language = list.Get(0)?.Language;
        return Locales.FirstOrDefault(l => string.Equals(l.Language, language, StringComparison.OrdinalIgnoreCase)).Id;
    }

    private static void ToSystem(string locale)
    {
        if (!OperatingSystem.IsAndroidVersionAtLeast(33) || Manager is not { } manager)
        {
            return;
        }
        var tag = Locales.FirstOrDefault(l => l.Id == locale).Tag;
        if (tag is null || FromSystem() == locale)
        {
            return;
        }
        manager.ApplicationLocales = LocaleList.ForLanguageTags(tag);
    }
}
