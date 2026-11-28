using Hz46.Unseal.Core.ViewModels;
using Hz46.Unseal.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.Unseal.Views;

/// <summary>Shows one <see cref="Notice"/> (or nothing): <c>&lt;views:NoticeBar Notice="{x:Bind Vm.Key.SecretNotice, Mode=OneWay}" /&gt;</c>.</summary>
public sealed partial class NoticeBar : UserControl
{
    public static readonly DependencyProperty NoticeProperty = DependencyProperty.Register(
        nameof(Notice), typeof(object), typeof(NoticeBar), new PropertyMetadata(null, (d, _) => ((NoticeBar)d).Update()));

    public NoticeBar()
    {
        InitializeComponent();
    }

    public object? Notice
    {
        get => GetValue(NoticeProperty);
        set => SetValue(NoticeProperty, value);
    }

    private void Update()
    {
        if (Notice is not Notice notice)
        {
            Bar.IsOpen = false;
            Visibility = Visibility.Collapsed;
            return;
        }
        Bar.Title = notice.Title;
        Bar.Message = notice.Message;
        Bar.Severity = Bind.Severity(notice.Severity);
        AutomationProperties.SetName(Bar, notice.AccessibleText);
        DetailsHeader.Text = App.Wizard.Text.ErrorDetails;
        DetailsText.Text = notice.Details ?? string.Empty;
        DetailsExpander.IsExpanded = false;
        DetailsExpander.Visibility = notice.HasDetails ? Visibility.Visible : Visibility.Collapsed;
        Visibility = Visibility.Visible;
        Bar.IsOpen = true;
        // A new outcome is read out: errors at once, the rest when the reader is free. Raised once the bar is shown (a bar
        // that was collapsed has no automation peer yet: one is made for it).
        AutomationProperties.SetLiveSetting(Bar, notice.Severity == NoticeSeverity.Error ? AutomationLiveSetting.Assertive : AutomationLiveSetting.Polite);
        DispatcherQueue.TryEnqueue(() =>
        {
            var peer = FrameworkElementAutomationPeer.FromElement(Bar) ?? FrameworkElementAutomationPeer.CreatePeerForElement(Bar);
            peer?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
        });
    }
}
