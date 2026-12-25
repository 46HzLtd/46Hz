using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;

namespace Hz46.Tests.ViewModels;

/// <summary>Builders for API models with sensible defaults.</summary>
internal static class M
{
    public static readonly DateTimeOffset Now = new(2026, 11, 3, 10, 0, 0, TimeSpan.Zero);

    /// <summary>The version of the consent wording the bundled locales carry (what the onboarding screen sends).</summary>
    public static string ConsentVersion => LocaleCatalog.Embedded.Translate("ko_KR", LocaleKeys.OnboardingConsentVersion);

    /// <summary>An onboarding request as the onboarding screen sends it: with the consent to the processing of
    /// sensitive information and the version of its wording.</summary>
    public static OnboardRequest Onboard(ReplyType preferred = ReplyType.Comfort, OnboardAgeRange age = OnboardAgeRange.Adult,
        string? language = "ko_KR") => new()
    {
        AgeRange = age,
        ConsentVersion = ConsentVersion,
        Language = language,
        PreferredReplyType = preferred,
        SensitiveConsent = true,
    };

    /// <summary><c>GET /session/records</c> with one sealed, ordinary letter record unless told otherwise.</summary>
    public static MyRecordsResponse Records(IReadOnlyList<MyOriginRecord>? origins = null, IReadOnlyList<MySealedCopy>? sealedCopies = null,
        IReadOnlyList<MyProvision>? provisions = null, bool consented = true, bool truncated = false, string? contact = "privacy@46hz.kr") => new()
    {
        ConsentVersion = consented ? ConsentVersion : null,
        Contact = contact,
        OriginRetentionMonths = 3,
        Origins = origins ?? [OriginRecord("or-1")],
        OriginsTruncated = truncated,
        Provisions = provisions ?? [],
        SealedCopies = sealedCopies ?? [],
        SensitiveConsentAt = consented ? Now.AddDays(-2) : null,
        TroublingRetentionMonths = 12,
    };

    public static MyOriginRecord OriginRecord(string id, OriginTargetType type = OriginTargetType.Letter, string? letterId = "l1",
        OriginTier tier = OriginTier.Ordinary, bool isSealed = true) => new()
    {
        Client = "winui",
        CollectedAt = Now.AddHours(-3),
        Id = id,
        KeepUntil = Now.AddMonths(tier == OriginTier.Troubling ? 12 : 3),
        LetterId = letterId,
        OsFamily = OsFamily.Windows,
        Sealed = isSealed,
        TargetType = type,
        Tier = tier,
    };

    public static PublicConfig Config(int? letterMin = null, int? replyMin = null, int deliveryDelay = 0, bool sparks = true,
        bool china = false, string prefix = BuildDefaults.MigrationCodePrefix) => new()
    {
        Ai = new ConfigAi { Enabled = true, ReplyCoach = true, ResonanceMatch = false, WritingSparks = sparks },
        Brand = new ConfigBrand { Name = "46Hz", Tagline = "t", Title = "t", Version = "1" },
        Claiming = new ConfigClaiming { LeaseDurationMinutes = BuildDefaults.LeaseDurationMinutes },
        Delivery = new ConfigDelivery { DeliveryDelaySeconds = deliveryDelay },
        I18n = new ConfigI18n { DefaultLocale = "ko_KR", LocaleOptions = [], SupportedLocales = ["ko_KR", "en_US", "zh_CN"] },
        Resonance = new ConfigResonance
        {
            DefaultMaxReplies = BuildDefaults.DefaultMaxReplies,
            ExpandedMaxReplies = BuildDefaults.ExpandedMaxReplies,
            HarmonicLabels = [],
        },
        Session = new ConfigSession { CookieMaxAgeDays = 180, MigrationCodePrefix = prefix },
        Support = new ConfigSupport { EnableChinaSupportInfo = china },
        Theme = new ConfigTheme { DefaultTheme = "system", SupportedThemes = ["system", "light", "dark"] },
        Validation = ConfigValidation.Defaults with
        {
            LetterMin = letterMin ?? ConfigValidation.Defaults.LetterMin,
            ReplyMin = replyMin ?? ConfigValidation.Defaults.ReplyMin,
        },
    };

    public static UserProfile User(ReplyType preferred = ReplyType.Comfort) => new()
    {
        AgeRange = AgeRange.Adult,
        AnonymousHandle = "Letter ABCDE",
        CreatedAt = Now,
        HasMigrationCode = true,
        Id = "u1",
        Language = "ko_KR",
        PreferredReplyType = preferred,
        Suspended = false,
        SuspendedAt = null,
        ThemePreference = "system",
        TrustScore = 50,
    };

