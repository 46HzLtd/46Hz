using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class SettingsPage : HzPage
{
    private readonly SettingsViewModel _viewModel;

    public SettingsPage(SettingsViewModel viewModel)
        : base(viewModel)
    {
        _viewModel = viewModel;
        InitializeComponent();
        AppVersion.Text = AppInfo.Current.VersionString;
    }

    private async void ViewLicense(object? sender, EventArgs e)
    {
        if (sender is not Button { CommandParameter: string file }) return;
        try
        {
            using var stream = await FileSystem.OpenAppPackageFileAsync("licenses/" + file);
            using var reader = new StreamReader(stream);
            var content = await reader.ReadToEndAsync();
            var page = new ContentPage
            {
                Title = file,
                Content = new ScrollView { Content = new Label { Text = content, Padding = 16 } },
            };
            await Navigation.PushAsync(page);
        }
        catch (IOException)
        {
            await DisplayAlertAsync(_viewModel.I18n[LocaleKeys.CommonErrorTitle],
                _viewModel.I18n[LocaleKeys.CommonErrorFallback], _viewModel.I18n[LocaleKeys.CommonClose]);
        }
    }

    private void OnLocaleChecked(object? sender, CheckedChangedEventArgs e)
    {
        if (e.Value && sender is BindableObject { BindingContext: OptionItem<string> option } && !option.IsSelected)
        {
            _viewModel.SelectLocaleCommand.Execute(option);
        }
    }

    private void OnThemeChecked(object? sender, CheckedChangedEventArgs e)
    {
        if (e.Value && sender is BindableObject { BindingContext: OptionItem<string> option } && !option.IsSelected)
        {
            _viewModel.SelectThemeCommand.Execute(option);
        }
    }

    private void OnReplyTypeChecked(object? sender, CheckedChangedEventArgs e)
    {
        if (e.Value && sender is BindableObject { BindingContext: OptionItem<ReplyType> option } && !option.IsSelected)
        {
            _viewModel.SelectReplyTypeCommand.Execute(option);
        }
    }
}
