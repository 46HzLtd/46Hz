using System.Diagnostics;
using Hz46.Mgr.Core.Services;
using Microsoft.UI.Dispatching;

namespace Hz46.Mgr.Services;

/// <summary>
/// Opens folders and local addresses through Explorer. The manager runs elevated; a browser started from it directly
/// would run elevated too. Explorer started from an elevated process hands the request to the operator's running
/// (not elevated) shell, which opens the folder or the default browser with the operator's normal rights.
/// </summary>
public sealed class ExplorerShellLauncher : IShellLauncher
{
    public void OpenFolder(string path)
    {
        if (string.IsNullOrWhiteSpace(path) || !Directory.Exists(path))
        {
            return;
        }
        Launch(path);
    }

    public void OpenLocalUrl(string url)
    {
        // Only this machine's addresses: the manager never opens anything elsewhere.
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme is not ("http" or "https") || !IsLocal(uri))
        {
            return;
        }
        Launch(uri.AbsoluteUri);
    }

    public void OpenConsoleUrl(string url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri)
            || !(uri.Scheme == "https" || (uri.Scheme == "http" && IsLocal(uri))))
        {
            return;
        }
        Launch(uri.AbsoluteUri);
    }

    private static bool IsLocal(Uri uri) =>
        uri.IsLoopback || string.Equals(uri.Host, Environment.MachineName, StringComparison.OrdinalIgnoreCase)
        || (System.Net.IPAddress.TryParse(uri.Host.Trim('[', ']'), out var ip) && IsThisMachine(ip));

    private static bool IsThisMachine(System.Net.IPAddress address)
    {
        try
        {
            return System.Net.NetworkInformation.NetworkInterface.GetAllNetworkInterfaces()
                .SelectMany(n => n.GetIPProperties().UnicastAddresses)
                .Any(a => a.Address.Equals(address));
        }
        catch (System.Net.NetworkInformation.NetworkInformationException)
        {
            return false;
        }
    }

    private static void Launch(string target)
    {
        try
        {
            var explorer = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
            var start = new ProcessStartInfo(explorer) { UseShellExecute = false };
            start.ArgumentList.Add(target);
            using var _ = Process.Start(start);
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            // Nothing to open with: the path is on screen and can be copied.
        }
    }
}

/// <summary><see cref="IUiDispatcher"/> over the window's dispatcher queue.</summary>
public sealed class DispatcherQueueUi : IUiDispatcher
{
    private readonly DispatcherQueue _queue;

    public DispatcherQueueUi(DispatcherQueue queue)
    {
        _queue = queue ?? throw new ArgumentNullException(nameof(queue));
    }

    public void Post(Action action)
    {
        ArgumentNullException.ThrowIfNull(action);
        if (_queue.HasThreadAccess)
        {
            action();
        }
        else
        {
            _queue.TryEnqueue(() => action());
        }
    }
}
