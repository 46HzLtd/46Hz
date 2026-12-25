using System.Globalization;
using System.Runtime.InteropServices;
using Hz46.Core.Session;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Controls;
using Hz46.WinUI.Localization;
using Hz46.WinUI.Services;
using Hz46.WinUI.Views;
using Microsoft.UI;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;
using Windows.UI;
using Windows.UI.ViewManagement;

namespace Hz46.WinUI;

/// <summary>
/// The single window: Mica (a solid page colour on Windows 10, in high contrast or when Mica is unavailable), the Tall
/// title bar with back, pane toggle and EXIT, and the root frame the navigator drives. Size and position are restored
/// from the last session.
/// </summary>
public sealed partial class MainWindow : Window
{
    private const string BoundsPreferenceKey = "hz46.window";
    private const double DefaultWidth = 1200;
    private const double DefaultHeight = 800;
    private const double MinimumWidth = 360;
    private const double MinimumHeight = 560;

    private readonly WinUiNavigator _navigator;
    private readonly IPreferences _preferences;

    public MainWindow(Strings strings, WinUiNavigator navigator, IPreferences preferences)
    {
        Strings = strings;
        _navigator = navigator;
        _preferences = preferences;
        InitializeComponent();

        Title = App.ProductName;
        AppTitleBar.Title = App.ProductName;
        // The taskbar and Alt+Tab icon: an unpackaged window shows none of its own otherwise.
        var icon = Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico");
        if (File.Exists(icon))
        {
            AppWindow.SetIcon(icon);
        }
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Tall;
        TitleExitGlyph.Content = ExitGlyph.Create(16);

        ApplyBackdrop();
        PlaceWindow();
        RootGrid.ActualThemeChanged += (_, _) => UpdateCaptionButtons();
        UpdateCaptionButtons();
        _navigator.Navigated += (_, _) => UpdateChrome();
        FocusKeeper.Attach();
        _titleBarIcon = AppTitleBar.IconSource;
        AppTitleBar.SizeChanged += (_, e) =>
        {
            UpdateTitleBarDensity(e.NewSize.Width);
            QueueTitleBarInsetFix();
        };
        AppWindow.Changed += (_, e) =>
        {
            if (e.DidSizeChange || e.DidPresenterChange)
            {
                QueueTitleBarInsetFix();
            }
        };
        Closed += (_, _) => SaveBounds();
    }

    public Strings Strings { get; }

    /// <summary>The root frame: pre-session screens, then the shell page.</summary>
    public Frame RootFrame => RootHost;

    /// <summary>Where EXIT shows over a pre-session screen.</summary>
    public Frame RootExitFrame => RootExitHost;

    /// <summary>An element that always has an automation peer, for announcements made while nothing has focus.</summary>
    public UIElement AnnouncementSource => AppTitleBar;

    private void UpdateChrome()
    {
        var shell = _navigator.Shell;
        AppTitleBar.IsBackButtonVisible = _navigator.CanGoBack;
        AppTitleBar.IsPaneToggleButtonVisible = shell is not null;
        // One EXIT on screen: the pane's item in the shell; the title bar's button where no pane shows that item (before
        // a session, or a narrow window whose pane is folded away). None on the EXIT screen itself.
        var onExit = _navigator.CurrentPageType == typeof(ExitSupportPage);
        TitleExitButton.Visibility = onExit || shell?.ShowsExitItem == true ? Visibility.Collapsed : Visibility.Visible;
    }

    /// <summary>
    /// Below this title-bar width the back and pane buttons, the app's icon and name and the EXIT button no longer fit
    /// next to the caption buttons, and EXIT slid under the minimize button (seen at about 380 DIP).
    /// </summary>
    private const double CompactTitleBarWidth = 480;

    private IconSource? _titleBarIcon;

    /// <summary>
    /// In a narrow window the title bar drops the app's icon and name, so the back and pane buttons and EXIT keep their
    /// place. The window title keeps the name for Alt+Tab, the taskbar and screen readers.
    /// </summary>
    private void UpdateTitleBarDensity(double width)
    {
        var compact = width < CompactTitleBarWidth;
        var title = compact ? string.Empty : App.ProductName;
        if (AppTitleBar.Title != title)
        {
            AppTitleBar.Title = title;
            AppTitleBar.IconSource = compact ? null : _titleBarIcon;
        }
    }

