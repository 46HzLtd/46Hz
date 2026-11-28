namespace Hz46.Core.Session;

/// <summary>
/// Platform secure storage (MAUI <c>SecureStorage</c> on device, an in-memory store in tests).
/// Holds credentials only: session tokens (per server origin), opt-in migration codes and the vault key.
/// Keys are short ASCII identifiers (see <see cref="SessionStore"/>); values are never logged.
/// </summary>
public interface ISecureStore
{
    /// <summary>The stored value, or <c>null</c> when absent.</summary>
    Task<string?> GetAsync(string key, CancellationToken cancellationToken = default);

    Task SetAsync(string key, string value, CancellationToken cancellationToken = default);

    /// <summary>Removes the value; <c>true</c> when something was removed.</summary>
    Task<bool> RemoveAsync(string key, CancellationToken cancellationToken = default);
}

/// <summary>
/// Non-secret key/value preferences (MAUI <c>Preferences</c> on device). Never put credentials here.
/// </summary>
public interface IPreferences
{
    string? Get(string key);

    void Set(string key, string value);

    void Remove(string key);
}

/// <summary>Thread-safe in-memory <see cref="ISecureStore"/> (tests, previews, and a fallback when the
/// platform store is unavailable).</summary>
public sealed class InMemorySecureStore : ISecureStore
{
    private readonly Dictionary<string, string> _values = new(StringComparer.Ordinal);
    private readonly Lock _gate = new();

    public Task<string?> GetAsync(string key, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(key);
        lock (_gate)
        {
            return Task.FromResult(_values.TryGetValue(key, out var value) ? value : null);
        }
    }

    public Task SetAsync(string key, string value, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(key);
        ArgumentNullException.ThrowIfNull(value);
        lock (_gate)
        {
            _values[key] = value;
        }
        return Task.CompletedTask;
    }

    public Task<bool> RemoveAsync(string key, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(key);
        lock (_gate)
        {
            return Task.FromResult(_values.Remove(key));
        }
    }

    /// <summary>Snapshot of the stored keys (tests).</summary>
    public IReadOnlyCollection<string> Keys
    {
        get
        {
            lock (_gate)
            {
                return [.. _values.Keys];
            }
        }
    }
}

/// <summary>Thread-safe in-memory <see cref="IPreferences"/> (tests and previews).</summary>
public sealed class InMemoryPreferences : IPreferences
{
    private readonly Dictionary<string, string> _values = new(StringComparer.Ordinal);
    private readonly Lock _gate = new();

    public string? Get(string key)
    {
        lock (_gate)
        {
            return _values.TryGetValue(key, out var value) ? value : null;
        }
    }

    public void Set(string key, string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        lock (_gate)
        {
            _values[key] = value;
        }
    }

    public void Remove(string key)
    {
        lock (_gate)
        {
            _values.Remove(key);
        }
    }
}
