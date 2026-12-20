using Hz46.Core.Localization;

namespace Hz46.Core.Support;

/// <summary>Where the breathing guide is.</summary>
public enum BreathingPhase
{
    /// <summary>Not started (or stopped).</summary>
    Idle,
    Inhale,
    Hold,
    Exhale,

    /// <summary>All cycles done.</summary>
    Complete,
}

/// <summary>Phase lengths of a breathing pattern.</summary>
public sealed record BreathingPattern
{
    public BreathingPattern(TimeSpan inhale, TimeSpan hold, TimeSpan exhale)
    {
        ArgumentOutOfRangeException.ThrowIfLessThanOrEqual(inhale, TimeSpan.Zero);
        ArgumentOutOfRangeException.ThrowIfLessThan(hold, TimeSpan.Zero);
        ArgumentOutOfRangeException.ThrowIfLessThanOrEqual(exhale, TimeSpan.Zero);
        Inhale = inhale;
        Hold = hold;
        Exhale = exhale;
    }

    /// <summary>
    /// 4 s in, 5 s hold, 4 s out (<c>resources.exitBreathPattern</c>; the same cadence as <c>motion.breathing</c> in
    /// shared/tokens/design-tokens.json, which a test keeps in step).
    /// </summary>
    public static BreathingPattern FourFiveFour { get; } =
        new(TimeSpan.FromSeconds(4), TimeSpan.FromSeconds(5), TimeSpan.FromSeconds(4));

    public TimeSpan Inhale { get; }

    public TimeSpan Hold { get; }

    public TimeSpan Exhale { get; }

    public TimeSpan CycleLength => Inhale + Hold + Exhale;

    public TimeSpan DurationOf(BreathingPhase phase) => phase switch
    {
        BreathingPhase.Inhale => Inhale,
        BreathingPhase.Hold => Hold,
        BreathingPhase.Exhale => Exhale,
        _ => TimeSpan.Zero,
    };
}

/// <summary>A snapshot of the breathing guide.</summary>
/// <param name="Phase">Current phase.</param>
/// <param name="Cycle">1-based cycle (0 when idle; the last cycle when complete).</param>
/// <param name="TotalCycles">Cycles in the session.</param>
/// <param name="PhaseElapsed">Time spent in the current phase.</param>
/// <param name="PhaseDuration">Length of the current phase (zero when idle / complete).</param>
public readonly record struct BreathingState(
    BreathingPhase Phase, int Cycle, int TotalCycles, TimeSpan PhaseElapsed, TimeSpan PhaseDuration)
{
    /// <summary>0 → 1 through the current phase (1 when complete), e.g. the ring's sweep.</summary>
    public double Progress => Phase switch
    {
        BreathingPhase.Complete => 1,
        _ when PhaseDuration <= TimeSpan.Zero => 0,
        _ => Math.Clamp(PhaseElapsed / PhaseDuration, 0, 1),
    };

    /// <summary>Whole seconds left in the phase, rounded up (4, 3, 2, 1).</summary>
    public int SecondsRemaining =>
        PhaseDuration <= TimeSpan.Zero ? 0 : (int)Math.Ceiling(Math.Max(0, (PhaseDuration - PhaseElapsed).TotalSeconds));

    public bool IsActive => Phase is BreathingPhase.Inhale or BreathingPhase.Hold or BreathingPhase.Exhale;

    /// <summary>Locale key of the phase instruction.</summary>
    public string LabelKey => Phase switch
    {
        BreathingPhase.Inhale => LocaleKeys.ResourcesBreathInhale,
        BreathingPhase.Hold => LocaleKeys.ResourcesBreathHold,
        BreathingPhase.Exhale => LocaleKeys.ResourcesBreathExhale,
        BreathingPhase.Complete => LocaleKeys.ResourcesBreathComplete,
        _ => LocaleKeys.ResourcesBreathReady,
    };
}

/// <summary>
/// The 4-5-4 breathing guide of the EXIT page as a clock-driven state machine: Idle → (Inhale → Hold → Exhale)
/// × cycles → Complete. The phase is always derived from the elapsed time of the injected
/// <see cref="TimeProvider"/>, so a late or skipped tick never drifts the rhythm. Events are raised on the timer
/// thread; view models marshal them to the UI thread (haptics on <see cref="PhaseChanged"/>, ring progress on
/// <see cref="Ticked"/>; both skipped by the UI when reduced motion is on).
/// </summary>
public sealed class BreathingCadence : IDisposable
{
    /// <summary>Cycles in a default session (the commonly recommended four breaths).</summary>
    public const int DefaultCycles = 4;

    /// <summary>Default refresh interval of <see cref="Ticked"/>.</summary>
    public static readonly TimeSpan DefaultTickInterval = TimeSpan.FromMilliseconds(100);

    private readonly TimeProvider _time;
    private readonly TimeSpan _tickInterval;
    private readonly Lock _gate = new();
    private ITimer? _timer;
    private long _startedAt;
    private BreathingState _state;
    private bool _disposed;

    public BreathingCadence(TimeProvider? timeProvider = null, BreathingPattern? pattern = null,
        int cycles = DefaultCycles, TimeSpan? tickInterval = null)
    {
        ArgumentOutOfRangeException.ThrowIfLessThan(cycles, 1);
        _time = timeProvider ?? TimeProvider.System;
        Pattern = pattern ?? BreathingPattern.FourFiveFour;
        TotalCycles = cycles;
        _tickInterval = tickInterval ?? DefaultTickInterval;
        ArgumentOutOfRangeException.ThrowIfLessThanOrEqual(_tickInterval, TimeSpan.Zero, nameof(tickInterval));
        _state = Idle(cycles);
    }

