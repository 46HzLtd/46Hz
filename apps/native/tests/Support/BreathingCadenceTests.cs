using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Support;

namespace Hz46.Tests.Support;

public sealed class BreathingCadenceTests
{
    private static readonly BreathingPattern Pattern = BreathingPattern.FourFiveFour;

    [Theory]
    [InlineData(0.0, BreathingPhase.Inhale, 1, 4)]
    [InlineData(3.2, BreathingPhase.Inhale, 1, 1)]
    [InlineData(4.0, BreathingPhase.Hold, 1, 5)]
    [InlineData(8.99, BreathingPhase.Hold, 1, 1)]
    [InlineData(9.0, BreathingPhase.Exhale, 1, 4)]
    [InlineData(12.5, BreathingPhase.Exhale, 1, 1)]
    [InlineData(13.0, BreathingPhase.Inhale, 2, 4)]
    [InlineData(39.0 + 9.0, BreathingPhase.Exhale, 4, 4)]
    [InlineData(52.0, BreathingPhase.Complete, 4, 0)]
    [InlineData(500.0, BreathingPhase.Complete, 4, 0)]
    [InlineData(-3.0, BreathingPhase.Inhale, 1, 4)]
    public void State_is_derived_from_elapsed_time(double seconds, BreathingPhase phase, int cycle, int secondsLeft)
    {
        var state = BreathingCadence.StateAt(Pattern, 4, TimeSpan.FromSeconds(seconds));
        Assert.Equal(phase, state.Phase);
        Assert.Equal(cycle, state.Cycle);
        Assert.Equal(4, state.TotalCycles);
        Assert.Equal(secondsLeft, state.SecondsRemaining);
    }

    [Fact]
    public void Pattern_is_four_five_four_and_matches_the_locale_copy()
    {
        Assert.Equal(TimeSpan.FromSeconds(4), Pattern.Inhale);
        Assert.Equal(TimeSpan.FromSeconds(5), Pattern.Hold);
        Assert.Equal(TimeSpan.FromSeconds(4), Pattern.Exhale);
        Assert.Equal(TimeSpan.FromSeconds(13), Pattern.CycleLength);
        var copy = LocaleCatalog.Embedded.Translate("en_US", LocaleKeys.ResourcesExitBreathPattern);
        Assert.Contains("4s Inhale", copy, StringComparison.Ordinal);
        Assert.Contains("5s Hold", copy, StringComparison.Ordinal);
        Assert.Contains("4s Exhale", copy, StringComparison.Ordinal);
    }

    [Fact]
    public void Pattern_matches_the_breathing_motion_tokens()
    {
        // shared/tokens/design-tokens.json is the cadence's source of truth for both clients.
        var dir = new DirectoryInfo(AppContext.BaseDirectory);
        while (dir is not null && !File.Exists(Path.Combine(dir.FullName, "shared", "tokens", "design-tokens.json")))
        {
            dir = dir.Parent;
        }
        Assert.NotNull(dir);
        using var tokens = System.Text.Json.JsonDocument.Parse(File.ReadAllText(Path.Combine(dir.FullName, "shared", "tokens", "design-tokens.json")));
        var breathing = tokens.RootElement.GetProperty("motion").GetProperty("breathing");
        TimeSpan Token(string phase) =>
            TimeSpan.FromMilliseconds(int.Parse(breathing.GetProperty(phase).GetProperty("$value").GetString()!.Replace("ms", string.Empty, StringComparison.Ordinal),
                System.Globalization.CultureInfo.InvariantCulture));
        Assert.Equal(Token("inhale"), Pattern.Inhale);
        Assert.Equal(Token("hold"), Pattern.Hold);
        Assert.Equal(Token("exhale"), Pattern.Exhale);
    }

    [Fact]
    public void Progress_and_label_keys()
    {
        var half = BreathingCadence.StateAt(Pattern, 4, TimeSpan.FromSeconds(2));
        Assert.Equal(0.5, half.Progress, 3);
        Assert.Equal(LocaleKeys.ResourcesBreathInhale, half.LabelKey);
        Assert.True(half.IsActive);
        Assert.Equal(LocaleKeys.ResourcesBreathHold, BreathingCadence.StateAt(Pattern, 4, TimeSpan.FromSeconds(5)).LabelKey);
        Assert.Equal(LocaleKeys.ResourcesBreathExhale, BreathingCadence.StateAt(Pattern, 4, TimeSpan.FromSeconds(12)).LabelKey);
        var done = BreathingCadence.StateAt(Pattern, 4, TimeSpan.FromSeconds(80));
        Assert.Equal(1, done.Progress);
        Assert.False(done.IsActive);
        Assert.Equal(LocaleKeys.ResourcesBreathComplete, done.LabelKey);
        using var idle = new BreathingCadence(new ManualTimeProvider());
        Assert.Equal(BreathingPhase.Idle, idle.State.Phase);
        Assert.Equal(LocaleKeys.ResourcesBreathReady, idle.State.LabelKey);
        Assert.Equal(0, idle.State.Progress);
    }

