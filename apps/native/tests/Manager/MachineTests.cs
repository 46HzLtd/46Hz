using Hz46.Mgr.Core.Logs;
using Hz46.Mgr.Core.Machine;
using Hz46.Mgr.Core.Processes;

namespace Hz46.Tests.Manager;

public sealed class LogLineTests
{
    [Fact]
    public void Json_lines_give_time_level_target_and_message_with_fields()
    {
        var line = LogLine.Parse("""{"timestamp":"2026-11-16T03:00:00.123456Z","level":"WARN","fields":{"message":"slow request","path":"/api/v1/letters","ms":812},"target":"hz_server::api"}""");
        Assert.Equal(LogLevel.Warn, line.Level);
        Assert.Equal("hz_server::api", line.Target);
        Assert.Equal("slow request path=/api/v1/letters ms=812", line.Message);
        Assert.Equal(new DateTimeOffset(2026, 11, 16, 3, 0, 0, TimeSpan.Zero).AddTicks(1234560), line.Timestamp);
        Assert.False(line.IsContinuation);
    }

    [Fact]
    public void Plain_lines_give_the_same_parts()
    {
        var line = LogLine.Parse("2026-11-16T03:00:00.123456Z ERROR hz_server::serve: hz-server failed error=address in use");
        Assert.Equal(LogLevel.Error, line.Level);
        Assert.Equal("hz_server::serve", line.Target);
        Assert.Equal("hz-server failed error=address in use", line.Message);

        var padded = LogLine.Parse("2026-11-16T03:00:01Z  INFO hz_server::serve: listening addr=127.0.0.1:8787");
        Assert.Equal(LogLevel.Info, padded.Level);
        Assert.Equal("listening addr=127.0.0.1:8787", padded.Message);
    }

    [Fact]
    public void Other_lines_continue_the_line_before()
    {
        var parsed = LogTail.Parse(
        [
            "2026-11-16T03:00:00Z ERROR hz_server::serve: panicked",
            "   at src/serve.rs:42",
            "hz-server: tracing was already initialized",
        ]);
        Assert.Equal(LogLevel.Error, parsed[1].Level);
        Assert.True(parsed[1].IsContinuation);
        Assert.Equal("   at src/serve.rs:42", parsed[1].Message);
        Assert.Equal(LogLevel.Error, parsed[2].Level);
        Assert.Equal(LogLevel.None, LogLine.Parse("before any entry").Level);
    }

    [Fact]
    public void Json_without_a_level_is_kept_as_text()
    {
        var line = LogLine.Parse("""{"note":"not a log entry"}""");
        Assert.True(line.IsContinuation);
        Assert.Equal("""{"note":"not a log entry"}""", line.Message);
    }

    [Theory]
    [InlineData("TRACE", LogLevel.Trace)]
    [InlineData("debug", LogLevel.Debug)]
    [InlineData(" INFO ", LogLevel.Info)]
    [InlineData("WARNING", LogLevel.Warn)]
    [InlineData("ERROR", LogLevel.Error)]
    [InlineData("FATAL", LogLevel.None)]
    [InlineData(null, LogLevel.None)]
    public void Levels_parse(string? text, LogLevel expected) => Assert.Equal(expected, LogLine.ParseLevel(text));
}

