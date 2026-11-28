using System.ComponentModel;
using Hz46.Unseal.Core.ViewModels;
using Microsoft.UI;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;
using Windows.UI;
using Windows.UI.ViewManagement;

namespace Hz46.Unseal;

/// <summary>
/// The app's single window: the Tall title bar (icon, name), Mica where Windows offers it, a size that fits the wizard,
/// and a close that waits while hz-unseal runs.
/// </summary>
public sealed partial class MainWindow : Window
{
    private const int DefaultWidth = 960;
    private const int DefaultHeight = 800;
    private const int MinimumWidth = 560;
    private const int MinimumHeight = 560;

    private bool _closeConfirmed;

    public MainWindow(WizardViewModel wizard)
    {
        Vm = wizard ?? throw new ArgumentNullException(nameof(wizard));
        InitializeComponent();
        UpdateTitle();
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
        RootGrid.ActualThemeChanged += (_, _) =>
        {
            UpdateCaptionButtons();
            // The step bar's colours come from x:Bind functions: read them again in the new theme.
            Bindings.Update();
        };
        UpdateCaptionButtons();
        Vm.Text.LocaleChanged += (_, _) => UpdateTitle();
        Vm.PropertyChanged += OnWizardChanged;
        Vm.Key.PropertyChanged += (_, e) => AnnounceBusyText(e, Vm.Key.BusyText);
        Vm.Bundle.PropertyChanged += (_, e) => AnnounceBusyText(e, Vm.Bundle.BusyText);
        Vm.Practice.PropertyChanged += (_, e) => AnnounceBusyText(e, Vm.Practice.BusyText);
        Vm.Create.PropertyChanged += (_, e) => AnnounceBusyText(e, Vm.Create.BusyText);
        Vm.Check.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(CheckStepViewModel.IsBusy) && Vm.Check.IsBusy)
            {
                Announce(Vm.Text.CheckRunning);
            }
        };
        AppWindow.Closing += OnClosing;
    }

    public WizardViewModel Vm { get; }

    private void UpdateTitle()
    {
        Title = Vm.Text.AppTitle;
        AppTitleBar.Title = Title;
    }

    /// <summary>
    /// A screen reader hears what the app is doing. A notification has to come from an element with an automation peer:
    /// panels have none, so it is raised from the focused element, else from the title bar (as in the 46Hz app).
    /// </summary>
    private void Announce(string text)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            return;
        }
        DispatcherQueue.TryEnqueue(() =>
        {
            var focused = RootGrid.XamlRoot is { } root ? FocusManager.GetFocusedElement(root) as UIElement : null;
            if ((PeerOf(focused) ?? PeerOf(AppTitleBar)) is { } peer)
            {
                peer.RaiseNotificationEvent(AutomationNotificationKind.Other, AutomationNotificationProcessing.MostRecent, text, "unseal-announce");
            }
        });
    }

    private static AutomationPeer? PeerOf(UIElement? element) =>
        element is null ? null : FrameworkElementAutomationPeer.FromElement(element) ?? FrameworkElementAutomationPeer.CreatePeerForElement(element);

    private void AnnounceBusyText(PropertyChangedEventArgs e, string text)
    {
        if (e.PropertyName == "BusyText" && text.Length > 0)
        {
            Announce(text);
        }
    }

    /// <summary>
    /// A new step: the keyboard focus moves to its first control (the one that had it collapsed or went disabled), and a
    /// screen reader hears the step's name.
    /// </summary>
    private void OnWizardChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(WizardViewModel.Step))
        {
            return;
        }
        UIElement view = Vm.Step switch
        {
            WizardStep.Home => HomeScreen,
            WizardStep.Key => KeyScreen,
            WizardStep.Bundle => BundleScreen,
            WizardStep.Check => CheckScreen,
            WizardStep.Practice => PracticeScreen,
            WizardStep.Checklist or WizardStep.Create or WizardStep.Card or WizardStep.Backup => CreateScreen,
            _ => DoneScreen,
        };
        DispatcherQueue.TryEnqueue(() =>
        {
            if (FocusManager.FindFirstFocusableElement(view) is Control first)
            {
                first.Focus(FocusState.Programmatic);
            }
        });
        Announce(Vm.IsHome ? Vm.Text.HomeTitle : Vm.StepTitle);
    }

    /// <summary>Closing waits while hz-unseal runs (a key being written or a bundle being opened is never cut off).</summary>
    private async void OnClosing(AppWindow sender, AppWindowClosingEventArgs args)
    {
        if (_closeConfirmed)
        {
            return;
        }
        args.Cancel = true;
        // ConfirmCloseAsync says why the window stays open while hz-unseal runs.
        if (!await Vm.ConfirmCloseAsync())
        {
            return;
        }
        _closeConfirmed = true;
        Close();
    }

    /// <summary>The caption buttons follow the app's theme (the system draws them black otherwise, even on a dark window).</summary>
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

    /// <summary>Mica on Windows 11; a solid page colour otherwise and in high contrast.</summary>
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
        var scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;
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

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(nint hwnd);
}
