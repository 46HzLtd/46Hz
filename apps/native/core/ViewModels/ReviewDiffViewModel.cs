using System.Text;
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

public enum DiffKind
{
    Same,
    Removed,
    Added,
}

/// <summary>A run of text in one column of the side-by-side diff.</summary>
public sealed record DiffSegment(string Text, DiffKind Kind)
{
    public bool IsChanged => Kind != DiffKind.Same;
}

/// <summary>Word-level diff (LCS over whitespace-separated tokens, whitespace kept with each token).</summary>
public static class TextDiff
{
    /// <summary>Above this many token pairs the diff degrades to "everything changed" (bounded memory).</summary>
    public const int MaxCells = 4_000_000;

    public static (IReadOnlyList<DiffSegment> Left, IReadOnlyList<DiffSegment> Right) Compute(string left, string right)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        var a = Tokenize(left);
        var b = Tokenize(right);
        if ((long)a.Count * b.Count > MaxCells)
        {
            return ([new DiffSegment(left, DiffKind.Removed)], [new DiffSegment(right, DiffKind.Added)]);
        }
        var lcs = new int[a.Count + 1, b.Count + 1];
        for (var i = a.Count - 1; i >= 0; i--)
        {
            for (var j = b.Count - 1; j >= 0; j--)
            {
                lcs[i, j] = string.Equals(a[i].Trim(), b[j].Trim(), StringComparison.Ordinal)
                    ? lcs[i + 1, j + 1] + 1
                    : Math.Max(lcs[i + 1, j], lcs[i, j + 1]);
            }
        }
        var leftOut = new List<DiffSegment>();
        var rightOut = new List<DiffSegment>();
        int x = 0, y = 0;
        while (x < a.Count && y < b.Count)
        {
            if (string.Equals(a[x].Trim(), b[y].Trim(), StringComparison.Ordinal))
            {
                Append(leftOut, a[x++], DiffKind.Same);
                Append(rightOut, b[y++], DiffKind.Same);
            }
            else if (lcs[x + 1, y] >= lcs[x, y + 1])
            {
                Append(leftOut, a[x++], DiffKind.Removed);
            }
            else
            {
                Append(rightOut, b[y++], DiffKind.Added);
            }
        }
        while (x < a.Count)
        {
            Append(leftOut, a[x++], DiffKind.Removed);
        }
        while (y < b.Count)
        {
            Append(rightOut, b[y++], DiffKind.Added);
        }
        return (leftOut, rightOut);
    }

    private static List<string> Tokenize(string text)
    {
        var tokens = new List<string>();
        var current = new StringBuilder();
        var inSpace = false;
        foreach (var c in text)
        {
            var space = char.IsWhiteSpace(c);
            if (!space && inSpace && current.Length > 0)
            {
                tokens.Add(current.ToString());
                current.Clear();
            }
            current.Append(c);
            inSpace = space;
        }
        if (current.Length > 0)
        {
            tokens.Add(current.ToString());
        }
        return tokens;
    }

    private static void Append(List<DiffSegment> output, string token, DiffKind kind)
    {
        if (output.Count > 0 && output[^1].Kind == kind)
        {
            output[^1] = output[^1] with { Text = output[^1].Text + token };
        }
        else
        {
            output.Add(new DiffSegment(token, kind));
        }
    }
}

public enum ReviewViewMode
{
    Processed,
    Raw,
    Compare,
}

/// <summary>
/// Review before sending (spec §4.3): the raw text next to the processed (anonymized, editable) version with a
/// word-level diff, the safety-routing notice, and confirm with the delayed-delivery note
/// (<c>deliveryDelaySeconds</c> from <c>/config/public</c>, generic copy when it is 0 or unknown). Own letters are
/// kept in the vault automatically.
/// </summary>
public sealed partial class ReviewDiffViewModel : ViewModelBase, IRecipient<LetterboxLeftMessage>, IRecipient<ConsentRenewedMessage>
{
    private readonly HzApiClient _api;
    private readonly ActiveServerContext _active;
    private readonly ServerConfigService _config;
    private readonly KeepsakeVaultService _vault;
    private readonly INavigator _navigator;
    private readonly IDialogs _dialogs;
    private readonly IMessenger _messenger;
    private readonly IHaptics _haptics;

