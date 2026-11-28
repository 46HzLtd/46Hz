namespace Hz46.Mgr.Core.Setup;

/// <summary>What <see cref="PublicKeyFiles.Inspect"/> found.</summary>
public enum PublicKeyFileCheck
{
    /// <summary>Nothing speaks against copying it (hz-server's <c>seal status</c> then checks the key itself).</summary>
    Ok,

    Missing,

    TooLarge,

    /// <summary>It holds a secret key: it must never reach the server, so it is not copied.</summary>
    SecretKey,

    Unreadable,
}

/// <summary>
/// The representative's public key files for the first-run setup. The opening key belongs on the representative's
/// offline PC only (AGENTS.md: never accept or store the representative's secret key), so a file that holds any secret
/// key is refused before anything is copied — 46Hz v4 secret keys (<c>-----BEGIN 46HZ SEAL SECRET KEY V4-----</c>,
/// <c>-----BEGIN 46HZ SERVER SIGNER SECRET V4-----</c>), PKCS#8 PEM private keys (<c>-----BEGIN ENCRYPTED PRIVATE KEY-----</c>,
/// <c>-----BEGIN PRIVATE KEY-----</c>), legacy armored OpenPGP private keys (<c>PRIVATE KEY BLOCK</c>), or binary OpenPGP
/// secret-key packets. Whether the rest is a usable pure post-quantum v4 public key is hz-server's check (<c>seal status</c>).
/// </summary>
public static class PublicKeyFiles
{
    /// <summary>An armored public key is a few kilobytes; anything far larger is not one.</summary>
    public const long MaxBytes = 1024 * 1024;

    /// <summary>The folder next to the environment file the keys are kept in.</summary>
    public const string KeysFolder = "keys";

    private static readonly string[] SecretKeyMarkers =
    [
        "46HZ SEAL SECRET KEY",
        "46HZ SERVER SIGNER SECRET",
        "ENCRYPTED PRIVATE KEY",
        "BEGIN PRIVATE KEY",
        "PRIVATE KEY BLOCK",
    ];

    public static PublicKeyFileCheck Inspect(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        try
        {
            var info = new FileInfo(path);
            if (!info.Exists)
            {
                return PublicKeyFileCheck.Missing;
            }
            if (info.Length > MaxBytes)
            {
                return PublicKeyFileCheck.TooLarge;
            }
            var bytes = File.ReadAllBytes(path);
            if (bytes.Length > 0 && IsSecretKeyPacket(bytes[0]))
            {
                return PublicKeyFileCheck.SecretKey;
            }
            var text = System.Text.Encoding.UTF8.GetString(bytes);
            return SecretKeyMarkers.Any(marker => text.Contains(marker, StringComparison.OrdinalIgnoreCase))
                ? PublicKeyFileCheck.SecretKey
                : PublicKeyFileCheck.Ok;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return PublicKeyFileCheck.Unreadable;
        }
    }

    /// <summary>
    /// The first byte of a binary OpenPGP packet of tag 5 (secret key) or 7 (secret subkey), old format
    /// (<c>10tttt ll</c>) or new format (<c>11tttttt</c>).
    /// </summary>
    internal static bool IsSecretKeyPacket(byte first)
    {
        if ((first & 0x80) == 0)
        {
            return false;
        }
        var tag = (first & 0x40) != 0 ? first & 0x3F : (first >> 2) & 0x0F;
        return tag is 5 or 7;
    }

    /// <summary>
    /// The copy of <paramref name="source"/> in <paramref name="keysFolder"/> (made when it is elsewhere). A different file
    /// of the same name already there is never overwritten.
    /// </summary>
    /// <exception cref="IOException">The copy failed, or a different file of that name is in the folder.</exception>
    public static string ImportInto(string source, string keysFolder)
    {
        ArgumentException.ThrowIfNullOrEmpty(source);
        ArgumentException.ThrowIfNullOrEmpty(keysFolder);
        var full = Path.GetFullPath(source);
        var folder = Path.GetFullPath(keysFolder);
        if (string.Equals(Path.GetDirectoryName(full), folder.TrimEnd(Path.DirectorySeparatorChar), StringComparison.OrdinalIgnoreCase))
        {
            return full;
        }
        Directory.CreateDirectory(folder);
        var destination = Path.Combine(folder, Path.GetFileName(full));
        if (File.Exists(destination))
        {
            if (File.ReadAllBytes(destination).AsSpan().SequenceEqual(File.ReadAllBytes(full)))
            {
                return destination;
            }
            throw new IOException($"a different file named {Path.GetFileName(full)} is already in {folder}");
        }
        File.Copy(full, destination, overwrite: false);
        return destination;
    }
}
