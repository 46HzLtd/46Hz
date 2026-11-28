using System.Globalization;

namespace Hz46.Core.Session;

/// <summary>
/// Remembers on this device, for <see cref="RememberFor"/>, that "under 14" was answered at onboarding. While it is
/// remembered no letterbox can be made on any server from this device and the age question cannot be answered again;
/// afterwards it can. Nothing leaves the device: the answer is never sent to a server, and what is kept is only the
/// time the question opens again, in <see cref="IPreferences"/> (it is not a secret).
/// </summary>
public sealed class Under14Gate
{
    /// <summary>Preference holding the time the question opens again (Unix seconds, UTC).</summary>
    public const string PreferenceKey = "hz46.onboarding.under14Until";

    /// <summary>How long the answer is remembered.</summary>
    public static readonly TimeSpan RememberFor = TimeSpan.FromHours(24);

    private readonly IPreferences _preferences;
    private readonly TimeProvider _time;

    public Under14Gate(IPreferences preferences, TimeProvider? timeProvider = null)
    {
        _preferences = preferences ?? throw new ArgumentNullException(nameof(preferences));
        _time = timeProvider ?? TimeProvider.System;
    }

    /// <summary>
    /// When the age question can be answered again, or <c>null</c> when nothing is remembered (never answered "under
    /// 14", or the time has passed, which also forgets it). A stored time further away than <see cref="RememberFor"/>
    /// (the device clock was set back, or the value was edited) is cut down to <see cref="RememberFor"/> from now, so
    /// the device is never held longer than that; a value that is no time at all is dropped.
    /// </summary>
    public DateTimeOffset? BlockedUntil
    {
        get
        {
            if (_preferences.Get(PreferenceKey) is not { } stored)
            {
                return null;
            }
            if (!long.TryParse(stored, NumberStyles.None, CultureInfo.InvariantCulture, out var seconds)
                || seconds > DateTimeOffset.MaxValue.ToUnixTimeSeconds())
            {
                _preferences.Remove(PreferenceKey);
                return null;
            }
            var until = DateTimeOffset.FromUnixTimeSeconds(seconds);
            var now = _time.GetUtcNow();
            if (until <= now)
            {
                _preferences.Remove(PreferenceKey);
                return null;
            }
            if (until - now > RememberFor)
            {
                until = now + RememberFor;
                Store(until);
            }
            return until;
        }
    }

    public bool IsBlocked => BlockedUntil is not null;

    /// <summary>Whole hours until the question opens again, rounded up (at least 1 while blocked); 0 when it is open.</summary>
    public int HoursLeft =>
        BlockedUntil is { } until ? Math.Max(1, (int)Math.Ceiling((until - _time.GetUtcNow()).TotalHours)) : 0;

    /// <summary>Remembers the answer from now; returns when the question opens again.</summary>
    public DateTimeOffset Remember()
    {
        var until = _time.GetUtcNow() + RememberFor;
        Store(until);
        return until;
    }

    private void Store(DateTimeOffset until) =>
        _preferences.Set(PreferenceKey, until.ToUnixTimeSeconds().ToString(CultureInfo.InvariantCulture));
}
