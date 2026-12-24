using System.Globalization;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.Vault;

namespace Hz46.Core.ViewModels;

/// <summary>A server event delivered on the UI thread (pool / inbox / composer / letter detail subscribe).</summary>
public sealed record HzEventMessage(HzEvent Event);

/// <summary>A letter was confirmed (the editor clears its text).</summary>
public sealed record LetterSubmittedMessage(string LetterId);

/// <summary>The user left this letterbox on purpose (logout, deletion). Both apps keep the main screens alive between
/// visits, so what those still hold of the person (an unsent letter, their letters) goes: the next letterbox opened on
/// this device may be somebody else's. Not sent when a session merely expired: the unsent letter waits for its writer.</summary>
public sealed record LetterboxLeftMessage;

/// <summary>The person consented to the wording the server asks for (<see cref="ConsentViewModel"/>). What was refused for
/// want of it can go on: a screen drops the error that said so, and shows the profile of now.</summary>
public sealed record ConsentRenewedMessage(UserProfile Profile);

/// <summary>
/// Locale keys derived from generated enums. <c>Unrecognized</c>, a value a newer server sent that this build does not
/// know, has a neutral label.
/// </summary>
public static class LabelKeys
{
    public static string Of(ReplyType type) =>
        type == ReplyType.Unrecognized ? LocaleKeys.ReplyTypeUnrecognized : "replyType." + WireEnum.ToWire(type);

    public static string Of(LetterStatus status) =>
        status == LetterStatus.Unrecognized ? LocaleKeys.StatusUnrecognized : "status." + WireEnum.ToWire(status);

    /// <summary>The notice a masked letter shows instead of its text. A letter of the counselor pool (someone aged 14
    /// to 17) says that a counselor reads it, never the peer or moderation wording, which would sit right above a
    /// counselor's reply. A peer letter still waiting for review has not been routed away from peers (yet), so it says
    /// that it waits. An absent pool (an older server) or one this build does not know reads as the peer pool.</summary>
    public static string MaskedNotice(LetterStatus status, LetterPool? pool) => pool == LetterPool.Counselor
        ? status == LetterStatus.Pending ? LocaleKeys.LetterMaskedCounselorPending : LocaleKeys.LetterMaskedCounselor
        : status == LetterStatus.Pending ? LocaleKeys.LetterMaskedPending : LocaleKeys.LetterMasked;

    public static string Of(RiskLevel risk) =>
        risk == RiskLevel.Unrecognized ? LocaleKeys.StatusUnrecognized : "status." + WireEnum.ToWire(risk);

    public static string Of(ReplyStatus status) =>
        status == ReplyStatus.Unrecognized ? LocaleKeys.StatusUnrecognized : "status." + WireEnum.ToWire(status);

    /// <summary>A stored age range. A value this build does not know (a newer server's) is "unknown", never "adult".</summary>
    public static string Of(AgeRange age) => age switch
    {
        AgeRange.Under18 => LocaleKeys.AgeUnder18,
        AgeRange.Adult => LocaleKeys.AgeAdult,
        _ => LocaleKeys.AgeUnknown,
    };

    /// <summary>An age choice at onboarding (request only: "under 14" is never stored and never sent).</summary>
    public static string Of(OnboardAgeRange age) => age switch
    {
        OnboardAgeRange.Under14 => LocaleKeys.AgeUnder14,
        OnboardAgeRange.Under18 => LocaleKeys.AgeUnder18,
        OnboardAgeRange.Adult => LocaleKeys.AgeAdult,
        _ => LocaleKeys.AgeUnknown,
    };

    /// <summary>What an origin record in "my records" was made for; absent or unknown reads as "something you sent".</summary>
    public static string Of(OriginTargetType? type) => type switch
    {
        OriginTargetType.Letter => LocaleKeys.RecordsTargetTypeLetter,
        OriginTargetType.Reply => LocaleKeys.RecordsTargetTypeReply,
        OriginTargetType.Comment => LocaleKeys.RecordsTargetTypeComment,
        _ => LocaleKeys.RecordsTargetTypeUnknown,
    };

    /// <summary>The retention tier of an origin record in "my records".</summary>
    public static string Of(OriginTier? tier) => tier switch
    {
        OriginTier.Ordinary => LocaleKeys.RecordsTierOrdinary,
        OriginTier.Troubling => LocaleKeys.RecordsTierTroubling,
        _ => LocaleKeys.RecordsTierUnknown,
    };

