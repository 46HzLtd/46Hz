using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.WinUI.Controls;

/// <summary>
/// A card that takes keyboard focus itself and is read out by its <c>AutomationProperties.Name</c> (a moderator's queued
/// letter), so focus can rest on an item without resting on one of its buttons, whose actions may not be undone. A plain
/// ContentControl has no automation peer of its own, so a focused one would be described by nothing; this one is a
/// group that screen readers name. Enter and Space do nothing on it.
/// </summary>
public sealed partial class FocusableCard : ContentControl
{
    public FocusableCard()
    {
        IsTabStop = true;
        UseSystemFocusVisuals = true;
        HorizontalContentAlignment = HorizontalAlignment.Stretch;
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new FocusableCardAutomationPeer(this);

    private sealed partial class FocusableCardAutomationPeer(FocusableCard owner) : FrameworkElementAutomationPeer(owner)
    {
        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.Group;

        protected override string GetClassNameCore() => nameof(FocusableCard);

        protected override bool IsControlElementCore() => true;

        protected override bool IsContentElementCore() => true;

        protected override bool IsKeyboardFocusableCore() => true;
    }
}