    /// <summary>Counts the letterboxes left (an answer asked for in one is not shown, kept or acted on in the next).</summary>
    private int _left;

    public ReviewDiffViewModel(HzApiClient api, ActiveServerContext active, ServerConfigService config, KeepsakeVaultService vault,
        INavigator navigator, IDialogs dialogs, IMessenger messenger, IHaptics haptics, I18nService i18n)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _vault = vault ?? throw new ArgumentNullException(nameof(vault));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _messenger = messenger ?? throw new ArgumentNullException(nameof(messenger));
        _haptics = haptics ?? throw new ArgumentNullException(nameof(haptics));
        _messenger.Register<LetterboxLeftMessage>(this);
        _messenger.Register<ConsentRenewedMessage>(this);
    }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasDraft), nameof(PreviewTranslationKo), nameof(HasPreviewTranslationKo))]
    public partial LetterDraft? Draft { get; private set; }

    public string LengthHint => LetterPresentation.LengthHint(I18n, _config, ProcessedText);

    public string OperatorTrust => LetterPresentation.Trust(I18n, _config);

    [ObservableProperty]
    public partial bool ShowTrust { get; private set; }

    [RelayCommand]
    private void ToggleTrust() => ShowTrust = !ShowTrust;

    public string? PreviewTranslationKo => !IsEdited ? Draft?.KoreanTranslation?.TranslatedText : null;

    public bool HasPreviewTranslationKo => !string.IsNullOrWhiteSpace(PreviewTranslationKo);

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(OriginalAction))]
    public partial bool ShowOriginal { get; private set; }

    public string OriginalAction => T(ShowOriginal ? LocaleKeys.TranslationHideOriginal : LocaleKeys.TranslationShowOriginal);

    [RelayCommand]
    private void ToggleOriginal() => ShowOriginal = !ShowOriginal;

    public bool HasDraft => Draft is not null;

    public string RawText => Draft?.RawText ?? string.Empty;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsEdited), nameof(CanConfirm), nameof(LengthHint), nameof(PreviewTranslationKo), nameof(HasPreviewTranslationKo))]
    [NotifyCanExecuteChangedFor(nameof(ConfirmCommand))]
    public partial string ProcessedText { get; set; } = string.Empty;

    public bool IsEdited => Draft is not null && !string.Equals(ProcessedText, Draft.ProcessedText, StringComparison.Ordinal);

    [ObservableProperty]
    public partial IReadOnlyList<DiffSegment> RawSegments { get; private set; } = [];

    [ObservableProperty]
    public partial IReadOnlyList<DiffSegment> ProcessedSegments { get; private set; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsProcessedMode), nameof(IsRawMode), nameof(IsCompareMode))]
    public partial ReviewViewMode ViewMode { get; set; } = ReviewViewMode.Compare;

    public bool IsProcessedMode => ViewMode == ReviewViewMode.Processed;

    public bool IsRawMode => ViewMode == ReviewViewMode.Raw;

    public bool IsCompareMode => ViewMode == ReviewViewMode.Compare;

    public IReadOnlyList<string> FlaggedTerms => Draft?.Analysis?.Anonymization.FlaggedTerms ?? [];

    public bool HasFlaggedTerms => FlaggedTerms.Count > 0;

    /// <summary>The letter will not reach peers (crisis routing); confirming opens the EXIT support screen.</summary>
    public bool IsSafetyRouted => Draft?.SafetyRouted == true;

    public string? RiskText => Draft is { } d ? T(LabelKeys.Of(d.RiskLevel)) : null;

    public IReadOnlyList<string> TagTexts => Draft is { } d ? [.. d.EmotionTags.Concat(d.SituationTags).Select(I18n.FormatTag)] : [];

    public string DeliveryNoteText => _config.DeliveryDelaySeconds is > 0 and var seconds
        ? F(LocaleKeys.ReviewDeliveryDelayNote, ("minutes", Math.Max(1, (int)Math.Ceiling(seconds / 60.0))))
        : T(LocaleKeys.ReviewModerationNotice);

    /// <summary>What happens to the connection record of this letter (sealed, kept for the server's live
    /// <c>originRetentionMonths</c>), said once before the confirm button.</summary>
    public string OriginNoticeText => F(LocaleKeys.PrivacyOriginNotice, ("months", _config.OriginRetentionMonths));

    /// <summary>Until it is sent, staff do not see the letter, and it is deleted after some days; null when the server
    /// does not say how many (an older one).</summary>
    public string? UnsentNoteText => _config.DraftRetentionDays is { } days ? F(LocaleKeys.ReviewUnsentNote, ("draftDays", days)) : null;

    public bool HasUnsentNote => UnsentNoteText is not null;

    public bool CanConfirm => Draft is not null && LengthHint.Length == 0 && !IsBusy;

    public override void ApplyParameters(IReadOnlyDictionary<string, object> parameters)
    {
        base.ApplyParameters(parameters);
        IsAbandoned = false;
        if (parameters.TryGetValue(NavParams.Draft, out var value) && value is LetterDraft draft)
        {
            Load(draft);
        }
        else if (parameters.TryGetValue(NavParams.LetterId, out var id) && id is string letterId)
        {
            _ = LoadByIdAsync(letterId);
        }
    }

    public override async Task OnAppearingAsync()
    {
        if (IsAbandoned)
        {
            await _navigator.GoBackAsync();
            return;
        }
        await _config.GetAsync();
        OnPropertyChanged(nameof(OperatorTrust));
        OnPropertyChanged(nameof(LengthHint));
        OnPropertyChanged(nameof(CanConfirm));
        ConfirmCommand.NotifyCanExecuteChanged();
        OnPropertyChanged(nameof(DeliveryNoteText));
        OnPropertyChanged(nameof(OriginNoticeText));
        OnPropertyChanged(nameof(UnsentNoteText));
        OnPropertyChanged(nameof(HasUnsentNote));
    }

    public void Load(LetterDraft draft)
    {
        ArgumentNullException.ThrowIfNull(draft);
        Show(draft);
    }

    public void Receive(ConsentRenewedMessage message) => DropConsentError();

    /// <summary>On Android this page can stay on its tab's stack after its person has left: the unsent letter does not
    /// stay on it.</summary>
    public void Receive(LetterboxLeftMessage message)
    {
        IsAbandoned = true;
        _left++;
        Show(null);
        NoticeKey = null;
        ErrorKey = null;
    }

    private void Show(LetterDraft? draft)
    {
        Draft = draft;
        ProcessedText = draft?.ProcessedText ?? string.Empty;
        RecomputeDiff();
        OnPropertyChanged(nameof(RawText));
        OnPropertyChanged(nameof(FlaggedTerms));
        OnPropertyChanged(nameof(HasFlaggedTerms));
        OnPropertyChanged(nameof(IsSafetyRouted));
        OnPropertyChanged(nameof(RiskText));
        OnPropertyChanged(nameof(TagTexts));
        OnPropertyChanged(nameof(CanConfirm));
        ConfirmCommand.NotifyCanExecuteChanged();
    }

    private async Task LoadByIdAsync(string letterId)
    {
        var left = _left;
        LetterDraft? draft = null;
        await RunAsync(async () => draft = await _api.GetDraftAsync(letterId));
        if (draft is not null && left == _left)
        {
            Load(draft);
        }
    }

    partial void OnProcessedTextChanged(string value) => RecomputeDiff();

    private void RecomputeDiff()
    {
        if (Draft is null)
        {
            RawSegments = ProcessedSegments = [];
            return;
        }
        var (left, right) = TextDiff.Compute(Draft.RawText, ProcessedText);
        RawSegments = left;
        ProcessedSegments = right;
    }

    [RelayCommand]
    private void SetViewMode(ReviewViewMode mode) => ViewMode = mode;

    [RelayCommand]
    private void ResetEdits()
    {
        if (Draft is not null)
        {
            ProcessedText = Draft.ProcessedText;
        }
    }

    [RelayCommand(CanExecute = nameof(CanConfirm))]
    private async Task ConfirmAsync()
    {
        if (!CanConfirm || Draft is not { } draft || _active.Origin is not { } origin)
        {
            return;
        }
        ConfirmResponse? confirmed = null;
        var left = _left;
        var text = ProcessedText;
        await RunAsync(
            async () => confirmed = await _api.ConfirmLetterAsync(new ConfirmRequest { LetterId = draft.Id, ProcessedText = text }),
            ex =>
            {
                if (ex.Code == ErrorCode.DraftNotFound)
                {
                    ErrorKey = LocaleKeys.ErrorDraftNotFound;
                    Draft = null;
                    return true;
                }
                return false;
            });
        if (confirmed is null || left != _left)
        {
            return;
        }
        await _vault.TrySaveLetterAsync(VaultLetter.FromConfirmed(origin, confirmed.Letter, draft.CreatedAt, draft.DesiredReplyType, draft.Language));
        _haptics.Perform(HapticKind.Confirm);
        _messenger.Send(new LetterSubmittedMessage(confirmed.Letter.Id));
        if (confirmed.RoutedToSupport)
        {
            await _navigator.GoToRootAsync(AppRoutes.Exit, new Dictionary<string, object> { [NavParams.Notice] = confirmed.Letter.RiskLevel == RiskLevel.Blocked
                ? LocaleKeys.ResourcesBlockedNotice : LocaleKeys.ResourcesHighRiskNotice });
        }
        else
        {
            // A letter of the counselor pool (its writer is 14 to 17) is answered by a counselor, which may take longer:
            // the notice says so. An older server sends no pool: a peer letter.
            var notice = confirmed.Letter.Pool == LetterPool.Counselor ? LocaleKeys.LetterCounselorSubmitSuccess : LocaleKeys.LetterSubmitSuccess;
            await _navigator.GoToRootAsync(AppRoutes.Inbox, new Dictionary<string, object> { [NavParams.Notice] = notice });
        }
    }

    /// <summary>Discards the draft after the user confirms (the letter cannot be brought back), then goes back to the editor.</summary>
    [RelayCommand]
    private async Task DiscardAsync()
    {
        if (Draft is { } draft)
        {
            var confirmed = await _dialogs.ConfirmAsync(T(LocaleKeys.ReviewDiscardConfirmTitle), T(LocaleKeys.ReviewDiscardConfirmDesc),
                T(LocaleKeys.ReviewDiscardConfirmButton), T(LocaleKeys.CommonCancel));
            if (!confirmed)
            {
                return;
            }
            try
            {
                await _api.DeleteDraftAsync(draft.Id);
            }
            catch (ApiException)
            {
                // Drafts expire server-side anyway.
            }
        }
        await _navigator.GoBackAsync();
    }

    [RelayCommand]
    private Task OpenExitAsync() => _navigator.GoToAsync(AppRoutes.Exit);

    protected override void OnPropertyChanged(System.ComponentModel.PropertyChangedEventArgs e)
    {
        base.OnPropertyChanged(e);
        if (e.PropertyName == nameof(IsBusy))
        {
            OnPropertyChanged(nameof(CanConfirm));
            ConfirmCommand.NotifyCanExecuteChanged();
        }
    }
}