    public static MeResponse Me(UserProfile? user = null) => new()
    {
        AvailableLocales = [],
        Locale = "ko_KR",
        StaffRole = null,
        Theme = "system",
        User = user ?? User(),
    };

    public static LetterDraft Draft(string id = "d1", string raw = "제 이름은 홍길동이고 요즘 너무 힘들어요.", string processed = "제 이름은 [이름 비공개]이고 요즘 너무 힘들어요. 오늘은 누군가 제 이야기를 들어주면 좋겠어요.",
        bool routed = false, RiskLevel risk = RiskLevel.Normal) => new()
    {
        Analysis = new DraftAnalysis
        {
            AiMode = AiMode.OfflineFallback,
            Anonymization = new DraftAnonymization { FlaggedTerms = ["possible name", "학교", "possible name"] },
            Risk = new DraftRisk { Level = risk, PeerSafe = !routed, Reasons = [], SupportMessage = null },
        },
        CreatedAt = Now,
        DesiredReplyType = ReplyType.Comfort,
        EmotionTags = ["tired"],
        Id = id,
        Language = "ko_KR",
        MaxReplies = 7,
        ProcessedText = processed,
        RawText = raw,
        RiskLevel = risk,
        SafetyRouted = routed,
        SituationTags = ["work"],
        Status = LetterStatus.Draft,
    };

    public static ConfirmResponse Confirmed(string id = "d1", string processed = "text", bool routed = false) => new()
    {
        Letter = new ConfirmedLetter
        {
            Id = id,
            Masked = routed,
            ProcessedText = processed,
            RiskLevel = routed ? RiskLevel.High : RiskLevel.Normal,
            Status = routed ? LetterStatus.RoutedToSupport : LetterStatus.Pending,
        },
        Reprocessed = false,
        RoutedToSupport = routed,
    };

    public static InboxLetter InboxLetter(string id, string text, LetterStatus status = LetterStatus.Approved, long replies = 0) => new()
    {
        CreatedAt = Now,
        DesiredReplyType = ReplyType.Comfort,
        EmotionTags = ["lonely"],
        Id = id,
        Masked = false,
        MaxReplies = 7,
        ProcessedText = text,
        ReplyCount = replies,
        RiskLevel = RiskLevel.Normal,
        SituationTags = [],
        Status = status,
    };

    public static InboxResponse Inbox(params InboxLetter[] letters) => new()
    {
        Letters = letters,
        ReceivedReplies = [],
        SentReplies = [],
    };

    public static SentReplyDto SentReply(string id, string letterId) => new()
    {
        CoachedText = "천천히 해도 괜찮아요.",
        CreatedAt = Now,
        Id = id,
        LetterDesiredReplyType = ReplyType.Comfort,
        LetterId = letterId,
        Status = ReplyStatus.Pending,
    };

    public static PoolLetterDto PoolLetter(string id, string text = "막막한 마음이 들어요.") => new()
    {
        AvailableAt = Now,
        CreatedAt = Now,
        DesiredReplyType = ReplyType.JustBeingHeard,
        EmotionTags = ["uncertain"],
        HeldByMe = false,
        Id = id,
        Language = "ko_KR",
        MatchReason = null,
        MaxReplies = 7,
        ProcessedText = text,
        Recommended = false,
        ReplyCount = 1,
        RiskLevel = RiskLevel.Normal,
        SituationTags = [],
        Status = LetterStatus.Approved,
    };

    public static PoolResponse Pool(params PoolLetterDto[] letters) => new()
    {
        AiRanked = false,
        LeaseDurationMinutes = 15,
        Letters = letters,
        MatchReasons = new Dictionary<string, string>(),
        RecommendedIds = [],
    };

    public static ClaimLetter ClaimLetter(string id) => new()
    {
        DesiredReplyType = ReplyType.Comfort,
        EmotionTags = ["tired"],
        Id = id,
        Language = "ko_KR",
        MaxReplies = 7,
        ProcessedText = "요즘 너무 지쳐요.",
        SituationTags = [],
    };

    public static LeaseState Lease(string letterId, long remaining, MatchStatus status = MatchStatus.Offered) => new()
    {
        LeaseDurationMinutes = 15,
        LeaseExpiresAt = Now.AddSeconds(remaining),
        LeaseStartedAt = Now,
        LetterId = letterId,
        Refreshed = false,
        RemainingSeconds = remaining,
        Status = status,
    };

