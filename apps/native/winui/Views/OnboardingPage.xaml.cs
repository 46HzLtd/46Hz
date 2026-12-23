using System.ComponentModel;
using System.Runtime.InteropServices;
using Hz46.Core.Generated;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.WinUI.Views;

/// <summary>Onboarding (route <c>onboarding</c>). The page keeps keyboard focus and screen-reader announcements in step
/// with the one-time transfer code, as Settings does for a rotated code, and with the support notice that replaces the
/// choices once "under 14" was answered.</summary>
public sealed partial class OnboardingPage : HzPage
{
    private bool _syncing;

    /// <summary>Whether Save securely had focus when it was pressed (noted at the click: the running command disables
    /// the button, and focus has left it by the time the code is saved).</summary>
    private bool _focusOnSaveSecurely;

    public OnboardingPage()
    {
        Target = Vm;
        InitializeComponent();
        Loaded += (_, _) =>
        {
            ShowSelection();
            if (Vm.IsUnder14Blocked)
            {
                // Arriving while "under 14" is remembered: the first control would be the youth line's call button, and
                // focus does not rest on a button that dials. It goes to the way to the support screen.
                MoveFocusSoon(Under14SupportButton);
            }
        };
        Vm.PropertyChanged += OnViewModelChanged;
        Unloaded += (_, _) => Vm.PropertyChanged -= OnViewModelChanged;
    }

    public OnboardingViewModel Vm { get; } = App.GetService<OnboardingViewModel>();

    /// <summary>Save securely was pressed (Click runs before its command).</summary>
    private void SaveSecurely_Click(object sender, RoutedEventArgs e) => _focusOnSaveSecurely = HasFocusWithin(SaveSecurelyButton);

    /// <summary>The youth line: dials where the PC can, else copies the number (the view model's notice says so, and
    /// the page says the notice).</summary>
    private async void CallYouthLine_Click(object sender, RoutedEventArgs e)
    {
        if (!Vm.CallYouthLineCommand.CanExecute(null))
        {
            return;
        }
        try
        {
            await Vm.CallYouthLineCommand.ExecuteAsync(null);
        }
        catch (Exception ex) when (ex is COMException or UnauthorizedAccessException)
        {
            // The clipboard can be held by another app for a moment; nothing was copied, so nothing is said.
            AppTrace.Write("call-copy-failed " + AppTrace.Describe(ex));
        }
    }

    /// <summary>The code is shown once: when it appears, focus moves to Copy and the title and the code are read out
    /// (the Start button and its panel are gone); the confirmations are announced; saving moves focus on to
    /// Continue. "Under 14" answered: the choices are gone, so the page returns to its top, focus moves to the support
    /// button and the notice is read out.</summary>
    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(OnboardingViewModel.SelectedAge):
                // The view model can move this choice itself (back to none once "under 14" is forgotten).
                ShowSelection();
                break;
            case nameof(OnboardingViewModel.IsUnder14Blocked) when Vm.IsUnder14Blocked && IsLoaded:
                Scroller.ChangeView(null, 0, null, disableAnimation: true);
                MoveFocusSoon(Under14SupportButton);
                App.GetService<IAccessibility>().Announce($"{Strings.OnboardingUnder14Title} {Strings.OnboardingUnder14Body}");
                break;
            case nameof(OnboardingViewModel.MigrationCode) when Vm.IsCodeRevealed:
                MoveFocusSoon(CopyCodeButton);
                App.GetService<IAccessibility>().Announce($"{Strings.OnboardingCodeRevealTitle} {Vm.MigrationCode}");
                break;
            case nameof(OnboardingViewModel.IsCodeCopied) when Vm.IsCodeCopied:
                AnnounceWhenShown(CopiedText);
                break;
            case nameof(OnboardingViewModel.IsCodeSavedSecurely) when Vm.IsCodeSavedSecurely:
                AnnounceWhenShown(SavedSecurelyText);
                // Saved from the keyboard: the button is gone, so on to Continue, unless the user went elsewhere while
                // it saved (focus stepped back to Copy meanwhile, which still counts as here).
                if (_focusOnSaveSecurely && FocusIsWithinOrLost(RevealPanel))
                {
                    MoveFocusSoon(ContinueButton);
                }
                _focusOnSaveSecurely = false;
                break;
        }
    }

    /// <summary>Marks the view model's current choices. The lists are never rebuilt, so a language switch only relabels
    /// them (the MAUI Windows radio chips looped when a selection was set again during a locale change).</summary>
    private void ShowSelection()
    {
        _syncing = true;
        try
        {
            // Only a choice that differs is set: setting the shown one again does nothing useful and, on a radio group,
            // has looped before.
            var age = IndexOf(Vm.AgeOptions, Vm.SelectedAge);
            if (AgeChoices.SelectedIndex != age)
            {
                AgeChoices.SelectedIndex = age;
            }
            var replyType = IndexOf(Vm.ReplyTypeOptions, Vm.SelectedReplyType);
            if (ReplyTypeChoices.SelectedIndex != replyType)
            {
                ReplyTypeChoices.SelectedIndex = replyType;
            }
        }
        finally
        {
            _syncing = false;
        }
    }

    /// <summary>The position of the choice, or -1 (no radio button checked) while there is none.</summary>
    private static int IndexOf<T>(IReadOnlyList<T> options, T? selected)
        where T : class
    {
        for (var i = 0; i < options.Count; i++)
        {
            if (ReferenceEquals(options[i], selected))
            {
                return i;
            }
        }
        return -1;
    }

    private void AgeChoices_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncing && AgeChoices.SelectedItem is OptionItem<OnboardAgeRange> option)
        {
            Vm.SelectAgeCommand.Execute(option);
        }
    }

    private void ReplyTypeChoices_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncing && ReplyTypeChoices.SelectedItem is OptionItem<ReplyType> option)
        {
            Vm.SelectReplyTypeCommand.Execute(option);
        }
    }
}
