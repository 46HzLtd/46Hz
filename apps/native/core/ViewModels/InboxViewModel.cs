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

/// <summary>One of the user's letters (from the server, or from the vault while offline).</summary>
public sealed class InboxLetterItemViewModel : LocalizedObject
{
    public InboxLetterItemViewModel(I18nService i18n, InboxLetter letter)
        : base(i18n)
    {
        ArgumentNullException.ThrowIfNull(letter);
        Id = letter.Id;
        Text = letter.ProcessedText;
        Status = letter.Status;
        Risk = letter.RiskLevel;
        ReplyCount = letter.ReplyCount;
        MaxReplies = letter.MaxReplies;
        IsMasked = letter.Masked;
        IsCounselorPool = letter.Pool == LetterPool.Counselor;
        CreatedAt = letter.CreatedAt;
        TagKeys = [.. letter.EmotionTags.Concat(letter.SituationTags)];
    }

    public InboxLetterItemViewModel(I18nService i18n, VaultLetter letter, int replyCount)
        : base(i18n)
    {
        ArgumentNullException.ThrowIfNull(letter);
        Id = letter.Id;
        Text = letter.ProcessedText;
        Status = letter.Status;
        Risk = letter.RiskLevel ?? RiskLevel.Normal;
        ReplyCount = replyCount;
        CreatedAt = letter.CreatedAt;
        TagKeys = [.. letter.EmotionTags.Concat(letter.SituationTags)];
        IsFromVault = true;
    }

    public string Id { get; }

    public string? Text { get; }

    public string Excerpt => IsMasked
        ? T(LabelKeys.MaskedNotice(Status, IsCounselorPool ? LetterPool.Counselor : LetterPool.Peer))
        : DisplayFormat.Excerpt(Text, 160);

    public LetterStatus Status { get; }

    public string StatusText => T(LabelKeys.Of(Status));

    public RiskLevel Risk { get; }

    public long ReplyCount { get; }

    public int? MaxReplies { get; }

    /// <summary>A letter of the counselor pool (14 to 17): counselors answer it, so its card shows how many replies came,
    /// never a peer resonance meter (<c>n / max</c>). Absent from an older server: a peer letter.</summary>
    public bool IsCounselorPool { get; }

    public string ReplyCountText => MaxReplies is { } max && !IsCounselorPool
        ? F(LocaleKeys.ResonanceMeterLabel, ("current", ReplyCount), ("max", max))
        : F(LocaleKeys.CommentBadge, ("count", ReplyCount));

    /// <summary>As on the web, a masked letter's card shows no reply count (the server still sends the real one).</summary>
    public bool ShowsReplyCount => !IsMasked;

    public bool IsMasked { get; }

    public bool IsFromVault { get; }

    public DateTimeOffset CreatedAt { get; }

    public string DateText => DisplayFormat.Date(CreatedAt, I18n.Culture);

    public IReadOnlyList<string> TagKeys { get; }

    public string TagsText => string.Join(" ", TagKeys.Select(I18n.FormatTag));

    /// <summary>Whether this row shows <paramref name="letter"/> as the server sends it now (a list refresh keeps it
    /// then, rather than replacing it).</summary>
    public bool Shows(InboxLetter letter) =>
        !IsFromVault && Id == letter.Id && Text == letter.ProcessedText && Status == letter.Status && Risk == letter.RiskLevel
        && ReplyCount == letter.ReplyCount && MaxReplies == letter.MaxReplies && IsMasked == letter.Masked
        && IsCounselorPool == (letter.Pool == LetterPool.Counselor)
        && CreatedAt == letter.CreatedAt && TagKeys.SequenceEqual(letter.EmotionTags.Concat(letter.SituationTags));

    /// <summary>Whether this row shows the vault copy <paramref name="letter"/> with <paramref name="replyCount"/> replies.</summary>
    public bool Shows(VaultLetter letter, int replyCount) =>
        IsFromVault && Id == letter.Id && Text == letter.ProcessedText && Status == letter.Status && ReplyCount == replyCount
        && CreatedAt == letter.CreatedAt && TagKeys.SequenceEqual(letter.EmotionTags.Concat(letter.SituationTags));
}

/// <summary>A reply the user sent to someone else's letter.</summary>
public sealed class SentReplyItemViewModel : LocalizedObject
{
    public SentReplyItemViewModel(I18nService i18n, SentReplyDto reply)
        : base(i18n)
    {
        Reply = reply ?? throw new ArgumentNullException(nameof(reply));
    }

    public SentReplyDto Reply { get; }

    public string LetterId => Reply.LetterId;

    public string Excerpt => DisplayFormat.Excerpt(Reply.CoachedText, 160);

    public string StatusText => T(LabelKeys.Of(Reply.Status));

    public string ContextText => F(LocaleKeys.InboxReplyContext, ("type", T(LabelKeys.Of(Reply.LetterDesiredReplyType))));

    public string DateText => DisplayFormat.Date(Reply.CreatedAt, I18n.Culture);
}