    public static ClaimResponse Claim(string letterId, long remaining = 900) => new()
    {
        Lease = Lease(letterId, remaining),
        Letter = ClaimLetter(letterId),
    };

    public static ReplyContextResponse Context(string letterId, LeaseState? lease) => new()
    {
        Lease = lease,
        LeaseDurationMinutes = 15,
        Letter = ClaimLetter(letterId),
        ReplyCount = 0,
    };

    public static CoachResponse Coach(string letterId, string text) => new()
    {
        AiMode = AiMode.Online,
        CoachedText = text + " (coached)",
        Flags = ["judgmental"],
        LetterId = letterId,
        Metrics = new ToneMetrics { Empathy = 0.8, Gentleness = 0.7, NonJudgmental = 0.9 },
        RawText = text,
        Reframings =
        [
            new ReplyReframing { Label = "w", Text = "warm version", Tone = ReframingTone.Warm },
            new ReplyReframing { Label = "l", Text = "listening version", Tone = ReframingTone.Listening },
            new ReplyReframing { Label = "g", Text = "grounding version", Tone = ReframingTone.Grounding },
        ],
        Suggestions = ["s1"],
    };

    /// <summary><c>POST /replies</c>'s answer. <paramref name="risk"/> picks the screen's result as the server routes it
    /// (HIGH: held and routed; BLOCKED: rejected and routed); <c>null</c> answers as a server from before reply
    /// screening (no risk, no <c>routedToSupport</c>).</summary>
    public static SubmitReplyResponse Submitted(string letterId, RiskLevel? risk = RiskLevel.Normal) => new()
    {
        Reply = new SubmittedReply
        {
            CoachedText = "c",
            CreatedAt = Now,
            Id = "r1",
            LetterId = letterId,
            RiskLevel = risk,
            Status = risk == RiskLevel.Blocked ? ReplyStatus.Rejected : ReplyStatus.Pending,
        },
        RoutedToSupport = risk is null ? null : risk is RiskLevel.High or RiskLevel.Blocked,
    };

    public static ResonanceState Resonance(long current = 2, int max = 7, bool canExpand = true, bool expanded = false) => new()
    {
        CanExpand = canExpand,
        Current = current,
        DefaultMaxReplies = 7,
        Expanded = expanded,
        ExpandedMaxReplies = 15,
        Fulfilled = current >= max,
        Max = max,
        NodeLabels = [.. Enumerable.Range(1, max).Select(i => $"{i * 7.83:0.##}Hz")],
    };

    public static ReplyView Reply(string id, bool mine = false, bool feedback = false) => new()
    {
        CoachedText = "따뜻한 답장이에요.",
        CreatedAt = Now,
        DeliveredAt = Now,
        FeedbackGiven = feedback,
        Id = id,
        IsMine = mine,
        Status = ReplyStatus.Approved,
    };

    public static CommentView Comment(string id, bool canDelete = true) => new()
    {
        CanDelete = canDelete,
        Content = "이 문장이 좋았어요.",
        CreatedAt = Now,
        Id = id,
        IsMine = true,
        SelectedText = "천천히",
    };

    public static LetterDetailResponse Detail(string id, bool author = true, ResonanceState? resonance = null,
        IReadOnlyList<ReplyView>? replies = null, IReadOnlyList<CommentView>? comments = null) => new()
    {
        AvailableAt = Now,
        Comments = comments ?? [],
        CreatedAt = Now,
        DesiredReplyType = ReplyType.Comfort,
        EmotionTags = ["lonely"],
        Id = id,
        IsAuthor = author,
        Language = "ko_KR",
        Masked = false,
        MaxReplies = 7,
        ProcessedText = "정돈된 편지예요.",
        RawText = author ? "원래 편지예요." : null,
        Replies = replies ?? [],
        Resonance = resonance ?? Resonance(),
        RiskLevel = RiskLevel.Normal,
        SituationTags = [],
        Status = LetterStatus.Approved,
    };

    public static AdminLetterItem AdminLetter(string id, RiskLevel risk) => new()
    {
        ActiveReplyCount = 0,
        AuthorHandle = "Letter X",
        AuthorTrustScore = 50,
        AvailableAt = Now,
        CreatedAt = Now,
        DesiredReplyType = ReplyType.Comfort,
        EmotionTags = [],
        Id = id,
        Language = "ko_KR",
        MaxReplies = 7,
        ProcessedText = "검토가 필요한 편지",
        ReplyCount = 0,
        RiskLevel = risk,
        SituationTags = [],
        Status = LetterStatus.Pending,
    };
}
