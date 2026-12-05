using System.Xml.Linq;
using Hz46.Mgr.Core.Machine;
using Hz46.Mgr.Core.Processes;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.Trial;

namespace Hz46.Tests.Manager;

/// <summary>
/// A scripted <see cref="IProcessRunner"/>: each rule answers the runs whose arguments start with its prefix (the
/// latest matching rule wins); every run is recorded, standard input included, so tests can check where a secret went.
/// </summary>
internal sealed class FakeProcessRunner : IProcessRunner
{
    private readonly List<(string[] Prefix, Func<ProcessRequest, ProcessResult> Answer)> _rules = [];

    public List<ProcessRequest> Runs { get; } = [];

    public FakeProcessRunner On(string[] prefix, ProcessResult result) => On(prefix, _ => result);

    public FakeProcessRunner On(string[] prefix, Func<ProcessRequest, ProcessResult> answer)
    {
        _rules.Add((prefix, answer));
        return this;
    }

    public FakeProcessRunner OnJson(string[] prefix, string json, int exitCode = 0) => On(prefix, Ok(json, exitCode));

    public Task<ProcessResult> RunAsync(ProcessRequest request, CancellationToken cancellationToken = default)
    {
        Runs.Add(request);
        for (var i = _rules.Count - 1; i >= 0; i--)
        {
            var (prefix, answer) = _rules[i];
            if (request.Arguments.Count >= prefix.Length && prefix.SequenceEqual(request.Arguments.Take(prefix.Length)))
            {
                return Task.FromResult(answer(request));
            }
        }
        return Task.FromResult(Error(2, "hz-server: unexpected command in the test\nusage: hz-server ..."));
    }

    /// <summary>The runs whose arguments start with <paramref name="prefix"/>.</summary>
    public IEnumerable<ProcessRequest> RunsOf(params string[] prefix) =>
        Runs.Where(r => r.Arguments.Count >= prefix.Length && prefix.SequenceEqual(r.Arguments.Take(prefix.Length)));

    public static ProcessResult Ok(string stdout, int exitCode = 0) =>
        new() { ExitCode = exitCode, StandardOutput = stdout, StandardError = string.Empty };

    public static ProcessResult Error(int exitCode, string stderr) =>
        new() { ExitCode = exitCode, StandardOutput = string.Empty, StandardError = stderr };
}

/// <summary>The manager's real English strings, read from the linked <c>Resources.resw</c>.</summary>
internal sealed class ReswText : IMgrText
{
    private static readonly Lazy<IReadOnlyDictionary<string, string>> Entries = new(Load);

    public static IReadOnlyDictionary<string, string> All => Entries.Value;

    public static string ReswPath => Path.Combine(AppContext.BaseDirectory, "Fixtures", "Mgr", "Resources.resw");

    public string Get(string key) => Entries.Value.TryGetValue(key, out var value) ? value : throw new KeyNotFoundException(key);

    private static IReadOnlyDictionary<string, string> Load()
    {
        var document = XDocument.Load(ReswPath);
        var entries = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var data in document.Root!.Elements("data"))
        {
            entries.Add((string)data.Attribute("name")!, (string?)data.Element("value") ?? string.Empty);
        }
        return entries;
    }
}

internal sealed class FakeDialogs : IMgrDialogs
{
    public bool Answer { get; set; } = true;

    public List<string> Confirmations { get; } = [];

    public List<string> Alerts { get; } = [];

    public Task<bool> ConfirmAsync(string title, string message, string accept, string cancel)
    {
        Confirmations.Add(title + "|" + message);
        return Task.FromResult(Answer);
    }

    public Task AlertAsync(string title, string message, string close)
    {
        Alerts.Add(title + "|" + message);
        return Task.CompletedTask;
    }

    /// <summary>What was shown once (sign-in words): the dialog's title and the value.</summary>
    public List<(string Title, string Value)> ShownOnce { get; } = [];

    public Task ShowOnceAsync(string title, string message, string value, string close)
    {
        ShownOnce.Add((title, value));
        return Task.CompletedTask;
    }
}

internal sealed class FakeShell : IShellLauncher
{
    public List<string> Folders { get; } = [];

    public List<string> Urls { get; } = [];

    public void OpenFolder(string path) => Folders.Add(path);

    public void OpenLocalUrl(string url) => Urls.Add(url);

    public void OpenConsoleUrl(string url) => Urls.Add(url);
}

internal sealed class ImmediateUi : IUiDispatcher
{
    public void Post(Action action) => action();
}

internal sealed class FakeNavigator : IMgrNavigator
{
    public List<string> Pages { get; } = [];

    public void Navigate(string page) => Pages.Add(page);
}

internal sealed class FakeClock : IClockSyncChecker
{
    public ClockSyncReport Report { get; set; } = new() { State = ClockSyncState.Synchronized, Source = "time.windows.com,0x9" };

