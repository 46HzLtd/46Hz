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

/// <summary>
/// Settings (spec §4.8): locale (instant switch; synced to the server by the shell), theme, preferred reply type,
/// migration code rotation (revealed once, optional secure-storage copy per server), change server (sessions stay
/// with their origin), logout / logout everywhere (the latter also removes this server's vault entries), vault
/// export and erase, "my records", the way to deleting the letterbox, this server's privacy policy, and this server's staff console (both in the system
/// browser: staff sign in there with their three words, never in the app).
/// </summary>
public sealed partial class SettingsViewModel : ViewModelBase, IRecipient<ConsentRenewedMessage>
{
    private readonly HzApiClient _api;
    private readonly SessionStore _sessions;
    private readonly ActiveServerContext _active;
    private readonly ServerConfigService _config;
    private readonly KeepsakeVaultService _vault;
    private readonly IKeepsakeFileSaver _fileSaver;
    private readonly IThemeService _theme;
    private readonly IClipboard _clipboard;
    private readonly IDialogs _dialogs;
    private readonly INavigator _navigator;
    private readonly ISessionRouter _router;
    private readonly PrivacyPolicyLink _privacy;
    private readonly StaffConsoleLink _staffConsole;
    private bool _syncing;

    public SettingsViewModel(HzApiClient api, SessionStore sessions, ActiveServerContext active, ServerConfigService config,
        KeepsakeVaultService vault, IKeepsakeFileSaver fileSaver, IThemeService theme, IClipboard clipboard, IDialogs dialogs,
        INavigator navigator, ISessionRouter router, PrivacyPolicyLink privacy, StaffConsoleLink staffConsole, IMessenger messenger, I18nService i18n)
        : base(i18n)
    {
        _privacy = privacy ?? throw new ArgumentNullException(nameof(privacy));
        _staffConsole = staffConsole ?? throw new ArgumentNullException(nameof(staffConsole));
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _sessions = sessions ?? throw new ArgumentNullException(nameof(sessions));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _vault = vault ?? throw new ArgumentNullException(nameof(vault));
        _fileSaver = fileSaver ?? throw new ArgumentNullException(nameof(fileSaver));
        _theme = theme ?? throw new ArgumentNullException(nameof(theme));
        _clipboard = clipboard ?? throw new ArgumentNullException(nameof(clipboard));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _router = router ?? throw new ArgumentNullException(nameof(router));
        ArgumentNullException.ThrowIfNull(messenger);
        messenger.Register<ConsentRenewedMessage>(this);

        LocaleOptions = [.. LocaleCatalog.SupportedLocales.Select(l => new OptionItem<string>(i18n, l, LabelKeys.OfLocale(l)))];
        ThemeOptions = [.. ThemeIds.All.Select(t => new OptionItem<string>(i18n, t, LabelKeys.OfTheme(t)))];
        ReplyTypeOptions = [.. LabelKeys.ReplyTypes.Select(t => new OptionItem<ReplyType>(i18n, t, LabelKeys.Of(t)))];
        _syncing = true;
        SelectedLocale = LocaleOptions.FirstOrDefault(o => o.Value == i18n.CurrentLocale);
        SelectedTheme = ThemeOptions.FirstOrDefault(o => o.Value == ThemeIds.Normalize(theme.Current));
        _syncing = false;
    }

    public IReadOnlyList<OptionItem<string>> LocaleOptions { get; }

    public IReadOnlyList<OptionItem<string>> ThemeOptions { get; }

    public IReadOnlyList<OptionItem<ReplyType>> ReplyTypeOptions { get; }

    [ObservableProperty]
    public partial OptionItem<string>? SelectedLocale { get; set; }

    [ObservableProperty]
    public partial OptionItem<string>? SelectedTheme { get; set; }

    [ObservableProperty]
    public partial OptionItem<ReplyType>? SelectedReplyType { get; set; }

