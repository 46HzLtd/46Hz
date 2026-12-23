using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.Support;

namespace Hz46.Core.ViewModels;

/// <summary>
/// Anonymous onboarding (spec §4.2): age range, preferred reply type and the separate consent to the processing of
/// sensitive information → <c>POST /session/onboard</c> (the token goes to secure storage inside
/// <see cref="HzApiClient"/>). The migration code is shown ONCE from memory, with copy and an opt-in "keep in this
/// device's secure storage" (per server); continuing forgets it.
/// <para>
/// "Under 14" makes no letterbox: answering it (pressing Start with it chosen; choosing alone commits nothing, so
/// stepping through the choices with the arrow keys is safe) sends nothing to any server, shows the support screen
/// with the youth line instead, and is remembered on this device by <see cref="Under14Gate"/>, so the age question
/// cannot simply be answered again right away. All of it works without a server.
/// </para>
/// </summary>
public sealed partial class OnboardingViewModel : ViewModelBase
{
    /// <summary>The bundled youth line shown to someone under 14 (Republic of Korea: 1388).</summary>
    public const string YouthLineId = "kr-1388";

    private readonly HzApiClient _api;
    private readonly SessionStore _sessions;
    private readonly ActiveServerContext _active;
    private readonly ServerConfigService _config;
    private readonly Under14Gate _under14;
    private readonly IClipboard _clipboard;
    private readonly IPhoneDialer _dialer;
    private readonly PrivacyPolicyLink _privacy;
    private readonly INavigator _navigator;
    private readonly ISessionRouter _router;

