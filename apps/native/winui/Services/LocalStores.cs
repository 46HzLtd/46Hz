using System.Runtime.InteropServices;
using Hz46.Core.Session;
using Hz46.Core.Storage;
using Windows.Security.Cryptography;
using Windows.Security.Cryptography.DataProtection;

namespace Hz46.WinUI.Services;

/// <summary>Where the app keeps its files: <c>ApplicationData.Current.LocalFolder</c> when running as a packaged MSIX
/// app (removed cleanly on uninstall), or <c>%LOCALAPPDATA%\46Hz</c> when unpackaged. The MAUI Windows build used
/// another folder; its data is not imported (design decision D3: restore with the transfer code). Debug builds take
/// <c>HZ46_DATA_DIR</c> instead when it is set, so a test run can use a throwaway profile.</summary>
public static class AppPaths
{
    public static string DataDirectory { get; } = Resolve();

    public static string File(string name) => Path.Combine(DataDirectory, name);

    private static string Resolve()
    {
#if DEBUG
        if (Environment.GetEnvironmentVariable("HZ46_DATA_DIR") is { Length: > 0 } testProfile)
        {
            return Path.GetFullPath(testProfile);
        }
#endif
        if (PackageIdentity.IsPackaged)
        {
            return Windows.Storage.ApplicationData.Current.LocalFolder.Path;
        }
        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "46Hz");
    }
}

/// <summary>
/// <see cref="ISecureStore"/> in a file whose values are each protected with DPAPI for the current user
/// (<c>DataProtectionProvider("LOCAL=user")</c>): session tokens per server, opt-in migration codes and the vault key.
/// Nothing roams to other devices (unlike the Credential Locker). Values are never logged.
/// <para>
/// The file is a <see cref="DurableStringMapFile"/>: every call reads it afresh and every change is a read-modify-write
/// under a cross-process lock, so another instance's token or vault key is never dropped; writes are flushed and keep a
/// <c>.bak</c>; a damaged file is kept as <c>.corrupt-*</c>. A file that exists but stays unreadable (locked past the
/// retries) throws <see cref="StoreUnavailableException"/> (an <see cref="IOException"/>) from every method instead of
/// reading as "no value": callers mint a new session or vault key for a missing one, which must never happen because a
/// scanner held the file for a moment. File work runs off the calling (UI) thread.
/// </para>
/// </summary>
public sealed class DpapiSecureStore(string path) : ISecureStore
{
    private readonly DurableStringMapFile _file = new(path, line => AppTrace.Write(line));

    public async Task<string?> GetAsync(string key, CancellationToken cancellationToken = default)
    {
        var encoded = await Task.Run(() => _file.Get(key), cancellationToken).ConfigureAwait(false);
        if (encoded is null)
        {
            return null;
        }
        try
        {
            var plain = await new DataProtectionProvider().UnprotectAsync(CryptographicBuffer.DecodeFromBase64String(encoded));
            return CryptographicBuffer.ConvertBinaryToString(BinaryStringEncoding.Utf8, plain);
        }
        catch (Exception ex) when (ex is COMException or ArgumentException or FormatException)
        {
            // Protected for another account or machine (a copied profile) or damaged: the value is gone, so it
            // reads as missing rather than stopping the start-up. Neither the key's value nor the bytes are logged.
            AppTrace.Write("secure-store-unreadable " + ex.GetType().Name);
            return null;
        }
    }

    public async Task SetAsync(string key, string value, CancellationToken cancellationToken = default)
    {
        var buffer = await new DataProtectionProvider("LOCAL=user")
            .ProtectAsync(CryptographicBuffer.ConvertStringToBinary(value, BinaryStringEncoding.Utf8));
        var encoded = CryptographicBuffer.EncodeToBase64String(buffer);
        await Task.Run(() => _file.Set(key, encoded), cancellationToken).ConfigureAwait(false);
    }

    public Task<bool> RemoveAsync(string key, CancellationToken cancellationToken = default) =>
        Task.Run(() => _file.Remove(key), cancellationToken);
}

/// <summary>
/// <see cref="IPreferences"/> in a JSON file (non-secret values only: saved server, locale, theme, window bounds), a
/// <see cref="DurableStringMapFile"/> like the secure store: read afresh, changed under a cross-process lock, flushed,
/// backed up and recovered the same way.
/// <para>
/// Preferences are called synchronously from the UI (the window's constructor, the start-up path) with no error
/// handling, so a file that cannot be read or written never throws from here: a read gives no value (the defaults), and
/// a change that could not be saved is kept in memory, so this run still sees it, and saved with the next change that
/// can be. The store never writes over a file it could not read, so the values on disk stay intact.
/// </para>
/// </summary>
public sealed class JsonPreferences(string path) : IPreferences
{
    private readonly DurableStringMapFile _file = new(path, line => AppTrace.Write(line));
    private readonly Lock _lock = new();

    /// <summary>Changes not saved yet (a <c>null</c> value is a removal).</summary>
    private readonly Dictionary<string, string?> _unsaved = new(StringComparer.Ordinal);

    public string? Get(string key)
    {
        lock (_lock)
        {
            if (_unsaved.TryGetValue(key, out var unsaved))
            {
                return unsaved;
            }
            try
            {
                return _file.Get(key);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                AppTrace.Write("preferences-read-failed " + ex.GetType().Name);
                return null;
            }
        }
    }

    public void Set(string key, string value) => Change(key, value);

    public void Remove(string key) => Change(key, null);

    private void Change(string key, string? value)
    {
        lock (_lock)
        {
            _unsaved[key] = value;
            try
            {
                _file.Update(map =>
                {
                    var changed = false;
                    foreach (var (unsavedKey, unsavedValue) in _unsaved)
                    {
                        if (unsavedValue is null)
                        {
                            changed |= map.Remove(unsavedKey);
                        }
                        else if (!map.TryGetValue(unsavedKey, out var current) || !string.Equals(current, unsavedValue, StringComparison.Ordinal))
                        {
                            map[unsavedKey] = unsavedValue;
                            changed = true;
                        }
                    }
                    return changed;
                });
                _unsaved.Clear();
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                AppTrace.Write("preferences-write-failed " + ex.GetType().Name);
            }
        }
    }
}
