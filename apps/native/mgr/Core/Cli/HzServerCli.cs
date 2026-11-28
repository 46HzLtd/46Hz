using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Processes;

namespace Hz46.Mgr.Core.Cli;

/// <summary>
/// The machine-readable commands of <c>hz-server</c> (crates/hz-server/src/main.rs: <c>manage</c>, <c>service</c>,
/// <c>seal</c>, <c>origin</c>, <c>config</c>, <c>staff</c>, <c>backup</c>), each run with <c>--json</c>. Every rule
/// stays in hz-server: this class only builds argument lists and reads the documents. Secrets go to standard input,
/// never into an argument; enrollment words come back only in the <see cref="StaffWordsReport"/> of the call that issued them.
/// </summary>
public sealed class HzServerCli
{
    public const string DefaultServiceName = "hz-server";

    /// <summary>A status query: the health probe alone waits up to 3 s.</summary>
    public static readonly TimeSpan StatusTimeout = TimeSpan.FromSeconds(45);

    /// <summary>Commands that read the database or the seal keys.</summary>
    public static readonly TimeSpan CommandTimeout = TimeSpan.FromSeconds(120);

    /// <summary>The service waits up to 120 s for the server to run (a start migrates first), after the snapshot.</summary>
    public static readonly TimeSpan StartTimeout = TimeSpan.FromSeconds(240);

    /// <summary>The service's own stop bound (drain, cancel, pool close and slack) is about a minute.</summary>
    public static readonly TimeSpan StopTimeout = TimeSpan.FromSeconds(150);

    public static readonly TimeSpan RestartTimeout = StartTimeout + StopTimeout;

    private readonly IProcessRunner _runner;
    private readonly Func<string?> _program;

    /// <param name="runner">Starts the program.</param>
    /// <param name="program">The full path of hz-server.exe, or <c>null</c> when it is missing (asked at every call, so a
    /// program copied in later is found).</param>
    public HzServerCli(IProcessRunner runner, Func<string?> program)
    {
        _runner = runner ?? throw new ArgumentNullException(nameof(runner));
        _program = program ?? throw new ArgumentNullException(nameof(program));
    }

    /// <summary>hz-server.exe is next to the manager.</summary>
    public bool IsAvailable => _program() is not null;

    public string? ProgramPath => _program();

    // ───────────────────────────── manage / service / seal / origin ─────────────────────────────

    /// <summary><c>manage status [--name] [--env-file] --json</c>: never a failure for a stopped or missing service.</summary>
    public Task<CliResult<ManageStatus>> ManageStatusAsync(string? serviceName, string? envFile, CancellationToken ct = default)
    {
        var args = new List<string> { "manage", "status" };
        AddName(args, serviceName);
        AddEnvFile(args, envFile);
        return RunAsync<ManageStatus>(args, StatusTimeout, null, ct);
    }

    /// <summary>
    /// <c>service start|stop|restart|status [--name] [--env-file] --json</c> (Windows, elevated). A start records a
    /// configuration snapshot first; <paramref name="envFile"/> is only used for that snapshot and is not allowed with
    /// <c>stop</c> and <c>status</c>.
    /// </summary>
    public Task<CliResult<ServiceControlReport>> ServiceAsync(ServiceAction action, string? serviceName, string? envFile,
        CancellationToken ct = default)
    {
        var args = new List<string> { "service", action.ToArgument() };
        AddName(args, serviceName);
        if (action is ServiceAction.Start or ServiceAction.Restart)
        {
            AddEnvFile(args, envFile);
        }
        var timeout = action switch
        {
            ServiceAction.Start => StartTimeout,
            ServiceAction.Stop => StopTimeout,
            ServiceAction.Restart => RestartTimeout,
            _ => StatusTimeout,
        };
        return RunAsync<ServiceControlReport>(args, timeout, null, ct);
    }

