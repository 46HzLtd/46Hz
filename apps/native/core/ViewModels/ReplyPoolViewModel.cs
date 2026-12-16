using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;

namespace Hz46.Core.ViewModels;

/// <summary>A letter offered in the reply pool.</summary>
public sealed class PoolLetterItemViewModel : LocalizedObject
{
    public PoolLetterItemViewModel(I18nService i18n, PoolLetterDto letter)
        : base(i18n)
    {
        Letter = letter ?? throw new ArgumentNullException(nameof(letter));
    }

    public PoolLetterDto Letter { get; }

    public string Id => Letter.Id;

    public string Excerpt => DisplayFormat.Excerpt(Letter.ProcessedText, 220);

    public string ReplyTypeText => T(LabelKeys.Of(Letter.DesiredReplyType));

    public IReadOnlyList<string> Tags => [.. Letter.EmotionTags.Concat(Letter.SituationTags).Select(I18n.FormatTag)];

    public string TagsText => string.Join(" ", Tags);

    public bool IsRecommended => Letter.Recommended;

    public bool IsHeldByMe => Letter.HeldByMe;

    public string ReplyCountText => F(LocaleKeys.ResonanceMeterLabel, ("current", Letter.ReplyCount), ("max", Letter.MaxReplies));

    /// <summary>
    /// Whether this card shows what <paramref name="letter"/> says now. A letter changes while it is offered (replies
    /// arrive, the author opens a deeper resonance, the lease moves, the ranking changes), so a refresh compares every
    /// value the card shows. The tag lists compare by content: a fresh response never has the same list objects.
    /// </summary>
    public bool Shows(PoolLetterDto letter) =>
        Id == letter.Id && Letter.ProcessedText == letter.ProcessedText && Letter.DesiredReplyType == letter.DesiredReplyType
        && Letter.ReplyCount == letter.ReplyCount && Letter.MaxReplies == letter.MaxReplies
        && Letter.Recommended == letter.Recommended && Letter.HeldByMe == letter.HeldByMe
        && Letter.EmotionTags.SequenceEqual(letter.EmotionTags) && Letter.SituationTags.SequenceEqual(letter.SituationTags);
}

/// <summary>
/// Reply pool (spec §4.4): approved letters open for replies, refreshed by the event stream
/// (<c>letter.available</c>, <c>lease.updated</c>, resync — debounced) while the page is visible.
/// <para>
/// Someone who said they are 14 to 17 answers no peer letter on a server with the counselor pool: the server says so
/// with <c>counselorOnly</c> (or refuses with <c>MINOR_PEER_REPLY</c>), and the page then shows that counselors answer
/// their own letters instead of a list (<see cref="IsCounselorOnly"/>). A server from before the pool sends neither, and
/// the pool works as it always did: the age band alone never closes it.
/// </para>
/// </summary>
public sealed partial class ReplyPoolViewModel : ViewModelBase, IRecipient<HzEventMessage>
{
    public static readonly TimeSpan RefreshDebounce = TimeSpan.FromSeconds(1);

    private readonly HzApiClient _api;
    private readonly ServerConfigService _config;
    private readonly INavigator _navigator;
    private readonly IMainThread _mainThread;
    private readonly TimeProvider _time;
    private ITimer? _debounce;
    private bool _isVisible;
    private bool _stale = true;