    [ObservableProperty]
    public partial UserProfile? Profile { get; private set; }

    public string? AnonymousHandle => Profile?.AnonymousHandle;

    /// <summary>The server asks for the consent again; until it is given, nothing new can be written.</summary>
    public bool AsksConsent => Profile?.ConsentRenewal is not null;

    public string? TrustScoreText => Profile?.TrustScore.ToString(I18n.Culture);

    public string? ServerName => _active.Current?.NameFor(I18n.CurrentLocale);

    public string? ServerAddress => _active.Origin?.Value;

    /// <summary>A server is selected, so its privacy policy can be opened.</summary>
    public bool HasPrivacyPolicy => _privacy.IsAvailable;

    /// <summary>A server is selected, so its staff console can be opened.</summary>
    public bool HasStaffConsole => _staffConsole.IsAvailable;

    /// <summary><c>{prefix}••••-••••</c>: the code itself is never shown again.</summary>
    public string MaskedMigrationCode => _config.MigrationCodePrefix + "••••-••••";

    /// <summary>A freshly rotated code, revealed once.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsNewCodeRevealed))]
    public partial string? NewMigrationCode { get; private set; }

    public bool IsNewCodeRevealed => NewMigrationCode is not null;

    [ObservableProperty]
    public partial bool IsNewCodeCopied { get; private set; }

    [ObservableProperty]
    public partial bool IsNewCodeSavedSecurely { get; private set; }

    /// <summary>A migration code for this server is kept in secure storage (opt-in).</summary>
    [ObservableProperty]
    public partial bool HasSavedCode { get; private set; }

    public string ServerBuild => string.Join("\n", new[] {
        _config.RunningCommit is { } commit ? F(LocaleKeys.HomeRunningVersion, ("commit", commit)) : null,
        _config.SourceUrl,
    }.Where(value => value is not null));

    public override async Task OnAppearingAsync()
    {
        _syncing = true;
        SelectedLocale = LocaleOptions.FirstOrDefault(o => o.Value == I18n.CurrentLocale);
        SelectedTheme = ThemeOptions.FirstOrDefault(o => o.Value == ThemeIds.Normalize(_theme.Current));
        MarkSelected();
        _syncing = false;
        OnPropertyChanged(nameof(ServerName));
        OnPropertyChanged(nameof(ServerAddress));
        OnPropertyChanged(nameof(HasPrivacyPolicy));
        OnPropertyChanged(nameof(HasStaffConsole));
        if (_active.Origin is { } origin)
        {
            HasSavedCode = await _sessions.GetMigrationCodeAsync(origin) is not null;
        }
        await _config.GetAsync();
        OnPropertyChanged(nameof(ServerBuild));
        OnPropertyChanged(nameof(MaskedMigrationCode));
        MeResponse? me = null;
        await RunAsync(async () => me = await _api.GetMeAsync());
        if (me?.User is { } user)
        {
            Profile = user;
            OnPropertyChanged(nameof(AnonymousHandle));
            OnPropertyChanged(nameof(TrustScoreText));
            OnPropertyChanged(nameof(AsksConsent));
            _syncing = true;
            SelectedReplyType = ReplyTypeOptions.FirstOrDefault(o => o.Value == user.PreferredReplyType);
            MarkSelected();
            _syncing = false;
        }
    }

    public override void OnDisappearing()
    {
        // A revealed code is never kept around after leaving the screen.
        NewMigrationCode = null;
    }

    private void MarkSelected()
    {
        foreach (var o in LocaleOptions)
        {
            o.IsSelected = ReferenceEquals(o, SelectedLocale);
        }
        foreach (var o in ThemeOptions)
        {
            o.IsSelected = ReferenceEquals(o, SelectedTheme);
        }
        foreach (var o in ReplyTypeOptions)
        {
            o.IsSelected = ReferenceEquals(o, SelectedReplyType);
        }
    }