    /// <summary>The operating system family of an origin record in "my records".</summary>
    public static string Of(OsFamily? os) => os switch
    {
        OsFamily.Android => LocaleKeys.RecordsOsFamilyAndroid,
        OsFamily.Ios => LocaleKeys.RecordsOsFamilyIos,
        OsFamily.Windows => LocaleKeys.RecordsOsFamilyWindows,
        OsFamily.Macos => LocaleKeys.RecordsOsFamilyMacos,
        OsFamily.Linux => LocaleKeys.RecordsOsFamilyLinux,
        OsFamily.Chromeos => LocaleKeys.RecordsOsFamilyChromeos,
        OsFamily.Other => LocaleKeys.RecordsOsFamilyOther,
        _ => LocaleKeys.RecordsOsFamilyUnknown,
    };

    /// <summary>The client kind of an origin record in "my records" (<c>web</c>, <c>maui</c>, <c>winui</c>, <c>other</c>).</summary>
    public static string OfRecordClient(string? client) => client switch
    {
        "web" => LocaleKeys.RecordsClientWeb,
        "maui" => LocaleKeys.RecordsClientMaui,
        "winui" => LocaleKeys.RecordsClientWinui,
        "other" => LocaleKeys.RecordsClientOther,
        _ => LocaleKeys.RecordsClientUnknown,
    };

    /// <summary>The legal basis of a provision in "my records" (<c>WARRANT</c>, <c>COURT_APPROVED_REQUEST</c>,
    /// <c>COURT_ORDER</c>, <c>EMERGENCY</c>, <c>SUBJECT_REQUEST</c>); <c>null</c> for a code this build has no label for (a newer server's),
    /// which the screen shows as it is, like the web.</summary>
    public static string? OfProvisionBasis(string? basis) => basis?.Trim() switch
    {
        "WARRANT" => LocaleKeys.RecordsProvisionBasisWarrant,
        "COURT_APPROVED_REQUEST" => LocaleKeys.RecordsProvisionBasisCourtApprovedRequest,
        "COURT_ORDER" => LocaleKeys.RecordsProvisionBasisCourtOrder,
        "EMERGENCY" => LocaleKeys.RecordsProvisionBasisEmergency,
        "SUBJECT_REQUEST" => LocaleKeys.RecordsProvisionBasisSubjectRequest,
        _ => null,
    };

    /// <summary>The kind of an item provided to an authority in "my records" (<c>ORIGIN</c>, <c>TEXT</c>,
    /// <c>SEALED_COPY</c>); <c>null</c> for a code this build has no label for, shown as it is.</summary>
    public static string? OfProvisionItemKind(string? kind) => kind?.Trim() switch
    {
        "ORIGIN" => LocaleKeys.RecordsProvisionItemKindOrigin,
        "TEXT" => LocaleKeys.RecordsProvisionItemKindText,
        "SEALED_COPY" => LocaleKeys.RecordsProvisionItemKindSealedCopy,
        _ => null,
    };

    public static string Of(ReframingTone tone) => tone switch
    {
        ReframingTone.Listening => LocaleKeys.AiCoachLabelListening,
        ReframingTone.Grounding => LocaleKeys.AiCoachLabelGrounding,
        _ => LocaleKeys.AiCoachLabelWarm,
    };

    public static string OfLocale(string locale) => locale switch
    {
        "en_US" => LocaleKeys.CommonLangEn,
        "zh_CN" => LocaleKeys.CommonLangZh,
        _ => LocaleKeys.CommonLangKo,
    };

    public static string OfTheme(string theme) => theme switch
    {
        ThemeIds.Light => LocaleKeys.ThemeLight,
        ThemeIds.Dark => LocaleKeys.ThemeDark,
        _ => LocaleKeys.ThemeSystem,
    };

    /// <summary>Locale key for a troubling-letter retention or escalation reason code.</summary>
    public static string TroublingReason(string? reason) => reason switch
    {
        "AUTHOR_SUSPENDED" => LocaleKeys.AdminOriginTroublingReasonAuthorSuspended,
        "LETTER_CONFIRMED_BLOCKED" => LocaleKeys.AdminOriginTroublingReasonLetterConfirmedBlocked,
        "LETTER_CONFIRMED_HIGH_RISK" => LocaleKeys.AdminOriginTroublingReasonLetterConfirmedHighRisk,
        "LETTER_HIGH_RISK" => LocaleKeys.AdminOriginTroublingReasonLetterHighRisk,
        "LETTER_REJECTED" => LocaleKeys.AdminOriginTroublingReasonLetterRejected,
        "LETTER_RISK_OVERRIDDEN" => LocaleKeys.AdminOriginTroublingReasonLetterRiskOverridden,
        "REPLY_REJECTED" => LocaleKeys.AdminOriginTroublingReasonReplyRejected,
        "REPLY_REPORTED" => LocaleKeys.AdminOriginTroublingReasonReplyReported,
        "REPLY_SUBMITTED_BLOCKED" => LocaleKeys.AdminOriginTroublingReasonReplySubmittedBlocked,
        "REPLY_SUBMITTED_HIGH_RISK" => LocaleKeys.AdminOriginTroublingReasonReplySubmittedHighRisk,
        _ => LocaleKeys.AdminOriginTroublingReasonUnknown,
    };

