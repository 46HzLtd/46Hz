namespace Hz46.Mgr.Core.Models;

// The JSON documents hz-server and hz-indexer print with `--json` (crates/hz-platform/src/service.rs,
// crates/hz-server/src/manage_cli.rs, crates/hz-indexer/src/manage.rs). Property names are the camelCase of the Rust
// fields (the serializer context applies the policy). Every value a newer program might extend (states, kinds, codes)
// is kept as the string it printed and read through a helper that maps an unknown value to a neutral one, so a manager
// next to a newer server still shows something sensible.

/// <summary>
/// One Windows service as the service manager describes it (<c>ServiceStatusReport</c>): never an error by itself,
/// a problem is in <see cref="Error"/>.
/// </summary>
public sealed class ServiceStatusReport
{
    public string Name { get; init; } = string.Empty;

    /// <summary><c>false</c> off Windows: there is no service manager to ask.</summary>
    public bool Supported { get; init; }

    public bool Installed { get; init; }

    /// <summary><c>stopped</c> | <c>start_pending</c> | <c>stop_pending</c> | <c>running</c> | <c>continue_pending</c> |
    /// <c>pause_pending</c> | <c>paused</c>; <c>null</c> when not installed.</summary>
    public string? State { get; init; }

    public uint? ProcessId { get; init; }

    public string? Account { get; init; }

    public string? DisplayName { get; init; }

    /// <summary><c>auto</c> | <c>manual</c> | <c>disabled</c> | <c>boot</c> | <c>system</c>.</summary>
    public string? StartType { get; init; }

    public string? CommandLine { get; init; }

    public uint? ExitCode { get; init; }

    /// <summary>The service's own exit code (hz-server: 1 failed, 2 invalid configuration, 3 no log folder, 101 panic).</summary>
    public uint? ServiceExitCode { get; init; }

    /// <summary>Why the service manager could not be asked (access denied, ...).</summary>
    public string? Error { get; init; }

    public ServiceDisplayState DisplayState => ServiceStates.From(this);
}

/// <summary>What the manager shows for a service.</summary>
public enum ServiceDisplayState
{
    /// <summary>The report could not be read, or the service manager answered with an error.</summary>
    Unknown,

    /// <summary>No Windows service manager on this system.</summary>
    Unsupported,

    NotInstalled,
    Stopped,
    Starting,
    Running,
    Stopping,
    Paused,
}

public static class ServiceStates
{
    public static ServiceDisplayState From(ServiceStatusReport? report)
    {
        if (report is null)
        {
            return ServiceDisplayState.Unknown;
        }
        if (!report.Supported)
        {
            return ServiceDisplayState.Unsupported;
        }
        if (report.Error is not null)
        {
            return ServiceDisplayState.Unknown;
        }
        if (!report.Installed)
        {
            return ServiceDisplayState.NotInstalled;
        }
        return report.State switch
        {
            "stopped" => ServiceDisplayState.Stopped,
            "start_pending" => ServiceDisplayState.Starting,
            "running" => ServiceDisplayState.Running,
            "stop_pending" => ServiceDisplayState.Stopping,
            "paused" or "pause_pending" or "continue_pending" => ServiceDisplayState.Paused,
            _ => ServiceDisplayState.Unknown,
        };
    }

    /// <summary>A service in this state can be started.</summary>
    public static bool CanStart(ServiceDisplayState state) => state is ServiceDisplayState.Stopped;

    /// <summary>A service in this state can be asked to stop.</summary>
    public static bool CanStop(ServiceDisplayState state) =>
        state is ServiceDisplayState.Running or ServiceDisplayState.Starting or ServiceDisplayState.Paused;

    public static bool CanRestart(ServiceDisplayState state) => state is ServiceDisplayState.Running or ServiceDisplayState.Paused;

    /// <summary>The service holds (or is about to hold) its port.</summary>
    public static bool IsActive(ServiceDisplayState state) =>
        state is ServiceDisplayState.Running or ServiceDisplayState.Starting or ServiceDisplayState.Stopping or ServiceDisplayState.Paused;
}

/// <summary>How a change was recorded in the configuration history (<c>HistoryOutcome</c>, both programs).</summary>
public class HistoryOutcome
{
    public string Dir { get; init; } = string.Empty;

    /// <summary>A record was written (<c>false</c> when nothing changed or recording failed: see <see cref="Warning"/>).</summary>
    public bool Recorded { get; init; }

    public string? Id { get; init; }

    public IReadOnlyList<string> ChangedFiles { get; init; } = [];

    /// <summary>Why recording failed, or what was left out; the change itself stands.</summary>
    public string? Warning { get; init; }

    /// <summary>The first seven characters of <see cref="Id"/>, as Git shows a commit.</summary>
    public string? ShortId => Id is null ? null : Id[..Math.Min(7, Id.Length)];
}

/// <summary>
/// The configuration snapshot hz-server records before a start (<c>SnapshotReport</c>: <c>effectiveSettings</c> plus
/// the flattened <see cref="HistoryOutcome"/>); also what <c>config snapshot</c> prints.
/// </summary>
public sealed class SnapshotReport : HistoryOutcome
{
    /// <summary>The live settings were read from the database and recorded.</summary>
    public bool EffectiveSettings { get; init; }
}

/// <summary>What <c>hz-server service start|stop|restart|status --json</c> prints.</summary>
public sealed class ServiceControlReport
{
    /// <summary><c>start</c> | <c>stop</c> | <c>restart</c> | <c>status</c>.</summary>
    public string Action { get; init; } = string.Empty;

    /// <summary>The service after the action.</summary>
    public ServiceStatusReport Service { get; init; } = new();

    /// <summary>The snapshot recorded before a start (<c>start</c>, <c>restart</c> only).</summary>
    public SnapshotReport? Snapshot { get; init; }
}

/// <summary>A service control action, as both programs spell it.</summary>
public enum ServiceAction
{
    Start,
    Stop,
    Restart,
    Status,
}

public static class ServiceActions
{
    public static string ToArgument(this ServiceAction action) => action switch
    {
        ServiceAction.Start => "start",
        ServiceAction.Stop => "stop",
        ServiceAction.Restart => "restart",
        ServiceAction.Status => "status",
        _ => throw new ArgumentOutOfRangeException(nameof(action)),
    };
}