    /// <summary>
    /// <c>service install --env-file &lt;path&gt; [--name]</c> (Windows, elevated): registers the service, which runs as its
    /// virtual account and starts automatically; the environment file becomes private to Administrators, SYSTEM and
    /// the service. hz-server refuses <c>--json</c> for install, so this reads its plain text: what it did on standard
    /// output, <c>warning: …</c> lines on standard error. It validates the configuration and the seal keys first.
    /// </summary>
    public Task<CliTextResult> ServiceInstallAsync(string envFile, string? serviceName, CancellationToken ct = default)
    {
        var args = WithEnvFile(["service", "install"], envFile);
        AddName(args, serviceName);
        return RunTextAsync(args, CommandTimeout, ct);
    }

    /// <summary>
    /// <c>seal-signing-key &lt;out.asc&gt;</c>: a new origin signing key, written private to <paramref name="outPath"/>, and
    /// its public half next to it (<c>&lt;stem&gt;.public.asc</c>). It never overwrites a file. Standard output is the
    /// fingerprint only (the key opens nothing; it only signs). The path should be absolute: the program resolves a
    /// relative one against the manager's folder.
    /// </summary>
    public Task<CliTextResult> SealSigningKeyAsync(string outPath, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(outPath);
        return RunTextAsync(["seal-signing-key", outPath], CommandTimeout, ct);
    }

    /// <summary><c>seal status [--env-file] --json</c>: fingerprints, expiry and file permissions; it opens nothing.</summary>
    public Task<CliResult<SealStatus>> SealStatusAsync(string? envFile, CancellationToken ct = default)
    {
        var args = new List<string> { "seal", "status" };
        AddEnvFile(args, envFile);
        return RunAsync<SealStatus>(args, CommandTimeout, null, ct);
    }

    /// <summary><c>origin stats [--env-file] --json</c>: counts per seal state, read without changing the database.</summary>
    public Task<CliResult<OriginStatsReport>> OriginStatsAsync(string? envFile, CancellationToken ct = default)
    {
        var args = new List<string> { "origin", "stats" };
        AddEnvFile(args, envFile);
        return RunAsync<OriginStatsReport>(args, CommandTimeout, null, ct);
    }

    /// <summary><c>backup --out &lt;dir&gt; [--env-file] --json</c>: a consistent copy of the embedded database.</summary>
    public Task<CliResult<BackupReport>> BackupAsync(string outDirectory, string? envFile, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(outDirectory);
        var args = new List<string> { "backup", "--out", outDirectory };
        AddEnvFile(args, envFile);
        return RunAsync<BackupReport>(args, TimeSpan.FromMinutes(30), null, ct);
    }

    // ───────────────────────────── config ─────────────────────────────

    /// <summary><c>config describe --json</c>: every variable the server reads (the single source of the list).</summary>
    public Task<CliResult<DescribeReport>> DescribeAsync(CancellationToken ct = default) =>
        RunAsync<DescribeReport>(["config", "describe"], StatusTimeout, null, ct);

    /// <summary><c>config show --env-file --json</c>: values, secrets only as set or not.</summary>
    public Task<CliResult<ShowReport>> ShowAsync(string envFile, CancellationToken ct = default) =>
        RunAsync<ShowReport>(WithEnvFile(["config", "show"], envFile), StatusTimeout, null, ct);

    /// <summary>
    /// <c>config check --env-file [--stdin] --json</c>: the production checks without starting the server. With
    /// <paramref name="proposed"/> it checks the file as it would be after those changes (<c>null</c> value: removed).
    /// An invalid configuration is <see cref="CliOutcome.Rejected"/> with the report.
    /// </summary>
    public Task<CliResult<CheckReport>> CheckAsync(string envFile, IReadOnlyDictionary<string, string?>? proposed = null,
        CancellationToken ct = default)
    {
        var args = WithEnvFile(["config", "check"], envFile);
        string? input = null;
        if (proposed is { Count: > 0 })
        {
            args.Add("--stdin");
            input = MgrJson.ChangesDocument(proposed);
        }
        return RunAsync<CheckReport>(args, CommandTimeout, input, ct);
    }

