using Hz46.Unseal.Core.Processes;
using Hz46.Unseal.Core.Services;
using Hz46.Unseal.Core.ViewModels;

namespace Hz46.Tests.Unseal;

/// <summary>A runner that answers each request with a handler (and records every request).</summary>
internal sealed class ScriptedRunner : IProcessRunner
{
    private readonly Func<ProcessRequest, ProcessResult> _handler;

    public ScriptedRunner(Func<ProcessRequest, ProcessResult> handler)
    {
        _handler = handler;
    }

    public List<ProcessRequest> Requests { get; } = [];

    /// <summary>Awaited before a request is answered (a test holds a run "in progress" with it).</summary>
    public Func<ProcessRequest, Task>? Gate { get; set; }

    /// <summary>Answer on a thread-pool thread, the way a real process run completes.</summary>
    public bool CompleteOnThreadPool { get; set; }

    public async Task<ProcessResult> RunAsync(ProcessRequest request, CancellationToken cancellationToken = default)
    {
        lock (Requests)
        {
            Requests.Add(request);
        }
        if (Gate is { } gate)
        {
            await gate(request).ConfigureAwait(false);
        }
        if (CompleteOnThreadPool)
        {
            return await Task.Run(() => _handler(request)).ConfigureAwait(false);
        }
        return _handler(request);
    }

    public static ProcessResult Ok(string stdout = "", string stderr = "") =>
        new() { ExitCode = 0, StandardOutput = stdout, StandardError = stderr };

    public static ProcessResult Exit(int code, string stdout = "", string stderr = "") =>
        new() { ExitCode = code, StandardOutput = stdout, StandardError = stderr };
}

internal sealed class FakePickers : IUnsealPickers
{
    public Dictionary<PickedFile, Queue<string?>> Files { get; } = new()
    {
        [PickedFile.SecretKey] = new(),
        [PickedFile.SignerKey] = new(),
        [PickedFile.Bundle] = new(),
    };

    public Dictionary<PickedFolder, Queue<string?>> Folders { get; } = new()
    {
        [PickedFolder.Results] = new(),
        [PickedFolder.KeyDrive] = new(),
        [PickedFolder.BackupDrive] = new(),
    };

    public Task<string?> PickFileAsync(PickedFile kind) =>
        Task.FromResult(Files[kind].Count > 0 ? Files[kind].Dequeue() : null);

    public Task<string?> PickFolderAsync(PickedFolder kind) =>
        Task.FromResult(Folders[kind].Count > 0 ? Folders[kind].Dequeue() : null);
}

/// <summary>A step's password field(s), as the view's adapter over its <c>PasswordBox</c>es: reading clears them.</summary>
internal sealed class FakePassphraseEntry : IPassphraseEntry
{
    public FakePassphraseEntry(string passphrase, string? repeat = null)
    {
        Passphrase = passphrase;
        Repeat = repeat;
    }

    public string Passphrase { get; private set; }

    public string? Repeat { get; private set; }

    public int Reads { get; private set; }

    public PassphraseInput Take()
    {
        Reads++;
        var input = new PassphraseInput(Passphrase, Repeat);
        Passphrase = string.Empty;
        Repeat = Repeat is null ? null : string.Empty;
        return input;
    }
}

internal sealed class FakeDialogs : IUnsealDialogs
{
    public bool Answer { get; set; } = true;

    public List<string> Asked { get; } = [];

    public List<string> Alerts { get; } = [];

    public Task<bool> ConfirmAsync(string title, string message, string accept, string cancel)
    {
        Asked.Add(title);
        return Task.FromResult(Answer);
    }

    public Task AlertAsync(string title, string message, string close)
    {
        Alerts.Add(title + ": " + message);
        return Task.CompletedTask;
    }
}

/// <summary>
/// A one-thread SynchronizationContext with a message pump, like the UI thread: work posted to it runs on that thread
/// only, so a test can tell whether a continuation came back to it.
/// </summary>
internal sealed class UiThreadContext : SynchronizationContext, IDisposable
{
    private readonly System.Collections.Concurrent.BlockingCollection<(SendOrPostCallback, object?)> _queue = new();
    private readonly Thread _thread;

    public UiThreadContext()
    {
        _thread = new Thread(() =>
        {
            SetSynchronizationContext(this);
            foreach (var (callback, state) in _queue.GetConsumingEnumerable())
            {
                callback(state);
            }
        }) { IsBackground = true };
        _thread.Start();
    }

    public int ThreadId => _thread.ManagedThreadId;

    public override void Post(SendOrPostCallback d, object? state) => _queue.Add((d, state));

    /// <summary>Runs <paramref name="work"/> on the context's thread and waits for it.</summary>
    public Task RunAsync(Func<Task> work)
    {
        var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Post(async _ =>
        {
            try
            {
                await work();
                done.SetResult();
            }
            catch (Exception ex)
            {
                done.SetException(ex);
            }
        }, null);
        return done.Task;
    }

    public void Dispose() => _queue.CompleteAdding();
}

internal sealed class FakeShell : IShellLauncher
{
    public List<string> Opened { get; } = [];

    public void OpenFolder(string path) => Opened.Add(path);
}

internal sealed class FakeNetwork : INetworkProbe
{
    public bool Connected { get; set; }

    public bool IsConnected() => Connected;
}

/// <summary>A folder under the test's temporary directory, removed at the end.</summary>
internal sealed class TempFolder : IDisposable
{
    public TempFolder()
    {
        Path = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "hz46-unseal-tests-" + Guid.NewGuid().ToString("N")[..8]);
        Directory.CreateDirectory(Path);
    }

    public string Path { get; }

    public string Combine(params string[] parts) => System.IO.Path.Combine([Path, .. parts]);

    public void Dispose()
    {
        try
        {
            Directory.Delete(Path, recursive: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // A child process may still hold a file for a moment; the OS cleans the temporary folder.
        }
    }
}

/// <summary>hz-unseal envelopes as the Rust side prints them (crates/hz-unseal/src/report.rs).</summary>
internal static class Envelopes
{
    public static string Ok(string command, string result, string warnings = "[]") =>
        $$"""{"command":"{{command}}","ok":true,"result":{{result}},"schema":"hz-unseal-v3","version":"1.0.0","warnings":{{warnings}}}""";

    public static string Failed(string command, string code, string message, string? path = null, string? result = null) =>
        $$"""{"command":"{{command}}","error":{"code":"{{code}}","message":"{{message}}","path":{{(path is null ? "null" : "\"" + path.Replace("\\", "\\\\") + "\"")}}},"ok":false{{(result is null ? "" : ",\"result\":" + result)}},"schema":"hz-unseal-v3","version":"1.0.0"}""";

    /// <summary>The formats of the pure post-quantum v4 seal (pinned in crates/hz-unseal/tests/cli.rs too).</summary>
    public const string Formats = """["46hz-origin-v4","46hz-copy-v3","46hz-text-v3"]""";

    public const string SelfTest = """{"bundle":true,"formats":["46hz-origin-v4","46hz-copy-v3","46hz-text-v3"],"transferCopy":true}""";
}