/// <summary>
/// Inbox (spec §4.5): the user's letters and sent replies; own letters are mirrored into the keepsake vault, and
/// while the server is unreachable the vault copy is shown. <c>reply.delivered</c> refreshes and announces. A sent reply
/// can be deleted here, which is the one place that always shows it (a masked letter's page does not).
/// </summary>
public sealed partial class InboxViewModel : ViewModelBase, IRecipient<HzEventMessage>, IRecipient<LetterboxLeftMessage>
{
    private readonly HzApiClient _api;
    private readonly ActiveServerContext _active;
    private readonly KeepsakeVaultService _vault;
    private readonly INavigator _navigator;
    private readonly IDialogs _dialogs;

    /// <summary>Counts the letterboxes left: an answer asked for in one fills neither the list nor the vault after it.</summary>
    private int _left;

    public InboxViewModel(HzApiClient api, ActiveServerContext active, KeepsakeVaultService vault, INavigator navigator,
        IDialogs dialogs, IMessenger messenger, I18nService i18n)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _vault = vault ?? throw new ArgumentNullException(nameof(vault));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        ArgumentNullException.ThrowIfNull(messenger);
        messenger.Register<HzEventMessage>(this);
        messenger.Register<LetterboxLeftMessage>(this);
    }

    /// <summary>Sent replies come in steps of this many, newest first, up to the server's most: each can be deleted from
    /// here, so all of them can be reached.</summary>
    private const int SentStep = 50;

    private const int SentMax = 500;

    private int _sentLimit = SentStep;

    /// <summary>The most this server lists: one from before the longer list refuses more than its 50.</summary>
    private int _sentMax = SentMax;

    public ObservableCollection<InboxLetterItemViewModel> Letters { get; } = [];

    public ObservableCollection<SentReplyItemViewModel> SentReplies { get; } = [];

    [ObservableProperty]
    public partial bool HasLetters { get; private set; }

    [ObservableProperty]
    public partial bool HasSentReplies { get; private set; }

    /// <summary>The list is as long as it was asked for, so older replies may follow (<see cref="ShowOlderRepliesCommand"/>).</summary>
    [ObservableProperty]
    public partial bool HasOlderReplies { get; private set; }

    /// <summary>The server could not be reached: <see cref="Letters"/> comes from the vault.</summary>
    [ObservableProperty]
    public partial bool IsOffline { get; private set; }

    // Every visit reloads. A moderator's decision on the author's own letter (approved, held, routed to support)
    // arrives through no live event, so a list kept from the last visit could show a stale status.
    public override Task OnAppearingAsync() => RefreshAsync();

    // A notice ("your letter was submitted", "a reply arrived") belongs to the visit that showed it.
    public override void OnDisappearing() => NoticeKey = null;

    [RelayCommand]
    private async Task RefreshAsync()
    {
        if (_active.Origin is not { } origin)
        {
            return;
        }
        var left = _left;
        InboxResponse? inbox = null;
        var offline = false;
        await RunAsync(async () => inbox = await GetInboxAsync(), ex =>
        {
            offline = IsOfflineError(ex);
            return offline;
        });
        if (left != _left)
        {
            ErrorKey = null;
            return;
        }
        if (inbox is not null)
        {
            IsOffline = false;
            if (NoticeKey == LocaleKeys.VaultOfflineNotice)
            {
                // Back online (the session router refetches through a resync): the list is the server's again.
                NoticeKey = null;
            }
            // In place: an unchanged row keeps its element (and the keyboard focus on it) through F5 and the refreshes
            // live events trigger; a changed one (status, reply count) is replaced.
            ListSync.Sync(Letters, inbox.Letters, item => item.Id, letter => letter.Id,
                letter => new InboxLetterItemViewModel(I18n, letter), (item, letter) => item.Shows(letter));
            ListSync.Sync(SentReplies, inbox.SentReplies, item => item.Reply.Id, reply => reply.Id,
                reply => new SentReplyItemViewModel(I18n, reply), (item, reply) => item.Reply == reply);
            HasOlderReplies = SentReplies.Count >= _sentLimit && _sentLimit < _sentMax;
            foreach (var letter in inbox.Letters)
            {
                if (left != _left)
                {
                    return;
                }
                // The vault follows the server: a letter it hides leaves the vault until it is shown again.
                if (VaultLetter.FromInbox(origin, letter) is { } kept)
                {
                    await _vault.TrySaveLetterAsync(kept);
                }
                else if (letter.Masked)
                {
                    await _vault.TryHideLetterAsync(origin, letter.Id);
                }
            }
        }
        else if (offline)
        {
            IsOffline = true;
            await LoadFromVaultAsync(origin, left);
        }
        if (left != _left)
        {
            return;
        }
        HasLetters = Letters.Count > 0;
        HasSentReplies = SentReplies.Count > 0;
    }

    private async Task<InboxResponse> GetInboxAsync()
    {
        try
        {
            return await _api.GetInboxAsync(_sentLimit);
        }
        catch (ApiException ex) when (ex.Code == ErrorCode.ValidationFailed && _sentLimit > SentStep)
        {
            // An older server: it lists no more than the first step.
            _sentLimit = _sentMax = SentStep;
            return await _api.GetInboxAsync(_sentLimit);
        }
    }

    /// <summary>Reads the list again with the next older replies the user sent.</summary>
    [RelayCommand]
    private async Task ShowOlderRepliesAsync()
    {
        if (!HasOlderReplies)
        {
            return;
        }
        _sentLimit = Math.Min(_sentLimit + SentStep, _sentMax);
        await RefreshAsync();
    }

    private async Task LoadFromVaultAsync(ServerOrigin origin, int left)
    {
        try
        {
            var entries = await _vault.GetEntriesAsync();
            if (left != _left)
            {
                return;
            }
            ListSync.Sync(Letters, entries.Where(e => e.Letter.Server == origin.Value).OrderByDescending(e => e.Letter.CreatedAt).ToList(),
                item => item.Id, entry => entry.Letter.Id, entry => new InboxLetterItemViewModel(I18n, entry.Letter, entry.Replies.Count),
                (item, entry) => item.Shows(entry.Letter, entry.Replies.Count));
            NoticeKey = LocaleKeys.VaultOfflineNotice;
        }
        catch (KeepsakeVaultUnavailableException)
        {
            ErrorKey = LocaleKeys.CommonOffline;
        }
    }

    [RelayCommand]
    private Task OpenLetterAsync(InboxLetterItemViewModel? item) =>
        item is null ? Task.CompletedTask : OpenAsync(item.Id);

    [RelayCommand]
    private Task OpenSentReplyAsync(SentReplyItemViewModel? item) =>
        item is null ? Task.CompletedTask : OpenAsync(item.LetterId);

    /// <summary>Deletes a reply the user wrote, after asking. "Not found" is no success by itself: an older server
    /// answers it for the route. So the list is read again, and a reply that is still there was not deleted. A failure
    /// is said in a dialog: the page's own error line can be far away from the reply. The list from before the
    /// connection dropped keeps its buttons, and one of them tries again.</summary>
    [RelayCommand]
    private async Task DeleteSentReplyAsync(SentReplyItemViewModel? item)
    {
        if (item is null || _active.Origin is not { } origin)
        {
            return;
        }
        var confirmed = await _dialogs.ConfirmAsync(T(LocaleKeys.ReplyDeleteConfirmTitle), T(LocaleKeys.ReplyDeleteConfirmDesc),
            T(LocaleKeys.ReplyDelete), T(LocaleKeys.CommonCancel));
        if (!confirmed)
        {
            return;
        }
        var id = item.Reply.Id;
        var missing = false;
        var deleted = await RunAsync(() => _api.DeleteReplyAsync(id), ex => missing = ex.Code == ErrorCode.NotFound);
        if (!deleted && !missing)
        {
            await SayNotDeletedAsync(ErrorText);
            return;
        }
        if (deleted)
        {
            SentReplies.Remove(item);
            HasSentReplies = SentReplies.Count > 0;
            await _vault.TryRemoveLetterAsync(origin, item.LetterId);
        }
        await RefreshAsync();
        if (SentReplies.Any(reply => reply.Reply.Id == id))
        {
            await SayNotDeletedAsync(T(LocaleKeys.ErrorNotFound));
        }
        else if (ErrorKey is null)
        {
            ShowNotice(LocaleKeys.ReplyDeleted);
        }
    }

    private Task SayNotDeletedAsync(string? why)
    {
        ErrorKey = null;
        return _dialogs.AlertAsync(T(LocaleKeys.ReplyDeleteFailedTitle), why ?? T(LocaleKeys.CommonErrorFallback), T(LocaleKeys.CommonConfirm));
    }

    [RelayCommand]
    private Task WriteAsync() => _navigator.GoToRootAsync(AppRoutes.Write);

    [RelayCommand]
    private Task BrowsePoolAsync() => _navigator.GoToRootAsync(AppRoutes.Pool);

    private Task OpenAsync(string letterId) =>
        _navigator.GoToAsync(AppRoutes.Letter, new Dictionary<string, object> { [NavParams.LetterId] = letterId });

    public void Receive(LetterboxLeftMessage message)
    {
        _left++;
        Letters.Clear();
        SentReplies.Clear();
        HasLetters = false;
        HasSentReplies = false;
        HasOlderReplies = false;
        _sentLimit = SentStep;
        _sentMax = SentMax;
        IsOffline = false;
        NoticeKey = null;
        ErrorKey = null;
    }

    public void Receive(HzEventMessage message)
    {
        switch (message.Event)
        {
            case HzReplyDelivered:
                // Shown (and announced by the screen) now if the inbox is in view, else when the user comes back to it.
                ShowNotice(LocaleKeys.LetterNewReplyArrived);
                _ = RefreshAsync();
                break;
            case HzResync:
                _ = RefreshAsync();
                break;
        }
    }
}
