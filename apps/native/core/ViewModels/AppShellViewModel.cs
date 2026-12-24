using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;

namespace Hz46.Core.ViewModels;

/// <summary>Where a screen sends the user once a server or a session changed.</summary>
public interface ISessionRouter
{
    /// <summary>A server just became active: session check → onboarding, or the inbox when signed in.</summary>
    Task RouteAfterConnectAsync(string? notice = null);

    /// <summary>A session was just created (onboarding / recovery): start live events and open <paramref name="route"/>.</summary>
    Task CompleteSignInAsync(string route, string? notice = null);

    /// <summary>Signed out on this server (logout or expiry): stop live events, back to onboarding.</summary>
    Task SignedOutAsync(string? notice = null);

    /// <summary>The user leaves this letterbox on purpose (logout, deletion): the screens forget what they still hold of
    /// the person (<see cref="LetterboxLeftMessage"/>). Comes before the device's vault is cleared, so that a screen still
    /// loading does not write into it again.</summary>
    void ForgetLetterbox();

    /// <summary><see cref="ForgetLetterbox"/>, then <see cref="SignedOutAsync"/>.</summary>
    Task LeaveAsync(string? notice = null);

    /// <summary>The saved server failed its health check but this device holds a session for it: open the inbox from
    /// the keepsake vault (read-only). <paramref name="failure"/> is why the check failed: when the server only gave no
    /// answer (unreachable, timed out) the session goes back online by itself once the server answers and passes the
    /// check again; after any other answer (another server id, not a 46Hz server, an HTTP error, …) it stays offline
    /// and nothing is sent to the server until the user picks it again.</summary>
    Task OpenOfflineAsync(HealthFailure? failure);
}

/// <summary>
/// App start-up and session routing (spec §2/§4): saved server → health → connect without the indexer, else the
/// verified directory in the server picker; then session check → onboarding or inbox. Reacts to session expiry
/// (→ onboarding / recovery), suspension (→ EXIT support), server switches and locale changes (synced to the
/// server's preferences while signed in). A session that starts offline (the server restarting, no network yet)
/// leaves offline mode by itself once the server answers again: the event stream runs while offline too, and its
/// connection, or any request that succeeds, checks the server and the session again where the user is
/// (<see cref="RecoverAsync"/>).
/// </summary>
public sealed partial class AppShellViewModel : ViewModelBase, ISessionRouter
{
    private readonly ServerSelectionService _selection;
    private readonly ActiveServerContext _active;
    private readonly SessionStore _sessions;
    private readonly HzApiClient _api;
    private readonly ServerConfigService _config;
    private readonly LiveEventsService _live;
    private readonly INavigator _navigator;
    private readonly IMainThread _mainThread;
    private readonly IMessenger _messenger;
    private bool _recovering;

    /// <summary>A trigger arrived while a recovery check ran (see <see cref="RecoverAsync"/>).</summary>
    private bool _recheck;

    /// <summary>The offline session may go back online by itself: the server passed its health check before it became
    /// unreachable, or the offline read was opened because it gave no answer at all.</summary>
    private bool _reconnects;

    public AppShellViewModel(
        ServerSelectionService selection,
        ActiveServerContext active,
        SessionStore sessions,
        HzApiClient api,
        ServerConfigService config,
        LiveEventsService live,
        INavigator navigator,
        IMainThread mainThread,
        IMessenger messenger,
        I18nService i18n)
        : base(i18n)
    {
        _selection = selection ?? throw new ArgumentNullException(nameof(selection));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _sessions = sessions ?? throw new ArgumentNullException(nameof(sessions));
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _live = live ?? throw new ArgumentNullException(nameof(live));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _mainThread = mainThread ?? throw new ArgumentNullException(nameof(mainThread));
        _messenger = messenger ?? throw new ArgumentNullException(nameof(messenger));

        _sessions.SessionExpired += OnSessionExpired;
        _sessions.AccountSuspended += OnAccountSuspended;
        _sessions.ConsentRequired += OnConsentRequired;
        _active.Changed += OnServerChanged;
        _live.Connected += OnServerAnswered;
        _api.RequestSucceeded += OnRequestSucceeded;
        I18n.LocaleChanged += OnLocaleChangedSync;
    }

    [ObservableProperty]
    public partial bool IsSignedIn { get; private set; }

