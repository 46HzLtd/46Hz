using Hz46.Mgr.Core.Models;

namespace Hz46.Mgr.Core.Services;

/// <summary>
/// Resolves the staff web console URL (<c>&lt;origin&gt;/admin</c>) for the manager's "Open web console" buttons.
/// </summary>
/// <remarks>
/// Uses the local health origin when the server answers, rewriting loopback IP hosts (<c>127.0.0.1</c> / <c>::1</c>)
/// to <c>localhost</c> so browsers treat the origin as trustworthy for secure session cookies on this PC.
/// </remarks>
public static class ConsoleUrls
{
    public static string? Resolve(HealthReport health)
    {
        ArgumentNullException.ThrowIfNull(health);
        if (!health.Answered || health.Origin is not { } origin)
        {
            return null;
        }
        return RewriteLoopback(origin) + "/admin";
    }

    private static string RewriteLoopback(string origin)
    {
        var trimmed = origin.TrimEnd('/');
        if (!Uri.TryCreate(trimmed, UriKind.Absolute, out var uri))
        {
            return trimmed;
        }
        if (uri.Host is "127.0.0.1" or "::1" or "[::1]")
        {
            var builder = new UriBuilder(uri.Scheme, "localhost", uri.IsDefaultPort ? -1 : uri.Port);
            return builder.Uri.GetLeftPart(UriPartial.Authority);
        }
        return uri.GetLeftPart(UriPartial.Authority);
    }
}
