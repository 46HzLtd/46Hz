using System.Net.NetworkInformation;

namespace Hz46.Unseal.Core.Services;

/// <summary>Which file a picker is for (its title and file types).</summary>
public enum PickedFile
{
    SecretKey,
    SignerKey,
    Bundle,
}

/// <summary>Which folder a picker is for (its title and where it starts).</summary>
public enum PickedFolder
{
    /// <summary>Where a bundle's verified records and documents go.</summary>
    Results,

    /// <summary>The empty folder on the first USB drive a new key is made into.</summary>
    KeyDrive,

    /// <summary>The empty folder on the second USB drive the key is backed up to.</summary>
    BackupDrive,
}

/// <summary>The system's file and folder pickers (the app never browses the disk itself).</summary>
public interface IUnsealPickers
{
    /// <summary>The chosen file's full path, or <c>null</c> when the picker was cancelled.</summary>
    Task<string?> PickFileAsync(PickedFile kind);

    /// <summary>The chosen folder's full path, or <c>null</c> when the picker was cancelled.</summary>
    Task<string?> PickFolderAsync(PickedFolder kind);
}

/// <summary>Confirmation dialogs. The default button is always the cancel button: Enter never confirms by accident.</summary>
public interface IUnsealDialogs
{
    Task<bool> ConfirmAsync(string title, string message, string accept, string cancel);

    /// <summary>Tells something with one button that closes the dialog.</summary>
    Task AlertAsync(string title, string message, string close);
}

/// <summary>Opens a folder in Explorer.</summary>
public interface IShellLauncher
{
    void OpenFolder(string path);
}

/// <summary>Whether this PC can reach a network (a key PC should not).</summary>
public interface INetworkProbe
{
    bool IsConnected();
}

/// <summary>
/// Connected means an interface is up with a gateway: a cable or Wi-Fi with a route out. Loopback, tunnels and virtual
/// switches without a gateway (Hyper-V, WSL) do not count, so a PC with its network off reads as offline.
/// </summary>
public sealed class SystemNetworkProbe : INetworkProbe
{
    public bool IsConnected()
    {
        try
        {
            return NetworkInterface.GetAllNetworkInterfaces().Any(adapter =>
                adapter.OperationalStatus == OperationalStatus.Up
                && adapter.NetworkInterfaceType is not (NetworkInterfaceType.Loopback or NetworkInterfaceType.Tunnel)
                && adapter.GetIPProperties().GatewayAddresses.Any(gateway =>
                    !gateway.Address.Equals(System.Net.IPAddress.Any) && !gateway.Address.Equals(System.Net.IPAddress.IPv6Any)));
        }
        catch (NetworkInformationException)
        {
            return false;
        }
    }
}
