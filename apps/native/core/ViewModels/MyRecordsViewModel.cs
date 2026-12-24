using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;

namespace Hz46.Core.ViewModels;

/// <summary>
/// One origin record kept about the user: made when they sent a letter, a reply or a passage comment. Only what the
/// server holds in clear is shown (time, app kind, operating system family, retention tier, keep-until date). What is
/// sealed with the record never reaches the app: it appears as "sealed, kept until …" alone. The network (ASN) is not
/// recorded; an older server's extra <c>asn</c>/<c>asnName</c> fields are ignored and never shown.
/// </summary>
public sealed class MyOriginRecordItemViewModel : LocalizedObject
{
    public MyOriginRecordItemViewModel(I18nService i18n, MyOriginRecord record)
        : base(i18n)
    {
        Record = record ?? throw new ArgumentNullException(nameof(record));
    }

    public MyOriginRecord Record { get; }

    /// <summary>The record's id, which the person quotes when asking to see the sealed items.</summary>
    public string Id => Record.Id ?? string.Empty;

    /// <summary>The letter the record belongs to; <c>null</c> once the letter, reply or comment was deleted.</summary>
    public string? LetterId => string.IsNullOrWhiteSpace(Record.LetterId) ? null : Record.LetterId;

    public bool CanOpenLetter => LetterId is not null;

    /// <summary>What was sent is gone; the record stays until its date.</summary>
    public bool IsTargetDeleted => LetterId is null;

    public string TypeText => T(LabelKeys.Of(Record.TargetType));

    public string TargetDeletedText => T(LocaleKeys.RecordsTargetDeleted);

    public string? CollectedAtText => Record.CollectedAt is { } at
        ? F(LocaleKeys.RecordsCollectedAt, ("date", DisplayFormat.Date(at, I18n.Culture)))
        : null;

    public bool HasCollectedAt => Record.CollectedAt is not null;

    public string ClientText => F(LocaleKeys.RecordsClientLabel, ("client", T(LabelKeys.OfRecordClient(Record.Client))));

    public string OsText => F(LocaleKeys.RecordsOsFamilyLabel, ("os", T(LabelKeys.Of(Record.OsFamily))));

    public string TierText => F(LocaleKeys.RecordsTierLabel, ("tier", T(LabelKeys.Of(Record.Tier))));

    public string KeepUntilText => Record.KeepUntil is { } until
        ? F(LocaleKeys.RecordsKeepUntil, ("date", DisplayFormat.Date(until, I18n.Culture)))
        : T(LocaleKeys.RecordsKeepUntilUnknown);

    /// <summary>The clear fields, one per line: when it was sent, the app kind, the operating system family, the
    /// retention tier and the keep-until date.</summary>
    public string DetailsText => string.Join('\n',
        new[] { CollectedAtText, ClientText, OsText, TierText, KeepUntilText }.Where(line => !string.IsNullOrEmpty(line)));

    /// <summary>Which items are sealed with the record (their names only), or that nothing is; <c>null</c> when the
    /// server did not say.</summary>
    public string? SealedItemsText => Record.Sealed switch
    {
        true => T(LocaleKeys.RecordsSealedItems),
        false => T(LocaleKeys.RecordsSealedNone),
        null => null,
    };

    public bool HasSealedItemsText => Record.Sealed is not null;

    /// <summary>"Sealed, kept until …": all the app ever learns of the sealed items.</summary>
    public string? SealedUntilText => Record.Sealed == true && Record.KeepUntil is { } until
        ? F(LocaleKeys.RecordsSealed, ("date", DisplayFormat.Date(until, I18n.Culture)))
        : null;

    public bool HasSealedUntil => SealedUntilText is not null;

    public string? RecordIdText => Id.Length > 0 ? F(LocaleKeys.RecordsRecordId, ("id", Id)) : null;

    public bool HasRecordId => Id.Length > 0;

    public string OpenLetterText => T(LocaleKeys.RecordsOpenLetter);

    /// <summary>"Open the letter · Letter · Sent: …" for screen readers (every record has the same button).</summary>
    public string OpenLetterDescription =>
        string.Join(" · ", new[] { OpenLetterText, TypeText, CollectedAtText }.Where(part => !string.IsNullOrEmpty(part)));
}

