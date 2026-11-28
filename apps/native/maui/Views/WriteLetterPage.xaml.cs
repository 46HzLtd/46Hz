using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

public partial class WriteLetterPage : HzPage
{
    private readonly WriteLetterViewModel _viewModel;

    public WriteLetterPage(WriteLetterViewModel viewModel)
        : base(viewModel)
    {
        _viewModel = viewModel;
        InitializeComponent();
    }

    private void OnMoodChecked(object? sender, CheckedChangedEventArgs e)
    {
        if (e.Value && sender is BindableObject { BindingContext: OptionItem<string> mood })
        {
            _viewModel.SelectMoodCommand.Execute(mood);
        }
    }
}
