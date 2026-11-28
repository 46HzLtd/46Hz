using Hz46.Mgr.Core.Services;
using Microsoft.UI;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;
using Windows.UI;
using Windows.UI.ViewManagement;

namespace Hz46.Mgr;

/// <summary>
/// The manager's single window: the same Tall title bar as the 46Hz app (icon, name, pane toggle), Mica where Windows
/// offers it, a sensible first size, the shell inside.
/// </summary>
public sealed partial class MainWindow : Window
{
    private const int DefaultWidth = 1100;
    private const int DefaultHeight = 760;
    private const int MinimumWidth = 480;
    private const int MinimumHeight = 480;

    public MainWindow(IMgrText text)
    {
        ArgumentNullException.ThrowIfNull(text);
        InitializeComponent();
        Title = text.Get(TextKeys.AppTitle);
        AppTitleBar.Title = Title;
        // The taskbar and Alt+Tab icon: an unpackaged window shows none of its own otherwise.
        var icon = Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico");
        if (File.Exists(icon))
        {
            AppWindow.SetIcon(icon);
        }
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Tall;
        ApplyBackdrop();
        PlaceWindow();
        RootGrid.ActualThemeChanged += (_, _) => UpdateCaptionButtons();
        UpdateCaptionButtons();
    }

    private void TitleBar_PaneToggleRequested(TitleBar sender, object args) => Shell.TogglePane();

    /// <summary>
    /// The caption buttons follow the app's theme (the system draws them black otherwise, even on a dark window), in the
    /// stock Fluent text colours: primary when active, tertiary when the window is inactive.
    /// </summary>
    private void UpdateCaptionButtons()
    {
        var dark = RootGrid.ActualTheme == ElementTheme.Dark;
        var ink = dark ? Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF) : Color.FromArgb(0xE4, 0x00, 0x00, 0x00);
        var muted = dark ? Color.FromArgb(0x8B, 0xFF, 0xFF, 0xFF) : Color.FromArgb(0x72, 0x00, 0x00, 0x00);
        var titleBar = AppWindow.TitleBar;
        titleBar.ButtonForegroundColor = ink;
        titleBar.ButtonHoverForegroundColor = ink;
        titleBar.ButtonPressedForegroundColor = ink;
        titleBar.ButtonInactiveForegroundColor = muted;
        titleBar.ButtonBackgroundColor = Colors.Transparent;
        titleBar.ButtonInactiveBackgroundColor = Colors.Transparent;
        titleBar.ButtonHoverBackgroundColor = Color.FromArgb(0x18, ink.R, ink.G, ink.B);
        titleBar.ButtonPressedBackgroundColor = Color.FromArgb(0x28, ink.R, ink.G, ink.B);
    }

    /// <summary>Mica on Windows 11 and Windows Server 2025 with the desktop; a solid page colour otherwise.</summary>
    private void ApplyBackdrop()
    {
        if (!new AccessibilitySettings().HighContrast && MicaController.IsSupported())
        {
            SystemBackdrop = new MicaBackdrop();
            RootGrid.Background = new SolidColorBrush(Colors.Transparent);
        }
    }

    private void PlaceWindow()
    {
        var scale = RootGrid.XamlRoot?.RasterizationScale ?? GetDpiScale();
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = (int)Math.Ceiling(MinimumWidth * scale);
            presenter.PreferredMinimumHeight = (int)Math.Ceiling(MinimumHeight * scale);
        }
        var work = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        var width = Math.Min((int)(DefaultWidth * scale), (int)(work.Width * 0.92));
        var height = Math.Min((int)(DefaultHeight * scale), (int)(work.Height * 0.92));
        AppWindow.MoveAndResize(new RectInt32(work.X + (work.Width - width) / 2, work.Y + (work.Height - height) / 2, width, height));
    }

    private double GetDpiScale() => GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(nint hwnd);
}
