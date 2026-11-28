using System.Runtime.InteropServices;
using Hz46.Core.Api;
using Windows.Security.ExchangeActiveSyncProvisioning;

namespace Hz46.WinUI.Services;

/// <summary>
/// What the Windows app tells hz-server about itself: <c>X-Hz-Client: winui</c>, its version, and for origin records
/// the PC's manufacturer and product name (<see cref="EasClientDeviceInformation.SystemManufacturer"/> and
/// <see cref="EasClientDeviceInformation.SystemProductName"/>) and the Windows release. Never
/// <see cref="EasClientDeviceInformation.FriendlyName"/> (the PC's name) or <see cref="EasClientDeviceInformation.Id"/>
/// (a device identifier).
/// </summary>
internal static class WindowsClientIdentity
{
    public static ClientIdentity Create()
    {
        var appVersion = typeof(App).Assembly.GetName().Version?.ToString(3);
        try
        {
            var device = new EasClientDeviceInformation();
            return ClientIdentity.ForWinui(appVersion, device.SystemManufacturer, device.SystemProductName, Environment.OSVersion.Version);
        }
        catch (COMException)
        {
            return ClientIdentity.ForWinui(appVersion, null, null, Environment.OSVersion.Version);
        }
    }
}
