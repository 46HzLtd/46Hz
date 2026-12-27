using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Safety;
using Hz46.Core.Session;
using Hz46.Core.Vault;

namespace Hz46.Core.ViewModels;

/// <summary>
/// Review before sending (spec §4.3): the letter with its personal details masked, which its writer checks and may
/// edit, the safety-routing notice, and confirm with the delayed-delivery note (<c>deliveryDelaySeconds</c> from
/// <c>/config/public</c>, generic copy when it is 0 or unknown). There is no other version to compare it with: the
/// server seals what was typed on receipt and gives it to no one. Own letters are kept in the vault automatically.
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

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsEdited), nameof(CanConfirm), nameof(LengthHint), nameof(PreviewTranslationKo), nameof(HasPreviewTranslationKo))]
    [NotifyCanExecuteChangedFor(nameof(ConfirmCommand))]
    public partial string ProcessedText { get; set; } = string.Empty;

    /// <summary>Whether the person changed the text. A Windows text box gives it back with line ends of its own, which is
    /// no change.</summary>
    public bool IsEdited => Draft is not null
        && !string.Equals(LineEnds.Unix(ProcessedText), LineEnds.Unix(Draft.ProcessedText), StringComparison.Ordinal);

    /// <summary>The kinds of detail that were masked, never the words themselves. The server gives the kinds its rules
    /// found fixed English names (<see cref="PiiCategories"/>), read here in the person's language; a kind it names in
    /// the letter's language stays as it is.</summary>
    public IReadOnlyList<string> FlaggedTerms => [.. (Draft?.Analysis?.Anonymization.FlaggedTerms ?? [])
        .Select(term => PiiCategories.TryParse(term, out var kind) ? T(PiiCategories.LabelKey(kind)) : term)
        .Distinct(StringComparer.Ordinal)];

    public bool HasFlaggedTerms => FlaggedTerms.Count > 0;

    /// <summary>The letter will not reach peers (crisis routing); confirming opens the EXIT support screen.</summary>
    public bool IsSafetyRouted => Draft?.SafetyRouted == true;

    public IReadOnlyList<string> TagTexts => Draft is { } d ? [.. d.EmotionTags.Concat(d.SituationTags).Select(I18n.FormatTag)] : [];

    public string DeliveryNoteText => _config.DeliveryDelaySeconds is > 0 and var seconds
        ? F(LocaleKeys.ReviewDeliveryDelayNote, ("minutes", Math.Max(1, (int)Math.Ceiling(seconds / 60.0))))
        : T(LocaleKeys.ReviewModerationNotice);

    /// <summary>When staff read it, once the server says so. Not beside a letter that leads to the helplines at once.</summary>
    public string? ReadingHoursText => IsSafetyRouted ? null : LetterPresentation.ReadingHours(I18n, _config);

    public bool HasReadingHours => ReadingHoursText is not null;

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
        OnPropertyChanged(nameof(ReadingHoursText));
        OnPropertyChanged(nameof(HasReadingHours));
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
        OnPropertyChanged(nameof(FlaggedTerms));
        OnPropertyChanged(nameof(HasFlaggedTerms));
        OnPropertyChanged(nameof(IsSafetyRouted));
        OnPropertyChanged(nameof(ReadingHoursText));
        OnPropertyChanged(nameof(HasReadingHours));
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
        var text = LineEnds.Unix(ProcessedText);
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

    /// <summary>Discards the draft after the user confirms (the letter cannot be brought back), then goes back to the
    /// editor, which clears its text.</summary>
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
            _messenger.Send(new LetterDiscardedMessage());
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