/// <summary>The sealed copy kept of a troubling letter the user deleted: that it exists and until when, never its
/// content.</summary>
public sealed class MySealedCopyItemViewModel : LocalizedObject
{
    public MySealedCopyItemViewModel(I18nService i18n, MySealedCopy copy)
        : base(i18n)
    {
        Copy = copy ?? throw new ArgumentNullException(nameof(copy));
    }

    public MySealedCopy Copy { get; }

    public string Id => Copy.Id ?? string.Empty;

    public string Text => Copy is { DeletedAt: { } deletedAt, KeepUntil: { } until }
        ? F(LocaleKeys.RecordsSealedCopyItem, ("deletedAt", DisplayFormat.Date(deletedAt, I18n.Culture)),
            ("date", DisplayFormat.Date(until, I18n.Culture)))
        : T(LocaleKeys.RecordsKeepUntilUnknown);

    public string? RecordIdText => Id.Length > 0 ? F(LocaleKeys.RecordsRecordId, ("id", Id)) : null;

    public bool HasRecordId => Id.Length > 0;
}

/// <summary>One provision of the user's records to an authority, listed only once it may be shown to them.</summary>
public sealed class MyProvisionItemViewModel : LocalizedObject
{
    public MyProvisionItemViewModel(I18nService i18n, MyProvision provision)
        : base(i18n)
    {
        Provision = provision ?? throw new ArgumentNullException(nameof(provision));
    }

    public MyProvision Provision { get; }

    /// <summary>Tells one provision from another in the list (a provision has no id of its own here).</summary>
    public string Key => KeyOf(Provision);

    /// <summary>The legal basis in words (a search warrant, a court-approved request, a court order, an emergency
    /// request); a code this build has no label for (a newer server's) is shown as it is, like the web.</summary>
    public string BasisText => Label(LabelKeys.OfProvisionBasis(Provision.Basis), Provision.Basis);

    /// <summary>Date, authority and legal basis. The date and the basis go in first, so the authority's name, which is
    /// free text, is shown as it is. The person's own request went to nobody else: that is said in the app's language, as the
    /// note that asks to look for it does (the server only knows its own default).</summary>
    public string Text => F(LocaleKeys.RecordsProvisionItem,
        ("date", Provision.ProvidedAt is { } at ? DisplayFormat.Date(at, I18n.Culture) : string.Empty),
        ("basis", BasisText),
        ("authority", Provision.Basis == "SUBJECT_REQUEST" ? T(LocaleKeys.RecordsProvisionSelf) : Provision.Authority ?? string.Empty));

    /// <summary>The kinds of the user's items that were provided, in words and in the server's order (the
    /// connection record, the text they wrote, the sealed copy of a deleted letter); <c>null</c> when none is named.</summary>
    public string? ItemsText => ItemLabels() is { Count: > 0 } labels
        ? F(LocaleKeys.RecordsProvisionItems, ("items", string.Join(", ", labels)))
        : null;

    public bool HasItems => ItemLabels().Count > 0;

    private List<string> ItemLabels() =>
        (Provision.Items ?? [])
            .Where(kind => !string.IsNullOrWhiteSpace(kind))
            .Select(kind => Label(LabelKeys.OfProvisionItemKind(kind), kind))
            .ToList();

    private string Label(string? key, string? code) => key is not null ? T(key) : code?.Trim() ?? string.Empty;

    internal static string KeyOf(MyProvision provision) => string.Join('\u001f',
        provision.ProvidedAt?.ToUnixTimeMilliseconds().ToString(CultureInfo.InvariantCulture) ?? string.Empty,
        provision.Authority ?? string.Empty, provision.Basis ?? string.Empty, string.Join(',', provision.Items ?? []));
}

/// <summary>
/// "My records" (<c>GET /session/records</c>): what the server keeps about this letterbox, and nothing about anyone
/// else. The date the user consented to the processing of sensitive information, one record per letter, reply and
/// passage comment they sent (newest first), the sealed copies of deleted troubling letters, the provisions to
/// authorities that may be shown, where to ask to see the sealed items (with the way to the server's privacy policy),
/// and the ways to the letterbox, where a letter is deleted, and to deleting the whole letterbox. Read-only: nothing here changes anything, and no sealed
/// value ever reaches the app.
/// </summary>
public sealed partial class MyRecordsViewModel : ViewModelBase, IRecipient<LetterboxLeftMessage>
{
    private readonly HzApiClient _api;
    private readonly ServerConfigService _config;
    private readonly PrivacyPolicyLink _privacy;
    private readonly INavigator _navigator;