    partial void OnSelectedLocaleChanged(OptionItem<string>? value)
    {
        if (_syncing || value is null)
        {
            return;
        }
        // Mark the choice before switching. The switch makes every option re-read IsSelected through its radio
        // binding; a stale flag there (the old locale still selected, the new one not) fought the radio group's own
        // state on Windows and kept the UI thread busy for good.
        MarkSelected();
        I18n.SetLocale(value.Value);
    }

    partial void OnSelectedThemeChanged(OptionItem<string>? value)
    {
        if (_syncing || value is null)
        {
            return;
        }
        MarkSelected();
        _theme.Apply(value.Value);
        _ = SavePreferencesAsync(new PreferencesRequest { Theme = value.Value }, notice: false);
    }

    partial void OnSelectedReplyTypeChanged(OptionItem<ReplyType>? value)
    {
        if (_syncing || value is null)
        {
            return;
        }
        MarkSelected();
        _ = SavePreferencesAsync(new PreferencesRequest { PreferredReplyType = value.Value }, notice: true);
    }

    [RelayCommand]
    private void SelectLocale(OptionItem<string>? option)
    {
        if (option is not null)
        {
            SelectedLocale = option;
        }
    }

    [RelayCommand]
    private void SelectTheme(OptionItem<string>? option)
    {
        if (option is not null)
        {
            SelectedTheme = option;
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

    private async Task SavePreferencesAsync(PreferencesRequest request, bool notice)
    {
        if (_active.Origin is null)
        {
            return;
        }
        PreferencesResponse? response = null;
        await RunAsync(async () => response = await _api.UpdatePreferencesAsync(request));
        if (response?.User is { } user)
        {
            Profile = user;
        }
        if (response is not null && notice)
        {
            ShowNotice(LocaleKeys.SettingsSaved);
        }
    }

    [RelayCommand]
    private async Task RotateCodeAsync()
    {
        var confirmed = await _dialogs.ConfirmAsync(T(LocaleKeys.SettingsRegenerateMigrationCodeTitle),
            T(LocaleKeys.SettingsRegenerateMigrationCodeConfirm), T(LocaleKeys.CommonConfirm), T(LocaleKeys.CommonCancel));
        if (!confirmed)
        {
            return;
        }
        RotateCodeResponse? rotated = null;
        await RunAsync(async () => rotated = await _api.RotateMigrationCodeAsync());
        if (rotated is null)
        {
            return;
        }
        IsNewCodeCopied = false;
        // HzApiClient already replaced a code kept in secure storage.
        IsNewCodeSavedSecurely = HasSavedCode;
        NewMigrationCode = rotated.MigrationCode;
        ShowNotice(LocaleKeys.SettingsRegenerateMigrationCodeSuccess);
    }

    [RelayCommand]
    private async Task CopyNewCodeAsync()
    {
        if (NewMigrationCode is { } code)
        {
            await _clipboard.SetTextAsync(code);
            IsNewCodeCopied = true;
        }
    }

    [RelayCommand]
    private async Task SaveNewCodeSecurelyAsync()
    {
        if (NewMigrationCode is { } code && _active.Origin is { } origin)
        {
            await RunAsync(async () =>
            {
                await _sessions.SaveMigrationCodeAsync(origin, code);
                IsNewCodeSavedSecurely = true;
                HasSavedCode = true;
            });
        }
    }

    [RelayCommand]
    private void DismissNewCode() => NewMigrationCode = null;

    [RelayCommand]
    private async Task ForgetSavedCodeAsync()
    {
        if (_active.Origin is { } origin)
        {
            await _sessions.RemoveMigrationCodeAsync(origin);
            HasSavedCode = false;
            IsNewCodeSavedSecurely = false;
        }
    }

    /// <summary>Opens the picker; this server's session stays stored for its origin.</summary>
    [RelayCommand]
    private Task ChangeServerAsync() => _navigator.GoToRootAsync(AppRoutes.ServerPicker);

    [RelayCommand]
    private async Task LogoutAsync()
    {
        await RunAsync(() => _api.LogoutAsync(everywhere: false));
        // The local token is gone either way (HzApiClient clears it even when the server is unreachable).
        await _router.LeaveAsync();
    }

    [RelayCommand]
    private async Task LogoutEverywhereAsync()
    {
        var confirmed = await _dialogs.ConfirmAsync(T(LocaleKeys.SettingsLogoutEverywhere), T(LocaleKeys.SettingsLogoutEverywhereConfirm),
            T(LocaleKeys.CommonConfirm), T(LocaleKeys.CommonCancel));
        if (!confirmed || _active.Origin is not { } origin)
        {
            return;
        }
        var ok = await RunAsync(() => _api.LogoutAsync(everywhere: true));
        if (!ok)
        {
            // The error shows and the user stays signed in: HzApiClient keeps the token unless the sessions were ended
            // (or this one was already gone, which the session router handles), so trying again can still end the
            // other devices' sessions.
            return;
        }
        _router.ForgetLetterbox();
        await _vault.TryRemoveServerAsync(origin);
        await _router.LeaveAsync();
    }

    [RelayCommand]
    private async Task ExportVaultAsync()
    {
        var saved = false;
        var ok = await RunAsync(async () => saved = await _vault.ExportAsync(_fileSaver, I18n.CurrentLocale));
        if (ok && saved)
        {
            ShowNotice(LocaleKeys.VaultExported);
        }
    }

    [RelayCommand]
    private async Task EraseVaultAsync()
    {
        var confirmed = await _dialogs.ConfirmAsync(T(LocaleKeys.VaultEraseConfirmTitle), T(LocaleKeys.VaultEraseConfirmBody),
            T(LocaleKeys.VaultErase), T(LocaleKeys.CommonCancel));
        if (!confirmed)
        {
            return;
        }
        if (await RunAsync(() => _vault.EraseAsync()))
        {
            ShowNotice(LocaleKeys.VaultErased);
        }
    }

    /// <summary>"My records": what the server keeps about this letterbox.</summary>
    [RelayCommand]
    private Task OpenRecordsAsync() => _navigator.GoToAsync(AppRoutes.Records);

    public void Receive(ConsentRenewedMessage message)
    {
        ArgumentNullException.ThrowIfNull(message);
        Profile = message.Profile;
        OnPropertyChanged(nameof(AsksConsent));
    }

    /// <summary>The page that asks for the consent again.</summary>
    [RelayCommand]
    private Task OpenConsentAsync() => _navigator.GoToAsync(AppRoutes.Consent);

    /// <summary>The screen that deletes the whole letterbox (nothing is deleted from here).</summary>
    [RelayCommand]
    private Task OpenDeleteMailboxAsync() => _navigator.GoToAsync(AppRoutes.DeleteMailbox);

    /// <summary>
    /// This server's privacy policy (<c>{origin}/privacy</c>) in the system browser: what is kept, why and for how long,
    /// with the server's own operator, contact and retention months. Asks the API nothing.
    /// </summary>
    [RelayCommand]
    private async Task OpenPrivacyPolicyAsync()
    {
        if (!await _privacy.OpenAsync())
        {
            ErrorKey = LocaleKeys.CommonErrorFallback;
        }
    }

    /// <summary>
    /// This server's staff console (<c>{origin}/admin</c>) in the system browser, where staff sign in with their three words.
    /// The apps hold no staff sign-in of their own. Asks the API nothing.
    /// </summary>
    [RelayCommand]
    private async Task OpenStaffConsoleAsync()
    {
        if (!await _staffConsole.OpenAsync())
        {
            ErrorKey = LocaleKeys.CommonErrorFallback;
        }
    }

    [RelayCommand]
    private Task OpenExitAsync() => _navigator.GoToAsync(AppRoutes.Exit);
}
