using System.ComponentModel;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

/// <summary>The consent asked again (route <c>consent</c>, pushed on top of the page something was written on).</summary>
public partial class ConsentPage : HzPage
{
    private readonly ConsentViewModel _viewModel;

    public ConsentPage(ConsentViewModel viewModel)
        : base(viewModel)
    {
        _viewModel = viewModel;
        InitializeComponent();
        // Page and view model are both transient and live together.
        _viewModel.PropertyChanged += OnViewModelPropertyChanged;
        // Shell goes back on the tab in front. While that is another one, this page goes back when it shows again.
        _viewModel.Renewed += (_, _) =>
        {
            if (IsShowing)
            {
                _viewModel.CloseCommand.Execute(null);
            }
        };
    }

    private void OnConsentLabelTapped(object? sender, TappedEventArgs e) => _viewModel.HasConsented = !_viewModel.HasConsented;

    /// <summary>Errors and what the page turns into are plain labels, which TalkBack does not read by itself: say each once,
    /// while this page shows, after the current turn like a notice.</summary>
    private void OnViewModelPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        var said = e.PropertyName switch
        {
            nameof(ConsentViewModel.ErrorText) when _viewModel.HasError => _viewModel.ErrorText,
            nameof(ConsentViewModel.IsDone) when _viewModel.IsDone => _viewModel.I18n[LocaleKeys.ConsentRenewDone],
            nameof(ConsentViewModel.IsOutdated) when _viewModel.IsOutdated => _viewModel.I18n[LocaleKeys.ConsentRenewUpdate],
            _ => null,
        };
        if (string.IsNullOrEmpty(said))
        {
            return;
        }
        Dispatcher.Dispatch(() =>
        {
            if (IsShowing)
            {
                SemanticScreenReader.Default.Announce(said);
            }
        });
    }
}
