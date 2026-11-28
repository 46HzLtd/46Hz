using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.WinUI.Controls;

/// <summary>
/// A visual that is not interactive but that screen readers still announce, by its
/// <c>AutomationProperties.Name</c>, as an image (a node of the resonance meter). Panels and shapes have no automation
/// peer, so a plain grid of ellipses would be skipped. Not a tab stop.
/// </summary>
public sealed partial class NamedVisual : ContentControl
{
    public NamedVisual()
    {
        IsTabStop = false;
        UseSystemFocusVisuals = false;
        // ContentControl aligns its content top-left by default: shapes without a size of their own would collapse to
        // their stroke (a 2 px dot instead of a 44 px node).
        HorizontalContentAlignment = HorizontalAlignment.Stretch;
        VerticalContentAlignment = VerticalAlignment.Stretch;
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new NamedVisualAutomationPeer(this);

    private sealed partial class NamedVisualAutomationPeer(NamedVisual owner) : FrameworkElementAutomationPeer(owner)
    {
        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.Image;

        protected override string GetClassNameCore() => nameof(NamedVisual);

        protected override bool IsControlElementCore() => true;

        protected override bool IsContentElementCore() => true;
    }
}
