using System.Diagnostics;
using System.Text;
using Hz46.Mgr.Core.Logs;

namespace Hz46.Mgr.Core.Trial;

/// <summary>
/// How the trial run starts hz-server. <see cref="Environment"/> holds the environment file's values, secrets included:
/// it goes to the child process only and <see cref="ToString"/> never prints it.
/// </summary>
public sealed class TrialStartInfo
{
    public required string FileName { get; init; }

    public required IReadOnlyList<string> Arguments { get; init; }

    public required string WorkingDirectory { get; init; }

    /// <summary>Variables set in the child (over the manager's own environment).</summary>
    public required IReadOnlyDictionary<string, string> Environment { get; init; }

    /// <summary>Variables removed from the inherited environment.</summary>
    public required IReadOnlyCollection<string> Removed { get; init; }

    public override string ToString() => $"{FileName} {string.Join(' ', Arguments)} (in {WorkingDirectory}, {Environment.Count} variables)";
}

/// <summary>
/// The environment of a trial run: what the Windows service would see (the environment file plus the service defaults),
/// except that the logs come to the window instead of the log folder.
/// </summary>
public static class TrialEnvironment
{
    /// <summary>
    /// The default the service adds for the live-settings override file (crates/hz-server/src/service.rs,
    /// <c>SERVICE_DEFAULTS</c>), so a trial reads the same live settings as the service.
    /// </summary>
    public static readonly KeyValuePair<string, string> OverrideDefault = new("HZ_SETTINGS_OVERRIDE_PATH", "data/.settings.override.json");

    /// <summary>The log folder variable: removed, so the trial writes its log to standard output (shown in the window).</summary>
    public const string LogDirVariable = "HZ_LOG_DIR";

    /// <param name="fileEntries">The environment file's entries.</param>
    /// <param name="inherited">The manager's own environment (names only matter here).</param>
    /// <param name="knownVariables">Every variable hz-server reads (<c>config describe</c>); an inherited one is removed
    /// so the trial sees what the service sees. Without the list, inherited <c>HZ_*</c> variables are removed.</param>
    public static (Dictionary<string, string> Set, List<string> Removed) Build(
        IReadOnlyList<KeyValuePair<string, string>> fileEntries,
        IEnumerable<string> inherited,
        IReadOnlyCollection<string>? knownVariables)
    {
        ArgumentNullException.ThrowIfNull(fileEntries);
        ArgumentNullException.ThrowIfNull(inherited);
        var set = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var (key, value) in fileEntries)
        {
            set[key] = value;
        }
        if (!set.ContainsKey(OverrideDefault.Key))
        {
            set[OverrideDefault.Key] = OverrideDefault.Value;
        }
        set.Remove(LogDirVariable);

        var known = knownVariables is { Count: > 0 } ? new HashSet<string>(knownVariables, StringComparer.OrdinalIgnoreCase) : null;
        var removed = new List<string>();
        foreach (var name in inherited)
        {
            if (set.ContainsKey(name))
            {
                continue;
            }
            var read = known?.Contains(name) ?? name.StartsWith("HZ_", StringComparison.OrdinalIgnoreCase);
            if (read || string.Equals(name, LogDirVariable, StringComparison.OrdinalIgnoreCase))
            {
                removed.Add(name);
            }
        }
        return (set, removed);
    }
}

/// <summary>A running trial process.</summary>
public interface ITrialProcess : IDisposable
{
    int ProcessId { get; }

    bool HasExited { get; }

    int? ExitCode { get; }

    /// <summary>A line of standard output or error (raised on a worker thread).</summary>
    event EventHandler<string>? LineReceived;

    /// <summary>The process ended (raised on a worker thread).</summary>
    event EventHandler? Exited;

    /// <summary>Starts delivering <see cref="LineReceived"/> (called once the handlers are attached, so no line is lost).</summary>
    void BeginOutput();

    /// <summary>Asks the server to shut down (Ctrl+C, so it drains its connections) and ends it after <paramref name="grace"/>.</summary>
    Task StopAsync(TimeSpan grace, CancellationToken ct = default);

    /// <summary>Ends it at once.</summary>
    void Kill();
}

public interface ITrialProcessFactory
{
    /// <summary>Starts the process; throws when it cannot.</summary>
    ITrialProcess Start(TrialStartInfo info);
}

/// <summary>
/// What only Windows can do for the trial (implemented by the app): put the child in a job object that ends it when the
/// manager's last handle closes (the manager exits or crashes), and send it Ctrl+C.
/// </summary>
public interface IProcessContainment
{
    /// <summary>Ties <paramref name="process"/> to the manager's lifetime.</summary>
    void Contain(Process process);

