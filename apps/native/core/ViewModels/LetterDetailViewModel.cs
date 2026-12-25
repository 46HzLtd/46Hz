using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.Vault;

namespace Hz46.Core.ViewModels;

/// <summary>One node of the resonance meter (7 by default, 15 once expanded).</summary>
public sealed class ResonanceNodeViewModel : LocalizedObject
{
    public ResonanceNodeViewModel(I18nService i18n, int index, string? frequency, bool isFilled)
        : base(i18n)
    {
        Index = index;
        Frequency = frequency;
        IsFilled = isFilled;
    }

    public int Index { get; }

    public string? Frequency { get; }

    public bool IsFilled { get; }

    public string Title => F(LocaleKeys.ResonanceHarmonicNodeTitle, ("index", Index), ("freq", Frequency ?? string.Empty));
}

/// <summary>A reply on the letter (delivered replies for the author; the user's own reply otherwise).</summary>
public sealed partial class ReplyItemViewModel : LocalizedObject
{
    public ReplyItemViewModel(I18nService i18n, string id, string text, DateTimeOffset createdAt, DateTimeOffset? deliveredAt,
        bool isMine, bool feedbackGiven, ReplyStatus? status, bool isFromCounselor = false)
        : base(i18n)
    {
        Id = id;
        Text = text;
        Translation = new TranslationViewModel(i18n, text);
        CreatedAt = createdAt;
        DeliveredAt = deliveredAt;
        IsMine = isMine;
        FeedbackGiven = feedbackGiven;
        Status = status;
        IsFromCounselor = isFromCounselor;
    }

    public string Id { get; }

    public string Text { get; }

    public TranslationViewModel Translation { get; init; }

    public DateTimeOffset CreatedAt { get; }

    public DateTimeOffset? DeliveredAt { get; }

    public bool IsMine { get; }

    public ReplyStatus? Status { get; }

    /// <summary>A counselor wrote it (<c>fromCounselor</c>: an answer to a letter of the counselor pool). Absent from
    /// an older server, which means a peer's reply.</summary>
    public bool IsFromCounselor { get; }

    public string BadgeText => T(IsMine
        ? LocaleKeys.LetterMyReplyBadge
        : IsFromCounselor ? LocaleKeys.LetterCounselorReplyTitle : LocaleKeys.LetterPeerReplyTitle);

    public string DateText => DisplayFormat.Date(DeliveredAt ?? CreatedAt, I18n.Culture);

    public string? StatusText => Status is { } s ? T(LabelKeys.Of(s)) : null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanGiveFeedback))]
    public partial bool FeedbackGiven { get; set; }

    [ObservableProperty]
    public partial bool FeltUnderstood { get; set; }

    [ObservableProperty]
    public partial bool Helpful { get; set; }

    [ObservableProperty]
    public partial bool TooJudgmental { get; set; }

    [ObservableProperty]
    public partial bool TooMuchAdvice { get; set; }

    /// <summary>The user wrote it (and the server is reachable): they can delete it.</summary>
    public bool CanDelete { get; internal set; }

    /// <summary>Feedback is for replies the author received.</summary>
    public bool CanGiveFeedback { get; internal set; }

    [ObservableProperty]
    public partial bool IsKept { get; set; }
}

/// <summary>A passage comment (quote + note).</summary>
public sealed partial class CommentItemViewModel : LocalizedObject
{
    public CommentItemViewModel(I18nService i18n, string id, string quote, string content, DateTimeOffset createdAt, bool canDelete)
        : base(i18n)
    {
        Id = id;
        Quote = quote;
        Content = content;
        CreatedAt = createdAt;
        CanDelete = canDelete;
    }

    public string Id { get; }

    public string Quote { get; }

    public bool HasQuote => !string.IsNullOrWhiteSpace(Quote);

    public string Content { get; }

    public DateTimeOffset CreatedAt { get; }

    public bool CanDelete { get; }

    public string DateText => DisplayFormat.Date(CreatedAt, I18n.Culture);

    [ObservableProperty]
    public partial bool IsKept { get; set; }
}

public enum LetterViewMode
{
    Processed,
    Raw,
    Compare,
}

