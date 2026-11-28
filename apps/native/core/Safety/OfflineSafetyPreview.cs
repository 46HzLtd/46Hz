using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;

namespace Hz46.Core.Safety;

/// <summary>A kind of personal detail the offline redaction found (wire names are hz-ai's flagged terms).</summary>
public enum PiiCategory
{
    EmailAddress,
    ResidentRegistrationNumber,
    NationalId,
    CardNumber,
    PhoneNumber,
    BankAccount,
    MessagingHandle,
    PossibleName,
    Address,
}

/// <summary>Wire names (hz-ai <c>flagged_terms</c>) and locale keys of <see cref="PiiCategory"/>.</summary>
public static class PiiCategories
{
    private static readonly (PiiCategory Category, string Wire, string LabelKey)[] Table =
    [
        (PiiCategory.EmailAddress, "email address", LocaleKeys.SafetyPiiEmail),
        (PiiCategory.ResidentRegistrationNumber, "resident registration number", LocaleKeys.SafetyPiiResidentId),
        (PiiCategory.NationalId, "national ID", LocaleKeys.SafetyPiiNationalId),
        (PiiCategory.CardNumber, "card number", LocaleKeys.SafetyPiiCard),
        (PiiCategory.PhoneNumber, "phone number", LocaleKeys.SafetyPiiPhone),
        (PiiCategory.BankAccount, "bank account", LocaleKeys.SafetyPiiAccount),
        (PiiCategory.MessagingHandle, "messaging handle", LocaleKeys.SafetyPiiMessenger),
        (PiiCategory.PossibleName, "possible name", LocaleKeys.SafetyPiiName),
        (PiiCategory.Address, "address", LocaleKeys.SafetyPiiAddress),
    ];

    /// <summary>The stable English kind name used by hz-ai and the shared vectors.</summary>
    public static string WireName(PiiCategory category) => Find(category).Wire;

    /// <summary>Locale key of the user-facing label (<c>safety.pii.*</c>).</summary>
    public static string LabelKey(PiiCategory category) => Find(category).LabelKey;

    public static bool TryParse(string wireName, out PiiCategory category)
    {
        foreach (var entry in Table)
        {
            if (string.Equals(entry.Wire, wireName, StringComparison.Ordinal))
            {
                category = entry.Category;
                return true;
            }
        }
        category = default;
        return false;
    }

    private static (PiiCategory Category, string Wire, string LabelKey) Find(PiiCategory category) =>
        Table.First(entry => entry.Category == category);
}

/// <summary>Offline redaction of a text: the redacted copy and what was found, in order of first detection.</summary>
public sealed record OfflineAnonymization(string Text, IReadOnlyList<string> FlaggedTerms)
{
    public IReadOnlyList<PiiCategory> Categories { get; } =
        [.. FlaggedTerms.Select(term => PiiCategories.TryParse(term, out var c) ? (PiiCategory?)c : null).OfType<PiiCategory>()];

    public bool HasPii => FlaggedTerms.Count > 0;
}

/// <summary>
/// Advisory pre-send view of a letter. <see cref="Risk"/> is the crisis lexicon level of the raw text
/// (<see cref="RiskLevel.Normal"/> when nothing matched — which is NOT a clearance: the server decides).
/// </summary>
public sealed record OfflineSafetyAssessment(OfflineAnonymization Anonymization, RiskLevel Risk)
{
    public string RedactedText => Anonymization.Text;

    public IReadOnlyList<PiiCategory> PiiCategories => Anonymization.Categories;

    public bool HasPii => Anonymization.HasPii;

    /// <summary>HIGH or BLOCKED: offer the EXIT support page before sending.</summary>
    public bool IsCrisis => Risk is RiskLevel.High or RiskLevel.Blocked;

    /// <summary>Anything to tell the writer before sending.</summary>
    public bool HasWarnings => HasPii || Risk != RiskLevel.Normal;

    /// <summary>Locale key of the risk notice, or <c>null</c> for <see cref="RiskLevel.Normal"/>.</summary>
    public string? RiskNoticeKey => Risk switch
    {
        RiskLevel.High or RiskLevel.Blocked => LocaleKeys.SafetyPreviewCrisis,
        RiskLevel.Sensitive => LocaleKeys.SafetyPreviewSensitive,
        _ => null,
    };

    /// <summary>Locale keys of the PII category labels, in order of first detection.</summary>
    public IReadOnlyList<string> PiiLabelKeys => [.. PiiCategories.Select(Hz46.Core.Safety.PiiCategories.LabelKey)];
}

