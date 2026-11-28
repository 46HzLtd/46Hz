using Android.OS;
using Android.Views.Accessibility;
using AndroidX.Core.View;
using AndroidX.Core.View.Accessibility;
using Microsoft.Maui.Handlers;
using AView = Android.Views.View;

namespace Hz46.Maui;

/// <summary>
/// A RadioButton with a ControlTemplate (the ChoiceChip style) renders as a plain view group, so TalkBack would read
/// only its label and could not select it. This gives it what the native radio it replaces had: the radio role, its
/// checked state, and a click action that selects it (KWCAG 2.2). MAUI's own accessibility delegate, when present,
/// still runs first.
/// </summary>
internal static class ChoiceChipAccessibility
{
    public static void Register()
    {
        RadioButtonHandler.Mapper.AppendToMapping("HzChoiceChipSemantics", (handler, view) =>
        {
            if (view is RadioButton { ControlTemplate: not null } radio && handler.PlatformView is AView platformView)
            {
                var inner = ViewCompat.GetAccessibilityDelegate(platformView);
                if (inner is not RadioRole)
                {
                    ViewCompat.SetAccessibilityDelegate(platformView, new RadioRole(radio, inner));
                }
            }
        });
        RadioButtonHandler.Mapper.AppendToMapping(nameof(IRadioButton.IsChecked), (handler, view) =>
        {
            if (view is RadioButton { ControlTemplate: not null } && handler.PlatformView is AView platformView)
            {
                platformView.SendAccessibilityEvent(EventTypes.WindowContentChanged);
            }
        });
    }

    private sealed class RadioRole(RadioButton radio, AccessibilityDelegateCompat? inner) : AccessibilityDelegateCompat
    {
        private readonly WeakReference<RadioButton> _radio = new(radio);

        public override void OnInitializeAccessibilityNodeInfo(AView? host, AccessibilityNodeInfoCompat? info)
        {
            if (inner is not null)
            {
                inner.OnInitializeAccessibilityNodeInfo(host, info);
            }
            else
            {
                base.OnInitializeAccessibilityNodeInfo(host, info);
            }
            if (info is null)
            {
                return;
            }
            info.ClassName = "android.widget.RadioButton";
            info.Checkable = true;
            info.Clickable = true;
            info.Checked = _radio.TryGetTarget(out var target) && target.IsChecked
                ? AccessibilityNodeInfoCompat.CheckedStateTrue
                : AccessibilityNodeInfoCompat.CheckedStateFalse;
            info.AddAction(AccessibilityNodeInfoCompat.AccessibilityActionCompat.ActionClick);
        }

        public override bool PerformAccessibilityAction(AView? host, int action, Bundle? args)
        {
            if (action == AccessibilityNodeInfoCompat.ActionClick && _radio.TryGetTarget(out var target) && target.IsEnabled)
            {
                target.IsChecked = true;
                return true;
            }
            return inner?.PerformAccessibilityAction(host, action, args) ?? base.PerformAccessibilityAction(host, action, args);
        }
    }
}