    public OnboardingViewModel(HzApiClient api, SessionStore sessions, ActiveServerContext active, ServerConfigService config,
        IPreferences preferences, IClipboard clipboard, IPhoneDialer dialer, PrivacyPolicyLink privacy, INavigator navigator,
        ISessionRouter router, I18nService i18n, TimeProvider? timeProvider = null)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _sessions = sessions ?? throw new ArgumentNullException(nameof(sessions));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _under14 = new Under14Gate(preferences ?? throw new ArgumentNullException(nameof(preferences)), timeProvider);
        _clipboard = clipboard ?? throw new ArgumentNullException(nameof(clipboard));
        _dialer = dialer ?? throw new ArgumentNullException(nameof(dialer));
        _privacy = privacy ?? throw new ArgumentNullException(nameof(privacy));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _router = router ?? throw new ArgumentNullException(nameof(router));
        AgeOptions =
        [
            new(i18n, OnboardAgeRange.Under14, LabelKeys.Of(OnboardAgeRange.Under14)),
            new(i18n, OnboardAgeRange.Under18, LabelKeys.Of(OnboardAgeRange.Under18)),
            new(i18n, OnboardAgeRange.Adult, LabelKeys.Of(OnboardAgeRange.Adult)),
        ];
        ReplyTypeOptions = [.. LabelKeys.ReplyTypes.Select(t => new OptionItem<ReplyType>(i18n, t, LabelKeys.Of(t)))];
        YouthLine = new HotlineItemViewModel(i18n, CrisisHotlines.ById(YouthLineId));
        SelectedReplyType = ReplyTypeOptions[0];
        IsUnder14Blocked = _under14.IsBlocked;
    }

    /// <summary>Under 14, 14 to 17, 18 and over, in that order.</summary>
    public IReadOnlyList<OptionItem<OnboardAgeRange>> AgeOptions { get; }

    public IReadOnlyList<OptionItem<ReplyType>> ReplyTypeOptions { get; }

    /// <summary>The chosen age range; <c>null</c> until the person chooses one (and again once an "under 14" answer is
    /// forgotten). Nothing is chosen beforehand: the range decides who reads the letters and cannot be changed later, so
    /// a 15-year-old who skips the question must not become an adult.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsUnder18CounselorNote))]
    public partial OptionItem<OnboardAgeRange>? SelectedAge { get; set; }

    /// <summary>
    /// "14 to 17" is chosen on a server with the counselor pool (<c>counselorPool</c> in its public config, since this
    /// screen runs before there is a session): the note that counselors answer the letters, that the letterbox answers
    /// no one else's, and that the band cannot be changed later. Never on a server without the pool, where minors are
    /// answered by peers as before.
    /// </summary>
    public bool ShowsUnder18CounselorNote => SelectedAge?.Value == OnboardAgeRange.Under18 && _config.CounselorPool;

    [ObservableProperty]
    public partial OptionItem<ReplyType> SelectedReplyType { get; set; }

    /// <summary>The server the account is created on.</summary>
    public string? ServerName => _active.Current?.NameFor(I18n.CurrentLocale);

    // ---- consent to the processing of sensitive information ----

    /// <summary>The consent box. Nothing is sent to the server while it is unchecked.</summary>
    [ObservableProperty]
    public partial bool HasConsented { get; set; }

    /// <summary>
    /// How long things are kept, with the server's live retention months. <c>null</c> while the months for records
    /// held for a safety review are unknown (a server from before it published them, which keeps no such records):
    /// the screen then leaves the paragraph out rather than state a number it does not have.
    /// </summary>
    public string? ConsentRetentionText => _config.TroublingRetentionMonths is { } troublingMonths
        ? F(LocaleKeys.OnboardingConsentRetention, ("originMonths", _config.OriginRetentionMonths), ("troublingMonths", troublingMonths))
        : null;

    public bool HasConsentRetention => ConsentRetentionText is not null;

    /// <summary>The version of the consent wording this build shows (sent with the consent, stored with its time).</summary>
    public string ConsentVersion => T(LocaleKeys.OnboardingConsentVersion);

    /// <summary>The chosen server's privacy policy can be read before the letterbox is made (the server is known
    /// here: it was picked before this screen).</summary>
    public bool HasPrivacyPolicy => _privacy.IsAvailable;

    partial void OnHasConsentedChanged(bool value)
    {
        if (value && ErrorKey == LocaleKeys.OnboardingConsentRequired)
        {
            ErrorKey = null;
        }
    }

    // ---- under 14 ----

    /// <summary>"Under 14" was answered on this device within <see cref="Under14Gate.RememberFor"/>: no letterbox can
    /// be made, the screen shows the support notice and the youth line instead of the choices.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsChoices), nameof(Under14RetryText))]
    public partial bool IsUnder14Blocked { get; private set; }

    /// <summary>The first step (choices, consent, Start) shows: no code is revealed and the device is not held.</summary>
    public bool ShowsChoices => !IsCodeRevealed && !IsUnder14Blocked;

    /// <summary>The youth line (1388), bundled with the app like every hotline: shown without a server.</summary>
    public HotlineItemViewModel YouthLine { get; }

    /// <summary>"You can choose again in N hours" (whole hours, rounded up).</summary>
    public string Under14RetryText => F(LocaleKeys.OnboardingUnder14Retry, ("hours", Math.Max(1, _under14.HoursLeft)));

    /// <summary>Whether the device can dial (else the number is copied).</summary>
    public bool CanDial => _dialer.IsSupported;

    /// <summary>Shown once after onboarding; never persisted unless the user opts in.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsCodeRevealed), nameof(ShowsChoices))]
    public partial string? MigrationCode { get; private set; }

    public bool IsCodeRevealed => MigrationCode is not null;

    [ObservableProperty]
    public partial bool IsCodeCopied { get; private set; }

    [ObservableProperty]
    public partial bool IsCodeSavedSecurely { get; private set; }

    public override async Task OnAppearingAsync()
    {
        RefreshUnder14();
        // The consent states the server's retention months (the session router fetched the config already; this
        // covers a screen opened another way).
        await _config.GetAsync();
        OnPropertyChanged(nameof(ConsentRetentionText));
        OnPropertyChanged(nameof(HasConsentRetention));
        OnPropertyChanged(nameof(ServerName));
        OnPropertyChanged(nameof(HasPrivacyPolicy));
        OnPropertyChanged(nameof(ShowsUnder18CounselorNote));
    }

    /// <summary>Follows the remembered answer: holds the screen while it is remembered, and opens the question again
    /// (with no age chosen and the consent unchecked) once it is forgotten.</summary>
    private void RefreshUnder14()
    {
        var blocked = _under14.IsBlocked;
        if (IsUnder14Blocked && !blocked)
        {
            SelectedAge = null;
            HasConsented = false;
        }
        IsUnder14Blocked = blocked;
        OnPropertyChanged(nameof(Under14RetryText));
    }

    /// <summary>The answer was "under 14": nothing is sent, the device remembers it and the screen changes.</summary>
    private void HoldUnder14()
    {
        _under14.Remember();
        ErrorKey = null;
        NoticeKey = null;
        HasConsented = false;
        IsUnder14Blocked = true;
        OnPropertyChanged(nameof(Under14RetryText));
    }

    partial void OnSelectedAgeChanged(OptionItem<OnboardAgeRange>? value)
    {
        foreach (var option in AgeOptions)
        {
            option.IsSelected = ReferenceEquals(option, value);
        }
        if (value is not null && ErrorKey == LocaleKeys.OnboardingAgeRequired)
        {
            ErrorKey = null;
        }
    }

    partial void OnSelectedReplyTypeChanged(OptionItem<ReplyType> value)
    {
        foreach (var option in ReplyTypeOptions)
        {
            option.IsSelected = ReferenceEquals(option, value);
        }
    }

    [RelayCommand]
    private void SelectAge(OptionItem<OnboardAgeRange>? option)
    {
        if (option is not null && !IsUnder14Blocked)
        {
            SelectedAge = option;
        }
    }

    [RelayCommand]
    private void SelectReplyType(OptionItem<ReplyType>? option)
    {
        if (option is not null)
        {
            SelectedReplyType = option;
        }
    }

    [RelayCommand]
    private async Task StartAsync()
    {
        if (IsBusy || IsCodeRevealed)
        {
            return;
        }
        RefreshUnder14();
        if (IsUnder14Blocked)
        {
            return;
        }
        if (SelectedAge is not { Value: var age })
        {
            ErrorKey = LocaleKeys.OnboardingAgeRequired;
            return;
        }
        // The age comes first, as on the server: under 14 is answered before the consent is looked at.
        if (age == OnboardAgeRange.Under14)
        {
            HoldUnder14();
            return;
        }
        if (!HasConsented)
        {
            ErrorKey = LocaleKeys.OnboardingConsentRequired;
            return;
        }
        await RunAsync(async () =>
        {
            var response = await _api.OnboardAsync(new OnboardRequest
            {
                AgeRange = age,
                PreferredReplyType = SelectedReplyType.Value,
                Language = I18n.CurrentLocale,
                SensitiveConsent = true,
                ConsentVersion = ConsentVersion,
            });
            IsCodeCopied = false;
            IsCodeSavedSecurely = false;
            MigrationCode = response.MigrationCode;
        }, ex =>
        {
            // Never sent by this screen with "under 14"; a server that answers so anyway is believed.
            if (ex.Code == ErrorCode.Under14)
            {
                HoldUnder14();
                return true;
            }
            return false;
        });
    }

    /// <summary>The support screen (EXIT): bundled hotlines and the breathing guide, open without a session.</summary>
    [RelayCommand]
    private Task OpenSupportAsync() => _navigator.GoToAsync(AppRoutes.Exit);

    /// <summary>
    /// The chosen server's privacy policy in the system browser, readable before consenting. It sends nothing to the
    /// API and changes nothing on this screen: the choices and the consent box stay as they are.
    /// </summary>
    [RelayCommand]
    private async Task OpenPrivacyPolicyAsync()
    {
        if (!await _privacy.OpenAsync())
        {
            ErrorKey = LocaleKeys.CommonErrorFallback;
        }
    }

    /// <summary>Calls the youth line, or copies its number where the device cannot dial (as the support screen does).</summary>
    [RelayCommand]
    private async Task CallYouthLineAsync()
    {
        if (_dialer.IsSupported)
        {
            try
            {
                _dialer.Open(YouthLine.Number);
                return;
            }
            catch (Exception ex) when (ex is NotSupportedException or InvalidOperationException or ArgumentException)
            {
                // Fall through to copying the number.
            }
        }
        await _clipboard.SetTextAsync(YouthLine.Number);
        ShowNotice(LocaleKeys.ResourcesNumberCopied);
    }

    [RelayCommand]
    private async Task CopyCodeAsync()
    {
        if (MigrationCode is { } code)
        {
            await _clipboard.SetTextAsync(code);
            IsCodeCopied = true;
        }
    }

    [RelayCommand]
    private async Task SaveCodeSecurelyAsync()
    {
        if (MigrationCode is { } code && _active.Origin is { } origin)
        {
            await RunAsync(async () =>
            {
                await _sessions.SaveMigrationCodeAsync(origin, code);
                IsCodeSavedSecurely = true;
            });
        }
    }

    /// <summary>"I kept it safe" → the code leaves memory, the editor opens.</summary>
    [RelayCommand]
    private async Task ContinueAsync()
    {
        MigrationCode = null;
        await _router.CompleteSignInAsync(AppRoutes.Write);
    }

    [RelayCommand]
    private Task OpenRecoveryAsync() => _navigator.GoToAsync(AppRoutes.Recovery);

    [RelayCommand]
    private Task ChangeServerAsync() => _navigator.GoToRootAsync(AppRoutes.ServerPicker);
}

