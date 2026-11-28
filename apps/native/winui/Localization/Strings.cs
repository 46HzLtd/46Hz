using System.ComponentModel;
using Hz46.Core.I18n;

namespace Hz46.WinUI.Localization;

/// <summary>
/// Every locale key of shared/locales as a bindable property: <c>{x:Bind Strings.LetterTitle, Mode=OneWay}</c>. The
/// properties are generated (Strings.g.cs, npm run codegen); this half raises a change for all of them when the language
/// changes, so the whole UI re-renders in place without rebuilding any control.
/// </summary>
public sealed partial class Strings : INotifyPropertyChanged
{
    private readonly I18nService _i18n;

    public Strings(I18nService i18n)
    {
        _i18n = i18n;
        _i18n.LocaleChanged += (_, _) => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    private string Get(string key) => _i18n[key];
}
