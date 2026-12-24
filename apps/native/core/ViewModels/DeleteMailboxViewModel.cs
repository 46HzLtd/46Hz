using System.ComponentModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.Vault;

namespace Hz46.Core.ViewModels;

/// <summary>
/// Deletes the whole letterbox (<c>DELETE /session/mailbox</c>, pushed from Settings). First it says what goes and what
/// stays (<c>GET /session/mailbox</c>); the button works once the user has ticked that it cannot be undone, and asks
/// once more. With the letterbox go this server's vault entries, the migration code saved on this device and the session.
/// Nothing is removed from the device while the server still has the letterbox.
/// </summary>
public sealed partial class DeleteMailboxViewModel : ViewModelBase
{
    private readonly HzApiClient _api;
    private readonly ActiveServerContext _active;
    private readonly KeepsakeVaultService _vault;
    private readonly PrivacyPolicyLink _privacy;
    private readonly IDialogs _dialogs;
    private readonly INavigator _navigator;
    private readonly ISessionRouter _router;

    public DeleteMailboxViewModel(HzApiClient api, ActiveServerContext active, KeepsakeVaultService vault, PrivacyPolicyLink privacy,
        IDialogs dialogs, INavigator navigator, ISessionRouter router, I18nService i18n)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _vault = vault ?? throw new ArgumentNullException(nameof(vault));
        _privacy = privacy ?? throw new ArgumentNullException(nameof(privacy));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _router = router ?? throw new ArgumentNullException(nameof(router));
    }

    /// <summary>The server's answer; <c>null</c> until it arrived (nothing can be deleted before that).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasLoaded), nameof(GoesText), nameof(StaysText), nameof(AppealText), nameof(HasAppeal))]
    [NotifyCanExecuteChangedFor(nameof(DeleteCommand))]
    public partial MailboxResponse? Contents { get; private set; }

    public bool HasLoaded => Contents is not null;

    /// <summary>Reading what goes failed. A failed deletion offers no "try again" next to its error: the button that
    /// deletes, and asks again, is still there.</summary>
    public bool CanRetryLoad => HasError && !HasLoaded;

    protected override void OnPropertyChanged(PropertyChangedEventArgs e)
    {
        ArgumentNullException.ThrowIfNull(e);
        base.OnPropertyChanged(e);
        if (e.PropertyName is nameof(HasError) or nameof(HasLoaded))
        {
            OnPropertyChanged(nameof(CanRetryLoad));
        }
    }

    /// <summary>The user ticked "I understand that this cannot be undone".</summary>
    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(DeleteCommand))]
    public partial bool HasAccepted { get; set; }

    /// <summary>What is deleted, one line each; what there is none of is left out.</summary>
    public string GoesText => Lines(
        Counted(LocaleKeys.MailboxGoesLetters, Contents?.Letters),
        Counted(LocaleKeys.MailboxGoesReplies, Contents?.Replies),
        Counted(LocaleKeys.MailboxGoesComments, Contents?.Comments),
        T(LocaleKeys.MailboxGoesProfile));

    /// <summary>What stays for a set period. The line about the law is the same for everyone: the app never knows
    /// whether a request covers this letterbox.</summary>
    public string StaysText => Lines(
        IsRetained
            ? F(LocaleKeys.MailboxStaysRetained, ("count", Contents!.RetainedLetters!.Value),
                ("date", DisplayFormat.Date(Contents.RetainedUntil!.Value, I18n.Culture)))
            : null,
        T(LocaleKeys.MailboxStaysOrigins),
        T(LocaleKeys.MailboxStaysLog),
        T(LocaleKeys.MailboxStaysBackup),
        T(LocaleKeys.MailboxStaysLaw));

    private bool IsRetained => Contents is { RetainedLetters: > 0, RetainedUntil: not null };

    /// <summary>Where to object to a kept copy; <c>null</c> when none is kept.</summary>
    public string? AppealText => !IsRetained ? null
        : string.IsNullOrWhiteSpace(Contents!.Contact) ? T(LocaleKeys.LetterDeleteRetainedAppealFallback)
        : F(LocaleKeys.LetterDeleteRetainedAppeal, ("contact", Contents.Contact.Trim()));

    public bool HasAppeal => IsRetained;

    /// <summary>A server is selected, so its privacy policy can be opened.</summary>
    public bool HasPrivacyPolicy => _privacy.IsAvailable;

    public override Task OnAppearingAsync() => RefreshAsync();

    [RelayCommand]
    private async Task RefreshAsync()
    {
        if (IsBusy)
        {
            return;
        }
        MailboxResponse? loaded = null;
        await RunAsync(async () => loaded = await _api.GetMailboxAsync(), ex =>
        {
            // Being offline, an ended session and the rate limit have their own words; anything else (a server from
            // before this route answers "not found") is "could not be checked".
            if (IsOfflineError(ex) || ex.Code is ErrorCode.Unauthenticated or ErrorCode.RateLimited)
            {
                return false;
            }
            ErrorKey = LocaleKeys.MailboxLoadError;
            return true;
        });
        if (loaded is not null)
        {
            Contents = loaded;
        }
    }

    private bool CanDelete => HasLoaded && HasAccepted;

    [RelayCommand(CanExecute = nameof(CanDelete))]
    private async Task DeleteAsync()
    {
        var confirmed = await _dialogs.ConfirmAsync(T(LocaleKeys.MailboxConfirmTitle), T(LocaleKeys.MailboxConfirmDesc),
            T(LocaleKeys.MailboxDelete), T(LocaleKeys.CommonCancel));
        if (!confirmed || _active.Origin is not { } origin)
        {
            return;
        }
        if (!await RunAsync(() => _api.DeleteMailboxAsync()))
        {
            // The error shows and everything on this device stays, so trying again works.
            return;
        }
        try
        {
            await _vault.RemoveServerAsync(origin);
        }
        catch (KeepsakeVaultUnavailableException)
        {
        }
        await _router.SignedOutAsync(LocaleKeys.MailboxDeleted);
    }

    /// <summary>The server's privacy policy in the system browser. Asks the API nothing.</summary>
    [RelayCommand]
    private async Task OpenPrivacyPolicyAsync()
    {
        if (!await _privacy.OpenAsync())
        {
            ErrorKey = LocaleKeys.CommonErrorFallback;
        }
    }

    /// <summary>The support resources and helplines, which need no letterbox.</summary>
    [RelayCommand]
    private Task OpenExitAsync() => _navigator.GoToAsync(AppRoutes.Exit);

    private string? Counted(string key, long? count) => count > 0 ? F(key, ("count", count.Value)) : null;

    private static string Lines(params string?[] lines) =>
        string.Join('\n', lines.Where(line => line is not null).Select(line => "• " + line));
}