    public static IReadOnlyList<ReplyType> ReplyTypes { get; } =
        [ReplyType.Comfort, ReplyType.Advice, ReplyType.SimilarExperiences, ReplyType.JustBeingHeard];
}

/// <summary>
/// <c>GET /config/public</c> of the active server, fetched once per server and refreshed on demand. The few
/// values needed offline (China hotlines, migration-code prefix) are remembered per origin in
/// <see cref="IPreferences"/> (not secret). Until then the values fall back to <see cref="BuildDefaults"/>
/// (generated from <c>settings.toml</c>) and the text length rules to <see cref="ConfigValidation.Defaults"/>
/// (generated from the server's OpenAPI document).
/// </summary>
public sealed class ServerConfigService
{
    private readonly HzApiClient _api;
    private readonly ActiveServerContext _active;
    private readonly IPreferences _preferences;
    private readonly Lock _gate = new();
    private PublicConfig? _current;
    private ServerOrigin? _currentOrigin;

    public ServerConfigService(HzApiClient api, ActiveServerContext active, IPreferences preferences)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _preferences = preferences ?? throw new ArgumentNullException(nameof(preferences));
        _active.Changed += (_, _) =>
        {
            lock (_gate)
            {
                _current = null;
                _currentOrigin = null;
            }
        };
    }

    /// <summary>The cached config of the active server (<c>null</c> until fetched).</summary>
    public PublicConfig? Current
    {
        get
        {
            lock (_gate)
            {
                return _currentOrigin is not null && _currentOrigin == _active.Origin ? _current : null;
            }
        }
    }

    /// <summary>The config of the active server; <c>null</c> when it cannot be fetched (offline).</summary>
    public async Task<PublicConfig?> GetAsync(bool refresh = false, CancellationToken cancellationToken = default)
    {
        var origin = _active.Origin;
        if (origin is null)
        {
            return null;
        }
        if (!refresh && Current is { } cached)
        {
            return cached;
        }
        try
        {
            var config = await _api.GetPublicConfigAsync(cancellationToken).ConfigureAwait(false);
            lock (_gate)
            {
                _current = config;
                _currentOrigin = origin;
            }
            _preferences.Set(ChinaKey(origin), config.Support.EnableChinaSupportInfo ? "1" : "0");
            _preferences.Set(PrefixKey(origin), config.Session.MigrationCodePrefix);
            return config;
        }
        catch (ApiException)
        {
            return Current;
        }
    }

    /// <summary>China (CN) hotlines: the server's switch, else the last one seen for this server, else the saved
    /// server's region (offline default for a KR server: hidden).</summary>
    public bool EnableChinaSupport
    {
        get
        {
            if (Current is { } config)
            {
                return config.Support.EnableChinaSupportInfo;
            }
            if (_active.Origin is { } origin && _preferences.Get(ChinaKey(origin)) is { } stored)
            {
                return stored == "1";
            }
            return _active.Current?.Region == CrisisRegion.Cn;
        }
    }

    public string MigrationCodePrefix =>
        Current?.Session.MigrationCodePrefix
        ?? (_active.Origin is { } origin ? _preferences.Get(PrefixKey(origin)) : null)
        ?? BuildDefaults.MigrationCodePrefix;

    /// <summary>Text length rules (UTF-16 code units after trimming): the server's, else the generated
    /// <see cref="ConfigValidation.Defaults"/>. The server validates every request again.</summary>
    public ConfigValidation Validation => Current?.Validation ?? ConfigValidation.Defaults;

    public int LetterMin => (int)Validation.LetterMin;

    public int LetterMax => (int)Validation.LetterMax;

    public int ReplyMin => (int)Validation.ReplyMin;

    public int ReplyMax => (int)Validation.ReplyMax;

    public int CommentMax => (int)Validation.CommentMax;

    public int LeaseMinutes => Current?.Claiming.LeaseDurationMinutes ?? BuildDefaults.LeaseDurationMinutes;

    private static string? NonBlank(string? value) => string.IsNullOrWhiteSpace(value) ? null : value.Trim();

    public bool TranslationEnabled => Current?.Ai is { Enabled: true, Translation: true };

    public string BrandName => NonBlank(Current?.Brand.Name) ?? BuildDefaults.BrandName;

    public string? RunningCommit => NonBlank(Current?.Brand.Commit);

    public string? SourceUrl => NonBlank(Current?.Brand.SourceUrl);

    public string? OperatorName => NonBlank(Current?.Privacy?.OperatorName);

    public string? OfficerName => NonBlank(Current?.Privacy?.OfficerName);

    public string? PrivacyContact => NonBlank(Current?.Privacy?.Contact);

    public int? StaffAccessLogRetentionMonths => Current?.Privacy?.StaffAccessLogRetentionMonths;

    public bool WritingSparksEnabled => Current is { } c && c.Ai.Enabled && c.Ai.WritingSparks;

    public bool ReplyCoachEnabled => Current is not { } c || (c.Ai.Enabled && c.Ai.ReplyCoach);

    public int? DeliveryDelaySeconds => Current?.Delivery.DeliveryDelaySeconds;

    /// <summary>Days a letter left on the review screen is kept (<c>privacy.draftRetentionDays</c>); null while
    /// unknown and from a server that does not say (there staff can still see such a letter).</summary>
    public int? DraftRetentionDays => Current?.Privacy?.DraftRetentionDays is > 0 and var days ? days : null;

    /// <summary>The server has the counselor pool (<c>counselorPool</c>): the letters of people aged 14 to 17 are
    /// answered by counselors, and they answer no peer letter. <c>false</c> until the config is fetched and for a server
    /// from before the pool (which sends no flag), where nothing may be said about counselors.</summary>
    public bool CounselorPool => Current?.CounselorPool == true;

    /// <summary>Months the server keeps the sealed origin record of a letter, reply or comment (live
    /// <c>originRetentionMonths</c>), for the notice next to each of the three submit buttons. A server from before
    /// the value was published (or one sending none) gets the build default.</summary>
    public int OriginRetentionMonths =>
        Current?.Privacy?.OriginRetentionMonths is > 0 and var months ? months : BuildDefaults.OriginRetentionMonths;

    /// <summary>Months the server keeps a troubling origin record and any sealed copy of a deleted troubling letter,
    /// or <c>null</c> when omitted by an older server.</summary>
    public int? TroublingRetentionMonths =>
        Current?.Privacy?.TroublingRetentionMonths is > 0 and var months ? months : null;

    /// <summary>Trimmed operator appeal contact for retained troubling letters, or <c>null</c> when blank or omitted
    /// (falling back to the privacy notice).</summary>
    public string? RetentionAppealContact =>
        Current?.Privacy?.RetentionAppealContact is { } contact && !string.IsNullOrWhiteSpace(contact)
            ? contact.Trim()
            : null;

    private static string ChinaKey(ServerOrigin origin) => "hz46.config.cn." + origin.StorageId;

    private static string PrefixKey(ServerOrigin origin) => "hz46.config.prefix." + origin.StorageId;
}

