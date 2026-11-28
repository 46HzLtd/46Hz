namespace Hz46.Mgr.Core.Machine;

/// <summary>Free space of the drive that holds a folder.</summary>
public sealed class DiskSpaceReport
{
    public required string Drive { get; init; }

    public required long FreeBytes { get; init; }

    public required long TotalBytes { get; init; }

    public double FreeFraction => TotalBytes > 0 ? (double)FreeBytes / TotalBytes : 1;

    /// <summary>
    /// Low: less than <see cref="LowFreeBytes"/> or less than <see cref="LowFreeFraction"/> of the drive free. The
    /// database, the daily logs and the configuration history all grow on this drive.
    /// </summary>
    public bool IsLow => FreeBytes < LowFreeBytes || FreeFraction < LowFreeFraction;

    public const long LowFreeBytes = 2L * 1024 * 1024 * 1024;
    public const double LowFreeFraction = 0.05;
}

public interface IDiskSpaceProbe
{
    /// <summary>The drive of <paramref name="path"/>, or <c>null</c> when it cannot be read.</summary>
    DiskSpaceReport? Probe(string path);
}

public sealed class DriveInfoDiskSpaceProbe : IDiskSpaceProbe
{
    public DiskSpaceReport? Probe(string path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return null;
        }
        try
        {
            var root = Path.GetPathRoot(Path.GetFullPath(path));
            if (string.IsNullOrEmpty(root))
            {
                return null;
            }
            var drive = new DriveInfo(root);
            if (!drive.IsReady)
            {
                return null;
            }
            return new DiskSpaceReport { Drive = drive.Name, FreeBytes = drive.AvailableFreeSpace, TotalBytes = drive.TotalSize };
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return null;
        }
    }
}
