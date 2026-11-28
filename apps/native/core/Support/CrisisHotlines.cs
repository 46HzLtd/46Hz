using Hz46.Core.Generated;
using Hz46.Core.Localization;

namespace Hz46.Core.Support;

/// <summary>
/// The crisis hotlines bundled with the app, so the EXIT page works fully offline. Mirrors
/// <c>hz_core::resources::CRISIS_HOTLINES</c> exactly (same ids, numbers, order and locale keys). Strict
/// geographic boundary: Republic of Korea and Mainland China only.
/// </summary>
public static class CrisisHotlines
{
    /// <summary>Every bundled hotline: KR first, then CN.</summary>
    public static IReadOnlyList<CrisisHotline> All { get; } =
    [
        Kr("kr-109", "109", LocaleKeys.ResourcesHotlineTitle109, LocaleKeys.ResourcesHotlineSubtitle109,
            LocaleKeys.ResourcesHotlineHours109, LocaleKeys.ResourcesHotlineDesc109, primary: true),
        Kr("kr-1393", "1393", LocaleKeys.ResourcesHotlineTitle1393, LocaleKeys.ResourcesHotlineSubtitle1393,
            LocaleKeys.ResourcesHotlineHours1393, LocaleKeys.ResourcesHotlineDesc1393),
        Kr("kr-1577-0199", "1577-0199", LocaleKeys.ResourcesHotlineTitle1577, LocaleKeys.ResourcesHotlineSubtitle1577,
            LocaleKeys.ResourcesHotlineHours1577, LocaleKeys.ResourcesHotlineDesc1577),
        Kr("kr-1388", "1388", LocaleKeys.ResourcesHotlineTitle1388, LocaleKeys.ResourcesHotlineSubtitle1388,
            LocaleKeys.ResourcesHotlineHours1388, LocaleKeys.ResourcesHotlineDesc1388),
        Kr("kr-1588-9191", "1588-9191", LocaleKeys.ResourcesHotlineTitle9191, LocaleKeys.ResourcesHotlineSubtitle9191,
            LocaleKeys.ResourcesHotlineHours9191, LocaleKeys.ResourcesHotlineDesc9191),
        Kr("kr-1588-5644", "1588-5644", LocaleKeys.ResourcesHotlineTitleBbb, LocaleKeys.ResourcesHotlineSubtitleBbb,
            LocaleKeys.ResourcesHotlineHoursBbb, LocaleKeys.ResourcesHotlineDescBbb),
        Cn("cn-400", "400-161-9995", LocaleKeys.ResourcesHotlineTitleCN400, LocaleKeys.ResourcesHotlineSubtitleCN400,
            LocaleKeys.ResourcesHotlineHoursCN400, LocaleKeys.ResourcesHotlineDescCN, primary: true),
        Cn("cn-12355", "12355", LocaleKeys.ResourcesHotlineTitleCN12355, LocaleKeys.ResourcesHotlineSubtitleCN12355,
            LocaleKeys.ResourcesHotlineHoursCN12355, LocaleKeys.ResourcesHotlineDescCN12355),
        Cn("cn-010", "010-82951332", LocaleKeys.ResourcesHotlineTitleCN800, LocaleKeys.ResourcesHotlineSubtitleCN800,
            LocaleKeys.ResourcesHotlineHoursCN800, LocaleKeys.ResourcesHotlineDescCN800),
    ];

    /// <summary>
    /// Hotlines for the EXIT page: CN lines only when <c>config/public.support.enableChinaSupportInfo</c> is on
    /// (pass <c>false</c> while the config is unknown — the offline default).
    /// </summary>
    public static IReadOnlyList<CrisisHotline> Visible(bool enableChinaSupportInfo) =>
        [.. All.Where(h => enableChinaSupportInfo || h.Region == CrisisRegion.Kr)];

    /// <summary>The two hero quick-call lines (web parity): 109, then 400-161-9995 when China support is on,
    /// else 1393.</summary>
    public static IReadOnlyList<CrisisHotline> QuickCall(bool enableChinaSupportInfo) =>
        [ById("kr-109"), ById(enableChinaSupportInfo ? "cn-400" : "kr-1393")];

    public static CrisisHotline ById(string id) =>
        All.FirstOrDefault(h => string.Equals(h.Id, id, StringComparison.Ordinal))
        ?? throw new KeyNotFoundException($"No bundled hotline {id}.");

    /// <summary>The <c>tel:</c> URI for a native dialer (digits only).</summary>
    public static Uri TelUri(CrisisHotline hotline)
    {
        ArgumentNullException.ThrowIfNull(hotline);
        if (hotline.Tel.Length == 0 || !hotline.Tel.All(char.IsAsciiDigit))
        {
            throw new ArgumentException("A hotline dial string must be ASCII digits.", nameof(hotline));
        }
        return new Uri("tel:" + hotline.Tel, UriKind.Absolute);
    }

    /// <summary>Every locale key a hotline row renders (title, subtitle, hours, description, region).</summary>
    public static IEnumerable<string> LocaleKeysOf(CrisisHotline hotline)
    {
        ArgumentNullException.ThrowIfNull(hotline);
        yield return hotline.TitleKey;
        yield return hotline.SubtitleKey;
        yield return hotline.HoursKey;
        yield return hotline.DescriptionKey;
        yield return hotline.RegionLabelKey;
    }

    private static CrisisHotline Kr(string id, string number, string title, string subtitle, string hours,
        string description, bool primary = false) =>
        Make(id, number, CrisisRegion.Kr, LocaleKeys.ResourcesRegionKR, title, subtitle, hours, description, primary);

    private static CrisisHotline Cn(string id, string number, string title, string subtitle, string hours,
        string description, bool primary = false) =>
        Make(id, number, CrisisRegion.Cn, LocaleKeys.ResourcesRegionCN, title, subtitle, hours, description, primary);

    private static CrisisHotline Make(string id, string number, CrisisRegion region, string regionLabel, string title,
        string subtitle, string hours, string description, bool primary) => new()
    {
        Id = id,
        Number = number,
        Tel = number.Replace("-", string.Empty, StringComparison.Ordinal),
        Region = region,
        TitleKey = title,
        SubtitleKey = subtitle,
        HoursKey = hours,
        DescriptionKey = description,
        RegionLabelKey = regionLabel,
        Primary = primary,
    };
}
