using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Processes;

namespace Hz46.Mgr.Core.Cli;

/// <summary>
/// The machine-readable commands of <c>hz-indexer</c> (crates/hz-indexer/src/manage.rs). <c>--config</c> goes first; without
/// it the program uses the installed service's <c>--config</c> (for <c>manage status</c>), else
/// <c>$HZ_INDEXER_CONFIG</c>, else <c>.\indexer.toml</c>. Neither indexer file holds a secret.
/// </summary>
public sealed class HzIndexerCli
{
    public const string DefaultServiceName = "hz-indexer";

    public static readonly TimeSpan StatusTimeout = TimeSpan.FromSeconds(45);
    public static readonly TimeSpan CommandTimeout = TimeSpan.FromSeconds(60);

    /// <summary>The program waits up to 60 s for a start and 90 s for a stop.</summary>
    public static readonly TimeSpan StartTimeout = TimeSpan.FromSeconds(120);
    public static readonly TimeSpan StopTimeout = TimeSpan.FromSeconds(150);
    public static readonly TimeSpan RestartTimeout = StartTimeout + StopTimeout;

    private readonly IProcessRunner _runner;
    private readonly Func<string?> _program;

    public HzIndexerCli(IProcessRunner runner, Func<string?> program)
    {
        _runner = runner ?? throw new ArgumentNullException(nameof(runner));
        _program = program ?? throw new ArgumentNullException(nameof(program));
    }

    /// <summary>hz-indexer.exe is next to the manager (an installation may run hz-server alone).</summary>
    public bool IsAvailable => _program() is not null;

    public string? ProgramPath => _program();

    /// <summary><c>[--config] manage status [--name] --json</c>.</summary>
    public Task<CliResult<IndexerStatus>> ManageStatusAsync(string? configFile, string? serviceName, CancellationToken ct = default)
    {
        var args = Config(configFile);
        args.AddRange(["manage", "status"]);
        AddName(args, serviceName);
        return RunAsync<IndexerStatus>(args, StatusTimeout, null, ct);
    }

    /// <summary><c>[--config] service start|stop|restart|status [--name] --json</c> (a start records the files first).</summary>
    public Task<CliResult<IndexerControlReport>> ServiceAsync(ServiceAction action, string? configFile, string? serviceName,
        CancellationToken ct = default)
    {
        var args = Config(configFile);
        args.AddRange(["service", action.ToArgument()]);
        AddName(args, serviceName);
        var timeout = action switch
        {
            ServiceAction.Start => StartTimeout,
            ServiceAction.Stop => StopTimeout,
            ServiceAction.Restart => RestartTimeout,
            _ => StatusTimeout,
        };
        return RunAsync<IndexerControlReport>(args, timeout, null, ct);
    }

    /// <summary><c>[--config] config check --json</c> (an invalid configuration is <see cref="CliOutcome.Rejected"/>).</summary>
    public Task<CliResult<IndexerCheckReport>> CheckAsync(string? configFile, CancellationToken ct = default)
    {
        var args = Config(configFile);
        args.AddRange(["config", "check"]);
        return RunAsync<IndexerCheckReport>(args, CommandTimeout, null, ct);
    }

    /// <summary>
    /// <c>[--config] config write indexer|servers --stdin [--dry-run] --json</c>: replaces the file with
    /// <paramref name="text"/> only when the result passes the check (otherwise <see cref="CliOutcome.Rejected"/>).
    /// </summary>
    public Task<CliResult<IndexerWriteReport>> WriteAsync(string? configFile, IndexerConfigFile file, string text, bool dryRun,
        CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(text);
        var args = Config(configFile);
        args.AddRange(["config", "write", file == IndexerConfigFile.Indexer ? "indexer" : "servers", "--stdin"]);
        if (dryRun)
        {
            args.Add("--dry-run");
        }
        return RunAsync<IndexerWriteReport>(args, CommandTimeout, text, ct);
    }

    public Task<CliResult<HistoryReport>> HistoryAsync(string? configFile, int? limit = null, CancellationToken ct = default)
    {
        var args = Config(configFile);
        args.AddRange(["config", "history"]);
        if (limit is { } n)
        {
            args.Add("--limit");
            args.Add(n.ToString(System.Globalization.CultureInfo.InvariantCulture));
        }
        return RunAsync<HistoryReport>(args, StatusTimeout, null, ct);
    }

    public Task<CliResult<DiffReport>> DiffAsync(string? configFile, string record, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(record);
        var args = Config(configFile);
        args.AddRange(["config", "diff", record]);
        return RunAsync<DiffReport>(args, StatusTimeout, null, ct);
    }

    /// <summary><c>[--config] config restore &lt;record&gt; --json</c> (written only when the result passes the check).</summary>
    public Task<CliResult<IndexerWriteReport>> RestoreAsync(string? configFile, string record, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(record);
        var args = Config(configFile);
        args.AddRange(["config", "restore", record]);
        return RunAsync<IndexerWriteReport>(args, CommandTimeout, null, ct);
    }

    public Task<CliResult<HistoryOutcome>> SnapshotAsync(string? configFile, CancellationToken ct = default)
    {
        var args = Config(configFile);
        args.AddRange(["config", "snapshot"]);
        return RunAsync<HistoryOutcome>(args, CommandTimeout, null, ct);
    }

    private static List<string> Config(string? configFile)
    {
        var args = new List<string>();
        if (!string.IsNullOrWhiteSpace(configFile))
        {
            args.Add("--config");
            args.Add(configFile.Trim());
        }
        return args;
    }

    private static void AddName(List<string> args, string? serviceName)
    {
        if (!string.IsNullOrWhiteSpace(serviceName))
        {
            args.Add("--name");
            args.Add(serviceName.Trim());
        }
    }

    private async Task<CliResult<T>> RunAsync<T>(List<string> args, TimeSpan timeout, string? standardInput, CancellationToken ct)
        where T : class
    {
        var program = _program();
        if (program is null)
        {
            return CliResult<T>.Missing(ToolLocator.ExecutableName(ToolLocator.IndexerProgram));
        }
        args.Add("--json");
        var request = new ProcessRequest(program, args)
        {
            Timeout = timeout,
            StandardInput = standardInput,
        };
        var result = await _runner.RunAsync(request, ct).ConfigureAwait(false);
        return CliResult<T>.From(result, ToolLocator.IndexerProgram);
    }
}