    /// <summary>The startup flow is running (splash).</summary>
    [ObservableProperty]
    public partial bool IsStarting { get; private set; }

    /// <summary>The server is unreachable but the user has a session: screens fall back to the vault.</summary>
    [ObservableProperty]
    public partial bool IsOffline { get; private set; }

    public string? ServerName => _active.Current?.NameFor(I18n.CurrentLocale);

    /// <summary>Launch flow: auto-connect to the saved server or open the picker.</summary>
    public async Task StartAsync()
    {
        IsStarting = true;
        try
        {
            ServerStartupResult? result = null;
            await RunAsync(async () => result = await _selection.StartAsync(I18n.CurrentLocale));
            if (result is { IsConnected: true })
            {
                await RouteAfterConnectAsync();
                return;
            }
            var parameters = result?.Picker is { } picker
                ? new Dictionary<string, object> { [NavParams.Picker] = picker }
                : null;
            await _navigator.GoToRootAsync(AppRoutes.ServerPicker, parameters);
        }
        finally
        {
            IsStarting = false;
        }
    }

    public async Task RouteAfterConnectAsync(string? notice = null)
    {
        var origin = _active.Origin;
        if (origin is null)
        {
            await _navigator.GoToRootAsync(AppRoutes.ServerPicker);
            return;
        }
        IsSignedIn = false;
        IsOffline = false;
        await _config.GetAsync(refresh: true);
        if (!await _sessions.HasTokenAsync(origin))
        {
            await _navigator.GoToRootAsync(AppRoutes.Onboarding, Notice(await EndedNoticeAsync(origin, notice)));
            return;
        }
        switch (await CheckSessionAsync())
        {
            case SessionCheck.NoUser:
                await _navigator.GoToRootAsync(AppRoutes.Onboarding, Notice(await EndedNoticeAsync(origin, notice)));
                return;
            case SessionCheck.Expired:
                // The client already cleared the token for this origin.
                await _navigator.GoToRootAsync(AppRoutes.Onboarding,
                    Notice(await EndedNoticeAsync(origin, LocaleKeys.ErrorUnauthenticated)));
                return;
            case SessionCheck.Suspended:
                await _navigator.GoToRootAsync(AppRoutes.Exit, Notice(LocaleKeys.ErrorSuspended));
                return;
            case SessionCheck.Unreachable:
                // Signed in but offline: the inbox shows the keepsake vault until the server answers again. The
                // server passed its health check just before (every way here checks it), so it may come back by itself.
                EnterSession(offline: true, reconnects: true);
                break;
            default:
                await _sessions.SettleDeletionAsync(origin);
                EnterSession(offline: false, reconnects: true);
                break;
        }
        await _navigator.GoToRootAsync(AppRoutes.Inbox, Notice(notice));
    }

    public async Task CompleteSignInAsync(string route, string? notice = null)
    {
        EnterSession(offline: false, reconnects: true);
        await _navigator.GoToRootAsync(route, Notice(notice));
    }

    public async Task SignedOutAsync(string? notice = null)
    {
        IsSignedIn = false;
        IsOffline = false;
        _live.Stop();
        if (notice is null or LocaleKeys.ErrorUnauthenticated && _active.Origin is { } origin)
        {
            notice = await EndedNoticeAsync(origin, notice);
        }
        await _navigator.GoToRootAsync(AppRoutes.Onboarding, Notice(notice));
    }

    /// <summary>What onboarding says when the session on <paramref name="origin"/> is gone: <paramref name="notice"/>, or,
    /// after a deletion whose answer was lost, that the letterbox may be gone too (once). The screens then forget the
    /// person, as after leaving.</summary>
    private async Task<string?> EndedNoticeAsync(ServerOrigin origin, string? notice)
    {
        if (!await _sessions.SettleDeletionAsync(origin))
        {
            return notice;
        }
        ForgetLetterbox();
        return LocaleKeys.MailboxSessionEndedDevice;
    }

    public void ForgetLetterbox() => _messenger.Send(new LetterboxLeftMessage());

    public async Task LeaveAsync(string? notice = null)
    {
        ForgetLetterbox();
        if (_active.Origin is { } origin)
        {
            // Leaving on purpose is no ended session: nothing is said about an earlier deletion but `notice`.
            await _sessions.SettleDeletionAsync(origin);
        }
        await SignedOutAsync(notice);
    }

