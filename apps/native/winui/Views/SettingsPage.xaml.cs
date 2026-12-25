using System.ComponentModel;
using System.Reflection;
using Hz46.Core.Generated;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;

namespace Hz46.WinUI.Views;

/// <summary>Settings (section <c>settings</c>); the view model is Hz46.Core's <see cref="SettingsViewModel"/>. The page
/// adds what has no view model: the app version, the bundled licence texts, and keeping keyboard focus and screen-reader
/// announcements in step with the transfer-code card.</summary>
public sealed partial class SettingsPage : HzPage
{
    private bool _syncing;
    private bool _leaving;
    private bool _focusInNewCode;

    /// <summary>Whether Save securely had focus when it was pressed (noted at the click: the running command disables
    /// the button, and focus has left it by the time the code is saved).</summary>
    private bool _focusOnSaveSecurely;

    private bool _focusInSavedCode;

    public SettingsPage()
    {
        Target = Vm;
        InitializeComponent();
        Loaded += (_, _) => ShowSelection();
        Vm.PropertyChanging += OnViewModelChanging;
        Vm.PropertyChanged += OnViewModelChanged;
        Unloaded += (_, _) =>
        {
            Vm.PropertyChanging -= OnViewModelChanging;
            Vm.PropertyChanged -= OnViewModelChanged;
        };
    }

    public SettingsViewModel Vm { get; } = App.GetService<SettingsViewModel>();

    /// <summary>The build's version (the csproj <c>Version</c>), without the source revision suffix.</summary>
    public string AppVersion { get; } = ReadVersion();

    private static string ReadVersion()
    {
        var assembly = typeof(App).Assembly;
        var version = assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion is { Length: > 0 } informational
            ? informational
            : assembly.GetName().Version?.ToString(4) ?? string.Empty;
        var plus = version.IndexOf('+');
        return plus > 0 ? version[..plus] : version;
    }

    /// <summary>A new transfer code shows once and replaced the old one: opening EXIT must not take it away. Leaving the
    /// page does.</summary>
    protected override void OnCovered()
    {
    }

    protected override void OnNavigatingFrom(NavigatingCancelEventArgs e)
    {
        // Leaving clears a revealed code (OnDisappearing): that is no reason to move focus on a page going away.
        _leaving = true;
        base.OnNavigatingFrom(e);
    }

    /// <summary>Notes, before a change collapses a control, whether that control holds keyboard focus.</summary>
    private void OnViewModelChanging(object? sender, PropertyChangingEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(SettingsViewModel.NewMigrationCode):
                _focusInNewCode = HasFocusWithin(NewCodeCard);
                break;
            case nameof(SettingsViewModel.HasSavedCode):
                _focusInSavedCode = HasFocusWithin(SavedCodeCard);
                break;
        }
    }

    /// <summary>Follows the view model's selections (it fills them once the profile loads; the option lists are never
    /// rebuilt, so a language switch only relabels them), brings a freshly revealed code into view, announces the
    /// card's confirmations, and moves focus on when the focused control collapses.</summary>
    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(SettingsViewModel.SelectedLocale) or nameof(SettingsViewModel.SelectedTheme)
                or nameof(SettingsViewModel.SelectedReplyType) or "" or null:
                ShowSelection();
                break;
            case nameof(SettingsViewModel.NewMigrationCode) when Vm.IsNewCodeRevealed:
                DispatcherQueue.TryEnqueue(() => NewCodeCard.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = true }));
                // Shown once: read the card's title and the code out, as onboarding does.
                Say($"{Strings.SettingsMigrationCodeNewTitle} {Vm.NewMigrationCode}");
                break;
            case nameof(SettingsViewModel.NewMigrationCode) when _focusInNewCode && !_leaving:
                // Confirm closed the card: back to the action that opened it.
                MoveFocusSoon(RotateCodeButton, TransferCodeExpander);
                break;
            case nameof(SettingsViewModel.IsNewCodeCopied) when Vm.IsNewCodeCopied:
                AnnounceWhenShown(CopiedText);
                break;
            case nameof(SettingsViewModel.IsNewCodeSavedSecurely) when Vm.IsNewCodeSavedSecurely:
                AnnounceWhenShown(SavedSecurelyText);
                // Saved from the keyboard: the button is gone, so on to Confirm, unless the user went elsewhere while it
                // saved (focus stepped back to Copy meanwhile, which still counts as here).
                if (_focusOnSaveSecurely && FocusIsWithinOrLost(NewCodeCard))
                {
                    MoveFocusSoon(DismissCodeButton);
                }
                _focusOnSaveSecurely = false;
                break;
            case nameof(SettingsViewModel.HasSavedCode) when !Vm.HasSavedCode && _focusInSavedCode && !_leaving:
                MoveFocusSoon(RotateCodeButton, TransferCodeExpander);
                break;
        }
    }

    /// <summary>Save securely was pressed (Click runs before its command).</summary>
    private void SaveSecurely_Click(object sender, RoutedEventArgs e) => _focusOnSaveSecurely = HasFocusWithin(SaveSecurelyButton);

    private void ShowSelection()
    {
        _syncing = true;
        try
        {
            Select(LocaleChoice, Vm.SelectedLocale);
            Select(ThemeChoice, Vm.SelectedTheme);
            Select(ReplyTypeChoice, Vm.SelectedReplyType);
        }
        finally
        {
            _syncing = false;
        }
    }

    private static void Select(ComboBox box, object? item)
    {
        if (!ReferenceEquals(box.SelectedItem, item))
        {
            box.SelectedItem = item;
        }
    }

    private void LocaleChoice_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncing && LocaleChoice.SelectedItem is OptionItem<string> option && !ReferenceEquals(option, Vm.SelectedLocale))
        {
            Vm.SelectLocaleCommand.Execute(option);
        }
    }

    private void ThemeChoice_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncing && ThemeChoice.SelectedItem is OptionItem<string> option && !ReferenceEquals(option, Vm.SelectedTheme))
        {
            Vm.SelectThemeCommand.Execute(option);
        }
    }

    private void ReplyTypeChoice_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncing && ReplyTypeChoice.SelectedItem is OptionItem<ReplyType> option && !ReferenceEquals(option, Vm.SelectedReplyType))
        {
            Vm.SelectReplyTypeCommand.Execute(option);
        }
    }

    private void ViewLicense_Click(object sender, RoutedEventArgs e) => _ = ShowBundledTextAsync(Strings.LicenseAgplSectionTitle, "LICENSE");

    private void OpenNotices_Click(object sender, RoutedEventArgs e) => _ = ShowBundledTextAsync(Strings.LicenseLibsSectionTitle, "THIRD_PARTY_NOTICES.md");

    /// <summary>Shows one of the licence files the build bundles (Assets\Notices) verbatim, as the documents of record.</summary>
    private async Task ShowBundledTextAsync(string title, string fileName)
    {
        string text;
        try
        {
            text = await File.ReadAllTextAsync(Path.Combine(AppContext.BaseDirectory, "Assets", "Notices", fileName));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            AppTrace.Write("notices-missing " + AppTrace.Describe(ex));
            return;
        }
        await App.GetService<DialogService>().ShowDocumentAsync(title, text, Strings.CommonClose);
    }
}