    public ReplyPoolViewModel(HzApiClient api, ServerConfigService config, INavigator navigator, IMainThread mainThread,
        IMessenger messenger, I18nService i18n, TimeProvider? timeProvider = null)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _mainThread = mainThread ?? throw new ArgumentNullException(nameof(mainThread));
        _time = timeProvider ?? TimeProvider.System;
        ArgumentNullException.ThrowIfNull(messenger);
        messenger.Register<HzEventMessage>(this);
    }

    public ObservableCollection<PoolLetterItemViewModel> Letters { get; } = [];

    [ObservableProperty]
    public partial bool IsEmpty { get; private set; }

    /// <summary>The peer pool is not this person's (14 to 17, on a server with the counselor pool): no letters are
    /// listed or opened, and the page says that counselors answer their own letters.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsPool))]
    public partial bool IsCounselorOnly { get; private set; }

    /// <summary>The pool's own notes (which letters are shown, how long a reservation lasts): not for
    /// <see cref="IsCounselorOnly"/>.</summary>
    public bool ShowsPool => !IsCounselorOnly && !IsTrustRestricted;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsPool))]
    public partial bool IsTrustRestricted { get; private set; }

    [ObservableProperty]
    public partial int LeaseMinutes { get; private set; } = BuildDefaults.LeaseDurationMinutes;

    public string ReservedNoteText => F(LocaleKeys.HomeSlowLoopBadge, ("minutes", LeaseMinutes));

    public override async Task OnAppearingAsync()
    {
        _isVisible = true;
        if (_stale || Letters.Count == 0)
        {
            await RefreshAsync();
        }
    }

    public override void OnDisappearing()
    {
        _isVisible = false;
        _debounce?.Dispose();
        _debounce = null;
    }

    [RelayCommand]
    private async Task RefreshAsync()
    {
        _stale = false;
        PoolResponse? pool = null;
        var refused = false;
        var restricted = false;
        await RunAsync(async () => pool = await _api.GetReplyPoolAsync(language: null), ex =>
        {
            // A server that refuses the pool outright rather than answering counselorOnly: the same state, no error.
            refused = ex.Code == ErrorCode.MinorPeerReply;
            restricted = ex.Code == ErrorCode.TrustRestricted;
            return refused || restricted;
        });
        if (restricted || pool?.TrustRestricted == true)
        {
            Letters.Clear();
            IsEmpty = IsCounselorOnly = false;
            IsTrustRestricted = true;
            return;
        }
        if (refused || pool?.CounselorOnly == true)
        {
            IsTrustRestricted = false;
            ShowCounselorOnly();
            return;
        }
        if (pool is null)
        {
            // A failed refresh keeps what the page showed: a counselor-only page stays one (the band never changes).
            IsEmpty = ShowsPool && Letters.Count == 0;
            return;
        }
        IsTrustRestricted = false;
        IsCounselorOnly = false;
        LeaseMinutes = pool.LeaseDurationMinutes;
        OnPropertyChanged(nameof(ReservedNoteText));
        // In place: a letter still offered keeps its card (and the keyboard focus on it) through the refreshes that live
        // events trigger, unless something the card shows has changed (its reply count, say), which replaces the card.
        ListSync.Sync(Letters, pool.Letters, item => item.Id, letter => letter.Id, letter => new PoolLetterItemViewModel(I18n, letter),
            (item, letter) => item.Shows(letter));
        IsEmpty = Letters.Count == 0;
    }

    /// <summary>Counselors answer this person's letters: no list, no "nothing to reply to" card, nothing to open.</summary>
    private void ShowCounselorOnly()
    {
        Letters.Clear();
        IsEmpty = false;
        IsCounselorOnly = true;
    }

    [RelayCommand]
    private Task OpenAsync(PoolLetterItemViewModel? item) =>
        item is null || !ShowsPool
            ? Task.CompletedTask
            : _navigator.GoToAsync(AppRoutes.Composer, new Dictionary<string, object> { [NavParams.LetterId] = item.Id });

    public void Receive(HzEventMessage message)
    {
        if (message.Event is not (HzLetterAvailable or HzLeaseUpdated or HzResync))
        {
            return;
        }
        if (IsCounselorOnly && message.Event is not HzResync)
        {
            // Peer letters coming and going change nothing for someone the pool is not for (the page asks again each
            // time it appears, as its list is empty).
            return;
        }
        if (!_isVisible)
        {
            _stale = true;
            return;
        }
        _debounce?.Dispose();
        _debounce = _time.CreateTimer(_ => _mainThread.BeginInvoke(() => _ = RefreshAsync()), null, RefreshDebounce, Timeout.InfiniteTimeSpan);
    }
}
