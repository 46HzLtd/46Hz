using System.Globalization;
using Hz46.Core.I18n;

namespace Hz46.Maui.Localization;

/// <summary>
/// <c>{i18n:Translate Key=write.title}</c>: a one-way binding to <c>I18nService.CurrentLocale</c> whose converter
/// returns the translation of <see cref="Key"/>, so every string updates instantly when the locale changes. (An
/// indexer path such as <c>[write.title]</c> cannot be used: binding paths split on dots.)
/// </summary>
[ContentProperty(nameof(Key))]
[AcceptEmptyServiceProvider]
public sealed class TranslateExtension : IMarkupExtension<BindingBase>
{
    /// <summary>Set once at startup (MauiProgram).</summary>
    public static I18nService? Service { get; set; }

    public string Key { get; set; } = string.Empty;

    public BindingBase ProvideValue(IServiceProvider serviceProvider)
    {
        var service = Service ?? throw new InvalidOperationException("I18nService is not initialized.");
        return new Binding(nameof(I18nService.CurrentLocale), BindingMode.OneWay, new KeyConverter(service, Key), source: service);
    }

    object IMarkupExtension.ProvideValue(IServiceProvider serviceProvider) => ProvideValue(serviceProvider);

    private sealed class KeyConverter(I18nService service, string key) : IValueConverter
    {
        public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture) => service[key];

        public object ConvertBack(object? value, Type targetType, object? parameter, CultureInfo culture) => throw new NotSupportedException();
    }
}

/// <summary>Inverts a bool.</summary>
public sealed class NotConverter : IValueConverter
{
    public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture) => value is not true;

    public object ConvertBack(object? value, Type targetType, object? parameter, CultureInfo culture) => value is not true;
}

/// <summary><c>true</c> when the value is a non-empty string / non-null object.</summary>
public sealed class HasValueConverter : IValueConverter
{
    public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture) =>
        value switch
        {
            null => false,
            string s => !string.IsNullOrWhiteSpace(s),
            System.Collections.ICollection c => c.Count > 0,
            _ => true,
        };

    public object ConvertBack(object? value, Type targetType, object? parameter, CultureInfo culture) => throw new NotSupportedException();
}
