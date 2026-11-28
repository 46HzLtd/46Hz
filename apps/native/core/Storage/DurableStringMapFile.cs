using System.Collections.Concurrent;
using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Hz46.Core.Storage;

/// <summary>
/// A small string map kept in one JSON file, safe to share between processes (a second copy of the app, a test run)
/// and between threads, and durable across a crash or a power loss. It holds values only as the caller gives them
/// (the Windows client's secure store protects each value with DPAPI before it gets here) and never logs one.
/// <list type="bullet">
/// <item>Every read goes to the disk, so a value another process wrote is never hidden behind a stale copy. A change
/// (<see cref="Set"/>, <see cref="Remove"/>, <see cref="Update"/>) takes a cross-process lock (an exclusive handle on
/// <c>&lt;file&gt;.lock</c>, which the system releases if the holder dies), reads the file again under it, changes
/// that fresh map and writes it back, so concurrent writers never drop each other's keys.</item>
/// <item>A write goes to a temporary file with a unique name, is flushed to the disk, then replaces the file in one
/// step, keeping the previous good file as <c>&lt;file&gt;.bak</c>.</item>
/// <item>A file that does not parse (zero-filled or cut short after a power loss) is renamed to
/// <c>&lt;file&gt;.corrupt-&lt;UTC yyyyMMddHHmmss&gt;</c>, never overwritten or deleted, and the <c>.bak</c> answers
/// instead. Only a missing file (with no readable <c>.bak</c>) reads as empty.</item>
/// <item>A file that exists but stays locked (an antivirus scan) is retried a few times with short pauses. If it is
/// still unreadable, reads and writes throw <see cref="StoreUnavailableException"/>: a store that could not read its
/// file never writes over it, so a passing lock can cost one operation but never the stored values.</item>
/// </list>
/// Plain .NET file APIs only: no platform-specific code (Hz46.Core also runs on Android).
/// </summary>
public sealed class DurableStringMapFile
{
    private static readonly TimeSpan[] DefaultRetryDelays =
    [
        TimeSpan.FromMilliseconds(20),
        TimeSpan.FromMilliseconds(40),
        TimeSpan.FromMilliseconds(80),
        TimeSpan.FromMilliseconds(160),
        TimeSpan.FromMilliseconds(320),
        TimeSpan.FromMilliseconds(640),
    ];

    private static readonly TimeSpan DefaultLockTimeout = TimeSpan.FromSeconds(5);

    private static readonly StringComparer PathComparer =
        OperatingSystem.IsWindows() || OperatingSystem.IsMacOS() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal;

    /// <summary>One gate per file in this process, so threads queue here instead of polling the lock file.</summary>
    private static readonly ConcurrentDictionary<string, Lock> ProcessGates = new(PathComparer);

    private readonly Action<string>? _trace;
    private readonly IReadOnlyList<TimeSpan> _retryDelays;
    private readonly TimeSpan _lockTimeout;
    private readonly Lock _gate;

    /// <param name="path">The file. Its folder is created on the first write.</param>
    /// <param name="trace">Receives short diagnostic events (file names and exception types, never values).</param>
    public DurableStringMapFile(string path, Action<string>? trace = null)
        : this(path, trace, DefaultRetryDelays, DefaultLockTimeout)
    {
    }