/// <summary>
/// Runs the user's event stream while signed in (also while the server cannot be reached: the stream keeps trying with
/// its backoff, and its connection tells the session router the server is back, <see cref="Connected"/>) and
/// republishes every event as an <see cref="HzEventMessage"/> on the UI thread. <see cref="HzSseClient"/> reconnects by
/// itself; the loop ends on a terminal error (session expiry is routed by <see cref="SessionStore.SessionExpired"/>) or
/// when no server is selected.
/// </summary>
public sealed class LiveEventsService : IDisposable
{
    private readonly HzSseClient _events;
    private readonly IMessenger _messenger;
    private readonly IMainThread _mainThread;
    private readonly Lock _gate = new();
    private CancellationTokenSource? _run;

    public LiveEventsService(HzSseClient events, IMessenger messenger, IMainThread mainThread)
    {
        _events = events ?? throw new ArgumentNullException(nameof(events));
        _messenger = messenger ?? throw new ArgumentNullException(nameof(messenger));
        _mainThread = mainThread ?? throw new ArgumentNullException(nameof(mainThread));
    }

    public bool IsRunning
    {
        get
        {
            lock (_gate)
            {
                return _run is not null;
            }
        }
    }

    public void Start()
    {
        CancellationTokenSource run;
        lock (_gate)
        {
            if (_run is not null)
            {
                return;
            }
            run = _run = new CancellationTokenSource();
        }
        _ = Task.Run(() => PumpAsync(run));
    }

    public void Stop()
    {
        CancellationTokenSource? run;
        lock (_gate)
        {
            run = _run;
            _run = null;
        }
        if (run is not null)
        {
            run.Cancel();
            run.Dispose();
        }
    }

