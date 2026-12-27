using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Support;

namespace Hz46.Core.ViewModels;

internal static class LetterPresentation
{
    public static string LengthHint(I18nService i18n, ServerConfigService config, string text)
    {
        var count = text.Trim().Length;
        if (count < config.LetterMin)
        {
            return i18n.Format(LocaleKeys.WriteErrorTooShort, ("min", config.LetterMin), ("current", count),
                ("remaining", config.LetterMin - count));
        }
        return count > config.LetterMax
            ? i18n.Format(LocaleKeys.WriteErrorTooLong, ("max", config.LetterMax), ("current", count),
                ("excess", count - config.LetterMax))
            : string.Empty;
    }

    /// <summary>When staff read letters and replies; <c>null</c> when the server does not say.</summary>
    public static string? ReadingHours(I18nService i18n, ServerConfigService config) =>
        ReadingHoursText.For(i18n, config.Current?.Delivery.ReadingHours, DateTimeOffset.Now, TimeZoneInfo.Local);

    public static string Trust(I18nService i18n, ServerConfigService config)
    {
        var lines = new List<string> { i18n[LocaleKeys.TrustPointWhoBody], i18n[LocaleKeys.TrustPointMaskedBody] };
        if (config.OperatorName is { } name)
        {
            lines.Add($"{i18n[LocaleKeys.TrustOperatorLabel]} · {name}");
        }
        else
        {
            lines.Add(i18n.Format(LocaleKeys.TrustOperatorFallback, ("brand", config.BrandName)));
        }
        if (config.OfficerName is { } officer)
        {
            lines.Add($"{i18n[LocaleKeys.TrustOfficerLabel]} · {officer}");
        }
        if (config.PrivacyContact is { } contact)
        {
            lines.Add($"{i18n[LocaleKeys.TrustContactLabel]} · {contact}");
        }
        lines.Add(config.StaffAccessLogRetentionMonths is > 0 and var months
            ? i18n.Format(LocaleKeys.TrustPointAuditBodyWithMonths, ("months", months))
            : i18n[LocaleKeys.TrustPointAuditBody]);
        return string.Join("\n\n", lines);
    }
}

/// <summary>Per visible item. A translation never replaces the source used for the vault.</summary>
public sealed partial class TranslationViewModel : LocalizedObject
{
    private readonly HzApiClient? _api;
    private readonly string _id;
    private readonly TranslationTargetType _type;
    private readonly string _original;
    private string? _translated;

    public TranslationViewModel(I18nService i18n, string original, HzApiClient? api = null, string id = "",
        TranslationTargetType type = TranslationTargetType.Letter, ContentTranslationView? cached = null) : base(i18n)
    {
        _original = original;
        _api = api;
        _id = id;
        _type = type;
        _translated = string.IsNullOrWhiteSpace(cached?.TranslatedText) ? null : cached.TranslatedText;
        ShowingTranslation = _translated is not null;
    }

    public bool Available => _api is not null || _translated is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(DisplayText), nameof(ActionText))]
    public partial bool ShowingTranslation { get; private set; }

    [ObservableProperty]
    public partial string? Failure { get; private set; }

    public string DisplayText => ShowingTranslation && _translated is not null ? _translated : _original;

    public string ActionText => T(ShowingTranslation ? LocaleKeys.TranslationShowOriginal
        : _translated is null ? LocaleKeys.TranslationTranslateButton : LocaleKeys.TranslationShowTranslation);

    [RelayCommand]
    private async Task ToggleAsync()
    {
        if (_translated is not null)
        {
            ShowingTranslation = !ShowingTranslation;
            return;
        }
        if (_api is null) return;

        Failure = null;
        try
        {
            var result = await _api.TranslateAsync(new TranslateContentRequest
            {
                TargetId = _id,
                TargetType = _type,
                TargetLocale = I18n.CurrentLocale,
            });
            if (!string.IsNullOrWhiteSpace(result.Translation?.TranslatedText))
            {
                _translated = result.Translation.TranslatedText;
                ShowingTranslation = true;
                return;
            }
        }
        catch (ApiException)
        {
            // Leave the original readable and the action available for retry.
        }
        Failure = T(LocaleKeys.TranslationUnavailable);
    }
}