    public Task<ClockSyncReport> CheckAsync(CancellationToken ct = default) => Task.FromResult(Report);
}

internal sealed class FakeDisk : IDiskSpaceProbe
{
    public DiskSpaceReport? Report { get; set; } = new() { Drive = @"C:\", FreeBytes = 200L * 1024 * 1024 * 1024, TotalBytes = 500L * 1024 * 1024 * 1024 };

    public List<string> Probed { get; } = [];

    public DiskSpaceReport? Probe(string path)
    {
        Probed.Add(path);
        return Report;
    }
}

internal sealed class MemoryPreferences : IPreferencesStore
{
    public MgrPreferences Current { get; } = new();

    public int Saves { get; private set; }

    public void Save() => Saves++;
}

internal sealed class FakeTrialProcess : ITrialProcess
{
    public FakeTrialProcess(TrialStartInfo info)
    {
        Info = info;
    }

    public TrialStartInfo Info { get; }

    public int ProcessId => 4242;

    public bool HasExited { get; private set; }

    public int? ExitCode { get; private set; }

    public bool Reading { get; private set; }

    public bool StopRequested { get; private set; }

    public bool Disposed { get; private set; }

    public event EventHandler<string>? LineReceived;

    public event EventHandler? Exited;

    public void BeginOutput() => Reading = true;

    public void Emit(string line) => LineReceived?.Invoke(this, line);

    public void Exit(int code)
    {
        HasExited = true;
        ExitCode = code;
        Exited?.Invoke(this, EventArgs.Empty);
    }

    public Task StopAsync(TimeSpan grace, CancellationToken ct = default)
    {
        StopRequested = true;
        Exit(0);
        return Task.CompletedTask;
    }

    public void Kill() => Exit(1);

    public void Dispose() => Disposed = true;
}

internal sealed class FakeTrialFactory : ITrialProcessFactory
{
    public List<FakeTrialProcess> Started { get; } = [];

    public ITrialProcess Start(TrialStartInfo info)
    {
        var process = new FakeTrialProcess(info);
        Started.Add(process);
        return process;
    }
}

/// <summary>Realistic documents, shaped like the Rust structs print them (camelCase, pretty-printed).</summary>
internal static class Docs
{
    public const string Server = @"C:\46Hz\hz-server.exe";
    public const string Indexer = @"C:\46Hz\hz-indexer.exe";

    public static string ManageStatus(string state = "running", bool installed = true, string? envFile = @"C:\46Hz\hz-server.env",
        bool healthOk = true, string runningVersion = "1.0.0", string version = "1.0.0", string warnings = "[]",
        string? logDir = @"C:\46Hz\logs", string? todayLog = @"C:\46Hz\logs\hz-server.2026-11-16.log",
        string? environment = "production") => $$"""
        {
          "program": "hz-server",
          "version": "{{version}}",
          "service": {
            "name": "hz-server",
            "supported": true,
            "installed": {{(installed ? "true" : "false")}},
            "state": {{(installed ? $"\"{state}\"" : "null")}},
            "processId": {{(installed && state == "running" ? "5120" : "null")}},
            "account": {{(installed ? "\"NT SERVICE\\\\hz-server\"" : "null")}},
            "displayName": {{(installed ? "\"46Hz server (hz-server)\"" : "null")}},
            "startType": {{(installed ? "\"auto\"" : "null")}},
            "commandLine": null,
            "exitCode": {{(installed ? "0" : "null")}},
            "serviceExitCode": null,
            "error": null
          },
          "envFile": {{Str(envFile)}},
          "environment": {{Str(environment)}},
          "configError": null,
          "health": {
            "url": "http://127.0.0.1:8787/api/v1/health",
            "ok": {{(healthOk ? "true" : "false")}},
            "status": {{(healthOk ? "\"ok\"" : "null")}},
            "version": {{(healthOk ? $"\"{runningVersion}\"" : "null")}},
            "serverId": "kr-1",
            "dbEngine": {{(healthOk ? "\"sqlite\"" : "null")}},
            "schemaVersion": {{(healthOk ? "11" : "null")}},
            "uptimeSeconds": {{(healthOk ? "93784" : "null")}},
            "latencyMs": {{(healthOk ? "4" : "null")}},
            "error": {{(healthOk ? "null" : "\"connection refused\"")}}
          },
          "logDir": {{Str(logDir)}},
          "todayLog": {{Str(todayLog)}},
          "configHistoryDir": "C:\\46Hz\\data\\config-history",
          "warnings": {{warnings}}
        }
        """;

    public const string CheckValid = """
        {
          "envFile": "C:\\46Hz\\hz-server.env",
          "environment": "production",
          "valid": true,
          "errors": [],
          "warnings": [],
          "proposed": []
        }
        """;

