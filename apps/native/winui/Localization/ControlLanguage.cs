using System.Runtime.InteropServices;
using Hz46.Core.I18n;
using Hz46.WinUI.Services;

namespace Hz46.WinUI.Localization;

/// <summary>
/// The language of the strings WinUI controls carry themselves (the title bar's back and pane-toggle names, text box
/// menus, picker labels): the app's language rather than Windows', so a Korean screen does not read out English control
/// names. Controls fetch these strings as they load, so after a change the controls already on screen keep theirs until
/// the next launch.
/// </summary>
internal static class ControlLanguage
{
    public static void Follow(I18nService i18n)
    {
        Apply(i18n.CurrentLocale);
        i18n.LocaleChanged += (_, e) => Apply(e.Locale);
    }

    private static void Apply(string locale)
    {
        try
        {
            Microsoft.Windows.Globalization.ApplicationLanguages.PrimaryLanguageOverride = locale.Replace('_', '-');
        }
        catch (Exception ex) when (ex is ArgumentException or COMException)
        {
            AppTrace.Write("control-language-failed " + AppTrace.Describe(ex));
        }
    }
}