/// <summary>
/// On-device, advisory safety preview shown before a letter is sent: the Zero-PII redaction and the crisis lexicon
/// of <c>crates/hz-ai/src/offline</c>, ported rule for rule (the shared vectors in
/// <c>shared/fixtures/offline-safety-vectors.json</c> keep both ports identical). The server remains the
/// authority. Never logs the text.
/// </summary>
public sealed class OfflineSafetyPreview
{
    private readonly LocaleCatalog _catalog;

    public OfflineSafetyPreview(LocaleCatalog? catalog = null)
    {
        _catalog = catalog ?? LocaleCatalog.Embedded;
    }

    /// <summary>hz-ai <c>offline_locale</c>: <c>en*</c> → en_US, <c>zh*</c> → zh_CN, anything else → ko_KR.</summary>
    public static string OfflineLocale(string? language)
    {
        var lower = (language ?? string.Empty).Trim().ToLowerInvariant();
        return lower.StartsWith("en", StringComparison.Ordinal) ? "en_US"
            : lower.StartsWith("zh", StringComparison.Ordinal) ? "zh_CN"
            : "ko_KR";
    }

    /// <summary>Redaction plus crisis screen of <paramref name="text"/>; placeholders follow
    /// <paramref name="language"/> (a locale id or language tag).</summary>
    public OfflineSafetyAssessment Assess(string text, string? language)
    {
        ArgumentNullException.ThrowIfNull(text);
        return new OfflineSafetyAssessment(Anonymize(text, language), ScreenRisk(text));
    }

    /// <summary>hz-ai <c>anonymize_offline</c>.</summary>
    public OfflineAnonymization Anonymize(string text, string? language)
    {
        ArgumentNullException.ThrowIfNull(text);
        var locale = OfflineLocale(language);
        var (redacted, flagged) = PiiRedactor.Anonymize(
            text,
            key => _catalog.Translate(locale, "ai.offline.redacted." + key));
        return new OfflineAnonymization(redacted, flagged);
    }

    /// <summary>hz-ai <c>screen_risk_level</c>: the most severe lexicon level, or <c>null</c> (not a clearance).</summary>
    public static RiskLevel? ScreenRiskLevel(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return CrisisLexicon.ScreenLevel(text);
    }

    /// <summary><see cref="ScreenRiskLevel"/> with no match reported as <see cref="RiskLevel.Normal"/>.</summary>
    public static RiskLevel ScreenRisk(string text) => ScreenRiskLevel(text) ?? RiskLevel.Normal;

    /// <summary>
    /// Builds every pattern and runs each one once, so the compile and JIT of the compiled patterns
    /// (<see cref="JsRegex.Compile"/>) happen here and the first preview after start is as quick as the later ones.
    /// Call it off the UI thread at startup (<c>Task.Run</c>): it takes a noticeable moment on a slow phone.
    /// </summary>
    public static void WarmUp()
    {
        PiiRedactor.WarmUp();
        _ = PiiRedactor.Anonymize(WarmUpSample, static key => key);
        CrisisLexicon.WarmUp(WarmUpSample);
    }

    /// <summary>
    /// Everyday words that start the way the lexicon's terms start (Korean, English, Chinese) plus number, address,
    /// link and handle shapes, so every pattern reaches its full matcher (a pattern whose first characters never occur
    /// is rejected before its matcher runs, and that matcher would compile on the first real letter). It contains no
    /// crisis term; the redaction result is discarded.
    /// </summary>
    internal const string WarmUpSample =
        "죽순 해변 살구 테니스 폭포 총무 불꽃 자전거 극장 목요일 생일 사과 더위 세탁 뛰기 투표 손님 유자 학교 스키 성당 "
        + "강물 트럭 왕관 집안 협동. Kind help shop stay band mass exit grape sun end seed want wish take do bet able "
        + "assist rally my name call me. 杀价 伤心 暴雨 炸鸡 报纸 自行车 轻松 不错 想家 结果 活动 跳舞 割草 家人 跟着 创新 "
        + "受欢迎 性格 强大 霸气 校园 张先生. 010-1234-5678 02 123 4567 1234-5678-9012-3456 900101-1234567 a.b@example.com "
        + "@handle kakao ID handle https://www.instagram.com/x 서울시 강남구 테헤란로 12 101동 202호 Apt 3 12 Main Street "
        + "北京市 朝阳区 建国路 88号 김민수 씨 Kim.";
}
