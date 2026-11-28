using System.ComponentModel;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class OnboardingPage : HzPage
{
    private readonly OnboardingViewModel _viewModel;

    public OnboardingPage(OnboardingViewModel viewModel)
        : base(viewModel)
    {
        _viewModel = viewModel;
        InitializeComponent();
        // The view model is this page's own (both are transient), so the page follows it for its whole life.
        viewModel.PropertyChanged += OnViewModelChanged;
    }

    private void OnAgeChecked(object? sender, CheckedChangedEventArgs e)
    {
        if (e.Value && sender is BindableObject { BindingContext: OptionItem<OnboardAgeRange> option })
        {
            _viewModel.SelectAgeCommand.Execute(option);
        }
    }

    private void OnReplyTypeChecked(object? sender, CheckedChangedEventArgs e)
    {
        if (e.Value && sender is BindableObject { BindingContext: OptionItem<ReplyType> option })
        {
            _viewModel.SelectReplyTypeCommand.Execute(option);
        }
    }

    /// <summary>The consent sentence next to the box ticks it too (the box alone is a small target to read by).</summary>
    private void OnConsentLabelTapped(object? sender, TappedEventArgs e) => _viewModel.HasConsented = !_viewModel.HasConsented;

    /// <summary>
    /// "Under 14" was answered: the choices are replaced by the support notice, which is above where Start was, so the
    /// page goes back to its top and TalkBack is told what the screen says now (nothing else would say it: the Start
    /// button that had focus is gone).
    /// </summary>
    private async void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(OnboardingViewModel.IsUnder14Blocked) || !_viewModel.IsUnder14Blocked || !IsShowing)
        {
            return;
        }
        try
        {
            await Scroller.ScrollToAsync(0, 0, animated: false);
        }
        catch (Exception ex) when (ex is InvalidOperationException or OperationCanceledException)
        {
            // The page left the screen meanwhile.
        }
        SemanticScreenReader.Default.Announce(
            _viewModel.I18n[LocaleKeys.OnboardingUnder14Title] + " " + _viewModel.I18n[LocaleKeys.OnboardingUnder14Body]);
    }
}