    public const string CheckInvalid = """
        {
          "envFile": "C:\\46Hz\\hz-server.env",
          "environment": "production",
          "valid": false,
          "errors": [
            { "variable": "HZ_MIGRATION_CODE_PEPPER", "code": "INVALID", "message": "HZ_MIGRATION_CODE_PEPPER is required in production" }
          ],
          "warnings": [
            { "variable": null, "code": "ENV_FILE_READABLE", "message": "other users can read the environment file" }
          ],
          "proposed": []
        }
        """;

    public static string OriginStats(long failed30 = 0, long failed24 = 0, long noAddress30 = 0, long noAddress24 = 0,
        bool sealConfigured = true, string? sealError = null, bool expiresSoon = false,
        long pendingLetters = 0, long pendingReplies = 0, long pendingComments = 0)
    {
        var seal = sealConfigured && sealError is null
            ? "{ \"signerFingerprint\": \"" + new string('A', 40) + "\", \"recipients\": [{ \"fingerprint\": \"" + new string('B', 40)
                + "\", \"expiresAt\": \"2026-12-01T00:00:00Z\", \"expiresSoon\": " + (expiresSoon ? "true" : "false") + " }] }"
            : "null";
        var newestFailed = failed30 > 0 ? "\"2026-11-15T22:10:00.000Z\"" : "null";
        var pendingTotal = pendingLetters + pendingReplies + pendingComments;
        return $$"""
            {
              "generatedAt": "2026-11-16T03:00:00.000Z",
              "retentionMonths": 3,
              "counts": [
                { "sealState": "SEALED", "last24Hours": 12, "last30Days": 340, "allTime": 1200 },
                { "sealState": "NO_KEY", "last24Hours": 0, "last30Days": 0, "allTime": 0 },
                { "sealState": "NO_ADDRESS", "last24Hours": {{noAddress24}}, "last30Days": {{noAddress30}}, "allTime": {{noAddress30}} },
                { "sealState": "FAILED", "last24Hours": {{failed24}}, "last30Days": {{failed30}}, "allTime": {{failed30}} }
              ],
              "newestFailedAt": {{newestFailed}},
              "seal": {{seal}},
              "sealError": {{Str(sealError)}},
              "pendingMasking": { "letters": {{pendingLetters}}, "replies": {{pendingReplies}}, "comments": {{pendingComments}}, "total": {{pendingTotal}} }
            }
            """;
    }

    /// <summary><c>staff list --json</c> of accounts with active or absent sign-in words (not waiting for first sign-in).</summary>
    public static string StaffList(params (string LoginId, string Role, string Status, bool HasWords)[] accounts) =>
        StaffListWith([.. accounts.Select(a => (a.LoginId, a.Role, a.Status, a.HasWords, (string?)null))]);

    /// <summary><c>staff list --json</c>, each account with whether it has sign-in words and the expiry of unused words (or none).</summary>
    public static string StaffListWith(params (string LoginId, string Role, string Status, bool HasWords, string? EnrollmentExpiresAt)[] accounts) =>
        "{ \"accounts\": [" + string.Join(",", accounts.Select(a => $$"""
            {
              "loginId": "{{a.LoginId}}",
              "displayName": "{{a.LoginId}}",
              "role": "{{a.Role}}",
              "status": "{{a.Status}}",
              "representative": false,
              "devSeeded": false,
              "hasWords": {{(a.HasWords ? "true" : "false")}},
              "enrollmentPending": {{(a.HasWords && a.EnrollmentExpiresAt is not null ? "true" : "false")}},
              "enrollmentExpiresAt": {{(a.HasWords && a.EnrollmentExpiresAt is { } at ? "\"" + at + "\"" : "null")}},
              "createdAt": "2026-11-15T01:00:00.000Z",
              "lastLoginAt": null
            }
            """)) + "] }";

    public static string IndexerStatus(bool installed = false, string state = "stopped") => $$"""
        {
          "program": "hz-indexer",
          "version": "1.0.0",
          "service": {
            "name": "hz-indexer",
            "supported": true,
            "installed": {{(installed ? "true" : "false")}},
            "state": {{(installed ? $"\"{state}\"" : "null")}},
            "processId": null,
            "account": null,
            "displayName": null,
            "startType": null,
            "commandLine": null,
            "exitCode": null,
            "serviceExitCode": null,
            "error": null
          },
          "config": "C:\\46Hz\\indexer.toml",
          "configExists": false,
          "configError": null,
          "bind": "127.0.0.1:4647",
          "health": {
            "url": "http://127.0.0.1:4647/api/v1/health",
            "ok": false,
            "httpStatus": null,
            "body": null,
            "error": "connection refused"
          },
          "logDir": null,
          "todayLog": null,
          "configHistoryDir": "C:\\46Hz\\config-history",
          "warnings": []
        }
        """;

    private static string Str(string? value) =>
        value is null ? "null" : "\"" + value.Replace("\\", "\\\\", StringComparison.Ordinal).Replace("\"", "\\\"", StringComparison.Ordinal) + "\"";
}