    [Fact]
    public void A_full_session_walks_every_phase_then_completes_and_stops_its_timer()
    {
        var clock = new ManualTimeProvider();
        using var cadence = new BreathingCadence(clock, cycles: 2, tickInterval: TimeSpan.FromMilliseconds(250));
        var phases = new List<(BreathingPhase Phase, int Cycle)>();
        var ticks = 0;
        cadence.PhaseChanged += (_, s) => phases.Add((s.Phase, s.Cycle));
        cadence.Ticked += (_, _) => ticks++;

        cadence.Start();
        Assert.True(cadence.IsRunning);
        Assert.Equal(1, clock.ActiveTimers);

        for (var i = 0; i < 40 * 4; i++)
        {
            clock.Advance(TimeSpan.FromMilliseconds(250));
        }

        Assert.Equal(
            [
                (BreathingPhase.Inhale, 1), (BreathingPhase.Hold, 1), (BreathingPhase.Exhale, 1),
                (BreathingPhase.Inhale, 2), (BreathingPhase.Hold, 2), (BreathingPhase.Exhale, 2),
                (BreathingPhase.Complete, 2),
            ],
            phases);
        Assert.Equal(26 * 4, ticks); // ticks stop at 26 s (completion: 2 cycles of 13 s)
        Assert.False(cadence.IsRunning);
        Assert.Equal(0, clock.ActiveTimers);
        Assert.Equal(BreathingPhase.Complete, cadence.State.Phase);
    }

    [Fact]
    public void A_late_tick_lands_on_the_right_phase_without_drift()
    {
        var clock = new ManualTimeProvider();
        using var cadence = new BreathingCadence(clock, tickInterval: TimeSpan.FromSeconds(30));
        var phases = new List<BreathingPhase>();
        cadence.PhaseChanged += (_, s) => phases.Add(s.Phase);
        cadence.Start();

        clock.Advance(TimeSpan.FromSeconds(30)); // one tick, 30 s in: cycle 3, 4 s → hold
        Assert.Equal(BreathingPhase.Hold, cadence.State.Phase);
        Assert.Equal(3, cadence.State.Cycle);
        Assert.Equal(5, cadence.State.SecondsRemaining);
        Assert.Equal([BreathingPhase.Inhale, BreathingPhase.Hold], phases);
    }

    [Fact]
    public void Stop_returns_to_idle_and_start_restarts_from_the_first_inhale()
    {
        var clock = new ManualTimeProvider();
        using var cadence = new BreathingCadence(clock);
        var phases = new List<BreathingPhase>();
        cadence.PhaseChanged += (_, s) => phases.Add(s.Phase);

        cadence.Start();
        clock.Advance(TimeSpan.FromSeconds(5));
        Assert.Equal(BreathingPhase.Hold, cadence.State.Phase);

        cadence.Stop();
        Assert.False(cadence.IsRunning);
        Assert.Equal(BreathingPhase.Idle, cadence.State.Phase);
        Assert.Equal(0, clock.ActiveTimers);
        clock.Advance(TimeSpan.FromSeconds(30));
        Assert.Equal(BreathingPhase.Idle, cadence.State.Phase);

        cadence.Start();
        Assert.Equal(BreathingPhase.Inhale, cadence.State.Phase);
        Assert.Equal(1, cadence.State.Cycle);
        clock.Advance(TimeSpan.FromSeconds(1));
        Assert.Equal(3, cadence.State.SecondsRemaining);
        Assert.Equal(1, clock.ActiveTimers);
        Assert.Equal([BreathingPhase.Inhale, BreathingPhase.Hold, BreathingPhase.Idle, BreathingPhase.Inhale], phases);

        cadence.Dispose();
        Assert.Equal(0, clock.ActiveTimers);
        Assert.Throws<ObjectDisposedException>(cadence.Start);
    }

    [Fact]
    public void Invalid_configuration_is_rejected()
    {
        Assert.Throws<ArgumentOutOfRangeException>(() => new BreathingCadence(new ManualTimeProvider(), cycles: 0));
        Assert.Throws<ArgumentOutOfRangeException>(() => new BreathingPattern(TimeSpan.Zero, TimeSpan.Zero, TimeSpan.FromSeconds(1)));
        Assert.Throws<ArgumentOutOfRangeException>(() =>
            new BreathingCadence(new ManualTimeProvider(), tickInterval: TimeSpan.Zero));
    }
}
