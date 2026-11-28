using System.Globalization;
using Hz46.Core.I18n;
using Hz46.Core.ViewModels;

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

/// <summary>Diff segments → a FormattedString where changed runs are highlighted (theme-aware token colors).</summary>
public sealed class DiffToFormattedStringConverter : IValueConverter
{
    public object? Convert(object? value, Type targetType, object? parameter, CultureInfo culture)
    {
        var formatted = new FormattedString();
        if (value is not IEnumerable<DiffSegment> segments)
        {
            return formatted;
        }
        var dark = Application.Current?.RequestedTheme == AppTheme.Dark;
        var highlight = Token(dark ? "MutedDark" : "MutedLight");
        var changedInk = Token(dark ? "AccentDark" : "AccentLight");
        foreach (var segment in segments)
        {
            var span = new Span { Text = segment.Text };
            if (segment.IsChanged)
            {
                span.BackgroundColor = highlight;
                span.TextColor = changedInk;
                span.FontAttributes = FontAttributes.Bold;
                span.TextDecorations = segment.Kind == DiffKind.Removed ? TextDecorations.Strikethrough : TextDecorations.Underline;
            }
            formatted.Spans.Add(span);
        }
        return formatted;
    }

    public object ConvertBack(object? value, Type targetType, object? parameter, CultureInfo culture) => throw new NotSupportedException();

    private static Color? Token(string key) =>
        Application.Current?.Resources.TryGetValue(key, out var color) == true ? color as Color : null;
}

/// <summary>Compares an enum / value with the converter parameter (view-mode tabs).</summary>
public sealed class EqualsConverter : IValueConverter
{
    public object Convert(object? value, Type targetType, object? parameter, CultureInfo culture) =>
        value is not null && parameter is not null && string.Equals(value.ToString(), parameter.ToString(), StringComparison.Ordinal);

    public object ConvertBack(object? value, Type targetType, object? parameter, CultureInfo culture) => throw new NotSupportedException();
}
