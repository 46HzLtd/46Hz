using Android.Content;
using Android.OS;
using Hz46.Core.ViewModels;

namespace Hz46.Maui;

/// <summary>
/// Breathing-guide cues from the haptic primitives of Android 12+ (API 31): a slow swell when an inhale begins, a soft
/// low tick for the hold, a gentle fall for the exhale. Played quietly (scaled well below full strength) and only when
/// the vibrator supports the primitive; otherwise the caller falls back to an ordinary tick.
/// </summary>
internal static class BreathingHaptics
{
    public static bool TryPerform(HapticKind kind)
    {
        if (!OperatingSystem.IsAndroidVersionAtLeast(31))
        {
            return false;
        }
        (VibrationEffectCompositionPrimitive Primitive, float Scale)? cue = kind switch
        {
            HapticKind.BreatheIn => (VibrationEffectCompositionPrimitive.SlowRise, 0.5f),
            HapticKind.BreatheHold => (VibrationEffectCompositionPrimitive.LowTick, 0.6f),
            HapticKind.BreatheOut => (VibrationEffectCompositionPrimitive.QuickFall, 0.4f),
            _ => null,
        };
        if (cue is not { } c
            || Android.App.Application.Context.GetSystemService(Context.VibratorManagerService) is not VibratorManager manager
            || manager.DefaultVibrator is not { HasVibrator: true } vibrator
            || !vibrator.AreAllPrimitivesSupported((int)c.Primitive))
        {
            return false;
        }
        if (VibrationEffect.StartComposition().AddPrimitive((int)c.Primitive, c.Scale).Compose() is { } effect)
        {
            vibrator.Vibrate(effect);
        }
        return true;
    }
}