public sealed class LogTailTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("hz46-mgr-logs-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    [Fact]
    public async Task Reads_the_whole_small_file()
    {
        var file = Path.Combine(_dir, "hz-server.2026-11-16.log");
        await File.WriteAllTextAsync(file, "2026-11-16T03:00:00Z  INFO a: one\r\n2026-11-16T03:00:01Z  WARN a: two\n");
        var tail = await LogTail.ReadAsync(file);
        Assert.False(tail.Truncated);
        Assert.Equal(2, tail.Lines.Count);
        Assert.Equal("two", tail.Lines[1].Message);
        Assert.Equal(new FileInfo(file).Length, tail.Length);
    }

    [Fact]
    public async Task Reads_only_the_end_and_drops_the_cut_line()
    {
        var file = Path.Combine(_dir, "hz-server.2026-11-16.log");
        var lines = Enumerable.Range(0, 500).Select(i => $"2026-11-16T03:00:00Z  INFO a: line {i:000}");
        await File.WriteAllLinesAsync(file, lines);
        var tail = await LogTail.ReadAsync(file, maxBytes: 1000, maxLines: 10);
        Assert.True(tail.Truncated);
        Assert.Equal(10, tail.Lines.Count);
        Assert.Equal("line 499", tail.Lines[^1].Message);
        Assert.All(tail.Lines, l => Assert.Equal(LogLevel.Info, l.Level));
    }

    [Fact]
    public async Task Reads_a_file_the_server_holds_open_for_writing()
    {
        var file = Path.Combine(_dir, "hz-server.2026-11-16.log");
        await using var writer = new FileStream(file, FileMode.Create, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete);
        var bytes = System.Text.Encoding.UTF8.GetBytes("2026-11-16T03:00:00Z  INFO a: open\n");
        await writer.WriteAsync(bytes);
        await writer.FlushAsync();
        var tail = await LogTail.ReadAsync(file);
        Assert.Equal("open", Assert.Single(tail.Lines).Message);
    }

    [Fact]
    public void Chooses_today_else_the_newest_dated_file()
    {
        var today = Path.Combine(_dir, "hz-server.2026-11-16.log");
        File.WriteAllText(Path.Combine(_dir, "hz-server.2026-11-14.log"), "x");
        File.WriteAllText(Path.Combine(_dir, "hz-server.2026-11-15.log"), "x");
        File.WriteAllText(Path.Combine(_dir, "hz-server.notes.log"), "x");
        File.WriteAllText(Path.Combine(_dir, "hz-indexer.2026-11-20.log"), "x");
        Assert.Equal(Path.Combine(_dir, "hz-server.2026-11-15.log"), LogTail.ChooseFile(today, _dir, "hz-server"));
        File.WriteAllText(today, "x");
        Assert.Equal(today, LogTail.ChooseFile(today, _dir, "hz-server"));
        Assert.Null(LogTail.ChooseFile(null, null, "hz-server"));
        Assert.Null(LogTail.ChooseFile(null, Path.Combine(_dir, "missing"), "hz-server"));
    }

    [Fact]
    public void Todays_file_takes_todays_date_when_the_status_named_an_earlier_day()
    {
        var named = Path.Combine(_dir, "hz-server.2026-11-16.log");
        var day = new DateOnly(2026, 11, 16);
        Assert.Equal(named, LogTail.CurrentFile(named, "hz-server", day));
        Assert.Equal(Path.Combine(_dir, "hz-server.2026-11-17.log"), LogTail.CurrentFile(named, "hz-server", day.AddDays(1)));
        Assert.Equal(Path.Combine(_dir, "HZ-INDEXER.2026-12-01.log"),
            LogTail.CurrentFile(Path.Combine(_dir, "HZ-INDEXER.2026-11-30.log"), "hz-indexer", new DateOnly(2026, 12, 1)));
        // A name from a later day (the clock went back) or without a date stays as the program gave it.
        Assert.Equal(named, LogTail.CurrentFile(named, "hz-server", day.AddDays(-1)));
        var undated = Path.Combine(_dir, "hz-server.log");
        Assert.Equal(undated, LogTail.CurrentFile(undated, "hz-server", day));
        Assert.Null(LogTail.CurrentFile(null, "hz-server", day));
    }

    [Theory]
    [InlineData("hz-server.2026-11-16.log", "hz-server", true)]
    [InlineData("HZ-SERVER.2026-11-16.LOG", "hz-server", true)]
    [InlineData("hz-server.2026-13-01.log", "hz-server", false)]
    [InlineData("hz-server.log", "hz-server", false)]
    [InlineData("hz-indexer.2026-11-16.log", "hz-server", false)]
    public void Day_of_a_file_name(string name, string prefix, bool dated) => Assert.Equal(dated, LogTail.DayOf(name, prefix) is not null);
}

