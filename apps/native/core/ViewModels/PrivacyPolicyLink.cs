using Hz46.Core.Session;

namespace Hz46.Core.ViewModels;

/// <summary>
/// The privacy policy of the active server: the web app's page <c>{origin}/privacy</c>, opened in the system browser.
/// Every server publishes its own policy (its operator, protection officer, contact, AI processor and where it
/// processes, and the retention months it runs with, all live settings read from <c>/config/public</c>), so the link
/// follows the server the app is connected to, and the app bundles no copy that could fall out of step with it. Every
/// release build of hz-server serves the page (the embedded web export), and so does the standalone web server in front
/// of one. Nothing is sent to the server by building the link; the browser fetches the page itself.
/// </summary>
public sealed class PrivacyPolicyLink
{
    /// <summary>The page's path on a server origin (the web app's <c>app/privacy</c> route).</summary>
    public const string PagePath = "/privacy";

    private readonly ActiveServerContext _active;
    private readonly IExternalBrowser _browser;

    public PrivacyPolicyLink(ActiveServerContext active, IExternalBrowser browser)
    {
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _browser = browser ?? throw new ArgumentNullException(nameof(browser));
    }

    /// <summary>The policy page of <paramref name="origin"/>; <c>null</c> without a server.</summary>
    public static Uri? For(ServerOrigin? origin) => origin?.Combine(PagePath);

    /// <summary>The active server's policy page; <c>null</c> while no server is selected.</summary>
    public Uri? PageUri => For(_active.Origin);

    /// <summary>A server is selected, so there is a policy to open.</summary>
    public bool IsAvailable => _active.Origin is not null;

    /// <summary>
    /// Opens the active server's policy in the system browser: <c>false</c> when no server is selected or no browser
    /// took the page (the screen then says so).
    /// </summary>
    public Task<bool> OpenAsync() => PageUri is { } page ? _browser.OpenAsync(page) : Task.FromResult(false);
}