    private void TitleBar_BackRequested(TitleBar sender, object args) => _ = _navigator.LeaveScreenAsync();

    private void TitleBar_PaneToggleRequested(TitleBar sender, object args) => _navigator.Shell?.TogglePane();

    private void Exit_Click(object sender, RoutedEventArgs e) => _ = _navigator.GoToAsync(AppRoutes.Exit);

    private void ExitAccelerator_Invoked(Microsoft.UI.Xaml.Input.KeyboardAccelerator sender, Microsoft.UI.Xaml.Input.KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        if (_navigator.CurrentPageType != typeof(ExitSupportPage))
        {
            _ = _navigator.GoToAsync(AppRoutes.Exit);
        }
    }

    /// <summary>
    /// The TitleBar control (Windows App SDK 2.6.5) sizes the column it keeps free for the caption buttons from
    /// <c>AppWindow.TitleBar.RightInset</c>, which is in physical pixels, without dividing by the display scale. At
    /// 200 % that pushes the EXIT button about one caption-button width too far left. This sets the column to the inset
    /// in effective pixels after the control's own layout pass, and again whenever the control resets the column (it
    /// does on a resize, after the window's own size events).
    /// </summary>
    private void QueueTitleBarInsetFix() =>
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, FixTitleBarInset);

    private ColumnDefinition? _insetColumn;

    private void FixTitleBarInset()
    {
        if (AppTitleBar.XamlRoot is not { } xamlRoot || VisualTreeHelper.GetChildrenCount(AppTitleBar) == 0
            || VisualTreeHelper.GetChild(AppTitleBar, 0) is not Grid root
            || (root.FindName("RightPaddingColumn") as ColumnDefinition ?? root.ColumnDefinitions.LastOrDefault()) is not { } column)
        {
            return;
        }
        if (_insetColumn != column)
        {
            _insetColumn = column;
            column.RegisterPropertyChangedCallback(ColumnDefinition.WidthProperty, (_, _) => QueueTitleBarInsetFix());
        }
        var scale = xamlRoot.RasterizationScale;
        var inset = AppWindow.TitleBar.RightInset / scale;
        // RightInset can be negative for a moment while the window or the display changes (seen when a Remote Desktop
        // session reconnected): a negative column width throws and would end the app. The next change fixes it.
        if (!(scale > 0) || !(inset >= 0) || double.IsInfinity(inset))
        {
            return;
        }
        if (Math.Abs(column.Width.Value - inset) > 0.5)
        {
            AppTrace.Write(FormattableString.Invariant($"titlebar-inset {column.Width.Value:0} -> {inset:0}"));
            column.Width = new GridLength(inset);
        }
    }

    /// <summary>Mica on Windows 11; on Windows 10, in high contrast or without Mica, the solid page colour.</summary>
    private void ApplyBackdrop()
    {
        if (!new AccessibilitySettings().HighContrast && MicaController.IsSupported())
        {
            SystemBackdrop = new MicaBackdrop();
            RootGrid.Background = new SolidColorBrush(Colors.Transparent);
        }
    }

    /// <summary>Caption buttons follow the app theme (it can differ from the Windows theme), in the ink colours.</summary>
    private void UpdateCaptionButtons()
    {
        var theme = RootGrid.ActualTheme == ElementTheme.Dark ? "Dark" : "Light";
        if (TryGetThemeColor(theme, "HzInkColor", out var inkColor) && TryGetThemeColor(theme, "HzInkMutedColor", out var mutedColor))
        {
            var titleBar = AppWindow.TitleBar;
            titleBar.ButtonForegroundColor = inkColor;
            titleBar.ButtonHoverForegroundColor = inkColor;
            titleBar.ButtonPressedForegroundColor = inkColor;
            titleBar.ButtonInactiveForegroundColor = mutedColor;
            titleBar.ButtonBackgroundColor = Colors.Transparent;
            titleBar.ButtonInactiveBackgroundColor = Colors.Transparent;
            titleBar.ButtonHoverBackgroundColor = Color.FromArgb(0x18, inkColor.R, inkColor.G, inkColor.B);
            titleBar.ButtonPressedBackgroundColor = Color.FromArgb(0x28, inkColor.R, inkColor.G, inkColor.B);
        }
    }

    /// <summary>A token colour of one theme. The tokens live in a merged dictionary (Themes/Tokens.g.xaml), whose theme
    /// dictionaries the application's own ThemeDictionaries do not include.</summary>
    private static bool TryGetThemeColor(string theme, string key, out Color color)
    {
        foreach (var dictionary in Flatten(Application.Current.Resources))
        {
            if (dictionary.ThemeDictionaries.TryGetValue(theme, out var themed) && themed is ResourceDictionary colors
                && colors.TryGetValue(key, out var value) && value is Color found)
            {
                color = found;
                return true;
            }
        }
        color = default;
        return false;
    }

    private static IEnumerable<ResourceDictionary> Flatten(ResourceDictionary root)
    {
        yield return root;
        foreach (var merged in root.MergedDictionaries)
        {
            foreach (var nested in Flatten(merged))
            {
                yield return nested;
            }
        }
    }

    /// <summary>
    /// The saved bounds fitted to the display that shows most of them (no larger than its work area, title bar inside
    /// it), else the default size centred on the work area (<see cref="WindowPlacement"/>). Physical pixels throughout.
    /// </summary>
    private void PlaceWindow()
    {
        var scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;
        var minimumWidth = (int)Math.Ceiling(MinimumWidth * scale);
        var minimumHeight = (int)Math.Ceiling(MinimumHeight * scale);
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = minimumWidth;
            presenter.PreferredMinimumHeight = minimumHeight;
        }
        if (TryReadBounds() is { } saved
            && WindowPlacement.Restore(ToPixels(saved), WorkAreas(saved), minimumWidth, minimumHeight) is { } restored)
        {
            AppWindow.MoveAndResize(ToRect(restored));
            return;
        }
        var work = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        AppWindow.MoveAndResize(ToRect(WindowPlacement.Centered(ToPixels(work), (int)(DefaultWidth * scale), (int)(DefaultHeight * scale))));
    }

    /// <summary>The work areas of the displays, else the one nearest to <paramref name="near"/>.</summary>
    private static List<PixelRect> WorkAreas(RectInt32 near)
    {
        var areas = new List<PixelRect>();
        try
        {
            // By index: enumerating this list has thrown InvalidCastException in some Windows App SDK projections.
            var displays = DisplayArea.FindAll();
            for (var i = 0; i < displays.Count; i++)
            {
                areas.Add(ToPixels(displays[i].WorkArea));
            }
        }
        catch (Exception ex) when (ex is InvalidCastException or COMException)
        {
            AppTrace.Write("window-restore displays unavailable: " + ex.GetType().Name);
            areas.Clear();
        }
        if (areas.Count == 0 && DisplayArea.GetFromRect(near, DisplayAreaFallback.Nearest) is { } nearest)
        {
            areas.Add(ToPixels(nearest.WorkArea));
        }
        return areas;
    }

    private static PixelRect ToPixels(RectInt32 rect) => new(rect.X, rect.Y, rect.Width, rect.Height);

    private static RectInt32 ToRect(PixelRect rect) => new(rect.X, rect.Y, rect.Width, rect.Height);

    private RectInt32? TryReadBounds()
    {
        var parts = _preferences.Get(BoundsPreferenceKey)?.Split(',');
        if (parts is not { Length: 4 })
        {
            return null;
        }
        var values = new int[4];
        for (var i = 0; i < 4; i++)
        {
            if (!int.TryParse(parts[i], NumberStyles.Integer, CultureInfo.InvariantCulture, out values[i]))
            {
                return null;
            }
        }
        return values[2] > 0 && values[3] > 0 ? new RectInt32(values[0], values[1], values[2], values[3]) : null;
    }

    private void SaveBounds()
    {
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Restored })
        {
            var p = AppWindow.Position;
            var s = AppWindow.Size;
            _preferences.Set(BoundsPreferenceKey, string.Join(',', new[] { p.X, p.Y, s.Width, s.Height }.Select(v => v.ToString(CultureInfo.InvariantCulture))));
        }
    }

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(nint hwnd);
}