    /// <summary>
    /// <c>config set --env-file --stdin --json</c>: applies the changes (secrets included) from standard input, rewrites
    /// the file keeping its permissions and records the configuration history (fingerprints only).
    /// </summary>
    public Task<CliResult<WriteReport>> SetAsync(string envFile, IReadOnlyDictionary<string, string?> changes,
        CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(changes);
        if (changes.Count == 0)
        {
            throw new ArgumentException("config set needs at least one change", nameof(changes));
        }
        var args = WithEnvFile(["config", "set"], envFile);
        args.Add("--stdin");
        return RunAsync<WriteReport>(args, CommandTimeout, MgrJson.ChangesDocument(changes), ct);
    }

    /// <summary>
    /// <c>config generate-secret &lt;NAME&gt; --env-file [--replace] --json</c>: the server makes the value and writes it;
    /// it is printed nowhere.
    /// </summary>
    public Task<CliResult<WriteReport>> GenerateSecretAsync(string name, string envFile, bool replace, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        var args = WithEnvFile(["config", "generate-secret", name], envFile);
        if (replace)
        {
            args.Add("--replace");
        }
        return RunAsync<WriteReport>(args, CommandTimeout, null, ct);
    }

    /// <summary><c>config history [--limit] [--env-file] --json</c>.</summary>
    public Task<CliResult<HistoryReport>> HistoryAsync(string? envFile, int? limit = null, CancellationToken ct = default)
    {
        var args = new List<string> { "config", "history" };
        if (limit is { } n)
        {
            args.Add("--limit");
            args.Add(n.ToString(System.Globalization.CultureInfo.InvariantCulture));
        }
        AddEnvFile(args, envFile);
        return RunAsync<HistoryReport>(args, StatusTimeout, null, ct);
    }

    /// <summary><c>config diff &lt;record&gt; [--env-file] --json</c>.</summary>
    public Task<CliResult<DiffReport>> DiffAsync(string record, string? envFile, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(record);
        var args = new List<string> { "config", "diff", record };
        AddEnvFile(args, envFile);
        return RunAsync<DiffReport>(args, StatusTimeout, null, ct);
    }

    /// <summary><c>config restore &lt;record&gt; --env-file --json</c>: non-secret values only.</summary>
    public Task<CliResult<RestoreReport>> RestoreAsync(string record, string envFile, CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(record);
        return RunAsync<RestoreReport>(WithEnvFile(["config", "restore", record], envFile), CommandTimeout, null, ct);
    }

    /// <summary><c>config snapshot [--env-file] --json</c>: records the files and the live settings now.</summary>
    public Task<CliResult<SnapshotReport>> SnapshotAsync(string? envFile, CancellationToken ct = default)
    {
        var args = new List<string> { "config", "snapshot" };
        AddEnvFile(args, envFile);
        return RunAsync<SnapshotReport>(args, CommandTimeout, null, ct);
    }

    // ───────────────────────────── staff ─────────────────────────────

    /// <summary><c>staff list [--env-file] --json</c>.</summary>
    public Task<CliResult<StaffListReport>> StaffListAsync(string? envFile, CancellationToken ct = default)
    {
        var args = new List<string> { "staff", "list" };
        AddEnvFile(args, envFile);
        return RunAsync<StaffListReport>(args, CommandTimeout, null, ct);
    }

    /// <summary><c>staff add &lt;loginId&gt; --role admin|moderator|counselor [--name] [--env-file] --json</c>: the enrollment words, once.</summary>
    public Task<CliResult<StaffWordsReport>> StaffAddAsync(string loginId, StaffRole role, string? displayName, string? envFile,
        CancellationToken ct = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(loginId);
        // Every role is named: a role this build does not spell is refused, never sent as another one.
        var roleArg = role switch
        {
            StaffRole.Admin => "admin",
            StaffRole.Moderator => "moderator",
            StaffRole.Counselor => "counselor",
            _ => throw new ArgumentOutOfRangeException(nameof(role), role, null),
        };
        var args = new List<string> { "staff", "add", loginId, "--role", roleArg };
        if (!string.IsNullOrWhiteSpace(displayName))
        {
            args.Add("--name");
            args.Add(displayName);
        }
        AddEnvFile(args, envFile);
        return RunAsync<StaffWordsReport>(args, CommandTimeout, null, ct);
    }

