using Hz46.Core.Discovery;

namespace Hz46.Core.Session;

/// <summary>Raised when the server the app talks to changes.</summary>
public sealed class ActiveServerChangedEventArgs(SavedServer? previous, SavedServer? current) : EventArgs
{
    public SavedServer? Previous { get; } = previous;

    public SavedServer? Current { get; } = current;
}

/// <summary>
/// The server every API call and event stream goes to (set by <see cref="ServerSelectionService"/> after a
/// successful health check). <see cref="HzApiClient"/> resolves the origin per request, so a switch takes effect
/// immediately and credentials are looked up for the new origin only.
/// </summary>
public sealed class ActiveServerContext
{
    private readonly Lock _gate = new();
    private SavedServer? _current;

    public event EventHandler<ActiveServerChangedEventArgs>? Changed;

    public SavedServer? Current
    {
        get
        {
            lock (_gate)
            {
                return _current;
            }
        }
    }

    public ServerOrigin? Origin => Current?.Origin;

    public bool IsConnected => Current is not null;

    public void Connect(SavedServer server)
    {
        ArgumentNullException.ThrowIfNull(server);
        SavedServer? previous;
        lock (_gate)
        {
            previous = _current;
            _current = server;
        }
        if (previous != server)
        {
            Changed?.Invoke(this, new ActiveServerChangedEventArgs(previous, server));
        }
    }

    public void Disconnect()
    {
        SavedServer? previous;
        lock (_gate)
        {
            previous = _current;
            _current = null;
        }
        if (previous is not null)
        {
            Changed?.Invoke(this, new ActiveServerChangedEventArgs(previous, null));
        }
    }

    /// <summary>The active origin, or <see cref="InvalidOperationException"/> when no server is selected.</summary>
    public ServerOrigin RequireOrigin() =>
        Origin ?? throw new InvalidOperationException("No server is selected.");
}