/// <summary>
/// Migration-code recovery (spec §4.2): accepts <c>46HZ-XXXX-XXXX</c>, the server's configured prefix, or just
/// <c>XXXX-XXXX</c>; paste from the clipboard restores immediately; a code kept in secure storage for this server
/// can be used directly. Success stores the new session token (inside <see cref="HzApiClient"/>).
/// </summary>
public sealed partial class MigrationRecoveryViewModel : ViewModelBase
{
    public const string LegacyPrefix = "46HZ-";

    private readonly HzApiClient _api;
    private readonly SessionStore _sessions;
    private readonly ActiveServerContext _active;
    private readonly ServerConfigService _config;
    private readonly IClipboard _clipboard;
    private readonly ISessionRouter _router;
    private string? _typedPrefix;

    public MigrationRecoveryViewModel(HzApiClient api, SessionStore sessions, ActiveServerContext active, ServerConfigService config,
        IClipboard clipboard, ISessionRouter router, I18nService i18n)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _sessions = sessions ?? throw new ArgumentNullException(nameof(sessions));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _clipboard = clipboard ?? throw new ArgumentNullException(nameof(clipboard));
        _router = router ?? throw new ArgumentNullException(nameof(router));
    }

    /// <summary>The prefix badge in front of the input (the server's configured prefix).</summary>
    public string Prefix => _config.MigrationCodePrefix;

    /// <summary>The <c>XXXX-XXXX</c> part (formatted as typed).</summary>
    [ObservableProperty]
    public partial string CodePart { get; set; } = string.Empty;

    [ObservableProperty]
    public partial bool HasSavedCode { get; private set; }

    private bool _formatting;

    partial void OnCodePartChanged(string value)
    {
        if (_formatting)
        {
            return;
        }
        _formatting = true;
        try
        {
            var trimmed = (value ?? string.Empty).Trim().ToUpperInvariant();
            if (trimmed.StartsWith(LegacyPrefix.TrimEnd('-'), StringComparison.Ordinal))
            {
                _typedPrefix = LegacyPrefix;
            }
            else if (Prefix.Length > 0 && trimmed.StartsWith(Prefix.ToUpperInvariant().TrimEnd('-'), StringComparison.Ordinal))
            {
                _typedPrefix = Prefix.ToUpperInvariant();
            }
            CodePart = FormatCodePart(value ?? string.Empty, Prefix);
        }
        finally
        {
            _formatting = false;
        }
    }

    public override async Task OnAppearingAsync()
    {
        await _config.GetAsync();
        OnPropertyChanged(nameof(Prefix));
        HasSavedCode = _active.Origin is { } origin && await _sessions.GetMigrationCodeAsync(origin) is not null;
    }

    /// <summary>
    /// Port of the web <c>formatMigrationCodePart</c>: uppercase, strip a leading <c>46HZ-</c> / <c>46HZ</c> (and the
    /// configured prefix), keep 8 alphanumerics, hyphen after 4.
    /// </summary>
    public static string FormatCodePart(string raw, string? configuredPrefix = null)
    {
        ArgumentNullException.ThrowIfNull(raw);
        var cleaned = raw.Trim().ToUpperInvariant();
        foreach (var prefix in Prefixes(configuredPrefix))
        {
            if (cleaned.StartsWith(prefix, StringComparison.Ordinal))
            {
                cleaned = cleaned[prefix.Length..];
                break;
            }
        }
        var alnum = new string([.. cleaned.Where(c => c is >= 'A' and <= 'Z' or >= '0' and <= '9').Take(8)]);
        return alnum.Length <= 4 ? alnum : string.Concat(alnum.AsSpan(0, 4), "-", alnum.AsSpan(4));
    }

    private static IEnumerable<string> Prefixes(string? configured)
    {
        if (!string.IsNullOrWhiteSpace(configured))
        {
            var upper = configured.Trim().ToUpperInvariant();
            yield return upper;
            if (upper.EndsWith('-'))
            {
                yield return upper.TrimEnd('-');
            }
        }
        yield return LegacyPrefix;
        yield return LegacyPrefix.TrimEnd('-');
    }

    public static bool IsComplete(string codePart) => codePart.Replace("-", string.Empty, StringComparison.Ordinal).Length == 8;

    [RelayCommand]
    private async Task RecoverAsync()
    {
        if (IsBusy)
        {
            return;
        }
        if (!IsComplete(CodePart))
        {
            ErrorKey = LocaleKeys.OnboardingErrorInvalidCode;
            return;
        }
        await RecoverWithAsync((_typedPrefix ?? Prefix.ToUpperInvariant()) + CodePart);
    }

    [RelayCommand]
    private async Task PasteAsync()
    {
        var text = await _clipboard.GetTextAsync();
        var part = text is null ? string.Empty : FormatCodePart(text, Prefix);
        if (!IsComplete(part))
        {
            ErrorKey = LocaleKeys.OnboardingClipboardNoCode;
            return;
        }
        // Restores immediately without filling the box (web parity).
        var trimmed = text!.Trim().ToUpperInvariant();
        var prefix = trimmed.StartsWith(LegacyPrefix.TrimEnd('-'), StringComparison.Ordinal) ? LegacyPrefix : Prefix.ToUpperInvariant();
        await RecoverWithAsync(prefix + part);
    }

    [RelayCommand]
    private async Task UseSavedCodeAsync()
    {
        if (_active.Origin is not { } origin || await _sessions.GetMigrationCodeAsync(origin) is not { } code)
        {
            HasSavedCode = false;
            return;
        }
        await RecoverWithAsync(code);
    }

    private async Task RecoverWithAsync(string fullCode)
    {
        var ok = await RunAsync(
            () => _api.RecoverAsync(new RecoverRequest { MigrationCode = fullCode }),
            ex =>
            {
                if (ex.Code is ErrorCode.InvalidCode or ErrorCode.EmptyCode)
                {
                    ErrorKey = LocaleKeys.OnboardingErrorInvalidCode;
                    return true;
                }
                return false;
            });
        if (ok)
        {
            CodePart = string.Empty;
            await _router.CompleteSignInAsync(AppRoutes.Inbox, LocaleKeys.InboxRestoredSuccess);
        }
    }
}
