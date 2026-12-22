using System.Runtime.InteropServices;

namespace Hz46.WinUI.Services;

/// <summary>
/// Detects whether the current process runs with MSIX package identity without throwing on unpackaged runs.
/// </summary>
internal static class PackageIdentity
{
    private const int AppModelErrorNoPackage = 15700;

    public static bool IsPackaged { get; } = Detect();

    private static bool Detect()
    {
        uint length = 0;
        return GetCurrentPackageFullName(ref length, nint.Zero) != AppModelErrorNoPackage;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = false)]
    private static extern int GetCurrentPackageFullName(ref uint packageFullNameLength, nint packageFullName);
}
