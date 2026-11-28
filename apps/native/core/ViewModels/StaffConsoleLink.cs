using Hz46.Core.Session;

namespace Hz46.Core.ViewModels;

/// <summary>
/// The staff console of the active server: the web app's page <c>{origin}/admin</c>, opened in the system browser.
/// Staff sign in there with a passkey (WebAuthn, which the browser runs with the platform's own authenticator), so the
/// apps hold no staff sign-in, no staff token and no staff screen of their own. Every release build of hz-server serves
/// the console (the embedded web export), and so does the standalone web server in front of one. Nothing is sent to the
/// server by building the link; the browser fetches the page itself.
/// </summary>
public sealed class StaffConsoleLink
{
    /// <summary>The console's path on a server origin (the web app's <c>app/admin</c> route).</summary>
    public const string PagePath = "/admin";

    private readonly ActiveServerContext _active;
    private readonly IExternalBrowser _browser;

    public StaffConsoleLink(ActiveServerContext active, IExternalBrowser browser)
    {
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _browser = browser ?? throw new ArgumentNullException(nameof(browser));
    }

    /// <summary>The staff console of <paramref name="origin"/>; <c>null</c> without a server.</summary>
    public static Uri? For(ServerOrigin? origin) => origin?.Combine(PagePath);

    /// <summary>The active server's staff console; <c>null</c> while no server is selected.</summary>
    public Uri? PageUri => For(_active.Origin);

    /// <summary>A server is selected, so there is a console to open.</summary>
    public bool IsAvailable => _active.Origin is not null;

    /// <summary>
    /// Opens the active server's staff console in the system browser: <c>false</c> when no server is selected or no
    /// browser took the page (the screen then says so).
    /// </summary>
    public Task<bool> OpenAsync() => PageUri is { } page ? _browser.OpenAsync(page) : Task.FromResult(false);
}