public sealed class W32tmParserTests
{
    private const string Synced = """
        Leap Indicator: 0(no warning)
        Stratum: 3 (secondary reference - syncd by (S)NTP)
        Precision: -23 (119.209ns per tick)
        Root Delay: 0.0312500s
        Root Dispersion: 7.7829431s
        ReferenceId: 0x14650039 (source IP:  20.101.57.9)
        Last Successful Sync Time: 11/16/2026 9:12:41 AM
        Source: time.windows.com,0x9
        Poll Interval: 10 (1024s)
        """;

    private const string NotSynced = """
        Leap Indicator: 3(not synchronized)
        Stratum: 0 (unspecified)
        Precision: -23 (119.209ns per tick)
        Root Delay: 0.0000000s
        Root Dispersion: 0.0000000s
        ReferenceId: 0x00000000 (unspecified)
        Last Successful Sync Time: unspecified
        Source: Local CMOS Clock
        Poll Interval: 10 (1024s)
        """;

    [Fact]
    public void A_synchronised_clock_names_its_source()
    {
        var report = W32tmParser.Parse(FakeProcessRunner.Ok(Synced));
        Assert.Equal(ClockSyncState.Synchronized, report.State);
        Assert.Equal("time.windows.com,0x9", report.Source);
    }

    [Fact]
    public void Leap_indicator_three_is_not_synchronised()
    {
        var report = W32tmParser.Parse(FakeProcessRunner.Ok(NotSynced));
        Assert.Equal(ClockSyncState.NotSynchronized, report.State);
        Assert.NotNull(report.Detail);
    }

    [Fact]
    public void A_localised_output_is_read_by_position()
    {
        // The labels follow the display language; the values keep their numbers.
        var localised = """
            윤초 표시기: 3(동기화되지 않음)
            계층: 0 (지정되지 않음)
            정밀도: -23 (틱당 119.209ns)
            """;
        Assert.Equal(ClockSyncState.NotSynchronized, W32tmParser.ParseStatus(localised).State);
        var fine = """
            윤초 표시기: 0(경고 없음)
            계층: 4 (보조 참조 - (S)NTP로 동기화)
            """;
        Assert.Equal(ClockSyncState.Synchronized, W32tmParser.ParseStatus(fine).State);
    }

    [Fact]
    public void A_free_running_clock_is_not_synchronised_even_at_stratum_one()
    {
        var local = Synced.Replace("Stratum: 3", "Stratum: 1", StringComparison.Ordinal)
            .Replace("time.windows.com,0x9", "Free-running System Clock", StringComparison.Ordinal);
        Assert.Equal(ClockSyncState.NotSynchronized, W32tmParser.ParseStatus(local).State);
    }

    [Fact]
    public void A_stopped_time_service_is_not_synchronised_and_other_failures_unknown()
    {
        var stopped = W32tmParser.Parse(FakeProcessRunner.Error(-2147023834,
            "The following error occurred: The service has not been started. (0x80070426)"));
        Assert.Equal(ClockSyncState.NotSynchronized, stopped.State);
        Assert.True(stopped.ServiceStopped);
        var other = W32tmParser.Parse(FakeProcessRunner.Error(1, "Access is denied. (0x80070005)"));
        Assert.Equal(ClockSyncState.Unknown, other.State);
        var timedOut = W32tmParser.Parse(new ProcessResult { ExitCode = -1, StandardOutput = "", StandardError = "", TimedOut = true });
        Assert.Equal(ClockSyncState.Unknown, timedOut.State);
        Assert.Equal(ClockSyncState.Unknown, W32tmParser.ParseStatus("nothing useful").State);
    }

    private static readonly DateTimeOffset Now = new(2026, 11, 19, 3, 20, 0, TimeSpan.Zero);

