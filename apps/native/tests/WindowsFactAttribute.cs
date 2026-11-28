using Xunit;

namespace Hz46.Tests;

/// <summary>
/// A test that holds only under Windows path rules. The server manager and the key-PC app are Windows apps, and a few
/// of their tests follow a path such as <c>D:\key\secret.asc</c> through <see cref="System.IO.Path.GetFullPath(string)"/>,
/// which treats it as a relative file name on other systems. CI's Linux job skips these; the Windows jobs run them.
/// </summary>
public sealed class WindowsFactAttribute : FactAttribute
{
    public WindowsFactAttribute()
    {
        if (!OperatingSystem.IsWindows())
        {
            Skip = "needs Windows path rules (the server manager and the key-PC app are Windows apps)";
        }
    }
}
