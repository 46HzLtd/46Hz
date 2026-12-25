using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Support;

namespace Hz46.Core.ViewModels;

/// <summary>A bundled crisis hotline row (KR / CN numbers only).</summary>
public sealed class HotlineItemViewModel : LocalizedObject
{
    public HotlineItemViewModel(I18nService i18n, CrisisHotline hotline)
        : base(i18n)
    {
        Hotline = hotline ?? throw new ArgumentNullException(nameof(hotline));
    }

    public CrisisHotline Hotline { get; }

    public string Number => Hotline.Number;

    public bool IsPrimary => Hotline.Primary;

    public string Title => T(Hotline.TitleKey);

    public string Subtitle => T(Hotline.SubtitleKey);

    public string Description => T(Hotline.DescriptionKey);

    public string Hours => T(Hotline.HoursKey);

    public string RegionText => T(Hotline.RegionLabelKey);

    /// <summary>A Korean screen names Korean lines only, so there the region goes without saying (as on the web).</summary>
    public bool ShowsRegion => !string.Equals(I18n.CurrentLocale, "ko_KR", StringComparison.Ordinal);

    /// <summary>"Call 109 · title" for screen readers.</summary>
    public string CallDescription => string.Join(" · ", T(LocaleKeys.ResourcesCallAction), Number, Title);

    /// <summary>"109 · Suicide prevention line": a quick call says who answers, not just a number.</summary>
    public string QuickCallText => CrisisHotlines.QuickCallKey(Hotline) is { } key ? T(key) : $"{Number} · {Title}";

    /// <summary>The same words for screen readers and voice control, with what the button does.</summary>
    public string QuickCallDescription => string.Join(" · ", QuickCallText, T(LocaleKeys.ResourcesCallAction));
}

/// <summary>
/// EXIT support (spec §4.6), fully offline: bundled hotlines (CN rows only on a Chinese screen, when the server offers
/// them or the remembered/offline default says so), one-tap dialing (the number is copied where the device cannot
/// dial), and the 4-5-4 breathing guide with gentle haptics that stay off with reduced motion.
/// </summary>
public sealed partial class ExitSupportViewModel : ViewModelBase, IDisposable
{
    private readonly ServerConfigService _config;
    private readonly IPhoneDialer _dialer;
    private readonly IClipboard _clipboard;
    private readonly IHaptics _haptics;
    private readonly IAccessibility _accessibility;
    private readonly IMainThread _mainThread;
    private readonly BreathingCadence _cadence;

    public ExitSupportViewModel(ServerConfigService config, IPhoneDialer dialer, IClipboard clipboard, IHaptics haptics,
        IAccessibility accessibility, IMainThread mainThread, I18nService i18n, TimeProvider? timeProvider = null)
        : base(i18n)
    {
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _dialer = dialer ?? throw new ArgumentNullException(nameof(dialer));
        _clipboard = clipboard ?? throw new ArgumentNullException(nameof(clipboard));
        _haptics = haptics ?? throw new ArgumentNullException(nameof(haptics));
        _accessibility = accessibility ?? throw new ArgumentNullException(nameof(accessibility));
        _mainThread = mainThread ?? throw new ArgumentNullException(nameof(mainThread));
        _cadence = new BreathingCadence(timeProvider);
        _cadence.PhaseChanged += (_, state) => _mainThread.BeginInvoke(() => OnPhaseChanged(state));
        _cadence.Ticked += (_, state) => _mainThread.BeginInvoke(() => Show(state));
        LoadHotlines();
        Show(_cadence.State);
    }

    [ObservableProperty]
    public partial IReadOnlyList<HotlineItemViewModel> Hotlines { get; private set; } = [];

    [ObservableProperty]
    public partial IReadOnlyList<HotlineItemViewModel> QuickCalls { get; private set; } = [];

    public bool CanDial => _dialer.IsSupported;

    public bool AnimationsEnabled => !_accessibility.PrefersReducedMotion;

    // ---- breathing ----

    [ObservableProperty]
    public partial bool IsBreathing { get; private set; }

    [ObservableProperty]
    public partial BreathingPhase Phase { get; private set; }

    [ObservableProperty]
    public partial string PhaseText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string SecondsText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string CycleText { get; private set; } = string.Empty;