    /// <param name="path">The file.</param>
    /// <param name="trace">Diagnostic events.</param>
    /// <param name="retryDelays">The pauses between attempts to read or replace a locked file.</param>
    /// <param name="lockTimeout">How long a change waits for the cross-process lock.</param>
    /// <param name="ownGate">Tests: skip the gate this process shares per file, so instances on several threads meet
    /// only at the lock file, as separate processes do.</param>
    internal DurableStringMapFile(string path, Action<string>? trace, IReadOnlyList<TimeSpan> retryDelays, TimeSpan lockTimeout, bool ownGate = false)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentNullException.ThrowIfNull(retryDelays);
        FilePath = Path.GetFullPath(path);
        _trace = trace;
        _retryDelays = retryDelays;
        _lockTimeout = lockTimeout;
        _gate = ownGate ? new Lock() : ProcessGates.GetOrAdd(FilePath, static _ => new Lock());
    }

    /// <summary>The default pauses between attempts to read or replace a locked file (about 1.3 s in all).</summary>
    internal static IReadOnlyList<TimeSpan> DefaultRetries => DefaultRetryDelays;

    /// <summary>The full path of the file.</summary>
    public string FilePath { get; }

    /// <summary>The previous good file, kept by every write.</summary>
    public string BackupPath => FilePath + ".bak";

    private string LockPath => FilePath + ".lock";

    /// <summary>The whole map as it is on disk now (a copy the caller may change).</summary>
    /// <exception cref="StoreUnavailableException">The file exists but could not be read.</exception>
    public Dictionary<string, string> Read()
    {
        // Writers replace the file in one step, so a read without the lock sees either the old or the new map. Anything
        // unusual (missing, damaged, locked) is settled under the lock, where a damaged file can be set aside safely.
        var primary = ReadFile(FilePath, retry: false);
        if (primary is { State: ReadState.Ok, Map: { } map })
        {
            return map;
        }
        if (primary.State == ReadState.Absent && ReadFile(BackupPath, retry: false).State == ReadState.Absent)
        {
            // Nothing stored yet (a first run): nothing to recover, and a change reads again under the lock.
            return new Dictionary<string, string>(StringComparer.Ordinal);
        }
        return Locked(ReadLocked);
    }

    /// <summary>The value for <paramref name="key"/>, or <c>null</c> when the map has none.</summary>
    /// <exception cref="StoreUnavailableException">The file exists but could not be read.</exception>
    public string? Get(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return Read().GetValueOrDefault(key);
    }

    /// <summary>Stores <paramref name="value"/> under <paramref name="key"/> (no write when it is already there).</summary>
    /// <exception cref="StoreUnavailableException">The file exists but could not be read; nothing was written.</exception>
    public void Set(string key, string value)
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(value);
        Update(map =>
        {
            if (map.TryGetValue(key, out var current) && string.Equals(current, value, StringComparison.Ordinal))
            {
                return false;
            }
            map[key] = value;
            return true;
        });
    }

    /// <summary>Removes <paramref name="key"/>; <c>true</c> when it was there.</summary>
    /// <exception cref="StoreUnavailableException">The file exists but could not be read; nothing was written.</exception>
    public bool Remove(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return Update(map => map.Remove(key));
    }

    /// <summary>
    /// Read-modify-write under the cross-process lock: <paramref name="change"/> gets the map as it is on disk now and
    /// returns <c>true</c> when it changed it, which writes the map back. Keep it short and free of I/O: other writers
    /// (in every process) wait while it runs.
    /// </summary>
    /// <returns><c>true</c> when the map was written.</returns>
    /// <exception cref="StoreUnavailableException">The file exists but could not be read; nothing was written.</exception>
    public bool Update(Func<Dictionary<string, string>, bool> change)
    {
        ArgumentNullException.ThrowIfNull(change);
        return Locked(() =>
        {
            var map = ReadLocked();
            if (!change(map))
            {
                return false;
            }
            WriteLocked(map);
            return true;
        });
    }

    private T Locked<T>(Func<T> body)
    {
        lock (_gate)
        {
            using var crossProcess = AcquireFileLock();
            return body();
        }
    }

    /// <summary>An exclusive handle on the lock file: other processes (and this one's other files) wait for it. The
    /// system closes the handle if the process dies, so a crash never leaves the store locked.</summary>
    private FileStream AcquireFileLock()
    {
        Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
        var started = Stopwatch.GetTimestamp();
        var pause = 1;
        while (true)
        {
            try
            {
                return new FileStream(LockPath, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None, bufferSize: 1, FileOptions.None);
            }
            catch (IOException) when (Stopwatch.GetElapsedTime(started) < _lockTimeout)
            {
                // Held by another process (or briefly by a scanner): wait for it.
                Thread.Sleep(pause);
                pause = Math.Min(pause * 2, 50);
            }
            catch (IOException ex)
            {
                Trace("store-lock-timeout", LockPath, ex);
                throw new StoreUnavailableException($"{Path.GetFileName(FilePath)} is locked by another process.", ex);
            }
        }
    }

    /// <summary>The map under the lock, recovering from a damaged file. Throws when the file exists but cannot be
    /// read: never answers "empty" for a file that may hold values.</summary>
    private Dictionary<string, string> ReadLocked()
    {
        var primary = ReadFile(FilePath, retry: true);
        switch (primary.State)
        {
            case ReadState.Ok:
                return primary.Map!;
            case ReadState.Unreadable:
                throw Unavailable(FilePath, primary.Error);
            case ReadState.Damaged:
                SetAside(FilePath);
                break;
        }

        var backup = ReadFile(BackupPath, retry: true);
        switch (backup.State)
        {
            case ReadState.Ok:
                Trace("store-backup-used", BackupPath);
                return backup.Map!;
            case ReadState.Unreadable:
                throw Unavailable(BackupPath, backup.Error);
            case ReadState.Damaged:
                SetAside(BackupPath);
                break;
        }
        return new Dictionary<string, string>(StringComparer.Ordinal);
    }

    private ReadResult ReadFile(string path, bool retry)
    {
        byte[] bytes;
        for (var attempt = 0; ; attempt++)
        {
            try
            {
                bytes = ReadAllBytesShared(path);
                break;
            }
            catch (Exception ex) when (ex is FileNotFoundException or DirectoryNotFoundException)
            {
                return new ReadResult(ReadState.Absent, null, null);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                if (!retry)
                {
                    return new ReadResult(ReadState.Unreadable, null, ex);
                }
                if (attempt >= _retryDelays.Count)
                {
                    Trace("store-unreadable", path, ex);
                    return new ReadResult(ReadState.Unreadable, null, ex);
                }
                Thread.Sleep(_retryDelays[attempt]);
            }
        }

        try
        {
            var map = JsonSerializer.Deserialize(bytes, StringMapJsonContext.Default.DictionaryStringString);
            return map is null
                ? new ReadResult(ReadState.Damaged, null, null)
                : new ReadResult(ReadState.Ok, new Dictionary<string, string>(map, StringComparer.Ordinal), null);
        }
        catch (Exception ex) when (ex is JsonException or InvalidOperationException or DecoderFallbackException)
        {
            return new ReadResult(ReadState.Damaged, null, ex);
        }
    }

    /// <summary>Reads the whole file while letting others read, replace or delete it meanwhile.</summary>
    private static byte[] ReadAllBytesShared(string path)
    {
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete, bufferSize: 1, FileOptions.None);
        var bytes = new byte[stream.Length];
        stream.ReadExactly(bytes);
        return bytes;
    }

    /// <summary>
    /// Writes the map to a uniquely named temporary file, flushes it to the disk, then replaces the file with it and
    /// keeps the replaced one as the backup. A partly failed replacement (the old file already renamed to the backup)
    /// is finished by the retry, and a reader finds the backup meanwhile.
    /// </summary>
    private void WriteLocked(Dictionary<string, string> values)
    {
        var bytes = JsonSerializer.SerializeToUtf8Bytes(values, StringMapJsonContext.Default.DictionaryStringString);
        DeleteOrphanedTemporaryFiles();
        var temp = TemporaryPrefix + Guid.NewGuid().ToString("N", CultureInfo.InvariantCulture) + TemporarySuffix;
        try
        {
            using (var stream = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None, bufferSize: 1, FileOptions.None))
            {
                stream.Write(bytes);
                stream.Flush(flushToDisk: true);
            }
            WithRetry(() =>
            {
                if (File.Exists(FilePath))
                {
                    File.Replace(temp, FilePath, BackupPath, ignoreMetadataErrors: true);
                }
                else
                {
                    File.Move(temp, FilePath);
                }
            });
        }
        finally
        {
            try
            {
                File.Delete(temp);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                // A leftover temporary file holds nothing the store's file does not, and never answers a read.
            }
        }
    }

    private const string TemporarySuffix = ".tmp";

    private string TemporaryPrefix => FilePath + ".";

    /// <summary>
    /// Deletes temporary files a writer left when it died between writing and replacing (they hold values the store
    /// may since have removed). Runs under the lock, and every writer holds the lock while its temporary file exists,
    /// so any such file found here is orphaned. Only this class's own names (a 32-digit hex id) are touched.
    /// </summary>
    private void DeleteOrphanedTemporaryFiles()
    {
        var directory = Path.GetDirectoryName(FilePath)!;
        var prefix = Path.GetFileName(TemporaryPrefix);
        try
        {
            foreach (var file in Directory.EnumerateFiles(directory, prefix + "*" + TemporarySuffix))
            {
                var name = Path.GetFileName(file);
                if (name.Length != prefix.Length + 32 + TemporarySuffix.Length
                    || !name.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)
                    || !name.EndsWith(TemporarySuffix, StringComparison.OrdinalIgnoreCase)
                    || name.AsSpan(prefix.Length, 32).ContainsAnyExcept(HexDigits))
                {
                    continue;
                }
                File.Delete(file);
                Trace("store-orphan-deleted", FilePath);
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // Tried again at the next write.
        }
    }

    private static readonly System.Buffers.SearchValues<char> HexDigits = System.Buffers.SearchValues.Create("0123456789abcdef");

    /// <summary>Keeps a damaged file by renaming it to <c>&lt;name&gt;.corrupt-&lt;UTC time&gt;</c>, with a counter when
    /// that name is taken. Never overwrites a kept copy. When the rename fails the store refuses to go on (nothing is
    /// written over a damaged file that could not be kept).</summary>
    private void SetAside(string path)
    {
        var stamp = DateTime.UtcNow.ToString("yyyyMMddHHmmss", CultureInfo.InvariantCulture);
        var baseName = path + ".corrupt-" + stamp;
        for (var n = 0; n < 1000; n++)
        {
            var target = n == 0 ? baseName : baseName + "-" + n.ToString(CultureInfo.InvariantCulture);
            if (File.Exists(target))
            {
                continue;
            }
            try
            {
                WithRetry(() => File.Move(path, target, overwrite: false));
                Trace("store-damaged-kept", target);
                return;
            }
            catch (IOException) when (File.Exists(target) && File.Exists(path))
            {
                // The name was taken meanwhile: try the next one.
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                Trace("store-damaged-not-kept", path, ex);
                throw new StoreUnavailableException($"{Path.GetFileName(path)} is damaged and could not be set aside.", ex);
            }
        }
        throw new StoreUnavailableException($"{Path.GetFileName(path)} is damaged and could not be set aside.");
    }

    /// <summary>Runs a file operation, retrying a sharing violation or a denied access (a scanner holding the file) a
    /// few times.</summary>
    private void WithRetry(Action operation)
    {
        for (var attempt = 0; ; attempt++)
        {
            try
            {
                operation();
                return;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException
                                       && ex is not FileNotFoundException and not DirectoryNotFoundException
                                       && attempt < _retryDelays.Count)
            {
                Thread.Sleep(_retryDelays[attempt]);
            }
        }
    }

    private StoreUnavailableException Unavailable(string path, Exception? error) =>
        new($"{Path.GetFileName(path)} exists but could not be read.", error);

    private void Trace(string what, string path, Exception? error = null) =>
        _trace?.Invoke(what + " " + Path.GetFileName(path) + (error is null ? string.Empty : " " + error.GetType().Name));

    private enum ReadState
    {
        Ok,
        Absent,
        Damaged,
        Unreadable,
    }

    private readonly record struct ReadResult(ReadState State, Dictionary<string, string>? Map, Exception? Error);
}

/// <summary>
/// A <see cref="DurableStringMapFile"/> whose file exists but could not be read (still locked after the retries, or
/// damaged and impossible to set aside), or whose lock stayed taken. Nothing was written: the stored values are intact.
/// </summary>
public sealed class StoreUnavailableException : IOException
{
    public StoreUnavailableException(string message)
        : base(message)
    {
    }

    public StoreUnavailableException(string message, Exception? innerException)
        : base(message, innerException)
    {
    }
}

[JsonSerializable(typeof(Dictionary<string, string>))]
internal sealed partial class StringMapJsonContext : JsonSerializerContext;