/// <summary>
/// Letter detail (spec §4.5): text (processed / raw / side by side for the author), status and masking, the
/// resonance meter (node labels from the server, 7 → 15 expand), desired reply type re-selector, replies with
/// feedback chips, passage comments, opt-in "keep in vault" for replies and comments (own letters are kept
/// automatically), delete, and an offline read from the vault. A letter of the counselor pool (14 to 17) has no
/// resonance meter or expansion, says that a counselor answers it, and its counselors' replies carry their own badge.
/// </summary>
public sealed partial class LetterDetailViewModel : ViewModelBase, IRecipient<HzEventMessage>, IRecipient<LetterboxLeftMessage>,
    IRecipient<ConsentRenewedMessage>
{
    private readonly HzApiClient _api;
    private readonly ActiveServerContext _active;
    private readonly ServerConfigService _config;
    private readonly KeepsakeVaultService _vault;
    private readonly INavigator _navigator;
    private readonly IDialogs _dialogs;
    private readonly IClipboard _clipboard;
    private LetterDetailResponse? _detail;

    /// <summary>Numbers what is loaded and shown: a page that comes back while its letter still loads asks for it again, and
    /// only the newest answer counts.</summary>
    private int _loads;
    private string? _detailAppealContact;
    private bool _syncingReplyType;

    public LetterDetailViewModel(HzApiClient api, ActiveServerContext active, ServerConfigService config, KeepsakeVaultService vault,
        INavigator navigator, IDialogs dialogs, IClipboard clipboard, IMessenger messenger, I18nService i18n)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _vault = vault ?? throw new ArgumentNullException(nameof(vault));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _clipboard = clipboard ?? throw new ArgumentNullException(nameof(clipboard));
        ArgumentNullException.ThrowIfNull(messenger);
        messenger.Register<HzEventMessage>(this);
        messenger.Register<LetterboxLeftMessage>(this);
        messenger.Register<ConsentRenewedMessage>(this);
        ReplyTypeOptions = [.. LabelKeys.ReplyTypes.Select(t => new OptionItem<ReplyType>(i18n, t, LabelKeys.Of(t)))];
    }

    public string? LetterId { get; private set; }

    [ObservableProperty]
    public partial bool IsLoaded { get; private set; }

    [ObservableProperty]
    public partial bool IsNotFound { get; private set; }

    /// <summary>Shown from the vault because the server is unreachable.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsResonance), nameof(ShowsDeleteLetterButton))]
    public partial bool IsOffline { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsDeleteLetterButton))]
    public partial bool IsAuthor { get; private set; }

    // ---- troubling retention (P8) ----

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasRetainedUntil), nameof(RetainedReasonText), nameof(RetainedUntilText),
        nameof(RetainedAppealText), nameof(DeleteConfirmTitle), nameof(DeleteConfirmMessage))]
    public partial bool IsRetainedOnDelete { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(RetainedReasonText), nameof(DeleteConfirmMessage))]
    public partial string? RetainedReason { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasRetainedUntil), nameof(RetainedUntilText), nameof(DeleteConfirmMessage))]
    public partial DateTimeOffset? RetainedUntil { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsDeleteLetterButton))]
    public partial bool IsConfirmingRetainedDelete { get; private set; }

    public bool ShowsDeleteLetterButton => IsAuthor && !IsOffline && !IsConfirmingRetainedDelete;

    public bool HasRetainedUntil => IsRetainedOnDelete && RetainedUntil is not null;

    public string? RetainedReasonText => !IsRetainedOnDelete
        ? null
        : F(LocaleKeys.LetterDeleteRetainedReason, ("reason", T(LabelKeys.TroublingReason(RetainedReason))));

    public string? RetainedUntilText => IsRetainedOnDelete && RetainedUntil is { } until
        ? F(LocaleKeys.LetterDeleteRetainedUntil, ("date", DisplayFormat.Date(until, I18n.Culture)))
        : null;

    public string? RetainedAppealText
    {
        get
        {
            if (!IsRetainedOnDelete)
            {
                return null;
            }
            var contact = !string.IsNullOrWhiteSpace(_detailAppealContact)
                ? _detailAppealContact
                : _config.RetentionAppealContact;
            return contact is not null
                ? F(LocaleKeys.LetterDeleteRetainedAppeal, ("contact", contact))
                : T(LocaleKeys.LetterDeleteRetainedAppealFallback);
        }
    }

    public string DeleteConfirmTitle => T(IsRetainedOnDelete ? LocaleKeys.LetterDeleteRetainedTitle : LocaleKeys.LetterDeleteConfirmTitle);

    public string DeleteConfirmMessage
    {
        get
        {
            if (!IsRetainedOnDelete)
            {
                return T(LocaleKeys.LetterDeleteConfirmDesc);
            }
            string?[] parts =
            [
                T(LocaleKeys.LetterDeleteRetainedDesc),
                RetainedReasonText,
                RetainedUntilText,
                RetainedAppealText,
            ];
            return string.Join("\n\n", parts.Where(static p => !string.IsNullOrEmpty(p)));
        }
    }

    [ObservableProperty]
    public partial TranslationViewModel? Translation { get; private set; }

    [ObservableProperty]
    public partial string ProcessedText { get; private set; } = string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsViewModes))]
    public partial string? RawText { get; private set; }

    public bool HasRawText => !string.IsNullOrEmpty(RawText);

    // As on the web, a masked letter shows only its notice: no view modes, letter card, resonance meter (or its expand
    // button) and no passage comments. The server would accept a comment or an expansion but hide the result.
    public bool ShowsViewModes => HasRawText && !IsMasked;

    // A letter of the counselor pool has no peer resonance to show or expand: counselors answer it.
    public bool ShowsResonance => !IsOffline && !IsMasked && !IsCounselorPool;

    /// <summary>
    /// A letter of the counselor pool (<c>pool: COUNSELOR</c>, written by someone aged 14 to 17): counselors answer
    /// it, so there is no resonance meter, no expansion and no copy about peers; the page says who answers instead
    /// (<see cref="ShowsCounselorPoolNote"/>). Absent from an older server, which means the peer pool.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsResonance), nameof(ArePeerRepliesClosed), nameof(ShowsNoRepliesYet), nameof(ShowsCounselorPoolNote),
        nameof(MaskedText))]
    public partial bool IsCounselorPool { get; private set; }

    /// <summary>"A counselor, not a peer, answers this letter", where a peer letter says no reply has come yet.</summary>
    public bool ShowsCounselorPoolNote => IsCounselorPool && !HasReplies;

    public bool ShowsComments => !IsMasked;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsProcessedMode), nameof(IsRawMode), nameof(IsCompareMode))]
    public partial LetterViewMode ViewMode { get; set; } = LetterViewMode.Processed;

    // A masked letter has no text to show: the masked notice stands alone instead of an empty letter card.
    public bool IsProcessedMode => !IsMasked && (ViewMode == LetterViewMode.Processed || !HasRawText);

    public bool IsRawMode => !IsMasked && ViewMode == LetterViewMode.Raw && HasRawText;

    public bool IsCompareMode => !IsMasked && ViewMode == LetterViewMode.Compare && HasRawText;

    [ObservableProperty]
    public partial IReadOnlyList<DiffSegment> RawSegments { get; private set; } = [];

    [ObservableProperty]
    public partial IReadOnlyList<DiffSegment> ProcessedSegments { get; private set; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(StatusText), nameof(MaskedText), nameof(ArePeerRepliesClosed), nameof(ShowsNoRepliesYet))]
    public partial LetterStatus Status { get; private set; }

    public string StatusText => T(LabelKeys.Of(Status));

    /// <summary>Shown in place of the text while <see cref="IsMasked"/>: a counselor-pool letter says a counselor reads
    /// it, never the peer or moderation wording above a counselor's reply.</summary>
    public string MaskedText => T(LabelKeys.MaskedNotice(Status, IsCounselorPool ? LetterPool.Counselor : LetterPool.Peer));

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsProcessedMode), nameof(IsRawMode), nameof(IsCompareMode), nameof(ShowsViewModes),
        nameof(ShowsResonance), nameof(ShowsComments), nameof(ArePeerRepliesClosed), nameof(ShowsNoRepliesYet))]
    public partial bool IsMasked { get; private set; }

    [ObservableProperty]
    public partial string DateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial IReadOnlyList<string> Tags { get; private set; } = [];

    // ---- resonance ----

    public ObservableCollection<ResonanceNodeViewModel> ResonanceNodes { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(MeterText), nameof(ProgressText))]
    public partial long ResonanceCurrent { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(MeterText), nameof(ProgressText), nameof(DefaultDescText), nameof(ExpandedDescText))]
    public partial int ResonanceMax { get; private set; }

    /// <summary>The server's live expanded cap (what an expansion raises the letter to).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(DefaultDescText), nameof(ExpandButtonText))]
    public partial int ResonanceExpandedMax { get; private set; } = BuildDefaults.ExpandedMaxReplies;

    public string MeterText => F(LocaleKeys.ResonanceMeterLabel, ("current", ResonanceCurrent), ("max", ResonanceMax));

    public string ProgressText => F(LocaleKeys.ResonanceProgressAria, ("current", ResonanceCurrent), ("max", ResonanceMax));

    // Copy about this letter takes its own cap (as the meter label does); the expand target is the live expanded cap.
    public string DefaultDescText => F(LocaleKeys.ResonanceDefaultDesc, ("max", ResonanceMax), ("expandedMaxReplies", ResonanceExpandedMax));

    public string ExpandedDescText => F(LocaleKeys.ResonanceExpandedDesc, ("max", ResonanceMax));

    public string ExpandButtonText => F(LocaleKeys.ResonanceExpandButton, ("expandedMaxReplies", ResonanceExpandedMax));

    [ObservableProperty]
    public partial bool CanExpand { get; private set; }

    [ObservableProperty]
    public partial bool IsExpanded { get; private set; }

    [ObservableProperty]
    public partial bool IsFulfilled { get; private set; }

    // ---- desired reply type ----

    public IReadOnlyList<OptionItem<ReplyType>> ReplyTypeOptions { get; }

    [ObservableProperty]
    public partial OptionItem<ReplyType>? SelectedReplyType { get; set; }

    // ---- replies / comments ----

    public ObservableCollection<ReplyItemViewModel> Replies { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsNoRepliesYet), nameof(ShowsCounselorPoolNote))]
    public partial bool HasReplies { get; private set; }

    /// <summary>As on the web: peers will not reply to a masked letter that was reviewed, routed to support or rejected.
    /// One still waiting for review is not closed to them (yet). Peers never answer a letter of the counselor pool, which
    /// says who does instead.</summary>
    public bool ArePeerRepliesClosed => IsMasked && Status != LetterStatus.Pending && !IsCounselorPool;

    public bool ShowsNoRepliesYet => !HasReplies && !ArePeerRepliesClosed && !IsCounselorPool;

    public ObservableCollection<CommentItemViewModel> Comments { get; } = [];

    [ObservableProperty]
    public partial bool HasComments { get; private set; }

    [ObservableProperty]
    public partial string NewCommentQuote { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string NewCommentText { get; set; } = string.Empty;

    /// <summary>
    /// Why the last comment was not saved (the per-person cap, a dropped connection, …), shown under the comment form
    /// where the user is: the page's error banner sits far above it. The typed comment is kept.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CommentErrorText), nameof(HasCommentError), nameof(CommentNeedsSupport))]
    public partial string? CommentErrorKey { get; private set; }

    public string? CommentErrorText => CommentErrorKey is null ? null : T(CommentErrorKey);

    public bool HasCommentError => CommentErrorKey is not null;

    /// <summary>
    /// The server's offline crisis screen kept the comment back (a crisis signal or words about harm): the form then
    /// offers the way to the EXIT screen its message names, like the web.
    /// </summary>
    public bool CommentNeedsSupport => CommentErrorKey is LocaleKeys.ErrorCommentCrisisSignal or LocaleKeys.ErrorCommentBlocked;

    /// <summary>Opens the EXIT support screen (offered when <see cref="CommentNeedsSupport"/>).</summary>
    [RelayCommand]
    private Task OpenExitAsync() => _navigator.GoToAsync(AppRoutes.Exit);

    /// <summary>What happens to the connection record of a comment (sealed, kept for the server's live
    /// <c>originRetentionMonths</c>), said once in the comment form before its button.</summary>
    public string OriginNoticeText => F(LocaleKeys.PrivacyOriginNotice, ("months", _config.OriginRetentionMonths));

    public override void ApplyParameters(IReadOnlyDictionary<string, object> parameters)
    {
        base.ApplyParameters(parameters);
        if (parameters.TryGetValue(NavParams.LetterId, out var value) && value is string id)
        {
            IsAbandoned = false;
            if (id != LetterId)
            {
                _detail = null;
                IsLoaded = false;
                CommentErrorKey = null;
                ApplyRetention(null);
                IsConfirmingRetainedDelete = false;
                IsCounselorPool = false;
            }
            LetterId = id;
        }
    }

    public override async Task OnAppearingAsync()
    {
        if (IsAbandoned)
        {
            await _navigator.GoBackAsync();
            return;
        }
        // The server's config (the months in the comment form's notice) is asked for beside the letter, not ahead of
        // it: an unreachable server must not hold back the vault copy. It is nearly always cached already.
        var config = RefreshOriginNoticeAsync();
        if (!IsLoaded)
        {
            await LoadAsync();
        }
        await config;
    }

    private async Task RefreshOriginNoticeAsync()
    {
        await _config.GetAsync();
        OnPropertyChanged(nameof(OriginNoticeText));
        OnPropertyChanged(nameof(RetainedAppealText));
        OnPropertyChanged(nameof(DeleteConfirmMessage));
    }

    [RelayCommand]
    private async Task LoadAsync()
    {
        if (LetterId is not { } letterId || _active.Origin is not { } origin)
        {
            return;
        }
        LetterDetailResponse? detail = null;
        var offline = false;
        var load = ++_loads;
        await RunAsync(async () => detail = await _api.GetLetterAsync(letterId), ex =>
        {
            if (load != _loads)
            {
                // A newer answer shows, or is on its way: this failure says nothing about it.
                return true;
            }
            if (ex.Code == ErrorCode.NotFound)
            {
                IsNotFound = true;
                return true;
            }
            offline = IsOfflineError(ex);
            return offline;
        });
        if (LetterId != letterId || load != _loads)
        {
            // The letterbox was left, another letter opened, or the same one asked for again meanwhile (the page came
            // back while it still loaded).
            return;
        }
        if (detail is not null)
        {
            await ShowAsync(origin, detail);
        }
        else if (offline)
        {
            await ShowFromVaultAsync(origin, letterId);
        }
    }

    private async Task ShowAsync(ServerOrigin origin, LetterDetailResponse detail)
    {
        var asked = LetterId;
        var load = ++_loads;
        bool Replaced() => LetterId != asked || load != _loads;
        var sameLetter = string.Equals(_detail?.Id, detail.Id, StringComparison.Ordinal);
        _detail = detail;
        IsOffline = false;
        if (NoticeKey == LocaleKeys.VaultOfflineNotice)
        {
            // Back online: the letter is the server's again, not the keepsake copy.
            NoticeKey = null;
        }
        IsNotFound = false;
        IsAuthor = detail.IsAuthor;
        ApplyRetention(detail);
        if (!sameLetter)
        {
            IsConfirmingRetainedDelete = false;
        }
        ProcessedText = detail.ProcessedText ?? string.Empty;
        Translation = new TranslationViewModel(I18n, ProcessedText,
            !detail.Masked && _config.TranslationEnabled && detail.Language != I18n.CurrentLocale ? _api : null, detail.Id);
        RawText = detail.IsAuthor ? detail.RawText : null;
        OnPropertyChanged(nameof(HasRawText));
        if (RawText is { } raw)
        {
            var (left, right) = TextDiff.Compute(raw, ProcessedText);
            RawSegments = left;
            ProcessedSegments = right;
        }
        Status = detail.Status;
        IsMasked = detail.Masked;
        IsCounselorPool = detail.Pool == LetterPool.Counselor;
        DateText = DisplayFormat.Date(detail.CreatedAt, I18n.Culture);
        Tags = [.. detail.EmotionTags.Concat(detail.SituationTags).Select(I18n.FormatTag)];
        ShowResonance(detail.Resonance);

        _syncingReplyType = true;
        SelectedReplyType = ReplyTypeOptions.FirstOrDefault(o => o.Value == detail.DesiredReplyType);
        foreach (var option in ReplyTypeOptions)
        {
            option.IsSelected = option.Value == detail.DesiredReplyType;
        }
        _syncingReplyType = false;

        Replies.Clear();
        foreach (var reply in detail.Replies)
        {
            var item = new ReplyItemViewModel(I18n, reply.Id, reply.CoachedText, reply.CreatedAt, reply.DeliveredAt, reply.IsMine,
                reply.FeedbackGiven, reply.IsMine ? reply.Status : null, isFromCounselor: reply.FromCounselor == true)
            {
                Translation = new TranslationViewModel(I18n, reply.CoachedText,
                    _config.TranslationEnabled && !reply.IsMine ? _api : null, reply.Id,
                    TranslationTargetType.Reply, detail.IsAuthor ? reply.AutoTranslation : null),
                CanGiveFeedback = detail.IsAuthor && !reply.IsMine,
                CanDelete = reply.IsMine && reply.FromCounselor != true,
                IsKept = await SafeContainsReplyAsync(origin, reply.Id),
            };
            if (Replaced())
            {
                // Left, or shown anew, while the vault was asked.
                return;
            }
            Replies.Add(item);
        }
        HasReplies = Replies.Count > 0;

        Comments.Clear();
        foreach (var comment in detail.Comments)
        {
            var kept = await SafeContainsCommentAsync(origin, comment.Id);
            if (Replaced())
            {
                return;
            }
            Comments.Add(new CommentItemViewModel(I18n, comment.Id, comment.SelectedText, comment.Content, comment.CreatedAt, comment.CanDelete)
            {
                IsKept = kept,
            });
        }
        HasComments = Comments.Count > 0;

        if (detail.IsAuthor)
        {
            // The vault follows the server: a letter it hides leaves the vault until it is shown again.
            if (VaultLetter.FromDetail(origin, detail) is { } copy)
            {
                await _vault.TrySaveLetterAsync(copy);
            }
            else if (detail.Masked)
            {
                await _vault.TryHideLetterAsync(origin, detail.Id);
            }
        }
        IsLoaded = LetterId == asked;
    }

    private void ShowResonance(ResonanceState resonance)
    {
        ResonanceCurrent = resonance.Current;
        ResonanceMax = resonance.Max;
        ResonanceExpandedMax = resonance.ExpandedMaxReplies;
        // The server never offers it for a letter of the counselor pool; an answer that did is not believed.
        CanExpand = IsAuthor && resonance.CanExpand && !IsCounselorPool;
        IsExpanded = resonance.Expanded;
        IsFulfilled = resonance.Fulfilled;
        ResonanceNodes.Clear();
        for (var i = 0; i < resonance.Max; i++)
        {
            var label = i < resonance.NodeLabels.Count ? resonance.NodeLabels[i] : null;
            ResonanceNodes.Add(new ResonanceNodeViewModel(I18n, i + 1, label, i < resonance.Current));
        }
    }

    private async Task ShowFromVaultAsync(ServerOrigin origin, string letterId)
    {
        VaultLetterEntry? entry;
        var load = _loads;
        try
        {
            entry = await _vault.GetLetterAsync(origin, letterId);
        }
        catch (KeepsakeVaultUnavailableException)
        {
            entry = null;
        }
        if (LetterId != letterId || load != _loads)
        {
            return;
        }
        if (entry is null)
        {
            ErrorKey = LocaleKeys.CommonOffline;
            return;
        }
        ErrorKey = null;
        _detail = null;
        IsOffline = true;
        IsAuthor = true;
        ApplyRetention(null);
        IsConfirmingRetainedDelete = false;
        // The vault only keeps letters the server showed unmasked.
        IsMasked = false;
        NoticeKey = LocaleKeys.VaultOfflineNotice;
        ProcessedText = entry.Letter.ProcessedText;
        Translation = new TranslationViewModel(I18n, ProcessedText);
        RawText = null;
        OnPropertyChanged(nameof(HasRawText));
        Status = entry.Letter.Status;
        DateText = DisplayFormat.Date(entry.Letter.CreatedAt, I18n.Culture);
        Tags = [.. entry.Letter.EmotionTags.Concat(entry.Letter.SituationTags).Select(I18n.FormatTag)];
        CanExpand = false;
        ResonanceNodes.Clear();
        Replies.Clear();
        foreach (var reply in entry.Replies)
        {
            Replies.Add(new ReplyItemViewModel(I18n, reply.Id, reply.Text, reply.CreatedAt, reply.DeliveredAt, false, true, null) { IsKept = true });
        }
        HasReplies = Replies.Count > 0;
        Comments.Clear();
        foreach (var comment in entry.Comments)
        {
            Comments.Add(new CommentItemViewModel(I18n, comment.Id, comment.SelectedText, comment.Content, comment.CreatedAt, false) { IsKept = true });
        }
        HasComments = Comments.Count > 0;
        IsLoaded = true;
    }

    [RelayCommand]
    private void SetViewMode(LetterViewMode mode) => ViewMode = mode;

    [RelayCommand]
    private async Task ExpandAsync()
    {
        if (LetterId is not { } letterId || !CanExpand)
        {
            return;
        }
        var ok = await RunAsync(() => _api.ExpandResonanceAsync(letterId), ex => ex.Code == ErrorCode.AlreadyExpanded);
        if (ok || ErrorKey is null)
        {
            await LoadAsync();
            ShowNotice(LocaleKeys.ResonanceExpandedNotice);
        }
    }

    partial void OnSelectedReplyTypeChanged(OptionItem<ReplyType>? value)
    {
        if (_syncingReplyType || value is null || !IsAuthor || IsOffline)
        {
            return;
        }
        _ = ChangeReplyTypeAsync(value);
    }

    [RelayCommand]
    private void SelectReplyType(OptionItem<ReplyType>? option)
    {
        if (option is not null)
        {
            SelectedReplyType = option;
        }
    }

    private async Task ChangeReplyTypeAsync(OptionItem<ReplyType> option)
    {
        if (LetterId is not { } letterId || _detail?.DesiredReplyType == option.Value)
        {
            return;
        }
        ReplyTypeResponse? response = null;
        await RunAsync(async () => response = await _api.SetDesiredReplyTypeAsync(letterId, new ReplyTypeRequest { DesiredReplyType = option.Value }));
        if (response is not null)
        {
            _detail = _detail is null ? null : _detail with { DesiredReplyType = response.DesiredReplyType };
            foreach (var o in ReplyTypeOptions)
            {
                o.IsSelected = o.Value == response.DesiredReplyType;
            }
            ShowNotice(LocaleKeys.LetterDesiredReplyTypeUpdated);
        }
        else
        {
            _syncingReplyType = true;
            SelectedReplyType = ReplyTypeOptions.FirstOrDefault(o => o.Value == _detail?.DesiredReplyType);
            _syncingReplyType = false;
        }
    }

    [RelayCommand]
    private async Task SendFeedbackAsync(ReplyItemViewModel? reply)
    {
        if (reply is null || reply.FeedbackGiven || !reply.CanGiveFeedback)
        {
            return;
        }
        var gone = false;
        var ok = await RunAsync(() => _api.SendFeedbackAsync(reply.Id, new FeedbackRequest
        {
            FeltUnderstood = reply.FeltUnderstood,
            Helpful = reply.Helpful,
            TooJudgmental = reply.TooJudgmental,
            TooMuchAdvice = reply.TooMuchAdvice,
        }), ex =>
        {
            gone = ex.Code == ErrorCode.NotFound;
            return gone || ex.Code == ErrorCode.FeedbackExists;
        });
        if (gone)
        {
            // Its writer deleted it meanwhile: the letter is read again, without it.
            await LoadAsync();
            return;
        }
        if (ok || ErrorKey is null)
        {
            reply.FeedbackGiven = true;
            ShowNotice(LocaleKeys.FeedbackSaved);
        }
    }

    /// <summary>Deletes the user's own reply, after asking. This letter is closed to them then, so the inbox opens.</summary>
    [RelayCommand]
    private async Task DeleteReplyAsync(ReplyItemViewModel? reply)
    {
        if (reply is not { CanDelete: true } || IsOffline || LetterId is not { } letterId || _active.Origin is not { } origin)
        {
            return;
        }
        var confirmed = await _dialogs.ConfirmAsync(T(LocaleKeys.ReplyDeleteConfirmTitle), T(LocaleKeys.ReplyDeleteConfirmDesc),
            T(LocaleKeys.ReplyDelete), T(LocaleKeys.CommonCancel));
        if (!confirmed)
        {
            return;
        }
        if (!await RunAsync(() => _api.DeleteReplyAsync(reply.Id)))
        {
            // Said in a dialog: the page's own error line can be far away from the reply.
            var why = ErrorText ?? T(LocaleKeys.CommonErrorFallback);
            ErrorKey = null;
            await _dialogs.AlertAsync(T(LocaleKeys.ReplyDeleteFailedTitle), why, T(LocaleKeys.CommonConfirm));
            return;
        }
        await _vault.TryRemoveLetterAsync(origin, letterId);
        await _navigator.GoToRootAsync(AppRoutes.Inbox, new Dictionary<string, object> { [NavParams.Notice] = LocaleKeys.ReplyDeleted });
    }

    [RelayCommand]
    private async Task ToggleKeepReplyAsync(ReplyItemViewModel? reply)
    {
        if (reply is null || _active.Origin is not { } origin || LetterId is not { } letterId)
        {
            return;
        }
        await RunAsync(async () =>
        {
            if (reply.IsKept)
            {
                await _vault.RemoveReplyAsync(origin, reply.Id);
                reply.IsKept = false;
                ShowNotice(LocaleKeys.VaultRemoved);
            }
            else
            {
                if (_detail is { IsAuthor: true } detail && VaultLetter.FromDetail(origin, detail) is { } kept)
                {
                    await _vault.SaveLetterAsync(kept);
                }
                await _vault.SaveReplyAsync(new VaultReply
                {
                    Server = origin.Value,
                    Id = reply.Id,
                    LetterId = letterId,
                    Text = reply.Text,
                    CreatedAt = reply.CreatedAt,
                    DeliveredAt = reply.DeliveredAt,
                });
                reply.IsKept = true;
                ShowNotice(LocaleKeys.VaultKept);
            }
        });
    }

    [RelayCommand]
    private async Task ToggleKeepCommentAsync(CommentItemViewModel? comment)
    {
        if (comment is null || _active.Origin is not { } origin || LetterId is not { } letterId)
        {
            return;
        }
        await RunAsync(async () =>
        {
            if (comment.IsKept)
            {
                await _vault.RemoveCommentAsync(origin, comment.Id);
                comment.IsKept = false;
                ShowNotice(LocaleKeys.VaultRemoved);
            }
            else
            {
                if (_detail is { IsAuthor: true } detail && VaultLetter.FromDetail(origin, detail) is { } kept)
                {
                    await _vault.SaveLetterAsync(kept);
                }
                await _vault.SaveCommentAsync(new VaultComment
                {
                    Server = origin.Value,
                    Id = comment.Id,
                    LetterId = letterId,
                    SelectedText = comment.Quote,
                    Content = comment.Content,
                    CreatedAt = comment.CreatedAt,
                });
                comment.IsKept = true;
                ShowNotice(LocaleKeys.VaultKept);
            }
        });
    }

    [RelayCommand]
    private async Task AddCommentAsync()
    {
        if (LetterId is not { } letterId || string.IsNullOrWhiteSpace(NewCommentText) || IsOffline)
        {
            return;
        }
        CommentView? created = null;
        CommentErrorKey = null;
        await RunAsync(async () => created = await _api.CreateCommentAsync(letterId, new CreateCommentRequest
        {
            Content = NewCommentText.Trim(),
            SelectedText = string.IsNullOrWhiteSpace(NewCommentQuote) ? null : NewCommentQuote.Trim(),
        }), ex =>
        {
            CommentErrorKey = ErrorKeyFor(ex);
            return true;
        });
        if (created is not null)
        {
            Comments.Insert(0, new CommentItemViewModel(I18n, created.Id, created.SelectedText, created.Content, created.CreatedAt, created.CanDelete));
            HasComments = true;
            NewCommentText = string.Empty;
            NewCommentQuote = string.Empty;
            ShowNotice(LocaleKeys.CommentSaved);
        }
    }

    [RelayCommand]
    private async Task DeleteCommentAsync(CommentItemViewModel? comment)
    {
        if (comment is null || !comment.CanDelete)
        {
            return;
        }
        var ok = await RunAsync(() => _api.DeleteCommentAsync(comment.Id));
        if (ok)
        {
            // A deletion can free the room a refusal was about: the form's error no longer holds.
            CommentErrorKey = null;
            Comments.Remove(comment);
            HasComments = Comments.Count > 0;
            ShowNotice(LocaleKeys.CommentDeleted);
        }
    }

    [RelayCommand]
    private async Task CopyRawAsync()
    {
        if (RawText is { } raw)
        {
            await _clipboard.SetTextAsync(raw);
            ShowNotice(LocaleKeys.CommonCopied);
        }
    }

    /// <summary>Refreshes public server config when a retained troubling letter needs the appeal-contact fallback.</summary>
    public async Task PrepareRetainedDeleteNoticeAsync()
    {
        if (IsRetainedOnDelete && string.IsNullOrWhiteSpace(_detailAppealContact) && _config.Current is null)
        {
            await RefreshOriginNoticeAsync();
        }
    }

    [RelayCommand]
    private async Task RequestDeleteAsync()
    {
        if (LetterId is null || !IsAuthor || IsOffline || _active.Origin is null)
        {
            return;
        }
        if (!IsRetainedOnDelete)
        {
            await DeleteLetterAsync();
            return;
        }
        await PrepareRetainedDeleteNoticeAsync();
        IsConfirmingRetainedDelete = true;
    }

    [RelayCommand]
    private void CancelRetainedDelete() => IsConfirmingRetainedDelete = false;

    [RelayCommand]
    private async Task ConfirmRetainedDeleteAsync()
    {
        if (LetterId is not { } letterId || !IsAuthor || IsOffline || _active.Origin is not { } origin)
        {
            return;
        }
        IsConfirmingRetainedDelete = false;
        await DeleteConfirmedAsync(origin, letterId);
    }

    [RelayCommand]
    private async Task DeleteLetterAsync()
    {
        if (LetterId is not { } letterId || !IsAuthor || IsOffline || _active.Origin is not { } origin)
        {
            return;
        }
        await PrepareRetainedDeleteNoticeAsync();
        var confirmed = await _dialogs.ConfirmAsync(DeleteConfirmTitle, DeleteConfirmMessage,
            T(LocaleKeys.LetterDeleteConfirmButton), T(LocaleKeys.CommonCancel));
        if (!confirmed)
        {
            return;
        }
        await DeleteConfirmedAsync(origin, letterId);
    }

    private async Task DeleteConfirmedAsync(ServerOrigin origin, string letterId)
    {
        var ok = await RunAsync(() => _api.DeleteLetterAsync(letterId));
        if (!ok)
        {
            return;
        }
        try
        {
            await _vault.RemoveLetterAsync(origin, letterId);
        }
        catch (KeepsakeVaultUnavailableException)
        {
        }
        await _navigator.GoToRootAsync(AppRoutes.Inbox, new Dictionary<string, object> { [NavParams.Notice] = LocaleKeys.LetterDeleteSuccess });
    }

    private void ApplyRetention(LetterDetailResponse? detail)
    {
        if (detail is { IsAuthor: true, RetainedOnDelete: true })
        {
            IsRetainedOnDelete = true;
            RetainedReason = detail.RetainedReason;
            RetainedUntil = detail.RetainedUntil;
            _detailAppealContact = !string.IsNullOrWhiteSpace(detail.AppealContact)
                ? detail.AppealContact.Trim()
                : null;
        }
        else
        {
            IsRetainedOnDelete = false;
            RetainedReason = null;
            RetainedUntil = null;
            _detailAppealContact = null;
        }
        OnPropertyChanged(nameof(RetainedAppealText));
        OnPropertyChanged(nameof(DeleteConfirmMessage));
    }

    [RelayCommand]
    private Task BackAsync() => _navigator.GoBackAsync();

    public void Receive(ConsentRenewedMessage message)
    {
        DropConsentError();
        if (CommentErrorKey == LocaleKeys.ErrorConsentRequired)
        {
            CommentErrorKey = null;
        }
    }

    /// <summary>On Android this page can stay on its tab's stack after its person has left: nothing of the letter stays
    /// on it.</summary>
    public void Receive(LetterboxLeftMessage message)
    {
        IsAbandoned = true;
        LetterId = null;
        _detail = null;
        IsLoaded = false;
        IsNotFound = false;
        IsAuthor = false;
        IsOffline = false;
        IsConfirmingRetainedDelete = false;
        ApplyRetention(null);
        ProcessedText = string.Empty;
        RawText = null;
        OnPropertyChanged(nameof(HasRawText));
        RawSegments = ProcessedSegments = [];
        Translation = null;
        Tags = [];
        Replies.Clear();
        HasReplies = false;
        Comments.Clear();
        HasComments = false;
        NoticeKey = null;
        ErrorKey = null;
    }

    public void Receive(HzEventMessage message)
    {
        if (message.Event is HzReplyDelivered { Data: var delivered } && delivered.LetterId == LetterId)
        {
            ShowNotice(LocaleKeys.LetterNewReplyArrived);
            _ = LoadAsync();
        }
        else if (message.Event is HzResync && IsOffline)
        {
            // Back online (the session router's resync): the server's letter replaces the keepsake copy, with its
            // comment form, delete and resonance.
            _ = LoadAsync();
        }
    }

    private async Task<bool> SafeContainsReplyAsync(ServerOrigin origin, string id)
    {
        try
        {
            return await _vault.ContainsReplyAsync(origin, id);
        }
        catch (KeepsakeVaultUnavailableException)
        {
            return false;
        }
    }

    private async Task<bool> SafeContainsCommentAsync(ServerOrigin origin, string id)
    {
        try
        {
            return await _vault.ContainsCommentAsync(origin, id);
        }
        catch (KeepsakeVaultUnavailableException)
        {
            return false;
        }
    }
}