    /// <summary>The phase or cycle changed (start, each transition, completion, stop).</summary>
    public event EventHandler<BreathingState>? PhaseChanged;

    /// <summary>Every tick while running (progress / countdown refresh).</summary>
    public event EventHandler<BreathingState>? Ticked;

    public BreathingPattern Pattern { get; }

    public int TotalCycles { get; }

    public BreathingState State
    {
        get
        {
            lock (_gate)
            {
                return _state;
            }
        }
    }

    public bool IsRunning
    {
        get
        {
            lock (_gate)
            {
                return _timer is not null;
            }
        }
    }

    /// <summary>(Re)starts from the first inhale.</summary>
    public void Start()
    {
        BreathingState state;
        lock (_gate)
        {
            ObjectDisposedException.ThrowIf(_disposed, this);
            _timer?.Dispose();
            _startedAt = _time.GetTimestamp();
            _state = StateAt(Pattern, TotalCycles, TimeSpan.Zero);
            state = _state;
            _timer = _time.CreateTimer(static self => ((BreathingCadence)self!).Update(), this, _tickInterval, _tickInterval);
        }
        PhaseChanged?.Invoke(this, state);
    }

    /// <summary>Stops and returns to <see cref="BreathingPhase.Idle"/>.</summary>
    public void Stop()
    {
        bool changed;
        BreathingState state;
        lock (_gate)
        {
            _timer?.Dispose();
            _timer = null;
            changed = _state.Phase != BreathingPhase.Idle;
            _state = Idle(TotalCycles);
            state = _state;
        }
        if (changed)
        {
            PhaseChanged?.Invoke(this, state);
        }
    }

    /// <summary>Recomputes the state from the clock (the timer calls this; callers may too).</summary>
    public BreathingState Update()
    {
        BreathingState previous;
        BreathingState state;
        lock (_gate)
        {
            if (_timer is null)
            {
                return _state;
            }
            previous = _state;
            _state = StateAt(Pattern, TotalCycles, _time.GetElapsedTime(_startedAt));
            state = _state;
            if (state.Phase == BreathingPhase.Complete)
            {
                _timer.Dispose();
                _timer = null;
            }
        }
        if (previous.Phase != state.Phase || previous.Cycle != state.Cycle)
        {
            PhaseChanged?.Invoke(this, state);
        }
        Ticked?.Invoke(this, state);
        return state;
    }

    /// <summary>Samples the live state from the clock without mutating or raising events (for 60 fps visuals).</summary>
    public BreathingState SampleNow()
    {
        lock (_gate)
        {
            if (_timer is null)
            {
                return _state;
            }
            return StateAt(Pattern, TotalCycles, _time.GetElapsedTime(_startedAt));
        }
    }

    /// <summary>
    /// Smooth 0..1 breath-expansion curve for the 7-petal luminous dot mandala (continuous in value and slope across
    /// all 4-5-4 transitions: cosine inhale, buoyant suspended hold, cosine exhale).
    /// </summary>
    public static double SmoothEnergy(BreathingState state) => state.Phase switch
    {
        BreathingPhase.Inhale => 0.5 - (0.5 * Math.Cos(Math.PI * state.Progress)),
        BreathingPhase.Hold => 1.0 - (0.035 * Math.Sin(Math.PI * state.Progress)),
        BreathingPhase.Exhale => 0.5 + (0.5 * Math.Cos(Math.PI * state.Progress)),
        BreathingPhase.Complete => 0.04,
        _ => 0.08,
    };

    /// <summary>Cosine-eased 0.7..1.0 scale factor matching the 4-5-4 rhythm.</summary>
    public static double SmoothRingScale(BreathingState state) => state.Phase switch
    {
        BreathingPhase.Inhale => 0.7 + (0.3 * (0.5 - (0.5 * Math.Cos(Math.PI * state.Progress)))),
        BreathingPhase.Hold => 1.0,
        BreathingPhase.Exhale => 0.7 + (0.3 * (0.5 + (0.5 * Math.Cos(Math.PI * state.Progress)))),
        _ => 0.7,
    };

    /// <summary>The state <paramref name="elapsed"/> after the start of a session (pure).</summary>
    public static BreathingState StateAt(BreathingPattern pattern, int cycles, TimeSpan elapsed)
    {
        ArgumentNullException.ThrowIfNull(pattern);
        ArgumentOutOfRangeException.ThrowIfLessThan(cycles, 1);
        if (elapsed < TimeSpan.Zero)
        {
            elapsed = TimeSpan.Zero;
        }
        var cycleLength = pattern.CycleLength;
        if (elapsed >= cycleLength * cycles)
        {
            return new BreathingState(BreathingPhase.Complete, cycles, cycles, TimeSpan.Zero, TimeSpan.Zero);
        }
        var cycleIndex = (int)(elapsed.Ticks / cycleLength.Ticks);
        var offset = elapsed - (cycleLength * cycleIndex);
        foreach (var phase in (ReadOnlySpan<BreathingPhase>)[BreathingPhase.Inhale, BreathingPhase.Hold, BreathingPhase.Exhale])
        {
            var duration = pattern.DurationOf(phase);
            if (offset < duration)
            {
                return new BreathingState(phase, cycleIndex + 1, cycles, offset, duration);
            }
            offset -= duration;
        }
        // Unreachable for a positive exhale; treat as the end of the cycle.
        return new BreathingState(BreathingPhase.Exhale, cycleIndex + 1, cycles, pattern.Exhale, pattern.Exhale);
    }

    public void Dispose()
    {
        lock (_gate)
        {
            _disposed = true;
            _timer?.Dispose();
            _timer = null;
        }
    }

    private static BreathingState Idle(int cycles) =>
        new(BreathingPhase.Idle, 0, cycles, TimeSpan.Zero, TimeSpan.Zero);
}
