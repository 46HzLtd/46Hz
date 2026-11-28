namespace Hz46.Unseal.Core.Session;

/// <summary>
/// The temporary folders earlier versions of the app left behind: <c>hz46-unseal-&lt;12 hex digits&gt;</c> under the
/// user's temporary folder, each a throwaway GnuPG home (with the secret key imported into it) and a work folder of
/// opened files. Since the post-quantum reset the app makes no such folder (hz-unseal opens everything in memory and
/// writes only the verified documents), so this only wipes what an older run left: once at every start, best effort.
/// </summary>
public static class Leftovers
{
    public const string Prefix = "hz46-unseal-";

    /// <summary>
    /// The lock file an older app held open (no sharing) while its session ran: a folder whose lock cannot be opened
    /// belongs to a running copy, and is left alone.
    /// </summary>
    internal const string LockFile = ".session-lock";

    /// <summary>The random part of a folder's name: 12 lower-case hex digits (nothing else matches).</summary>
    private const int RandomHexLength = 12;

    /// <summary>
    /// The leftover folders under <paramref name="temporaryRoot"/> (the user's temporary folder by default): named exactly
    /// like an older session's folder, a real folder (not a link), and not locked by a running copy.
    /// </summary>
    public static IReadOnlyList<string> Find(string? temporaryRoot = null)
    {
        var parent = Path.GetFullPath(temporaryRoot ?? Path.GetTempPath());
        if (!Directory.Exists(parent))
        {
            return [];
        }
        try
        {
            return Directory.EnumerateDirectories(parent, Prefix + "*")
                .Where(root => IsLeftoverName(Path.GetFileName(root)))
                .Where(root => !new DirectoryInfo(root).Attributes.HasFlag(FileAttributes.ReparsePoint))
                .Where(root => !IsLocked(root))
                .ToList();
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return [];
        }
    }

    /// <summary>Wipes every leftover folder; returns how many are gone.</summary>
    public static async Task<int> CleanAsync(string? temporaryRoot = null, CancellationToken cancellationToken = default)
    {
        var cleaned = 0;
        foreach (var root in Find(temporaryRoot))
        {
            if (await WipeAsync(root, cancellationToken).ConfigureAwait(false))
            {
                cleaned++;
            }
        }
        return cleaned;
    }

    internal static bool IsLeftoverName(string name) =>
        name.Length == Prefix.Length + RandomHexLength
        && name.StartsWith(Prefix, StringComparison.Ordinal)
        && name[Prefix.Length..].All(c => c is (>= '0' and <= '9') or (>= 'a' and <= 'f'));

    /// <summary>Whether a running copy of an older app holds the folder's lock file.</summary>
    private static bool IsLocked(string root)
    {
        var path = Path.Combine(root, LockFile);
        if (!File.Exists(path))
        {
            return false;
        }
        try
        {
            using var probe = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
            return false;
        }
        catch (IOException)
        {
            return true;
        }
        catch (UnauthorizedAccessException)
        {
            // Not ours to open (another user's folder): never wipe it.
            return true;
        }
    }

    /// <summary>
    /// Deletes <paramref name="root"/>, overwriting each file with zeros first (best effort: an SSD may keep old blocks,
    /// which is why the key PC's disk is encrypted with BitLocker). An old GnuPG agent may still be letting go of its
    /// files, so it retries for a few seconds. <c>true</c> when the folder is gone.
    /// </summary>
    public static async Task<bool> WipeAsync(string root, CancellationToken cancellationToken = default, int attempts = 10)
    {
        // Never through a link: the zero fill writes only to files that really live in the folder.
        var walk = new EnumerationOptions
        {
            RecurseSubdirectories = true,
            AttributesToSkip = FileAttributes.ReparsePoint,
            IgnoreInaccessible = false,
        };
        for (var attempt = 0; attempt < attempts; attempt++)
        {
            if (!Directory.Exists(root))
            {
                return true;
            }
            try
            {
                if (new DirectoryInfo(root).Attributes.HasFlag(FileAttributes.ReparsePoint))
                {
                    // A link where a folder should be: remove the link itself, nothing behind it.
                    Directory.Delete(root, recursive: false);
                    return true;
                }
                foreach (var file in Directory.EnumerateFiles(root, "*", walk))
                {
                    Overwrite(file);
                }
                Directory.Delete(root, recursive: true);
                return true;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                await Task.Delay(300, cancellationToken).ConfigureAwait(false);
            }
        }
        return !Directory.Exists(root);
    }

    private static void Overwrite(string file)
    {
        var info = new FileInfo(file);
        if (info.Attributes.HasFlag(FileAttributes.ReadOnly))
        {
            info.Attributes &= ~FileAttributes.ReadOnly;
        }
        if (info.Attributes.HasFlag(FileAttributes.ReparsePoint))
        {
            // Never write through a link to somewhere else.
            return;
        }
        var length = info.Length;
        if (length == 0)
        {
            return;
        }
        using var stream = new FileStream(file, FileMode.Open, FileAccess.Write, FileShare.None);
        var zeros = new byte[(int)Math.Min(length, 64 * 1024)];
        for (long written = 0; written < length; written += zeros.Length)
        {
            stream.Write(zeros, 0, (int)Math.Min(zeros.Length, length - written));
        }
        stream.Flush(flushToDisk: true);
    }
}
