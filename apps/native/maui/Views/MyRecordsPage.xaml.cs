using Hz46.Core.ViewModels;

namespace Hz46.Maui.Views;

/// <summary>"My records" (route <c>records</c>, pushed from Settings).</summary>
public partial class MyRecordsPage : HzPage
{
    public MyRecordsPage(MyRecordsViewModel viewModel)
        : base(viewModel)
    {
        InitializeComponent();
    }
}
