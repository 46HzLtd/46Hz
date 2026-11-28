using Hz46.Mgr.Core.Models;

namespace Hz46.Mgr.Core.Services;

/// <summary>
/// Resolves the staff web console URL (<c>&lt;origin&gt;/admin</c>) for the manager's "Open web console" buttons.
/// </summary>
/// <remarks>
/// Passkeys are bound to the relying party's origin, never a raw IP address such as <c>127.0.0.1</c>. In production
/// this uses the first configured <c>HZ_WEBAUTHN_ORIGINS</c> entry; in development without explicit origins it rewrites
/// loopback IP hosts on the local health origin to <c>localhost</c> so WebAuthn ceremonies work in the browser.
/// </remarks>
public static class ConsoleUrls
{
    public static string? Resolve(ShowReport? shown, HealthReport health, string? environment)
    {
        ArgumentNullException.ThrowIfNull(health);
        if (!health.Answered)
        {
            return null;
        }

        var origins = shown?.Variables
            .FirstOrDefault(v => string.Equals(v.Name, "HZ_WEBAUTHN_ORIGINS", StringComparison.Ordinal))
            ?.Value;
        if (FirstOrigin(origins) is { } configured)
        {
            return configured + "/admin";
        }

        if (!string.Equals(environment, "production", StringComparison.OrdinalIgnoreCase)
            && health.Origin is { } origin)
        {
            return RewriteLoopback(origin) + "/admin";
        }

        return null;
    }

    private static string? FirstOrigin(string? list)
    {
        if (string.IsNullOrWhiteSpace(list))
        {
            return null;
        }
        foreach (var entry in list.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            var trimmed = entry.TrimEnd('/');
            if (!(trimmed.StartsWith("https://", StringComparison.OrdinalIgnoreCase)
                    || trimmed.StartsWith("http://", StringComparison.OrdinalIgnoreCase)))
            {
                continue;
            }
            if (Uri.TryCreate(trimmed, UriKind.Absolute, out var uri)
                && uri.Scheme is "http" or "https"
                && !string.IsNullOrEmpty(uri.Host)
                && string.IsNullOrEmpty(uri.UserInfo)
                && uri.AbsolutePath == "/"
                && string.IsNullOrEmpty(uri.Query)
                && string.IsNullOrEmpty(uri.Fragment))
            {
                return uri.GetLeftPart(UriPartial.Authority);
            }
        }
        return null;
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
