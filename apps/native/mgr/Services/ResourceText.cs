using System.Runtime.InteropServices;
using Hz46.Mgr.Core.Services;
using Microsoft.Windows.ApplicationModel.Resources;

namespace Hz46.Mgr.Services;

/// <summary>
/// <see cref="IMgrText"/> over the app's resource index (<c>Strings/en-US/Resources.resw</c>, compiled into
/// <c>Hz46.Mgr.pri</c> next to the program). A missing key, or a missing resource index, shows the key itself, so a gap
/// is visible instead of a blank and the manager still starts.
/// </summary>
public sealed class ResourceText : IMgrText
{
    private readonly ResourceLoader? _loader = TryCreate();

    public string Get(string key)
    {
        ArgumentException.ThrowIfNullOrEmpty(key);
        if (_loader is null)
        {
            return key;
        }
        try
        {
            var value = _loader.GetString(key);
            return string.IsNullOrEmpty(value) ? key : value;
        }
        catch (Exception ex) when (ex is COMException or ArgumentException)
        {
            return key;
        }
    }

    private static ResourceLoader? TryCreate()
    {
        try
        {
            return new ResourceLoader();
        }
        catch (Exception ex) when (ex is COMException or FileNotFoundException)
        {
            return null;
        }
    }
}
