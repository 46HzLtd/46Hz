using System.Diagnostics;
using System.Text;

namespace Hz46.Unseal.Core.Processes;

// The same runner as the server manager's (apps/native/mgr/Core/Processes/ProcessRunner.cs): keep the two in step.

/// <summary>
/// One program run: the program, its arguments (passed as a list, so nothing is quoted by hand), the folder it runs in,
/// what it reads on standard input and how long it may take.
/// </summary>
/// <remarks>
/// Secrets travel only in <see cref="StandardInput"/>, never in <see cref="Arguments"/>: a command line is visible to
/// every user in the process list. Nothing in this namespace logs or prints a request or its standard input.
/// </remarks>
public sealed class ProcessRequest
{
    public ProcessRequest(string fileName, IReadOnlyList<string> arguments)
    {
        ArgumentException.ThrowIfNullOrEmpty(fileName);
        FileName = fileName;
        Arguments = arguments ?? throw new ArgumentNullException(nameof(arguments));
    }

    public string FileName { get; }

    public IReadOnlyList<string> Arguments { get; }

    /// <summary>The working directory; <c>null</c> keeps the app's own.</summary>
    public string? WorkingDirectory { get; init; }

    /// <summary>Written to the program's standard input, which is then closed (always closed, so nothing waits on it).</summary>
    public string? StandardInput { get; init; }

    /// <summary>How long the whole run may take from its start: writing the input, running and exiting.</summary>
    public TimeSpan Timeout { get; init; } = TimeSpan.FromSeconds(60);

    /// <summary>
    /// How long the output may still take to end once the program exited or was ended. A process the program started
    /// and left running holds the same pipes open; past this the run returns what was read so far.
    /// </summary>
    public TimeSpan OutputDrainTimeout { get; init; } = TimeSpan.FromSeconds(5);

    /// <summary>The arguments for a log line or an error message: never the standard input.</summary>
    public override string ToString() => FileName + " " + string.Join(' ', Arguments);
}

/// <summary>What a run produced.</summary>
public sealed class ProcessResult
{
    public required int ExitCode { get; init; }

    public required string StandardOutput { get; init; }

    public required string StandardError { get; init; }

    /// <summary>The run took longer than its timeout and was ended (exit code -1).</summary>
    public bool TimedOut { get; init; }

    /// <summary>The program could not be started at all (missing file, access denied); the reason is in <see cref="StandardError"/>.</summary>
    public bool FailedToStart { get; init; }
}

/// <summary>Runs programs; the view models never start a process themselves (tests replace this).</summary>
public interface IProcessRunner
{
    Task<ProcessResult> RunAsync(ProcessRequest request, CancellationToken cancellationToken = default);
}

