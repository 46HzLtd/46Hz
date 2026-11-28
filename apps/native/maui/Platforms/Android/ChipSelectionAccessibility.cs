using Hz46.Maui.Views;
using Microsoft.Maui.Handlers;
using AView = Android.Views.View;

namespace Hz46.Maui;

/// <summary>
/// Marks a chip button the page shows as selected (<see cref="ChipState"/>) as a selected native view, so TalkBack
/// reads "selected" with its label and the choice is not conveyed by color alone (KWCAG 2.2).
/// </summary>
internal static class ChipSelectionAccessibility
{
    public static void Register() =>
        ButtonHandler.Mapper.AppendToMapping(ChipState.MapperKey, (handler, view) =>
        {
            if (view is Button button && handler.PlatformView is AView platformView)
            {
                platformView.Selected = ChipState.GetIsSelected(button);
            }
        });
}
