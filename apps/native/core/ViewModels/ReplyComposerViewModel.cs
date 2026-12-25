using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Safety;

namespace Hz46.Core.ViewModels;

public enum ComposerState
{
    Loading,
    Writing,
    LeaseEnded,
    ReservedByOther,
    TooManyHeld,
    AlreadyReplied,
    ResonanceFull,
    Unavailable,
    Submitted,
}

/// <summary>One of the coach's three reframings (warm / listening / grounding).</summary>
public sealed class ReframingItem : LocalizedObject
{
    public ReframingItem(I18nService i18n, ReplyReframing reframing)
        : base(i18n)
    {
        Reframing = reframing ?? throw new ArgumentNullException(nameof(reframing));
    }

    public ReplyReframing Reframing { get; }

    public ReframingTone Tone => Reframing.Tone;

    public string Label => T(LabelKeys.Of(Reframing.Tone));

    public string Text => Reframing.Text;
}

/// <summary>
/// Reply composer (spec §4.4) with the exclusive lease: claim on open, a countdown driven by the server's
/// <c>remainingSeconds</c> anchored to the monotonic clock (client clock skew ignored), polite announcements at
/// 5 and 1 minutes, the lease-ended state (timer at 0, <c>lease.updated</c> for our lease with a non-OFFERED
/// status, or <c>LEASE_REQUIRED</c>) with reclaim keeping the drafts, voluntary release, the coach drawer with the
/// three reframings, and the minimum length from config. The server screens every reply: one it routes to support
/// (<c>routedToSupport</c>, a HIGH reply held for a moderator or a BLOCKED one rejected) takes the writer to the EXIT
/// support resources instead of "submitted", as a routed letter does. Someone aged 14 to 17 answers no peer letter on a
/// server with the counselor pool (<c>MINOR_PEER_REPLY</c> on the claim, coach, reply context or submit): the letter
/// shows as unavailable with that error's text.
/// </summary>
public sealed partial class ReplyComposerViewModel : ViewModelBase, IRecipient<HzEventMessage>, IRecipient<LetterboxLeftMessage>,
    IRecipient<ConsentRenewedMessage>, IDisposable
{
    public static readonly TimeSpan TickInterval = TimeSpan.FromSeconds(1);

    private readonly HzApiClient _api;
    private readonly ServerConfigService _config;
    private readonly INavigator _navigator;
    private readonly IAccessibility _accessibility;
    private readonly IHaptics _haptics;
    private readonly IMainThread _mainThread;
    private readonly TimeProvider _time;
    private ITimer? _timer;
    private long _deadline;
    private bool _announced5;
    private bool _announced1;

    /// <summary>A submit is waiting for its answer, which alone decides the state (read and written with
    /// <see cref="Volatile"/>: events can arrive on another thread). The server announces the reply
    /// (<c>lease.updated RESPONDED</c> for our lease) just before it answers, so without this the event ended the lease
    /// ("the reservation ended" said to the user) right before the reply showed as sent.</summary>
    private bool _submitting;

    /// <summary>The claim was refused for want of the consent the server asks for now: it is made again once that is given
    /// (<see cref="ConsentRenewedMessage"/>), not on every return to the page, which would ask for the consent again.</summary>
    private bool _waitsForConsent;

    /// <summary>The page is in front, or under a dialog: only then is a letter reserved for its reader, and only then is
    /// anything of it said aloud.</summary>
    private bool _showing;

    /// <summary>What was not said while the page was out of sight (under the helplines, say), as it is once it is back.</summary>
    private Func<string?>? _unsaid;

    public ReplyComposerViewModel(HzApiClient api, ServerConfigService config, INavigator navigator, IAccessibility accessibility,
        IHaptics haptics, IMainThread mainThread, IMessenger messenger, I18nService i18n,
        TimeProvider? timeProvider = null)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _accessibility = accessibility ?? throw new ArgumentNullException(nameof(accessibility));
        _haptics = haptics ?? throw new ArgumentNullException(nameof(haptics));
        _mainThread = mainThread ?? throw new ArgumentNullException(nameof(mainThread));
        _time = timeProvider ?? TimeProvider.System;
        ArgumentNullException.ThrowIfNull(messenger);
        messenger.Register<HzEventMessage>(this);
        messenger.Register<LetterboxLeftMessage>(this);
        messenger.Register<ConsentRenewedMessage>(this);
    }

    public string? LetterId { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsWriting), nameof(IsLeaseEnded), nameof(IsReservedByOther), nameof(IsTooManyHeld), nameof(IsAlreadyReplied),
        nameof(IsResonanceFull), nameof(IsUnavailable), nameof(IsLoading), nameof(CanCoach), nameof(CanSubmit))]
    [NotifyCanExecuteChangedFor(nameof(CoachCommand), nameof(SubmitCommand))]
    public partial ComposerState State { get; private set; } = ComposerState.Loading;

    public bool IsLoading => State == ComposerState.Loading;

    public bool IsWriting => State == ComposerState.Writing;

    public bool IsLeaseEnded => State == ComposerState.LeaseEnded;

    public bool IsReservedByOther => State == ComposerState.ReservedByOther;

    /// <summary>The person already holds as many other letters as they may.</summary>
    public bool IsTooManyHeld => State == ComposerState.TooManyHeld;

    public bool IsAlreadyReplied => State == ComposerState.AlreadyReplied;

    public bool IsResonanceFull => State == ComposerState.ResonanceFull;

    public bool IsUnavailable => State == ComposerState.Unavailable;

    [ObservableProperty]
    public partial ClaimLetter? Letter { get; private set; }

    [ObservableProperty]
    public partial TranslationViewModel? Translation { get; private set; }

    public string LetterText => Letter?.ProcessedText ?? string.Empty;

    public string? DesiredReplyTypeText => Letter is { } l ? T(LabelKeys.Of(l.DesiredReplyType)) : null;

    public IReadOnlyList<string> Tags => Letter is { } l ? [.. l.EmotionTags.Concat(l.SituationTags).Select(I18n.FormatTag)] : [];

    // ---- lease countdown ----

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(RemainingText), nameof(RemainingTime))]
    public partial long RemainingSeconds { get; private set; }

    /// <summary><c>mm:ss</c>.</summary>
    public string RemainingTime => DisplayFormat.Countdown(RemainingSeconds);

    /// <summary>"Remaining mm:ss" for the timer element (role timer, not live).</summary>
    public string RemainingText => F(LocaleKeys.ReplyLeaseRemaining, ("time", RemainingTime));

    [ObservableProperty]
    public partial int LeaseMinutes { get; private set; } = BuildDefaults.LeaseDurationMinutes;

    public string ReservedForYouText => F(LocaleKeys.ReplyReservedForYou, ("minutes", LeaseMinutes));

    /// <summary>Another responder holds the letter: we hold no lease, so the minutes are the server's configured lease.</summary>
    public string ReservedByOtherText => F(LocaleKeys.ReplyReservedByOtherDesc, ("minutes", _config.LeaseMinutes));

    public string TooManyHeldText => F(LocaleKeys.ReplyTooManyHeldDesc, ("minutes", _config.LeaseMinutes));

    /// <summary>Last polite announcement (also shown in a status element).</summary>
    [ObservableProperty]
    public partial string? LeaseAnnouncement { get; private set; }

    // ---- drafts ----

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CounterText), nameof(CanCoach), nameof(CanSubmit))]
    [NotifyCanExecuteChangedFor(nameof(CoachCommand), nameof(SubmitCommand))]
    public partial string ReplyText { get; set; } = string.Empty;

    public int MinLength => _config.ReplyMin;

    public string CounterText => F(LocaleKeys.ReplyCounter, ("current", ReplyText.Length), ("min", MinLength));

    /// <summary>The coached (final) text the user may edit; empty until coached.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSubmit))]
    [NotifyCanExecuteChangedFor(nameof(SubmitCommand))]
    public partial string CoachedText { get; set; } = string.Empty;

    [ObservableProperty]
    public partial bool IsCoachOpen { get; set; }

    /// <summary>Shown under the coach button when no model coached the draft (a locale key, translated on read).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CoachNoticeText), nameof(HasCoachNotice))]
    public partial string? CoachNoticeKey { get; private set; }

    public string? CoachNoticeText => CoachNoticeKey is null ? null : T(CoachNoticeKey);

    public bool HasCoachNotice => CoachNoticeKey is not null;

    public bool CoachAvailable => _config.ReplyCoachEnabled;

    public ObservableCollection<ReframingItem> Reframings { get; } = [];

    [ObservableProperty]
    public partial IReadOnlyList<string> Suggestions { get; private set; } = [];

    [ObservableProperty]
    public partial IReadOnlyList<string> FlagTexts { get; private set; } = [];

    [ObservableProperty]
    public partial ToneMetrics? Metrics { get; private set; }

    public string? EmpathyText => Metrics is { } m ? Percent(m.Empathy) : null;

    public string? GentlenessText => Metrics is { } m ? Percent(m.Gentleness) : null;

    public string? NonJudgmentalText => Metrics is { } m ? Percent(m.NonJudgmental) : null;

    public bool CanCoach => IsWriting && ReplyText.Trim().Length >= MinLength && !IsBusy;

    public bool CanSubmit => IsWriting && ReplyText.Trim().Length >= MinLength && !IsBusy;

    /// <summary>What happens to the connection record of this reply (sealed, kept for the server's live
    /// <c>originRetentionMonths</c>), said once before the send button.</summary>
    public string OriginNoticeText => F(LocaleKeys.PrivacyOriginNotice, ("months", _config.OriginRetentionMonths));

    public override void ApplyParameters(IReadOnlyDictionary<string, object> parameters)
    {
        base.ApplyParameters(parameters);
        if (parameters.TryGetValue(NavParams.LetterId, out var value) && value is string id && id != LetterId)
        {
            IsAbandoned = false;
            LetterId = id;
            _waitsForConsent = false;
            State = ComposerState.Loading;
        }
    }

    public override void OnDisappearing() => _showing = false;

    public override async Task OnAppearingAsync()
    {
        _showing = true;
        if (IsAbandoned)
        {
            await _navigator.GoBackAsync();
            return;
        }
        if (_unsaid is { } unsaid)
        {
            _unsaid = null;
            if (unsaid() is { } text)
            {
                _accessibility.Announce(text);
            }
        }
        await _config.GetAsync();
        OnPropertyChanged(nameof(MinLength));
        OnPropertyChanged(nameof(CounterText));
        OnPropertyChanged(nameof(CoachAvailable));
        OnPropertyChanged(nameof(ReservedByOtherText));
        OnPropertyChanged(nameof(TooManyHeldText));
        OnPropertyChanged(nameof(OriginNoticeText));
        if (State == ComposerState.Loading && LetterId is not null)
        {
            await ClaimAsync();
        }
    }

    /// <summary>Claims (or refreshes) the lease on <see cref="LetterId"/>.</summary>
    public async Task ClaimAsync()
    {
        if (LetterId is not { } letterId)
        {
            return;
        }
        ClaimResponse? claim = null;
        await RunAsync(async () => claim = await _api.ClaimLetterAsync(letterId), HandleClaimError);
        if (LetterId != letterId)
        {
            return;
        }
        if (claim is not null)
        {
            Letter = claim.Letter;
            Translation = new TranslationViewModel(I18n, LetterText,
                _config.TranslationEnabled && TextLanguage.NeedsTranslation(LetterText, I18n.CurrentLocale) ? _api : null, letterId);
            OnPropertyChanged(nameof(LetterText));
            OnPropertyChanged(nameof(DesiredReplyTypeText));
            OnPropertyChanged(nameof(Tags));
            StartLease(claim.Lease);
        }
        else if (State == ComposerState.Loading)
        {
            State = ComposerState.Unavailable;
        }
    }

    private bool HandleClaimError(ApiException ex)
    {
        switch (ex.Code)
        {
            case ErrorCode.LockedByAnother:
                StopTimer();
                State = ComposerState.ReservedByOther;
                return true;
            case ErrorCode.Conflict when ex.Fields.Any(static f => f.Code == "too_many_active"):
                StopTimer();
                State = ComposerState.TooManyHeld;
                return true;
            case ErrorCode.AlreadyReplied:
                StopTimer();
                State = ComposerState.AlreadyReplied;
                return true;
            case ErrorCode.ResonanceLimitReached:
                StopTimer();
                State = ComposerState.ResonanceFull;
                return true;
            case ErrorCode.ConsentRequired when State != ComposerState.Writing:
                _waitsForConsent = true;
                if (State != ComposerState.LeaseEnded)
                {
                    // An ended reservation keeps its draft and the button that asks for the letter again.
                    State = ComposerState.Unavailable;
                }
                ErrorKey = ex.LocaleKey;
                return true;
            // MINOR_PEER_REPLY: someone aged 14 to 17 answers no peer letter (counselors answer theirs); its text says so.
            case ErrorCode.IneligibleLetter or ErrorCode.NotFound or ErrorCode.CannotReplyOwnLetter or ErrorCode.MinorPeerReply or ErrorCode.TrustRestricted:
                StopTimer();
                State = ComposerState.Unavailable;
                ErrorKey = ex.LocaleKey;
                return true;
            default:
                return false;
        }
    }

    /// <summary>A coach or submit refused because the writer is 14 to 17 (<c>MINOR_PEER_REPLY</c>, normally already
    /// answered by the claim): the letter cannot be answered here, and the typed drafts are kept.</summary>
    private bool HandlePeerRefusal(ApiException ex)
    {
        if (ex.Code is not (ErrorCode.MinorPeerReply or ErrorCode.TrustRestricted))
        {
            return false;
        }
        StopTimer();
        State = ComposerState.Unavailable;
        ErrorKey = ex.LocaleKey;
        return true;
    }

    private void StartLease(LeaseState lease)
    {
        LeaseMinutes = lease.LeaseDurationMinutes;
        OnPropertyChanged(nameof(ReservedForYouText));
        if (lease.Status != MatchStatus.Offered || lease.RemainingSeconds <= 0)
        {
            EndLease();
            return;
        }
        SetDeadline(lease.RemainingSeconds);
        State = ComposerState.Writing;
        _timer ??= _time.CreateTimer(_ => _mainThread.BeginInvoke(Tick), null, TickInterval, TickInterval);
    }

    private void SetDeadline(long remainingSeconds)
    {
        _deadline = _time.GetTimestamp() + (remainingSeconds * _time.TimestampFrequency);
        // Thresholds already passed when the lease (re)starts are not announced.
        _announced5 = remainingSeconds <= 5 * 60;
        _announced1 = remainingSeconds <= 60;
        RemainingSeconds = remainingSeconds;
        LeaseAnnouncement = null;
    }

    /// <summary>One countdown step (the timer calls it every second on the UI thread).</summary>
    public void Tick()
    {
        if (State != ComposerState.Writing)
        {
            return;
        }
        var left = _deadline - _time.GetTimestamp();
        var seconds = left <= 0 ? 0 : (long)Math.Ceiling(left / (double)_time.TimestampFrequency);
        RemainingSeconds = seconds;
        if (!_announced5 && seconds <= 5 * 60)
        {
            _announced5 = true;
            Announce(5);
        }
        if (!_announced1 && seconds <= 60)
        {
            _announced1 = true;
            _announced5 = true;
            Announce(1);
        }
        if (seconds == 0 && !Volatile.Read(ref _submitting))
        {
            // While a submit waits, its answer says whether the lease still held; the next tick ends it otherwise.
            EndLease();
        }
    }

    private void Announce(int minutes)
    {
        LeaseAnnouncement = F(LocaleKeys.ReplyLeaseEndingSoon, ("minutes", minutes));
        if (!_showing)
        {
            _unsaid = LeaseNews;
            return;
        }
        _accessibility.Announce(LeaseAnnouncement);
        _haptics.Perform(HapticKind.Tick);
    }

    /// <summary>How the reservation stands now, for someone who comes back to the page: the minutes left, or that it
    /// ended.</summary>
    private string? LeaseNews() => State switch
    {
        ComposerState.LeaseEnded => T(LocaleKeys.ReplyLeaseExpiredTitle),
        ComposerState.Writing => F(LocaleKeys.ReplyLeaseEndingSoon, ("minutes", (RemainingSeconds + 59) / 60)),
        _ => null,
    };

    private void EndLease()
    {
        StopTimer();
        RemainingSeconds = 0;
        if (State is ComposerState.Writing or ComposerState.Loading)
        {
            State = ComposerState.LeaseEnded;
            if (_showing)
            {
                _accessibility.Announce(T(LocaleKeys.ReplyLeaseExpiredTitle));
            }
            else
            {
                _unsaid = LeaseNews;
            }
        }
    }

    private void StopTimer()
    {
        _timer?.Dispose();
        _timer = null;
    }

    public void Receive(ConsentRenewedMessage message)
    {
        DropConsentError();
        if (!_waitsForConsent)
        {
            return;
        }
        _waitsForConsent = false;
        if (State == ComposerState.Unavailable)
        {
            // Covered by the consent page (Android), the claim is made when this one appears again.
            State = ComposerState.Loading;
        }
        if (_showing)
        {
            _ = ClaimAsync();
        }
    }

    /// <summary>On Android this page can stay on its tab's stack after its person has left: neither the letter nor the
    /// unsent reply stays on it.</summary>
    public void Receive(LetterboxLeftMessage message)
    {
        IsAbandoned = true;
        StopTimer();
        LetterId = null;
        Letter = null;
        Translation = null;
        OnPropertyChanged(nameof(LetterText));
        OnPropertyChanged(nameof(DesiredReplyTypeText));
        OnPropertyChanged(nameof(Tags));
        ReplyText = string.Empty;
        CoachedText = string.Empty;
        IsCoachOpen = false;
        CoachNoticeKey = null;
        Reframings.Clear();
        Suggestions = [];
        FlagTexts = [];
        Metrics = null;
        OnPropertyChanged(nameof(EmpathyText));
        OnPropertyChanged(nameof(GentlenessText));
        OnPropertyChanged(nameof(NonJudgmentalText));
        LeaseAnnouncement = null;
        RemainingSeconds = 0;
        NoticeKey = null;
        ErrorKey = null;
        State = ComposerState.Unavailable;
    }

    public void Receive(HzEventMessage message)
    {
        if (Volatile.Read(ref _submitting))
        {
            // The submit's answer decides (see _submitting).
            return;
        }
        switch (message.Event)
        {
            case HzLeaseUpdated { Data: var lease } when lease.LetterId == LetterId && lease.Mine && State == ComposerState.Writing:
                if (lease.Status != MatchStatus.Offered)
                {
                    EndLease();
                }
                else
                {
                    // Our lease was refreshed (e.g. on another device): resync the deadline from the server.
                    _ = ResyncAsync();
                }
                break;
            case HzResync when State == ComposerState.Writing:
                _ = ResyncAsync();
                break;
        }
    }

    private async Task ResyncAsync()
    {
        if (LetterId is not { } letterId)
        {
            return;
        }
        try
        {
            var context = await _api.GetReplyContextAsync(letterId);
            if (State != ComposerState.Writing || Volatile.Read(ref _submitting))
            {
                return;
            }
            if (context.Lease is { Status: MatchStatus.Offered, RemainingSeconds: > 0 } lease)
            {
                SetDeadline(lease.RemainingSeconds);
            }
            else
            {
                EndLease();
            }
        }
        catch (ApiException ex) when (ex.Code == ErrorCode.LeaseRequired)
        {
            EndLease();
        }
        catch (ApiException ex) when (ex.Code is ErrorCode.MinorPeerReply or ErrorCode.TrustRestricted)
        {
            if (State == ComposerState.Writing && !Volatile.Read(ref _submitting))
            {
                HandlePeerRefusal(ex);
            }
        }
        catch (ApiException)
        {
            // Transient: the local countdown keeps running.
        }
    }

    private bool HandleLeaseError(ApiException ex)
    {
        if (ex.Code == ErrorCode.LeaseRequired)
        {
            EndLease();
            return true;
        }
        return false;
    }

    [RelayCommand(CanExecute = nameof(CanCoach))]
    private async Task CoachAsync()
    {
        if (LetterId is not { } letterId)
        {
            return;
        }
        CoachNoticeKey = null;
        CoachResponse? coach = null;
        await RunAsync(async () => coach = await _api.CoachReplyAsync(new CoachRequest
        {
            LetterId = letterId,
            ReplyText = LineEnds.Unix(ReplyText),
            Language = I18n.CurrentLocale,
        }), ex => HandleLeaseError(ex) || HandlePeerRefusal(ex));
        if (coach is null || LetterId != letterId)
        {
            return;
        }
        if (coach.AiMode != AiMode.Online)
        {
            // No model coached the draft (none configured, it failed, or coaching is off): the server sends it back
            // unchanged with placeholder scores, which must not be shown as an AI tone diagnosis. The typed reply is
            // what gets sent.
            Reframings.Clear();
            Suggestions = [];
            FlagTexts = [];
            Metrics = null;
            OnPropertyChanged(nameof(EmpathyText));
            OnPropertyChanged(nameof(GentlenessText));
            OnPropertyChanged(nameof(NonJudgmentalText));
            CoachedText = string.Empty;
            IsCoachOpen = false;
            // Not the screen's notice (NoticeKey), so announced here; the banner showing it does not announce itself.
            CoachNoticeKey = LocaleKeys.ReplyCoachUnavailable;
            if (_showing)
            {
                _accessibility.Announce(T(LocaleKeys.ReplyCoachUnavailable));
            }
            else
            {
                _unsaid ??= () => T(LocaleKeys.ReplyCoachUnavailable);
            }
            return;
        }
        Reframings.Clear();
        foreach (var reframing in coach.Reframings)
        {
            Reframings.Add(new ReframingItem(I18n, reframing));
        }
        Suggestions = coach.Suggestions;
        FlagTexts = [.. coach.Flags.Select(I18n.FormatToneFlag)];
        Metrics = coach.Metrics;
        OnPropertyChanged(nameof(EmpathyText));
        OnPropertyChanged(nameof(GentlenessText));
        OnPropertyChanged(nameof(NonJudgmentalText));
        CoachedText = coach.CoachedText;
        IsCoachOpen = true;
    }

    [RelayCommand]
    private void ApplyReframing(ReframingItem? item)
    {
        if (item is not null)
        {
            CoachedText = item.Text;
        }
    }

    [RelayCommand]
    private void CloseCoach() => IsCoachOpen = false;

    [RelayCommand(CanExecute = nameof(CanSubmit))]
    private async Task SubmitAsync()
    {
        if (LetterId is not { } letterId)
        {
            return;
        }
        var final = LineEnds.Unix(string.IsNullOrWhiteSpace(CoachedText) ? ReplyText : CoachedText);
        SubmitReplyResponse? submitted = null;
        var raw = LineEnds.Unix(ReplyText);
        Volatile.Write(ref _submitting, true);
        try
        {
            await RunAsync(async () =>
            {
                submitted = await _api.SubmitReplyAsync(new SubmitReplyRequest
                {
                    LetterId = letterId,
                    RawText = raw,
                    CoachedText = final,
                });
            }, ex =>
            {
                if (HandleLeaseError(ex) || HandlePeerRefusal(ex))
                {
                    return true;
                }
                if (ex.Code == ErrorCode.AlreadyReplied)
                {
                    StopTimer();
                    State = ComposerState.AlreadyReplied;
                    return true;
                }
                return false;
            });
            if (LetterId != letterId)
            {
                // The letterbox was left meanwhile: the reply was sent, and this screen is nobody's now.
                return;
            }
            if (submitted is not null)
            {
                // Routed or not, the lease is used up and the reply is stored: the timer stops and the state is set
                // before a late lease event can be heard, so "the reservation ended" is never said.
                StopTimer();
                State = ComposerState.Submitted;
            }
        }
        finally
        {
            // Released only once the answer has set the state, so a late event sees it.
            Volatile.Write(ref _submitting, false);
        }
        if (submitted is null)
        {
            return;
        }
        _haptics.Perform(HapticKind.Confirm);
        if (IsRoutedToSupport(submitted))
        {
            await _navigator.GoToRootAsync(AppRoutes.Exit, new Dictionary<string, object> { [NavParams.Notice] = LocaleKeys.ResourcesHighRiskReplyNotice });
        }
        else
        {
            await _navigator.GoToRootAsync(AppRoutes.Inbox, new Dictionary<string, object> { [NavParams.Notice] = LocaleKeys.InboxReplySubmittedSuccess });
        }
    }

    /// <summary>The screen held or blocked the reply: <c>routedToSupport</c> says so, and an explicit
    /// <c>false</c> is honoured. Only when the flag is absent does the status decide: a server from before reply
    /// screening leaves it out (always PENDING), which reads as not routed, and a reply already rejected when it was
    /// submitted was never delivered, so it is never called "submitted".</summary>
    private static bool IsRoutedToSupport(SubmitReplyResponse submitted) =>
        submitted.RoutedToSupport ?? (submitted.Reply.Status == ReplyStatus.Rejected);

    /// <summary>"Put it back in the letterbox" (voluntary release).</summary>
    [RelayCommand]
    private async Task ReleaseAsync()
    {
        if (LetterId is not { } letterId)
        {
            return;
        }
        var ok = await RunAsync(() => _api.ReleaseLetterAsync(letterId), ex => ex.Code is ErrorCode.LeaseRequired or ErrorCode.NotFound);
        if (ok || ErrorKey is null)
        {
            StopTimer();
            State = ComposerState.Unavailable;
            await _navigator.GoBackAsync();
        }
    }

    /// <summary>Lease ended → claim again; the typed drafts are kept.</summary>
    [RelayCommand]
    private async Task ReclaimAsync()
    {
        ErrorKey = null;
        await ClaimAsync();
    }

    [RelayCommand]
    private Task BackToPoolAsync() => _navigator.GoBackAsync();

    public void Dispose()
    {
        StopTimer();
        _showing = false;
        _waitsForConsent = false;
        _unsaid = null;
    }

    protected override void OnPropertyChanged(System.ComponentModel.PropertyChangedEventArgs e)
    {
        base.OnPropertyChanged(e);
        if (e.PropertyName == nameof(IsBusy))
        {
            OnPropertyChanged(nameof(CanCoach));
            OnPropertyChanged(nameof(CanSubmit));
            CoachCommand.NotifyCanExecuteChanged();
            SubmitCommand.NotifyCanExecuteChanged();
        }
    }

    private string Percent(double value)
    {
        var fraction = value <= 1 ? value : value / 100;
        return Math.Clamp(fraction, 0, 1).ToString("P0", I18n.Culture);
    }
}
