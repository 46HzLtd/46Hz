using Hz46.Core.Generated;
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
