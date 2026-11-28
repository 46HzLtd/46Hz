namespace Hz46.Unseal.Core.Services;

/// <summary>
/// Folders a cloud client copies off the PC. The verified records hold network addresses in clear, so the app never
/// suggests such a folder and warns when one is chosen. OneDrive names its folders in <c>OneDrive</c>,
/// <c>OneDriveConsumer</c> and <c>OneDriveCommercial</c>; with Known Folder Move, Documents lives under one of them.
/// </summary>
public static class SyncedFolders
{
    private static readonly string[] Variables = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"];

    /// <summary>Whether <paramref name="path"/> is inside a OneDrive folder.</summary>
    public static bool IsSynced(string? path, Func<string, string?>? environment = null)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return false;
        }
        environment ??= Environment.GetEnvironmentVariable;
        var full = Normalize(path);
        foreach (var variable in Variables)
        {
            if (environment(variable) is { Length: > 0 } root && Path.IsPathFullyQualified(root))
            {
                var prefix = Normalize(root);
                if (string.Equals(full, prefix, StringComparison.OrdinalIgnoreCase)
                    || full.StartsWith(prefix + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                {
                    return true;
                }
            }
        }
        return false;
    }

    /// <summary>Where result folders are suggested: Documents, unless OneDrive syncs it, then the user's own folder.</summary>
    public static string ResultParent(string documents, string profile, Func<string, string?>? environment = null) =>
        IsSynced(documents, environment) ? profile : documents;

    private static string Normalize(string path) =>
        Path.GetFullPath(path).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
}
