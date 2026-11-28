using Hz46.Core.ViewModels;
using Hz46.Maui.Services;

namespace Hz46.Maui.Views;

/// <summary>Splash while the saved server is health-checked (or the directory fetched).</summary>
public partial class StartupPage : HzPage
{
    /// <summary>Shell rejects a root navigation while it is still building its first section (seen on the former
    /// Windows head), so the startup flow begins once the page is loaded and the shell had a moment to settle.</summary>
    private static readonly TimeSpan SettleDelay = TimeSpan.FromMilliseconds(250);

    private readonly AppShellViewModel _shell;
    private bool _started;

    public StartupPage(AppShellViewModel shell)
        : base(shell, exitShortcut: false)
    {
        _shell = shell;
        InitializeComponent();
        Loaded += OnLoaded;
    }

    private void OnLoaded(object? sender, EventArgs e)
    {
        if (_started)
        {
            return;
        }
        _started = true;
        Dispatcher.DispatchDelayed(SettleDelay, async () =>
        {
            try
            {
                await _shell.StartAsync();
            }
            catch (Exception ex) when (ex is InvalidOperationException or ArgumentException)
            {
                AppTrace.Write("startup-failed " + AppTrace.Describe(ex));
            }
        });
    }
}