    /// <summary>0..1 through the current phase.</summary>
    [ObservableProperty]
    public partial double Progress { get; private set; }

    /// <summary>Ring scale: grows while inhaling, holds, shrinks while exhaling (constant with reduced motion).</summary>
    [ObservableProperty]
    public partial double RingScale { get; private set; } = 0.7;

    public string BreathToggleText => T(IsBreathing ? LocaleKeys.ResourcesExitBreathStop : LocaleKeys.ResourcesExitBreathStart);

    public override async Task OnAppearingAsync()
    {
        await _config.GetAsync();
        LoadHotlines();
        OnPropertyChanged(nameof(AnimationsEnabled));
    }

    public override void OnDisappearing() => StopBreathing();

    private void LoadHotlines()
    {
        var china = CrisisHotlines.ShowsChinaLines(_config.EnableChinaSupport, I18n.CurrentLocale);
        Hotlines = [.. CrisisHotlines.Visible(china).Select(h => new HotlineItemViewModel(I18n, h))];
        QuickCalls = [.. CrisisHotlines.QuickCall(china).Select(h => new HotlineItemViewModel(I18n, h))];
    }

    [RelayCommand]
    private async Task CallAsync(HotlineItemViewModel? hotline)
    {
        if (hotline is null)
        {
            return;
        }
        if (_dialer.IsSupported)
        {
            try
            {
                _dialer.Open(hotline.Number);
                return;
            }
            catch (Exception ex) when (ex is NotSupportedException or InvalidOperationException or ArgumentException)
            {
                // Fall through to copying the number.
            }
        }
        await _clipboard.SetTextAsync(hotline.Number);
        // Shown anew for every copy, so the screen says a second number copied again.
        ShowNotice(LocaleKeys.ResourcesNumberCopied);
    }

    [RelayCommand]
    private void ToggleBreathing()
    {
        if (IsBreathing)
        {
            StopBreathing();
        }
        else
        {
            IsBreathing = true;
            _cadence.Start();
            Show(_cadence.State);
        }
        OnPropertyChanged(nameof(BreathToggleText));
    }

    private void StopBreathing()
    {
        if (!IsBreathing)
        {
            return;
        }
        _cadence.Stop();
        IsBreathing = false;
        Show(_cadence.State);
        OnPropertyChanged(nameof(BreathToggleText));
    }

    private void OnPhaseChanged(BreathingState state)
    {
        Show(state);
        if (state.Phase == BreathingPhase.Complete)
        {
            IsBreathing = false;
            OnPropertyChanged(nameof(BreathToggleText));
            _accessibility.Announce(PhaseText);
            return;
        }
        if (state.IsActive)
        {
            _accessibility.Announce(PhaseText);
            if (!_accessibility.PrefersReducedMotion)
            {
                // A distinct cue per phase lets someone follow the rhythm with their eyes closed.
                _haptics.Perform(state.Phase switch
                {
                    BreathingPhase.Inhale => HapticKind.BreatheIn,
                    BreathingPhase.Hold => HapticKind.BreatheHold,
                    BreathingPhase.Exhale => HapticKind.BreatheOut,
                    _ => HapticKind.Tick,
                });
            }
        }
    }

    /// <summary>Live sub-frame state for 60 fps native breathing visuals without waiting for the 100 ms tick.</summary>
    public BreathingState SampleBreathingState() => _cadence.SampleNow();

    private void Show(BreathingState state)
    {
        Phase = state.Phase;
        PhaseText = T(state.LabelKey);
        SecondsText = state.IsActive ? F(LocaleKeys.ResourcesBreathSecondsLeft, ("seconds", state.SecondsRemaining)) : string.Empty;
        CycleText = state.IsActive ? F(LocaleKeys.ResourcesBreathCycle, ("current", state.Cycle), ("total", state.TotalCycles)) : string.Empty;
        Progress = state.Progress;
        RingScale = !AnimationsEnabled ? 1.0 : BreathingCadence.SmoothRingScale(state);
    }

    protected override void OnLocaleChanged()
    {
        base.OnLocaleChanged();
        LoadHotlines();
        Show(_cadence.State);
    }

    public void Dispose() => _cadence.Dispose();
}
