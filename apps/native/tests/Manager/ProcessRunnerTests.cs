using System.Diagnostics;
using System.Globalization;
using Hz46.Mgr.Core.Processes;

namespace Hz46.Tests.Manager;

/// <summary>
/// <see cref="SystemProcessRunner"/> with real programs that ship with the system: <c>ping</c> (Windows) or <c>sleep</c>
/// as a program that runs for a while and never reads its standard input, a shell to leave a process running behind,
/// and <c>sort</c> or <c>cat</c> as one that reads all of it.
/// </summary>
public sealed class SystemProcessRunnerTests
{
    /// <summary>Far more than a pipe holds (4 KiB to 64 KiB), so a writer blocks while nobody reads.</summary>
    private static readonly string LargeInput = new('x', 1024 * 1024);

    /// <summary>
    /// The most a run that must be ended early may take: far below the 60 s its program would run, and well above what
    /// ending it costs on a busy machine. After a timeout the run may still wait for the output's end (5 s by default),
    /// and its timer and continuations share the thread pool with every other test: 5.8 s was seen on a CI runner.
    /// </summary>
    private static readonly TimeSpan EndedEarly = TimeSpan.FromSeconds(30);

    /// <summary>A program that runs for about <paramref name="seconds"/> seconds and never reads its standard input.</summary>
    private static (string File, string[] Arguments) NeverReads(int seconds) => OperatingSystem.IsWindows()
        ? ("ping.exe", ["-n", (seconds + 1).ToString(CultureInfo.InvariantCulture), "127.0.0.1"])
        : ("sleep", [seconds.ToString(CultureInfo.InvariantCulture)]);

    [Fact]
    public async Task A_program_that_never_reads_a_large_input_times_out_and_is_ended()
    {
        var started = new List<int>();
        var runner = new SystemProcessRunner { Started = started.Add };
        var (file, arguments) = NeverReads(60);
        var request = new ProcessRequest(file, arguments) { StandardInput = LargeInput, Timeout = TimeSpan.FromSeconds(1) };

        var clock = Stopwatch.StartNew();
        var result = await runner.RunAsync(request);
        clock.Stop();

        Assert.True(result.TimedOut);
        Assert.Equal(-1, result.ExitCode);
        Assert.InRange(clock.Elapsed, TimeSpan.FromSeconds(0.9), EndedEarly);
        AssertEnded(Assert.Single(started));
    }

    [Fact]
    public async Task Cancelling_while_the_input_is_written_ends_the_program()
    {
        using var cancel = new CancellationTokenSource();
        var started = new List<int>();
        // Cancelled once the program runs and the write is blocked on the full pipe.
        var runner = new SystemProcessRunner
        {
            Started = id =>
            {
                started.Add(id);
                cancel.CancelAfter(TimeSpan.FromMilliseconds(300));
            },
        };
        var (file, arguments) = NeverReads(60);
        var request = new ProcessRequest(file, arguments) { StandardInput = LargeInput, Timeout = TimeSpan.FromSeconds(60) };

        var clock = Stopwatch.StartNew();
        var thrown = await Assert.ThrowsAnyAsync<OperationCanceledException>(() => runner.RunAsync(request, cancel.Token));
        clock.Stop();

        Assert.Equal(cancel.Token, thrown.CancellationToken);
        Assert.True(clock.Elapsed < EndedEarly, $"the run took {clock.Elapsed}");
        AssertEnded(Assert.Single(started));
    }

    [Fact]
    public async Task A_process_left_holding_the_output_does_not_hold_the_run()
    {
        // The program prints a line, starts a process that keeps its standard error open for 10 s, and exits.
        var (file, arguments) = OperatingSystem.IsWindows()
            ? ("cmd.exe", new[] { "/d", "/c", "echo before& start /b ping -n 11 127.0.0.1 >nul" })
            : ("/bin/sh", new[] { "-c", "echo before; sleep 10 >/dev/null &" });
        var request = new ProcessRequest(file, arguments)
        {
            Timeout = TimeSpan.FromSeconds(30),
            OutputDrainTimeout = TimeSpan.FromMilliseconds(500),
        };

        var clock = Stopwatch.StartNew();
        var result = await new SystemProcessRunner().RunAsync(request);
        clock.Stop();

        Assert.False(result.TimedOut);
        Assert.Equal(0, result.ExitCode);
        Assert.Equal("before", result.StandardOutput.Trim());
        Assert.True(clock.Elapsed < TimeSpan.FromSeconds(5), $"the run took {clock.Elapsed}");
    }

    [Fact]
    public async Task A_program_that_reads_its_input_gets_all_of_it()
    {
        var lines = Enumerable.Range(0, 50_000).Select(i => i.ToString("D6", CultureInfo.InvariantCulture)).ToList();
        var request = new ProcessRequest(OperatingSystem.IsWindows() ? "sort.exe" : "cat", [])
        {
            StandardInput = string.Join('\n', lines) + "\n",
            Timeout = TimeSpan.FromSeconds(30),
        };

        var result = await new SystemProcessRunner().RunAsync(request);

        Assert.False(result.TimedOut);
        Assert.Equal(0, result.ExitCode);
        Assert.Equal(lines, result.StandardOutput.Split('\n', StringSplitOptions.RemoveEmptyEntries).Select(l => l.TrimEnd('\r')));
    }

    [Fact]
    public async Task A_missing_program_fails_to_start()
    {
        var missing = Path.Combine(Path.GetTempPath(), "hz46-no-such-program.exe");
        var result = await new SystemProcessRunner().RunAsync(new ProcessRequest(missing, []));
        Assert.True(result.FailedToStart);
        Assert.Equal(-1, result.ExitCode);
    }

    private static void AssertEnded(int processId)
    {
        try
        {
            using var process = Process.GetProcessById(processId);
            Assert.True(process.WaitForExit(TimeSpan.FromSeconds(5)), $"process {processId} still runs");
        }
        catch (Exception ex) when (ex is ArgumentException or InvalidOperationException)
        {
            // Gone already.
        }
    }
}