    public void Dispose() => Stop();

    /// <summary>The stream (re)connected to the server (raised on the stream's thread, before the events that follow
    /// are published).</summary>
    public event EventHandler? Connected;

    /// <summary>Publishes a synthetic <see cref="HzResync"/> on the UI thread: events may have been missed (the session
    /// was offline), so the screens refetch what they show.</summary>
    public void Resync() => _mainThread.BeginInvoke(() => _messenger.Send(new HzEventMessage(new HzResync(Synthetic: true))));

    private async Task PumpAsync(CancellationTokenSource run)
    {
        CancellationToken token;
        try
        {
            token = run.Token;
        }
        catch (ObjectDisposedException)
        {
            return;
        }
        try
        {
            await foreach (var hzEvent in _events.ReadEventsAsync(cancellationToken: token).ConfigureAwait(false))
            {
                if (hzEvent is HzHeartbeat)
                {
                    continue;
                }
                if (hzEvent is HzStreamStatus { State: HzStreamState.Connected } && !token.IsCancellationRequested)
                {
                    Connected?.Invoke(this, EventArgs.Empty);
                }
                _mainThread.BeginInvoke(() => _messenger.Send(new HzEventMessage(hzEvent)));
            }
        }
        catch (OperationCanceledException)
        {
        }
        catch (ApiException)
        {
            // Terminal (401 / suspended / 4xx): session handling already ran in the client.
        }
        finally
        {
            lock (_gate)
            {
                if (ReferenceEquals(_run, run))
                {
                    _run = null;
                    run.Dispose();
                }
            }
        }
    }
}

/// <summary>Best-effort writes to the keepsake vault from screens (a failing vault never blocks the flow).</summary>
public static class VaultExtensions
{
    public static async Task<bool> TrySaveLetterAsync(this KeepsakeVaultService vault, VaultLetter? letter)
    {
        if (letter is null)
        {
            return false;
        }
        try
        {
            await vault.SaveLetterAsync(letter).ConfigureAwait(false);
            return true;
        }
        catch (Exception ex) when (IsVaultFailure(ex))
        {
            return false;
        }
    }

    /// <summary><see cref="KeepsakeVaultService.HideLetterAsync"/>, best effort.</summary>
    public static async Task<bool> TryHideLetterAsync(this KeepsakeVaultService vault, ServerOrigin server, string letterId)
    {
        try
        {
            return await vault.HideLetterAsync(server, letterId).ConfigureAwait(false);
        }
        catch (Exception ex) when (IsVaultFailure(ex))
        {
            return false;
        }
    }

    /// <summary><see cref="KeepsakeVaultService.RemoveLetterAsync"/>, best effort: the letter and what was kept with it.</summary>
    public static async Task<bool> TryRemoveLetterAsync(this KeepsakeVaultService vault, ServerOrigin server, string letterId)
    {
        try
        {
            await vault.RemoveLetterAsync(server, letterId).ConfigureAwait(false);
            return true;
        }
        catch (Exception ex) when (IsVaultFailure(ex))
        {
            return false;
        }
    }

    /// <summary><see cref="KeepsakeVaultService.RemoveServerAsync"/>, best effort: whether it worked.</summary>
    public static async Task<bool> TryRemoveServerAsync(this KeepsakeVaultService vault, ServerOrigin server)
    {
        try
        {
            await vault.RemoveServerAsync(server).ConfigureAwait(false);
            return true;
        }
        catch (Exception ex) when (IsVaultFailure(ex))
        {
            return false;
        }
    }

    private static bool IsVaultFailure(Exception ex) =>
        ex is KeepsakeVaultUnavailableException or IOException or InvalidOperationException or SQLite.SQLiteException;
}

/// <summary>Display formatting shared by the screens (culture of the UI locale).</summary>
public static class DisplayFormat
{
    public static string Date(DateTimeOffset value, CultureInfo culture) =>
        value.ToLocalTime().ToString("g", culture);

    /// <summary><c>mm:ss</c> (minutes may exceed 59 for long leases).</summary>
    public static string Countdown(long seconds)
    {
        var clamped = Math.Max(0, seconds);
        return string.Create(CultureInfo.InvariantCulture, $"{clamped / 60:00}:{clamped % 60:00}");
    }

    /// <summary>First <paramref name="max"/> characters on one line.</summary>
    public static string Excerpt(string? text, int max = 140)
    {
        if (string.IsNullOrEmpty(text))
        {
            return string.Empty;
        }
        var flat = text.ReplaceLineEndings(" ").Trim();
        return flat.Length <= max ? flat : string.Concat(flat.AsSpan(0, max).TrimEnd(), "…");
    }
}