    [Fact]
    public void An_idle_trigger_start_service_that_synchronised_recently_keeps_the_clock_in_step()
    {
        var report = W32tmParser.WhenStopped(new W32TimeRecord { StartType = 3, LastKnownGoodTime = Now.AddMinutes(-16) }, Now);
        Assert.Equal(ClockSyncState.Synchronized, report.State);
        Assert.Contains("2026-11-19 03:04 UTC", report.Detail, StringComparison.Ordinal);
        var weekOld = W32tmParser.WhenStopped(new W32TimeRecord { StartType = 3, LastKnownGoodTime = Now.AddDays(-7) }, Now);
        Assert.Equal(ClockSyncState.Synchronized, weekOld.State);
    }

    [Fact]
    public void A_disabled_service_an_old_record_or_none_is_not_synchronised()
    {
        var disabled = W32tmParser.WhenStopped(new W32TimeRecord { StartType = 4, LastKnownGoodTime = Now.AddMinutes(-1) }, Now);
        Assert.Equal(ClockSyncState.NotSynchronized, disabled.State);
        Assert.Contains("disabled", disabled.Detail, StringComparison.Ordinal);
        var old = W32tmParser.WhenStopped(new W32TimeRecord { StartType = 3, LastKnownGoodTime = Now.AddDays(-30) }, Now);
        Assert.Equal(ClockSyncState.NotSynchronized, old.State);
        Assert.Contains("2026-10-20", old.Detail, StringComparison.Ordinal);
        Assert.Equal(ClockSyncState.NotSynchronized, W32tmParser.WhenStopped(new W32TimeRecord(), Now).State);
        // A record from the future is not trusted.
        Assert.Equal(ClockSyncState.NotSynchronized,
            W32tmParser.WhenStopped(new W32TimeRecord { StartType = 3, LastKnownGoodTime = Now.AddHours(2) }, Now).State);
    }

    [Fact]
    public async Task The_checker_asks_the_record_only_when_the_service_is_stopped()
    {
        var reader = new FixedRecord(new W32TimeRecord { StartType = 3, LastKnownGoodTime = Now.AddHours(-1) });
        var time = new FixedTime(Now);
        var stopped = new W32tmClockSyncChecker(new SingleAnswer(FakeProcessRunner.Error(-2147023834, "The service has not been started. (0x80070426)")), reader, time);
        if (OperatingSystem.IsWindows())
        {
            Assert.Equal(ClockSyncState.Synchronized, (await stopped.CheckAsync()).State);
            Assert.Equal(1, reader.Reads);
        }
    }

    private sealed class FixedRecord(W32TimeRecord record) : IW32TimeRecordReader
    {
        public int Reads { get; private set; }

        public W32TimeRecord Read()
        {
            Reads++;
            return record;
        }
    }

    private sealed class FixedTime(DateTimeOffset now) : TimeProvider
    {
        public override DateTimeOffset GetUtcNow() => now;
    }

    private sealed class SingleAnswer(ProcessResult result) : IProcessRunner
    {
        public Task<ProcessResult> RunAsync(ProcessRequest request, CancellationToken cancellationToken = default) => Task.FromResult(result);
    }
}

public sealed class DiskSpaceTests
{
    [Fact]
    public void Low_is_under_two_gigabytes_or_five_percent()
    {
        const long GB = 1024L * 1024 * 1024;
        Assert.True(new DiskSpaceReport { Drive = "C:", FreeBytes = GB, TotalBytes = 1000 * GB }.IsLow);
        Assert.True(new DiskSpaceReport { Drive = "C:", FreeBytes = 40 * GB, TotalBytes = 1000 * GB }.IsLow);
        Assert.False(new DiskSpaceReport { Drive = "C:", FreeBytes = 60 * GB, TotalBytes = 1000 * GB }.IsLow);
        Assert.False(new DiskSpaceReport { Drive = "C:", FreeBytes = 3 * GB, TotalBytes = 10 * GB }.IsLow);
    }

    [Fact]
    public void The_probe_reads_a_real_drive_and_refuses_nonsense()
    {
        var probe = new DriveInfoDiskSpaceProbe();
        var report = probe.Probe(AppContext.BaseDirectory);
        Assert.NotNull(report);
        Assert.True(report!.TotalBytes > 0);
        Assert.Null(probe.Probe("  "));
    }
}
