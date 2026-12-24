using Hz46.Core.ViewModels;
using Hz46.Maui.Services;
using Hz46.Maui.Views;

namespace Hz46.Maui;

public partial class AppShell : Shell
{
    public AppShell()
    {
        InitializeComponent();
        Routing.RegisterRoute(AppRoutes.Recovery, typeof(MigrationRecoveryPage));
        Routing.RegisterRoute(AppRoutes.Review, typeof(ReviewDiffPage));
        Routing.RegisterRoute(AppRoutes.Composer, typeof(ReplyComposerPage));
        Routing.RegisterRoute(AppRoutes.Letter, typeof(LetterDetailPage));
        Routing.RegisterRoute(AppRoutes.Records, typeof(MyRecordsPage));
        Routing.RegisterRoute(AppRoutes.DeleteMailbox, typeof(DeleteMailboxPage));
        Routing.RegisterRoute(AppRoutes.Consent, typeof(ConsentPage));
        Routing.RegisterRoute(MauiNavigator.ExitPushRoute, typeof(ExitSupportPage));
    }
}
