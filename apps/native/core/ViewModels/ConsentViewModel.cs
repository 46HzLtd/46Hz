using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;

namespace Hz46.Core.ViewModels;

/// <summary>
/// Asks again for the consent to the processing of sensitive information after its wording changed (<c>consentRenewal</c>
/// of the profile). It opens when the server refuses something new (<c>CONSENT_REQUIRED</c>) and from Settings, on top of
/// what was being written (a pushed page on Android, a dialog on Windows), which stays as it is. Reading, deleting and the
/// helplines need no new consent. A build that is older than the wording asked for never shows its old text as if it were
/// the new one: it asks for an update of the app.
/// </summary>
public sealed partial class ConsentViewModel : ViewModelBase, IRecipient<LetterboxLeftMessage>, IRecipient<ConsentRenewedMessage>
{
    private readonly HzApiClient _api;
    private readonly ServerConfigService _config;
    private readonly PrivacyPolicyLink _privacy;
    private readonly INavigator _navigator;
    private readonly IMessenger _messenger;
    private bool _hasLiveMonths;

    /// <summary>Given, here or on a page of another tab: a page that is still open only goes back.</summary>
    private bool _renewed;

    public ConsentViewModel(HzApiClient api, ServerConfigService config, PrivacyPolicyLink privacy, INavigator navigator,
        IMessenger messenger, I18nService i18n)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _privacy = privacy ?? throw new ArgumentNullException(nameof(privacy));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _messenger = messenger ?? throw new ArgumentNullException(nameof(messenger));
        messenger.Register<LetterboxLeftMessage>(this);
        messenger.Register<ConsentRenewedMessage>(this);
    }

    /// <summary>The consent was given: whoever shows this closes it, and the person is back at what they were writing.</summary>
    public event EventHandler? Renewed;

    private enum Step
    {
        Loading,
        /// <summary>What changed and the whole wording show, with its box.</summary>
        Asking,
        /// <summary>The server asks for a newer wording than this build carries.</summary>
        Outdated,
        /// <summary>Nothing has to be consented to again.</summary>
        Done,
    }

    private Step Current
    {
        get;
        set
        {
            field = value;
            OnPropertyChanged(nameof(IsAsking));
            OnPropertyChanged(nameof(IsOutdated));
            OnPropertyChanged(nameof(IsDone));
            OnPropertyChanged(nameof(CanRetryLoad));
            OnPropertyChanged(nameof(IsRefusable));
        }
    }

    public bool IsAsking => Current == Step.Asking;

    public bool IsOutdated => Current == Step.Outdated;

    public bool IsDone => Current == Step.Done;

    /// <summary>What refusing means is said for as long as the server asks.</summary>
    public bool IsRefusable => IsAsking || IsOutdated;

    /// <summary>Whether the server asks for the consent could not be read.</summary>
    public bool CanRetryLoad => Current == Step.Loading && !IsBusy && HasError;

    /// <summary>The consent box. Nothing is sent while it is unchecked.</summary>
    [ObservableProperty]
    public partial bool HasConsented { get; set; }

    /// <summary>What changed since the wordings consented to before, in short: the first thing to read here.</summary>
    public IReadOnlyList<string> Changes => T(LocaleKeys.ConsentChanges).Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);

    /// <summary>How long things are kept, with the server's live months. Without them the consent would name no period, so it
    /// is not asked for.</summary>
    public string? ConsentRetentionText => _config.TroublingRetentionMonths is { } troublingMonths
        ? F(LocaleKeys.OnboardingConsentRetention, ("originMonths", _config.OriginRetentionMonths), ("troublingMonths", troublingMonths))
        : null;

    /// <summary>The version of the wording this build shows, in the language it shows.</summary>
    public string ConsentVersion => T(LocaleKeys.OnboardingConsentVersion);

    public bool HasPrivacyPolicy => _privacy.IsAvailable;

    partial void OnHasConsentedChanged(bool value)
    {
        if (value && ErrorKey == LocaleKeys.OnboardingConsentRequired)
        {
            ErrorKey = null;
        }
    }

    public override Task OnAppearingAsync() => IsAbandoned || _renewed ? _navigator.GoBackAsync() : RefreshAsync();

    [RelayCommand]
    private async Task RefreshAsync()
    {
        if (IsBusy || IsAsking)
        {
            // Coming back from the policy or the helplines: the box stays as it is.
            return;
        }
        UserProfile? profile = null;
        await RunAsync(async () =>
        {
            // The months of now, not the ones read when the app connected: the wording states what the server does today.
            var before = _config.Current;
            var config = await _config.GetAsync(refresh: true);
            _hasLiveMonths = config is not null && !ReferenceEquals(config, before);
            profile = (await _api.GetMeAsync()).User;
        });
        if (profile is not null && !IsAbandoned)
        {
            Show(profile.ConsentRenewal);
        }
        else if (!HasError && !IsAbandoned)
        {
            // An ended session is no error to the server: it answers without a user.
            ErrorKey = LocaleKeys.ErrorUnauthenticated;
        }
        OnPropertyChanged(nameof(CanRetryLoad));
    }

    /// <summary>What the page shows for the wording the server asks for (<c>null</c>: none).</summary>
    private void Show(string? asked)
    {
        OnPropertyChanged(nameof(ConsentRetentionText));
        OnPropertyChanged(nameof(HasPrivacyPolicy));
        if (asked is null)
        {
            Current = Step.Done;
            return;
        }
        if (string.CompareOrdinal(ConsentVersion, asked) < 0)
        {
            Current = Step.Outdated;
            return;
        }
        if (!_hasLiveMonths || ConsentRetentionText is null)
        {
            ErrorKey = LocaleKeys.OnboardingConsentUnavailable;
            Current = Step.Loading;
            return;
        }
        Current = Step.Asking;
    }

    [RelayCommand]
    private async Task AgreeAsync()
    {
        if (IsBusy || !IsAsking)
        {
            return;
        }
        if (!HasConsented)
        {
            ErrorKey = LocaleKeys.OnboardingConsentRequired;
            return;
        }
        UserProfile? renewed = null;
        var outdated = false;
        await RunAsync(async () => renewed = await _api.RenewConsentAsync(new RenewConsentRequest
        {
            SensitiveConsent = true,
            ConsentVersion = ConsentVersion,
        }), ex => outdated = ex.Code == ErrorCode.ValidationFailed && ex.Fields.Any(f => f.Field == "consentVersion"));
        if (IsAbandoned)
        {
            return;
        }
        if (outdated)
        {
            Current = Step.Outdated;
            return;
        }
        if (renewed is not null)
        {
            HasConsented = false;
            Show(renewed.ConsentRenewal);
            if (IsDone)
            {
                _messenger.Send(new ConsentRenewedMessage(renewed));
                Renewed?.Invoke(this, EventArgs.Empty);
            }
        }
    }

    /// <summary>Back to what was being written, or read.</summary>
    [RelayCommand]
    private Task CloseAsync() => _navigator.GoBackAsync();

    [RelayCommand]
    private async Task OpenPrivacyPolicyAsync()
    {
        if (!await _privacy.OpenAsync())
        {
            ErrorKey = LocaleKeys.CommonErrorFallback;
        }
    }

    /// <summary>The support resources and helplines, which need no consent.</summary>
    [RelayCommand]
    private Task OpenExitAsync() => _navigator.GoToAsync(AppRoutes.Exit);

    public void Receive(ConsentRenewedMessage message)
    {
        _renewed = true;
        HasConsented = false;
        ErrorKey = null;
        Current = Step.Done;
    }

    /// <summary>On Android a pushed page can stay on its tab after its person has left.</summary>
    public void Receive(LetterboxLeftMessage message)
    {
        IsAbandoned = true;
        HasConsented = false;
        ErrorKey = null;
        Current = Step.Loading;
    }
}
