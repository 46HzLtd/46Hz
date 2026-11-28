using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Hz46.WinUI.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace Hz46.WinUI;

/// <summary>
/// The entry point (the XAML compiler's own Main is off: DISABLE_XAML_GENERATED_MAIN in the project). One instance of
/// the app runs per data folder: a second launch hands its activation to the running instance, which brings its window
/// to the front, and exits. Two instances would share secure.json, preferences.json and the keepsake vault; the stores
/// lock their files across processes anyway, but one window per profile is what a user expects.
/// <para>
/// The redirection follows the Windows App SDK's documented pattern for a single-instanced C# WinUI app: the key is
/// claimed with <see cref="AppInstance.FindOrRegisterForKey"/> before any XAML starts, and the hand-over
/// (<see cref="AppInstance.RedirectActivationToAsync"/>) runs on a thread-pool thread while this STA thread waits in
/// <c>CoWaitForMultipleObjects</c>, which keeps COM calls flowing, so the hand-over cannot deadlock.
/// </para>
/// </summary>
public static class Program
{
    /// <summary>How long a second launch waits for the running instance to take its activation.</summary>
    private const uint RedirectTimeoutMs = 30_000;

    [STAThread]
    private static void Main()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        if (HandedToRunningInstance())
        {
            return;
        }
        Application.Start(static callbackParams =>
        {
            var context = new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread());
            SynchronizationContext.SetSynchronizationContext(context);
            _ = new App();
        });
    }

    /// <summary>
    /// <c>true</c> when another instance owns this data folder and has taken this launch's activation (this process then
    /// exits); <c>false</c> when this process is the instance and should start.
    /// </summary>
    private static bool HandedToRunningInstance()
    {
        AppActivationArguments activation;
        try
        {
            activation = AppInstance.GetCurrent().GetActivatedEventArgs();
        }
        catch (COMException ex)
        {
            // App lifecycle unavailable: start as before. The stores still lock their files across processes.
            AppTrace.Write("single-instance-unavailable " + ex.GetType().Name);
            return false;
        }

        var key = InstanceKey();
        // Twice: if the running instance closes during the hand-over, this launch takes its place.
        for (var attempt = 0; attempt < 2; attempt++)
        {
            AppInstance owner;
            try
            {
                owner = AppInstance.FindOrRegisterForKey(key);
            }
            catch (COMException ex)
            {
                AppTrace.Write("single-instance-unavailable " + ex.GetType().Name);
                return false;
            }
            if (owner.IsCurrent)
            {
                owner.Activated += OnRedirectedActivation;
                return false;
            }
            // Windows lets the process the user just started (this one) take the foreground; this passes that on, so the
            // running instance may bring its window to the front when the activation arrives.
            _ = AllowSetForegroundWindow(owner.ProcessId);
            switch (Redirect(owner, activation))
            {
                case Handover.Done:
                    AppTrace.Write("single-instance-redirected");
                    BringOwnerToFront(owner.ProcessId);
                    return true;
                case Handover.NoAnswer:
                    // The other instance holds the key but does not answer: never open a second window over the same
                    // profile.
                    AppTrace.Write("single-instance-no-answer");
                    return true;
            }
        }
        AppTrace.Write("single-instance-redirect-failed");
        return true;
    }

    private enum Handover
    {
        Done,
        OwnerGone,
        NoAnswer,
    }

    /// <summary>Hands the activation to <paramref name="owner"/> from a thread-pool thread while this STA thread waits
    /// with COM pumping (the documented pattern).</summary>
    private static Handover Redirect(AppInstance owner, AppActivationArguments activation)
    {
        // Not disposed: after a timeout the hand-over task may still set it, and this process exits soon anyway.
        var done = new EventWaitHandle(initialState: false, EventResetMode.ManualReset);
        var outcome = Handover.OwnerGone;
        _ = Task.Run(() =>
        {
            try
            {
                owner.RedirectActivationToAsync(activation).AsTask().Wait();
                outcome = Handover.Done;
            }
            catch (Exception ex)
            {
                // The running instance went away: the caller tries to take its place.
                AppTrace.Write("single-instance-redirect-error " + (ex is AggregateException { InnerException: { } inner } ? inner : ex).GetType().Name);
            }
            finally
            {
                done.Set();
            }
        });
        var handles = new[] { done.SafeWaitHandle.DangerousGetHandle() };
        var result = CoWaitForMultipleObjects(CwmoDefault, RedirectTimeoutMs, (uint)handles.Length, handles, out _);
        // Set happens after the outcome is written; the wait observed it, so the outcome is current.
        return result == 0 ? outcome : Handover.NoAnswer;
    }

    /// <summary>The documented sample's last step, from the launch the user just started (which may set the foreground
    /// window): the running instance's main window to the front. The running instance restores it if minimized.</summary>
    private static void BringOwnerToFront(uint processId)
    {
        try
        {
            using var process = System.Diagnostics.Process.GetProcessById((int)processId);
            if (process.MainWindowHandle != 0)
            {
                _ = SetForegroundWindow(process.MainWindowHandle);
            }
        }
        catch (Exception ex) when (ex is ArgumentException or InvalidOperationException)
        {
            // It closed meanwhile.
        }
    }

    /// <summary>Raised on a thread-pool thread in the running instance when a second launch redirected to it.</summary>
    private static void OnRedirectedActivation(object? sender, AppActivationArguments args)
    {
        AppTrace.Write("single-instance-activated");
        if (App.MainWindow is { } window)
        {
            window.DispatcherQueue.TryEnqueue(() => BringToFront(window));
        }
    }

    /// <summary>Restores the window if it is minimized and makes it the foreground window.</summary>
    private static void BringToFront(Window window)
    {
        if (window.AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } presenter)
        {
            presenter.Restore(activateWindow: true);
        }
        window.Activate();
        _ = SetForegroundWindow(WinRT.Interop.WindowNative.GetWindowHandle(window));
    }

    /// <summary>The instancing key: the app and a hash of its data folder, so a Debug run with a throwaway profile
    /// (<c>HZ46_DATA_DIR</c>) does not hand over to the user's own instance.</summary>
    private static string InstanceKey()
    {
        var folder = Encoding.UTF8.GetBytes(AppPaths.DataDirectory.TrimEnd('\\', '/').ToUpperInvariant());
        return "46Hz-" + Convert.ToHexString(SHA256.HashData(folder), 0, 16);
    }

    private const uint CwmoDefault = 0;

    [DllImport("ole32.dll")]
    private static extern int CoWaitForMultipleObjects(uint dwFlags, uint dwTimeout, uint cHandles, nint[] pHandles, out uint lpdwindex);

    [DllImport("user32.dll")]
    private static extern bool AllowSetForegroundWindow(uint dwProcessId);

    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(nint hWnd);
}