/// <summary>
/// <see cref="IProcessRunner"/> over <see cref="Process"/>: no window, UTF-8 both ways, standard output and error read
/// concurrently (so a full pipe never blocks the child), the whole process tree ended on timeout, cancellation or any
/// other failure, and the output's end awaited for <see cref="ProcessRequest.OutputDrainTimeout"/> at most.
/// </summary>
public sealed class SystemProcessRunner : IProcessRunner
{
    /// <summary>Output beyond this many characters per stream is dropped (hz-unseal prints far less).</summary>
    public const int MaxOutputChars = 8 * 1024 * 1024;

    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);

    /// <summary>Tests learn each started program's process id here, to check that it was ended.</summary>
    internal Action<int>? Started { get; init; }

    public async Task<ProcessResult> RunAsync(ProcessRequest request, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(request);
        var info = new ProcessStartInfo(request.FileName)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Utf8NoBom,
            StandardErrorEncoding = Utf8NoBom,
            StandardInputEncoding = Utf8NoBom,
        };
        foreach (var argument in request.Arguments)
        {
            info.ArgumentList.Add(argument);
        }
        if (!string.IsNullOrEmpty(request.WorkingDirectory))
        {
            info.WorkingDirectory = request.WorkingDirectory;
        }

        using var process = new Process { StartInfo = info };
        try
        {
            if (!process.Start())
            {
                return StartFailure("the program did not start");
            }
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            return StartFailure(ex.Message);
        }

        Started?.Invoke(process.Id);
        // The timeout runs from the start, so it covers writing the input too: a program that never reads a large input
        // (more than the pipe holds) would otherwise block the write, and the run, for ever.
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeout.CancelAfter(request.Timeout);
        // A write blocked on a full pipe does not notice a token: ending the process tree breaks the pipe and frees it.
        var killOnCancel = timeout.Token.UnsafeRegister(static state => Kill((Process)state!), process);
        var stdout = new CappedText();
        var stderr = new CappedText();
        var reads = Task.WhenAll(ReadCappedAsync(process.StandardOutput, stdout), ReadCappedAsync(process.StandardError, stderr));
        // Written on the thread pool while the exit is awaited (a pipe write may block the thread that starts it), and
        // not awaited itself: a process outside the tree may hold the input pipe open after the program exited, and the
        // program's own exit is what the run waits for.
        var stdin = process.StandardInput;
        var input = request.StandardInput;
        var token = timeout.Token;
        _ = Task.Run(() => WriteInputAsync(stdin, input, token), CancellationToken.None);
        var timedOut = false;
        try
        {
            await process.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (timeout.IsCancellationRequested && !cancellationToken.IsCancellationRequested)
        {
            timedOut = true;
            Kill(process);
        }
        catch
        {
            // Cancelled by the caller, or anything unexpected: no program is left running behind the app.
            Kill(process);
            cancellationToken.ThrowIfCancellationRequested();
            throw;
        }
        finally
        {
            // A late timeout must not end processes the program left running after it exited on its own.
            killOnCancel.Dispose();
        }

        // The streams end once the process and every process holding its pipes is gone; one the program started and
        // left running may hold them for ever, so their end is awaited for a short while only.
        try
        {
            await reads.WaitAsync(request.OutputDrainTimeout).ConfigureAwait(false);
        }
        catch (TimeoutException)
        {
            // Keep what was read; the readers end with the last process holding the pipes.
        }
        return new ProcessResult
        {
            ExitCode = timedOut ? -1 : process.ExitCode,
            StandardOutput = stdout.ToString(),
            StandardError = stderr.ToString(),
            TimedOut = timedOut,
        };
    }

    /// <summary>
    /// Writes the input, then closes the program's standard input (always, so nothing waits on it); never faults (the
    /// run's outcome is the program's exit, or its timeout or cancellation).
    /// </summary>
    private static async Task WriteInputAsync(StreamWriter stdin, string? input, CancellationToken cancellationToken)
    {
        try
        {
            if (input is not null)
            {
                await stdin.WriteAsync(input.AsMemory(), cancellationToken).ConfigureAwait(false);
                await stdin.FlushAsync(cancellationToken).ConfigureAwait(false);
            }
        }
        catch (Exception ex) when (ex is IOException or OperationCanceledException or ObjectDisposedException)
        {
            // The program exited (or was ended) before reading all of its input; its exit code and standard error say why.
        }
        finally
        {
            try
            {
                // Only this writer uses the pipe (the run may already have returned).
                stdin.Close();
            }
            catch (Exception ex) when (ex is IOException or InvalidOperationException or ObjectDisposedException)
            {
                // The pipe is broken or the cancelled write still holds the writer: the program's end closes it.
            }
        }
    }

    private static ProcessResult StartFailure(string reason) => new()
    {
        ExitCode = -1,
        StandardOutput = string.Empty,
        StandardError = reason,
        FailedToStart = true,
    };

    private static void Kill(Process process)
    {
        try
        {
            process.Kill(entireProcessTree: true);
        }
        catch (InvalidOperationException)
        {
            // Already gone.
        }
        catch (System.ComponentModel.Win32Exception)
        {
            // Exiting right now, or not ours to end.
        }
        catch (AggregateException)
        {
            // Kill(entireProcessTree: true) wraps Win32Exception/InvalidOperationException from a concurrently
            // exiting child in an AggregateException.
        }
    }

    /// <summary>Reads <paramref name="reader"/> to its end into <paramref name="text"/>; never faults.</summary>
    private static async Task ReadCappedAsync(StreamReader reader, CappedText text)
    {
        var buffer = new char[16 * 1024];
        try
        {
            int read;
            while ((read = await reader.ReadAsync(buffer.AsMemory()).ConfigureAwait(false)) > 0)
            {
                text.Append(buffer, read);
            }
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException)
        {
            // The pipe broke: what was read is kept.
        }
        finally
        {
            // Only this reader uses the stream (the run may already have returned).
            reader.Dispose();
        }
    }

    /// <summary>One stream's text, capped at <see cref="MaxOutputChars"/>; readable while its reader still appends.</summary>
    private sealed class CappedText
    {
        private readonly StringBuilder _text = new();
        private readonly Lock _gate = new();

        public void Append(char[] buffer, int count)
        {
            lock (_gate)
            {
                var room = MaxOutputChars - _text.Length;
                if (room > 0)
                {
                    _text.Append(buffer, 0, Math.Min(room, count));
                }
            }
        }

        public override string ToString()
        {
            lock (_gate)
            {
                return _text.ToString();
            }
        }
    }
}
