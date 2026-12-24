using Hz46.Core.ViewModels;
using Hz46.Maui.Views;

namespace Hz46.Maui.Services;

/// <summary>
/// <see cref="INavigator"/> over Shell. Root routes replace the stack (startup, picker, onboarding, and the main
/// tabs); pushed routes (recovery, review, composer, letter, my records) are registered with
/// <see cref="Routing"/> in <see cref="AppShell"/>. EXIT support exists as a tab and as a pushed page so it is
/// reachable from every screen, including before onboarding.
/// </summary>
public sealed class MauiNavigator : INavigator
{
    /// <summary>Pushed route of the EXIT page (the tab uses <see cref="AppRoutes.Exit"/>).</summary>
    public const string ExitPushRoute = "exit-support";

    public static string RootPath(string route) => route switch
    {
        AppRoutes.Startup => "//" + AppRoutes.Startup,
        AppRoutes.ServerPicker => "//" + AppRoutes.ServerPicker,
        AppRoutes.Onboarding => "//" + AppRoutes.Onboarding,
        AppRoutes.Inbox or AppRoutes.Write or AppRoutes.Pool or AppRoutes.Exit or AppRoutes.Settings => "//main/" + route,
        _ => "//main/" + AppRoutes.Inbox + "/" + route,
    };

    public static string PushPath(string route) => route == AppRoutes.Exit ? ExitPushRoute : route;

    public Task GoToAsync(string route, IReadOnlyDictionary<string, object>? parameters = null) =>
        NavigateAsync(PushPath(route), parameters, endsFlow: false);

    public Task GoToRootAsync(string route, IReadOnlyDictionary<string, object>? parameters = null) =>
        NavigateAsync(RootPath(route), parameters, endsFlow: true);

    public Task GoBackAsync() => NavigateAsync("..", null, endsFlow: false);

    /// <summary>The consent is asked by whatever the server refused, which can be two requests at once, or a late answer after
    /// the person went to the support resources: one page is enough, and nothing covers the helplines.</summary>
    private static bool IsConsentUnwanted(Shell shell) =>
        shell.CurrentPage is ConsentPage or ExitSupportPage || shell.Navigation.NavigationStack.Any(page => page is ConsentPage);

    /// <summary>One Shell navigation at a time (overlapping GoToAsync calls are rejected by Shell).</summary>
    private static readonly SemaphoreSlim Gate = new(1, 1);

    private static Task NavigateAsync(string path, IReadOnlyDictionary<string, object>? parameters, bool endsFlow) =>
        MainThread.InvokeOnMainThreadAsync(async () =>
        {
            await Gate.WaitAsync();
            try
            {
                if (Shell.Current is not { } shell)
                {
                    return;
                }
                if (path == AppRoutes.Consent && IsConsentUnwanted(shell))
                {
                    return;
                }
                // A root route ends the flow on the current tab (the review after a letter is sent, the composer after
                // a reply). Shell only switches tabs and keeps that tab's pages, so it would reopen on the finished
                // screen: pop them first.
                if (endsFlow && shell.Navigation.NavigationStack.Count > 1)
                {
                    await shell.Navigation.PopToRootAsync(animated: false);
                }
                if (parameters is { Count: > 0 })
                {
                    await shell.GoToAsync(path, new ShellNavigationQueryParameters(parameters));
                }
                else
                {
                    await shell.GoToAsync(path);
                }
                AppTrace.Write("route " + path);
            }
            finally
            {
                Gate.Release();
            }
        });
}
