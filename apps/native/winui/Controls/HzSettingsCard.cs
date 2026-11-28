using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;

namespace Hz46.WinUI.Controls;

/// <summary>
/// A <see cref="SettingsCard"/> that a screen reader can activate. The toolkit's card reports itself as a button while
/// <see cref="SettingsCard.IsClickEnabled"/> is set, and its peer hands out the Invoke pattern, but invoking it runs
/// nothing (only a pointer or the keyboard reaches the card's click). This peer runs the card's command on Invoke, so
/// Narrator's activate works like a mouse click.
/// </summary>
public sealed partial class HzSettingsCard : SettingsCard
{
    protected override AutomationPeer OnCreateAutomationPeer() => new Peer(this);

    private sealed partial class Peer(HzSettingsCard owner) : SettingsCardAutomationPeer(owner), IInvokeProvider
    {
        protected override object GetPatternCore(PatternInterface patternInterface) =>
            patternInterface == PatternInterface.Invoke && Owner is HzSettingsCard { IsClickEnabled: true } ? this : base.GetPatternCore(patternInterface)!;

        public void Invoke()
        {
            if (Owner is HzSettingsCard { IsEnabled: true, IsClickEnabled: true } card && card.Command is { } command && command.CanExecute(card.CommandParameter))
            {
                command.Execute(card.CommandParameter);
            }
        }
    }
}