    public MyRecordsViewModel(HzApiClient api, ServerConfigService config, PrivacyPolicyLink privacy, INavigator navigator,
        IMessenger messenger, I18nService i18n)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _privacy = privacy ?? throw new ArgumentNullException(nameof(privacy));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        ArgumentNullException.ThrowIfNull(messenger);
        messenger.Register<LetterboxLeftMessage>(this);
    }

    /// <summary>The server's answer; <c>null</c> until the first one arrived.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasLoaded), nameof(HasConsent), nameof(ConsentText), nameof(ConsentVersionText),
        nameof(HasConsentVersion), nameof(RetentionNoteText), nameof(HasRetentionNote), nameof(OriginsTruncatedText),
        nameof(IsOriginsTruncated), nameof(ContactText))]
    public partial MyRecordsResponse? Records { get; private set; }

    /// <summary>The records are shown (the sections stay hidden until then, so nothing reads as "none kept" before
    /// the server answered).</summary>
    public bool HasLoaded => Records is not null;

    // ---- consent ----

    public bool HasConsent => Records?.SensitiveConsentAt is not null;

    /// <summary>"Consented on …", or that the letterbox is older than the consent.</summary>
    public string ConsentText => Records?.SensitiveConsentAt is { } at
        ? F(LocaleKeys.RecordsConsentAt, ("date", DisplayFormat.Date(at, I18n.Culture)))
        : T(LocaleKeys.RecordsConsentNone);

    public string? ConsentVersionText => HasConsent && !string.IsNullOrWhiteSpace(Records?.ConsentVersion)
        ? F(LocaleKeys.RecordsConsentVersion, ("version", Records!.ConsentVersion!.Trim()))
        : null;

    public bool HasConsentVersion => ConsentVersionText is not null;

    // ---- origin records ----

    public ObservableCollection<MyOriginRecordItemViewModel> Origins { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsOriginsEmpty))]
    public partial bool HasOrigins { get; private set; }

    public bool ShowsOriginsEmpty => HasLoaded && !HasOrigins;

    public bool IsOriginsTruncated => Records?.OriginsTruncated == true;

    public string? OriginsTruncatedText => IsOriginsTruncated
        ? F(LocaleKeys.RecordsOriginsTruncated, ("count", Records?.Origins?.Count ?? 0))
        : null;

    /// <summary>How long ordinary and troubling records are kept, with the months the server computed the dates
    /// with (else the published ones); <c>null</c> when a number is missing.</summary>
    public string? RetentionNoteText
    {
        get
        {
            if (Records is null)
            {
                return null;
            }
            var originMonths = Records.OriginRetentionMonths is > 0 and var live ? live : _config.OriginRetentionMonths;
            var troublingMonths = Records.TroublingRetentionMonths is > 0 and var kept ? kept : _config.TroublingRetentionMonths;
            return troublingMonths is { } months
                ? F(LocaleKeys.RecordsRetentionNote, ("originMonths", originMonths), ("troublingMonths", months))
                : null;
        }
    }

    public bool HasRetentionNote => RetentionNoteText is not null;

    // ---- sealed copies of deleted letters ----

    public ObservableCollection<MySealedCopyItemViewModel> SealedCopies { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsSealedCopiesEmpty))]
    public partial bool HasSealedCopies { get; private set; }

    public bool ShowsSealedCopiesEmpty => HasLoaded && !HasSealedCopies;

    // ---- provisions to authorities ----

    public ObservableCollection<MyProvisionItemViewModel> Provisions { get; } = [];

    /// <summary>Some provision may be shown. When none is listed the screen says one sentence, the same whether none
    /// exists or one exists that may not be shown (the server's answer is the same too).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsProvisionsEmpty))]
    public partial bool HasProvisions { get; private set; }

    public bool ShowsProvisionsEmpty => HasLoaded && !HasProvisions;

    // ---- asking to see the sealed items ----

    /// <summary>The operator's contact, or the pointer to the privacy policy when none is set.</summary>
    public string ContactText => !string.IsNullOrWhiteSpace(Records?.Contact)
        ? F(LocaleKeys.RecordsContact, ("contact", Records!.Contact!.Trim()))
        : T(LocaleKeys.RecordsContactFallback);

    /// <summary>The server's privacy policy can be opened from the contact section (where the fallback points).</summary>
    public bool HasPrivacyPolicy => _privacy.IsAvailable;

    // Every visit reloads: a record made or a letter deleted since the last visit shows.
    public override Task OnAppearingAsync() => IsAbandoned ? _navigator.GoBackAsync() : RefreshAsync();

    /// <summary>On Android this page can stay on the Settings tab after its person has left: none of the records stays on
    /// it.</summary>
    public void Receive(LetterboxLeftMessage message)
    {
        IsAbandoned = true;
        Show(new MyRecordsResponse());
        Records = null;
        ErrorKey = null;
    }

    [RelayCommand]
    private async Task RefreshAsync()
    {
        if (IsBusy)
        {
            return;
        }
        // The published retention months back the note up when the answer carries none.
        await _config.GetAsync();
        MyRecordsResponse? loaded = null;
        await RunAsync(async () => loaded = await _api.GetMyRecordsAsync(), ex =>
        {
            // Being offline, an ended session and the rate limit have their own words; anything else (a server from
            // before this route answers "not found") is "could not be loaded".
            if (IsOfflineError(ex) || ex.Code is ErrorCode.Unauthenticated or ErrorCode.Suspended or ErrorCode.RateLimited)
            {
                return false;
            }
            ErrorKey = LocaleKeys.RecordsLoadError;
            return true;
        });
        if (loaded is not null && !IsAbandoned)
        {
            Show(loaded);
        }
    }

    /// <summary>In place: an unchanged row keeps its element (and the keyboard focus on it) through a reload.</summary>
    private void Show(MyRecordsResponse records)
    {
        ListSync.Sync(Origins, records.Origins ?? [], item => item.Id, record => record.Id ?? string.Empty,
            record => new MyOriginRecordItemViewModel(I18n, record), (item, record) => item.Record == record);
        ListSync.Sync(SealedCopies, records.SealedCopies ?? [], item => item.Id, copy => copy.Id ?? string.Empty,
            copy => new MySealedCopyItemViewModel(I18n, copy), (item, copy) => item.Copy == copy);
        ListSync.Sync(Provisions, records.Provisions ?? [], item => item.Key, MyProvisionItemViewModel.KeyOf,
            provision => new MyProvisionItemViewModel(I18n, provision));
        Records = records;
        HasOrigins = Origins.Count > 0;
        HasSealedCopies = SealedCopies.Count > 0;
        HasProvisions = Provisions.Count > 0;
        OnPropertyChanged(nameof(ShowsOriginsEmpty));
        OnPropertyChanged(nameof(ShowsSealedCopiesEmpty));
        OnPropertyChanged(nameof(ShowsProvisionsEmpty));
    }

    /// <summary>Opens the letter a record belongs to (the letter itself, or the one the reply or comment is on).</summary>
    [RelayCommand]
    private Task OpenLetterAsync(MyOriginRecordItemViewModel? item) =>
        item?.LetterId is { } letterId
            ? _navigator.GoToAsync(AppRoutes.Letter, new Dictionary<string, object> { [NavParams.LetterId] = letterId })
            : Task.CompletedTask;

    /// <summary>To the letterbox, where a letter (and its replies with it) is deleted on its own page.</summary>
    [RelayCommand]
    private Task OpenLetterboxAsync() => _navigator.GoToRootAsync(AppRoutes.Inbox);

    /// <summary>The screen that deletes the whole letterbox (nothing is deleted from here).</summary>
    [RelayCommand]
    private Task OpenDeleteMailboxAsync() => _navigator.GoToAsync(AppRoutes.DeleteMailbox);

    /// <summary>The server's privacy policy in the system browser (its contact, the protection officer, the retention
    /// months and how to ask for the sealed items). Asks the API nothing.</summary>
    [RelayCommand]
    private async Task OpenPrivacyPolicyAsync()
    {
        if (!await _privacy.OpenAsync())
        {
            ErrorKey = LocaleKeys.CommonErrorFallback;
        }
    }
}