    public async Task OpenOfflineAsync(HealthFailure? failure)
    {
        EnterSession(offline: true, reconnects: IsNoAnswer(failure));
        await _navigator.GoToRootAsync(AppRoutes.Inbox, Notice(LocaleKeys.VaultOfflineNotice));
    }

    /// <summary>The server gave no answer at all (it may be restarting, or the network is not up yet).</summary>
    private static bool IsNoAnswer(HealthFailure? failure) => failure is HealthFailure.Unreachable or HealthFailure.Timeout;

    [RelayCommand]
    private Task OpenExitAsync() => _navigator.GoToAsync(AppRoutes.Exit);

    private static Dictionary<string, object>? Notice(string? key) =>
        key is null ? null : new Dictionary<string, object> { [NavParams.Notice] = key };

    /// <summary>What <c>GET /session/me</c> says about the stored session.</summary>
    private enum SessionCheck
    {
        Valid,
        /// <summary>The server knows no user for it.</summary>
        NoUser,
        /// <summary><c>UNAUTHENTICATED</c>: the client cleared the token and raised <see cref="SessionStore.SessionExpired"/>.</summary>
        Expired,
        /// <summary><c>SUSPENDED</c>: the client raised <see cref="SessionStore.AccountSuspended"/>.</summary>
        Suspended,
        /// <summary>No usable answer (unreachable, timed out, circuit open, a server error): offline.</summary>
        Unreachable,
    }

    private async Task<SessionCheck> CheckSessionAsync()
    {
        try
        {
            var me = await _api.GetMeAsync();
            return me.User is null ? SessionCheck.NoUser : SessionCheck.Valid;
        }
        catch (ApiException ex) when (ex.Code == ErrorCode.Unauthenticated)
        {
            return SessionCheck.Expired;
        }
        catch (ApiException ex) when (ex.Code == ErrorCode.Suspended)
        {
            return SessionCheck.Suspended;
        }
        catch (ApiException)
        {
            return SessionCheck.Unreachable;
        }
    }

    /// <summary>
    /// Signed in on the active server (the one place that starts live events). With <paramref name="reconnects"/> the
    /// stream runs while offline too: <see cref="HzSseClient"/> keeps trying with its backoff, and its connection brings
    /// the session back online (<see cref="RecoverAsync"/>). Without it nothing is sent to the server: the session stays
    /// offline until the user picks the server again.
    /// </summary>
    private void EnterSession(bool offline, bool reconnects)
    {
        IsSignedIn = true;
        IsOffline = offline;
        _reconnects = reconnects;
        if (reconnects)
        {
            _live.Start();
        }
        else
        {
            _live.Stop();
        }
    }

    /// <summary>The event stream connected: the server answers, and it knows this session.</summary>
    private void OnServerAnswered(object? sender, EventArgs e) => _mainThread.BeginInvoke(() => _ = StreamConnectedAsync());

    private async Task StreamConnectedAsync()
    {
        if (_active.Origin is { } origin)
        {
            // The letterbox is there: a deletion whose answer was lost did not happen.
            await _sessions.SettleDeletionAsync(origin);
        }
        await RecoverAsync();
    }

    /// <summary>A request to the active server succeeded (a screen's own refresh, say): the server answers.</summary>
    private void OnRequestSucceeded(object? sender, SessionEventArgs e)
    {
        if (IsOffline && e.Origin == _active.Origin)
        {
            _mainThread.BeginInvoke(() => _ = RecoverAsync());
        }
    }

    /// <summary>An offline session that may go back online by itself, still on <paramref name="origin"/>.</summary>
    private bool CanRecover(ServerOrigin origin) => _reconnects && IsSignedIn && IsOffline && _active.Origin == origin;