    /// <summary>Sends Ctrl+C to the process's console; <c>false</c> when that was not possible.</summary>
    bool RequestInterrupt(int processId);
}

/// <summary><see cref="ITrialProcessFactory"/> over <see cref="Process"/>.</summary>
public sealed class SystemTrialProcessFactory : ITrialProcessFactory
{
    private readonly IProcessContainment _containment;

    public SystemTrialProcessFactory(IProcessContainment containment)
    {
        _containment = containment ?? throw new ArgumentNullException(nameof(containment));
    }

    public ITrialProcess Start(TrialStartInfo info)
    {
        ArgumentNullException.ThrowIfNull(info);
        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        var start = new ProcessStartInfo(info.FileName)
        {
            UseShellExecute = false,
            // Its own hidden console: Ctrl+C can reach it without reaching the manager.
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = utf8,
            StandardErrorEncoding = utf8,
            WorkingDirectory = info.WorkingDirectory,
        };
        foreach (var argument in info.Arguments)
        {
            start.ArgumentList.Add(argument);
        }
        foreach (var name in info.Removed)
        {
            start.Environment.Remove(name);
        }
        foreach (var (name, value) in info.Environment)
        {
            start.Environment[name] = value;
        }
        var process = new Process { StartInfo = start, EnableRaisingEvents = true };
        if (!process.Start())
        {
            process.Dispose();
            throw new InvalidOperationException("hz-server did not start");
        }
        try
        {
            _containment.Contain(process);
        }
        catch
        {
            // A trial that could outlive the manager is not started.
            try
            {
                process.Kill(entireProcessTree: true);
            }
            catch (InvalidOperationException)
            {
            }
            process.Dispose();
            throw;
        }
        return new SystemTrialProcess(process, _containment);
    }

    private sealed class SystemTrialProcess : ITrialProcess
    {
        private readonly Process _process;
        private readonly IProcessContainment _containment;
        private readonly TaskCompletionSource _exited = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public SystemTrialProcess(Process process, IProcessContainment containment)
        {
            _process = process;
            _containment = containment;
            ProcessId = process.Id;
            process.OutputDataReceived += (_, e) => Forward(e.Data);
            process.ErrorDataReceived += (_, e) => Forward(e.Data);
            process.Exited += (_, _) =>
            {
                _exited.TrySetResult();
                Exited?.Invoke(this, EventArgs.Empty);
            };
            process.StandardInput.Close();
            if (process.HasExited)
            {
                _exited.TrySetResult();
            }
        }

        private int _reading;

        public void BeginOutput()
        {
            if (Interlocked.Exchange(ref _reading, 1) == 0)
            {
                _process.BeginOutputReadLine();
                _process.BeginErrorReadLine();
            }
        }

        public int ProcessId { get; }

        public bool HasExited => _exited.Task.IsCompleted;

        public int? ExitCode => HasExited ? SafeExitCode() : null;

        public event EventHandler<string>? LineReceived;

        public event EventHandler? Exited;

        public async Task StopAsync(TimeSpan grace, CancellationToken ct = default)
        {
            if (HasExited)
            {
                return;
            }
            if (_containment.RequestInterrupt(ProcessId))
            {
                try
                {
                    await _exited.Task.WaitAsync(grace, ct).ConfigureAwait(false);
                    return;
                }
                catch (TimeoutException)
                {
                }
            }
            Kill();
            try
            {
                await _exited.Task.WaitAsync(TimeSpan.FromSeconds(10), ct).ConfigureAwait(false);
            }
            catch (TimeoutException)
            {
                // The process is being ended; its Exited event follows.
            }
        }

        public void Kill()
        {
            try
            {
                _process.Kill(entireProcessTree: true);
            }
            catch (InvalidOperationException)
            {
            }
            catch (System.ComponentModel.Win32Exception)
            {
            }
        }

        public void Dispose()
        {
            if (!HasExited)
            {
                Kill();
            }
            _process.Dispose();
        }

        private void Forward(string? line)
        {
            if (line is not null)
            {
                LineReceived?.Invoke(this, line);
            }
        }

        private int? SafeExitCode()
        {
            try
            {
                return _process.ExitCode;
            }
            catch (InvalidOperationException)
            {
                return null;
            }
        }
    }
}

/// <summary>Where the trial run is.</summary>
public enum TrialState
{
    Idle,
    Running,
    Stopping,
    Exited,
}

/// <summary>
/// The trial run ("run in this window"): hz-server started as a child of the manager with the environment file's
/// values, its output kept in memory for the Logs page (bounded), ended when the operator stops it or the manager
/// closes (the job object ends it even if the manager crashes). One at a time.
/// </summary>
public sealed class TrialRunService : IDisposable
{
    /// <summary>Lines of output kept.</summary>
    public const int MaxLines = 5000;

