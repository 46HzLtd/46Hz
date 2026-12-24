namespace Hz46.Core.Session;

/// <summary>Raised for one server origin (never carries the credential itself).</summary>
public sealed class SessionEventArgs(ServerOrigin origin) : EventArgs
{
    public ServerOrigin Origin { get; } = origin;
}

/// <summary>
/// Credentials per server origin. User session tokens and opt-in migration codes live in
/// <see cref="ISecureStore"/> under keys derived from the origin, so switching servers never sends one server's
/// token to another and each server keeps its own session. The apps hold no staff credential: staff sign in with their
/// three words in the server's web console, in the system browser. Nothing here is ever logged.
/// </summary>
public sealed class SessionStore(ISecureStore secureStore)
{
    private const string TokenKeyPrefix = "hz46.session.";
    private const string MigrationCodeKeyPrefix = "hz46.migration.";
    private const string DeletionKeyPrefix = "hz46.deletion.";

    private readonly ISecureStore _secureStore = secureStore ?? throw new ArgumentNullException(nameof(secureStore));
    private readonly SemaphoreSlim _tokenGate = new(1, 1);

    /// <summary>A user session token was stored or removed for an origin (e.g. restart the event stream).</summary>
    public event EventHandler<SessionEventArgs>? SessionChanged;

    /// <summary>The server answered <c>UNAUTHENTICATED</c> to a user request; the token was already cleared.
    /// The app routes to onboarding / migration-code recovery.</summary>
    public event EventHandler<SessionEventArgs>? SessionExpired;

    /// <summary>The server answered <c>SUSPENDED</c>; the app shows the support page.</summary>
    public event EventHandler<SessionEventArgs>? AccountSuspended;

    /// <summary>The server answered <c>CONSENT_REQUIRED</c>: nothing new can be written before the person has consented to the
    /// wording it asks for now. The app shows the consent page on top of what they were writing.</summary>
    public event EventHandler<SessionEventArgs>? ConsentRequired;

    public static string TokenKey(ServerOrigin origin) => TokenKeyPrefix + origin.StorageId;

    public static string MigrationCodeKey(ServerOrigin origin) => MigrationCodeKeyPrefix + origin.StorageId;

    /// <summary>Opaque tokens only: printable ASCII without spaces (they go into an HTTP header).</summary>
    public static bool IsWellFormedToken(string? token) =>
        !string.IsNullOrEmpty(token) && token.Length <= 1024 && token.All(c => c is > ' ' and < '\u007f');

    public Task<string?> GetTokenAsync(ServerOrigin origin, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        return _secureStore.GetAsync(TokenKey(origin), cancellationToken);
    }

    public async Task<bool> HasTokenAsync(ServerOrigin origin, CancellationToken cancellationToken = default) =>
        await GetTokenAsync(origin, cancellationToken).ConfigureAwait(false) is not null;

    public async Task SetTokenAsync(ServerOrigin origin, string token, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        if (!IsWellFormedToken(token))
        {
            throw new ArgumentException("Malformed session token.", nameof(token));
        }
        await _tokenGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            await _secureStore.SetAsync(TokenKey(origin), token, cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _tokenGate.Release();
        }
        // Another session, or another letterbox: what was asked of the one before says nothing about it.
        await SettleDeletionAsync(origin, cancellationToken).ConfigureAwait(false);
        SessionChanged?.Invoke(this, new SessionEventArgs(origin));
    }

    public async Task<bool> ClearTokenAsync(ServerOrigin origin, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        bool removed;
        await _tokenGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            removed = await _secureStore.RemoveAsync(TokenKey(origin), cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _tokenGate.Release();
        }
        if (removed)
        {
            SessionChanged?.Invoke(this, new SessionEventArgs(origin));
        }
        return removed;
    }

    /// <summary>
    /// A request made with <paramref name="tokenUsed"/> was answered <c>UNAUTHENTICATED</c>: clear the stored
    /// token unless it was replaced meanwhile (a recovery that finished while the old request was in flight),
    /// then raise <see cref="SessionExpired"/>.
    /// </summary>
    public async Task HandleUnauthenticatedAsync(ServerOrigin origin, string? tokenUsed, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        var removed = false;
        await _tokenGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            var current = await _secureStore.GetAsync(TokenKey(origin), cancellationToken).ConfigureAwait(false);
            if (current is not null && (tokenUsed is null || string.Equals(current, tokenUsed, StringComparison.Ordinal)))
            {
                removed = await _secureStore.RemoveAsync(TokenKey(origin), cancellationToken).ConfigureAwait(false);
            }
            else if (current is not null)
            {
                // A newer session exists: the 401 belonged to the replaced token.
                return;
            }
        }
        finally
        {
            _tokenGate.Release();
        }
        if (removed)
        {
            SessionChanged?.Invoke(this, new SessionEventArgs(origin));
        }
        SessionExpired?.Invoke(this, new SessionEventArgs(origin));
    }

    /// <summary>The server reported the account as suspended.</summary>
    public void NotifySuspended(ServerOrigin origin)
    {
        ArgumentNullException.ThrowIfNull(origin);
        AccountSuspended?.Invoke(this, new SessionEventArgs(origin));
    }

    /// <summary>The server asks for the consent again before anything new is written.</summary>
    public void NotifyConsentRequired(ServerOrigin origin)
    {
        ArgumentNullException.ThrowIfNull(origin);
        ConsentRequired?.Invoke(this, new SessionEventArgs(origin));
    }

    // ---- a deletion of the letterbox that nothing has confirmed ----

    /// <summary>The deletion of the letterbox on this server is asked for. Until its answer, or a session that turns out to
    /// be alive (<see cref="SettleDeletionAsync"/>), nobody here knows whether the letterbox still exists. It outlives the
    /// app, which may be closed while it waits.</summary>
    public Task MarkDeletionUnconfirmedAsync(ServerOrigin origin, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        return _secureStore.SetAsync(DeletionKeyPrefix + origin.StorageId, "1", cancellationToken);
    }

    /// <summary>What <see cref="MarkDeletionUnconfirmedAsync"/> noted is settled, or has just been said; <c>true</c> when
    /// something was noted.</summary>
    public async Task<bool> SettleDeletionAsync(ServerOrigin origin, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        var key = DeletionKeyPrefix + origin.StorageId;
        if (await _secureStore.GetAsync(key, cancellationToken).ConfigureAwait(false) is null)
        {
            return false;
        }
        await _secureStore.RemoveAsync(key, cancellationToken).ConfigureAwait(false);
        return true;
    }

    // ---- Migration code (opt-in "save to secure storage", per server) ----

    public Task<string?> GetMigrationCodeAsync(ServerOrigin origin, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        return _secureStore.GetAsync(MigrationCodeKey(origin), cancellationToken);
    }

    public Task SaveMigrationCodeAsync(ServerOrigin origin, string migrationCode, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        ArgumentException.ThrowIfNullOrWhiteSpace(migrationCode);
        return _secureStore.SetAsync(MigrationCodeKey(origin), migrationCode.Trim(), cancellationToken);
    }

    public Task<bool> RemoveMigrationCodeAsync(ServerOrigin origin, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(origin);
        return _secureStore.RemoveAsync(MigrationCodeKey(origin), cancellationToken);
    }
}