    /// <summary><c>staff reset &lt;loginId&gt; [--env-file] --json</c>: new enrollment words, once; every passkey of the account is removed and its sessions end.</summary>
    public Task<CliResult<StaffWordsReport>> StaffResetAsync(string loginId, string? envFile, CancellationToken ct = default) =>
        RunAsync<StaffWordsReport>(StaffArgs("reset", loginId, envFile), CommandTimeout, null, ct);

    public Task<CliResult<StaffChangeReport>> StaffDisableAsync(string loginId, string? envFile, CancellationToken ct = default) =>
        RunAsync<StaffChangeReport>(StaffArgs("disable", loginId, envFile), CommandTimeout, null, ct);

    public Task<CliResult<StaffChangeReport>> StaffEnableAsync(string loginId, string? envFile, CancellationToken ct = default) =>
        RunAsync<StaffChangeReport>(StaffArgs("enable", loginId, envFile), CommandTimeout, null, ct);

    /// <summary><c>staff representative &lt;loginId&gt; [--clear]</c>: marks (or unmarks) the representative's ADMIN account.</summary>
    public Task<CliResult<StaffChangeReport>> StaffRepresentativeAsync(string loginId, bool clear, string? envFile,
        CancellationToken ct = default)
    {
        var args = StaffArgs("representative", loginId, envFile);
        if (clear)
        {
            args.Add("--clear");
        }
        return RunAsync<StaffChangeReport>(args, CommandTimeout, null, ct);
    }

    // ───────────────────────────── plumbing ─────────────────────────────

    private static List<string> StaffArgs(string action, string loginId, string? envFile)
    {
        ArgumentException.ThrowIfNullOrEmpty(loginId);
        var args = new List<string> { "staff", action, loginId };
        AddEnvFile(args, envFile);
        return args;
    }

    private static List<string> WithEnvFile(List<string> args, string envFile)
    {
        ArgumentException.ThrowIfNullOrEmpty(envFile);
        AddEnvFile(args, envFile);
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

    private static void AddEnvFile(List<string> args, string? envFile)
    {
        if (!string.IsNullOrWhiteSpace(envFile))
        {
            args.Add("--env-file");
            args.Add(envFile.Trim());
        }
    }

    private async Task<CliResult<T>> RunAsync<T>(List<string> args, TimeSpan timeout, string? standardInput, CancellationToken ct)
        where T : class
    {
        var program = _program();
        if (program is null)
        {
            return CliResult<T>.Missing(ToolLocator.ExecutableName(ToolLocator.ServerProgram));
        }
        args.Add("--json");
        var request = new ProcessRequest(program, args)
        {
            Timeout = timeout,
            StandardInput = standardInput,
        };
        var result = await _runner.RunAsync(request, ct).ConfigureAwait(false);
        return CliResult<T>.From(result, ToolLocator.ServerProgram);
    }

    /// <summary>A command without <c>--json</c> (its plain text is read by <see cref="CliTextResult"/>).</summary>
    private async Task<CliTextResult> RunTextAsync(List<string> args, TimeSpan timeout, CancellationToken ct)
    {
        var program = _program();
        if (program is null)
        {
            return CliTextResult.Missing(ToolLocator.ExecutableName(ToolLocator.ServerProgram));
        }
        var request = new ProcessRequest(program, args) { Timeout = timeout };
        var result = await _runner.RunAsync(request, ct).ConfigureAwait(false);
        return CliTextResult.From(result, ToolLocator.ServerProgram);
    }
}