    /// <summary>How long a stop waits for the server to drain before ending it (its own bound is about 30 s).</summary>
    public static readonly TimeSpan StopGrace = TimeSpan.FromSeconds(45);

    private readonly ITrialProcessFactory _factory;
    private readonly object _gate = new();
    private readonly LinkedList<LogLine> _lines = new();
    private ITrialProcess? _process;
    private LogLevel _lastLevel = LogLevel.None;

    public TrialRunService(ITrialProcessFactory factory)
    {
        _factory = factory ?? throw new ArgumentNullException(nameof(factory));
    }

    public TrialState State { get; private set; } = TrialState.Idle;

    public int? ProcessId => _process?.ProcessId;

    public int? ExitCode { get; private set; }

    /// <summary>The environment file the current (or last) trial used.</summary>
    public string? EnvFile { get; private set; }

    public bool IsRunning => State is TrialState.Running or TrialState.Stopping;

    /// <summary>The state changed (raised on any thread).</summary>
    public event EventHandler? StateChanged;

    /// <summary>New output arrived (raised on a worker thread; read <see cref="Snapshot"/>).</summary>
    public event EventHandler? OutputChanged;

    /// <summary>The kept output, oldest first.</summary>
    public IReadOnlyList<LogLine> Snapshot()
    {
        lock (_gate)
        {
            return [.. _lines];
        }
    }

    /// <summary>
    /// Starts hz-server with the environment file at <paramref name="envFile"/>. The caller has checked that the service
    /// is not running and nothing answers on its address.
    /// </summary>
    /// <exception cref="EnvFileException">The file is not a valid environment file.</exception>
    /// <exception cref="IOException">The file cannot be read.</exception>
    /// <exception cref="UnauthorizedAccessException">The file is private and the manager is not elevated.</exception>
    public void Start(string serverProgram, string envFile, IReadOnlyCollection<string>? knownVariables)
    {
        ArgumentException.ThrowIfNullOrEmpty(serverProgram);
        ArgumentException.ThrowIfNullOrEmpty(envFile);
        if (IsRunning)
        {
            throw new InvalidOperationException("a trial run is already running");
        }
        var path = Path.GetFullPath(envFile);
        var entries = Trial.EnvFile.Parse(File.ReadAllText(path));
        var inherited = System.Environment.GetEnvironmentVariables().Keys.Cast<object>().Select(k => k.ToString() ?? string.Empty);
        var (set, removed) = TrialEnvironment.Build(entries, inherited, knownVariables);
        var info = new TrialStartInfo
        {
            FileName = serverProgram,
            Arguments = ["serve"],
            WorkingDirectory = Path.GetDirectoryName(path) ?? System.Environment.CurrentDirectory,
            Environment = set,
            Removed = removed,
        };

        lock (_gate)
        {
            _lines.Clear();
            _lastLevel = LogLevel.None;
        }
        if (_process is { } previous)
        {
            previous.LineReceived -= OnLine;
            previous.Exited -= OnExited;
            previous.Dispose();
            _process = null;
        }
        var process = _factory.Start(info);
        _process = process;
        EnvFile = path;
        ExitCode = null;
        process.LineReceived += OnLine;
        process.Exited += OnExited;
        process.BeginOutput();
        SetState(process.HasExited ? TrialState.Exited : TrialState.Running);
        if (process.HasExited)
        {
            ExitCode = process.ExitCode;
        }
        OutputChanged?.Invoke(this, EventArgs.Empty);
    }

    /// <summary>Asks the trial server to stop (it drains first) and ends it after <see cref="StopGrace"/>.</summary>
    public async Task StopAsync(CancellationToken ct = default)
    {
        if (_process is not { HasExited: false } process)
        {
            return;
        }
        SetState(TrialState.Stopping);
        await process.StopAsync(StopGrace, ct).ConfigureAwait(false);
    }

    public void Dispose()
    {
        if (_process is { } process)
        {
            process.LineReceived -= OnLine;
            process.Exited -= OnExited;
            process.Dispose();
            _process = null;
        }
    }

    private void OnLine(object? sender, string line)
    {
        lock (_gate)
        {
            var parsed = LogLine.Parse(line, _lastLevel);
            _lastLevel = parsed.Level;
            _lines.AddLast(parsed);
            while (_lines.Count > MaxLines)
            {
                _lines.RemoveFirst();
            }
        }
        OutputChanged?.Invoke(this, EventArgs.Empty);
    }

    private void OnExited(object? sender, EventArgs e)
    {
        ExitCode = (sender as ITrialProcess)?.ExitCode;
        SetState(TrialState.Exited);
    }

    private void SetState(TrialState state)
    {
        State = state;
        StateChanged?.Invoke(this, EventArgs.Empty);
    }
}