    /// <summary>
    /// The server answers again while the session is offline: first the server's health check as at start-up (the
    /// health answer of a 46Hz server and the saved <c>serverId</c>), then the session check as in
    /// <see cref="RouteAfterConnectAsync"/>, and when both hold it leaves offline mode where the user is (no navigation),
    /// refreshes the server's config, makes sure the stream runs, lets the screens refetch what they showed from the
    /// vault and syncs the language (it may have changed offline). An expired or suspended session is routed by the
    /// session events, as for any request; one the server no longer knows goes to onboarding. Another server (or none)
    /// answering at the address stops the stream and leaves the session offline for good. Still unreachable: nothing
    /// changes, and the next connection of the stream (with its backoff) or the next request that succeeds tries
    /// again. Runs on the UI thread, one check at a time; a trigger that arrives during a check runs it once more.
    /// </summary>
    private async Task RecoverAsync()
    {
        if (_active.Origin is not { } origin || !CanRecover(origin))
        {
            return;
        }
        if (_recovering)
        {
            _recheck = true;
            return;
        }
        _recovering = true;
        try
        {
            await RecoverOnceAsync(origin);
            if (_recheck && CanRecover(origin))
            {
                // The stream connected (or a request succeeded) while a check that did not pass was running.
                await RecoverOnceAsync(origin);
            }
        }
        catch (InvalidOperationException)
        {
            // The server was deselected meanwhile.
        }
        finally
        {
            _recovering = false;
            _recheck = false;
        }
    }

    private async Task RecoverOnceAsync(ServerOrigin origin)
    {
        _recheck = false;
        if (_active.Current is not { } server)
        {
            return;
        }
        var health = await _selection.CheckAsync(server);
        if (!CanRecover(origin))
        {
            return;
        }
        if (!health.Succeeded)
        {
            if (health.Failure is HealthFailure.ServerIdMismatch or HealthFailure.WrongService or HealthFailure.InsecureTransport)
            {
                // Not the server this session belongs to: send it nothing more.
                _reconnects = false;
                _live.Stop();
            }
            return;
        }
        var check = await CheckSessionAsync();
        if (!CanRecover(origin))
        {
            // Signed out, suspended, back online or another server meanwhile.
            return;
        }
        switch (check)
        {
            case SessionCheck.Valid:
                await _sessions.SettleDeletionAsync(origin);
                IsOffline = false;
                await _config.GetAsync(refresh: true);
                if (!IsSignedIn || IsOffline || _active.Origin != origin)
                {
                    // Signed out, suspended or another server while the config loaded.
                    return;
                }
                _live.Start();
                _live.Resync();
                _ = SyncLocaleAsync(I18n.CurrentLocale);
                break;
            case SessionCheck.NoUser:
                await SignedOutAsync();
                break;
        }
    }

    private void OnSessionExpired(object? sender, SessionEventArgs e)
    {
        if (!IsSignedIn || e.Origin != _active.Origin)
        {
            return;
        }
        _mainThread.BeginInvoke(() => _ = SignedOutAsync(LocaleKeys.ErrorUnauthenticated));
    }

    private void OnAccountSuspended(object? sender, SessionEventArgs e)
    {
        if (e.Origin != _active.Origin)
        {
            return;
        }
        _mainThread.BeginInvoke(() =>
        {
            IsSignedIn = false;
            IsOffline = false;
            _live.Stop();
            _ = _navigator.GoToRootAsync(AppRoutes.Exit, Notice(LocaleKeys.ErrorSuspended));
        });
    }

    /// <summary>Asked where it is needed, when something new is about to be written: on top of the page, which keeps what
    /// was typed. Never at the start of the app, where reading needs no new consent.</summary>
    private void OnConsentRequired(object? sender, SessionEventArgs e)
    {
        if (!IsSignedIn || e.Origin != _active.Origin)
        {
            return;
        }
        _mainThread.BeginInvoke(() => _ = _navigator.GoToAsync(AppRoutes.Consent));
    }

    private void OnServerChanged(object? sender, ActiveServerChangedEventArgs e)
    {
        // Raised synchronously inside the selection call, i.e. before the caller routes again (which restarts
        // the stream for the new origin's session).
        _live.Stop();
        _mainThread.BeginInvoke(() => OnPropertyChanged(nameof(ServerName)));
    }

    private void OnLocaleChangedSync(object? sender, LocaleChangedEventArgs e)
    {
        if (IsSignedIn && !IsOffline && _active.Origin is not null)
        {
            _ = SyncLocaleAsync(e.Locale);
        }
    }

    private async Task SyncLocaleAsync(string locale)
    {
        try
        {
            await _api.UpdatePreferencesAsync(new PreferencesRequest { Locale = locale });
        }
        catch (ApiException)
        {
            // Best effort: the locale is persisted on the device either way.
        }
        catch (InvalidOperationException)
        {
            // The server was deselected meanwhile.
        }
    }
}
