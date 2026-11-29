using Hz46.Core.Storage;

namespace Hz46.Tests.Storage;

/// <summary>
/// The Windows client's secure store and preferences file (DurableStringMapFile): several instances on one file (a
/// second app process), damaged files after a power loss, files locked by a scanner, and concurrent writers.
/// </summary>
public sealed class DurableStringMapFileTests : IDisposable
{
    private static readonly TimeSpan[] QuickRetries =
    [
        TimeSpan.FromMilliseconds(10),
        TimeSpan.FromMilliseconds(20),
        TimeSpan.FromMilliseconds(40),
    ];

    private readonly string _directory = Path.Combine(Path.GetTempPath(), "hz46-store-tests", Guid.NewGuid().ToString("N"));
    private readonly List<string> _trace = [];

    private string StorePath => Path.Combine(_directory, "secure.json");

    private DurableStringMapFile NewStore() => new(StorePath, Trace);

    /// <summary>Gives up on a locked file or lock after well under a second.</summary>
    private DurableStringMapFile NewQuickStore() => new(StorePath, Trace, QuickRetries, TimeSpan.FromMilliseconds(300));

    /// <summary>Meets other instances only at the lock file, as a separate process does.</summary>
    private DurableStringMapFile NewProcessLikeStore() =>
        new(StorePath, Trace, DurableStringMapFile.DefaultRetries, TimeSpan.FromSeconds(30), ownGate: true);

    private void Trace(string line)
    {
        lock (_trace)
        {
            _trace.Add(line);
        }
    }

    public void Dispose()
    {
        if (Directory.Exists(_directory))
        {
            Directory.Delete(_directory, recursive: true);
        }
    }

    private string[] CorruptCopies() =>
        Directory.Exists(_directory) ? Directory.GetFiles(_directory, "secure.json.corrupt-*") : [];

    private static Dictionary<string, string> Map(params (string Key, string Value)[] entries) =>
        entries.ToDictionary(e => e.Key, e => e.Value, StringComparer.Ordinal);

    // (a) Two processes on one file

    [Fact]
    public void Two_instances_on_one_file_keep_each_others_keys()
    {
        var first = NewStore();
        var second = NewStore();
        // Both have read the file before either writes (the old store cached that first read for ever).
        Assert.Null(first.Get("session"));
        Assert.Null(second.Get("vault"));

        first.Set("session", "token-a");
        second.Set("vault", "key-b");
        first.Set("code", "code-c");

        Assert.Equal(Map(("session", "token-a"), ("vault", "key-b"), ("code", "code-c")), NewStore().Read());
        Assert.Equal("key-b", first.Get("vault"));
        Assert.Equal("code-c", second.Get("code"));
    }

    [Fact]
    public void A_removal_in_one_instance_keeps_what_another_added()
    {
        var first = NewStore();
        var second = NewStore();
        first.Set("session", "token-a");
        Assert.Equal("token-a", second.Get("session"));
        second.Set("vault", "key-b");

        Assert.True(first.Remove("session"));
        Assert.False(first.Remove("session"));

        Assert.Equal(Map(("vault", "key-b")), NewStore().Read());
        Assert.Null(second.Get("session"));
    }

    // (b) Damaged files

    [Theory]
    [InlineData("zero-filled")]
    [InlineData("truncated")]
    public void A_damaged_file_is_kept_aside_and_the_backup_answers(string damage)
    {
        var store = NewStore();
        store.Set("session", "token-1");
        store.Set("vault", "key-1");
        Assert.True(File.Exists(store.BackupPath));
        var good = File.ReadAllBytes(StorePath);
        var damaged = damage == "zero-filled" ? new byte[good.Length] : good[..(good.Length / 2)];
        File.WriteAllBytes(StorePath, damaged);

        var fresh = NewStore();
        // The backup is the file before the last write.
        Assert.Equal(Map(("session", "token-1")), fresh.Read());
        var kept = Assert.Single(CorruptCopies());
        Assert.Matches(@"^secure\.json\.corrupt-\d{14}$", Path.GetFileName(kept));
        Assert.Equal(damaged, File.ReadAllBytes(kept));

        fresh.Set("vault", "key-2");

        Assert.Equal(damaged, File.ReadAllBytes(Assert.Single(CorruptCopies())));
        Assert.Equal(Map(("session", "token-1"), ("vault", "key-2")), NewStore().Read());
        Assert.Contains(_trace, line => line.StartsWith("store-damaged-kept secure.json.corrupt-", StringComparison.Ordinal));
        Assert.Contains("store-backup-used secure.json.bak", _trace);
        Assert.DoesNotContain(_trace, line => line.Contains("token-", StringComparison.Ordinal) || line.Contains("key-", StringComparison.Ordinal));
    }

    [Fact]
    public void A_damaged_file_without_a_backup_reads_as_empty_and_every_damaged_copy_is_kept()
    {
        Directory.CreateDirectory(_directory);
        var zeros = new byte[48];
        File.WriteAllBytes(StorePath, zeros);

        var store = NewStore();
        Assert.Empty(store.Read());
        var firstCopy = Assert.Single(CorruptCopies());
        Assert.Equal(zeros, File.ReadAllBytes(firstCopy));

        store.Set("session", "token-1");
        Assert.Equal(Map(("session", "token-1")), NewStore().Read());

        // Damaged again within the same second: the second copy gets its own name, the first stays as it was.
        var truncated = "{\"session\":\"tok"u8.ToArray();
        File.WriteAllBytes(StorePath, truncated);
        Assert.Empty(NewStore().Read());

        var copies = CorruptCopies();
        Assert.Equal(2, copies.Length);
        Assert.Equal(zeros, File.ReadAllBytes(firstCopy));
        Assert.Equal(truncated, File.ReadAllBytes(Assert.Single(copies, c => c != firstCopy)));

        store.Set("vault", "key-1");
        Assert.Equal(2, CorruptCopies().Length);
        Assert.Equal(Map(("vault", "key-1")), NewStore().Read());
    }

    [Fact]
    public void A_missing_file_falls_back_to_the_backup()
    {
        var store = NewStore();
        store.Set("session", "token-1");
        store.Set("vault", "key-1");
        File.Delete(StorePath);

        Assert.Equal(Map(("session", "token-1")), NewStore().Read());
        Assert.Empty(CorruptCopies());
    }

    [Fact]
    public void Writes_leave_no_temporary_files_and_keep_a_backup()
    {
        var store = NewStore();
        for (var i = 0; i < 5; i++)
        {
            store.Set("k" + i, "v" + i);
        }
        Assert.Empty(Directory.GetFiles(_directory, "*.tmp"));
        Assert.Equal(5, NewStore().Read().Count);
        Assert.True(File.Exists(store.BackupPath));
    }

    [Fact]
    public void A_write_deletes_temporary_files_a_dead_writer_left_and_nothing_else()
    {
        var store = NewStore();
        store.Set("session", "token-1");
        var orphan = StorePath + "." + Guid.NewGuid().ToString("N") + ".tmp";
        File.WriteAllText(orphan, "{\"session\":\"token-0\"}");
        var oldFixedName = StorePath + ".tmp";
        File.WriteAllText(oldFixedName, "{}");
        var unrelated = Path.Combine(_directory, "preferences.json." + Guid.NewGuid().ToString("N") + ".tmp");
        File.WriteAllText(unrelated, "{}");

        store.Set("vault", "key-1");

        Assert.False(File.Exists(orphan));
        Assert.True(File.Exists(oldFixedName));
        Assert.True(File.Exists(unrelated));
        Assert.Equal(Map(("session", "token-1"), ("vault", "key-1")), NewStore().Read());
    }

    [Fact]
    public void A_first_run_reads_as_empty_and_writes_no_file()
    {
        var store = NewStore();
        Assert.Empty(store.Read());
        Assert.Null(store.Get("session"));
        Assert.False(store.Remove("session"));
        Assert.False(File.Exists(StorePath));
    }

    // (c) Locked files

    [Fact]
    public void A_briefly_locked_file_is_read_and_changed_after_a_retry()
    {
        var store = NewStore();
        store.Set("session", "token-1");

        var release = ReleaseSoon(new FileStream(StorePath, FileMode.Open, FileAccess.ReadWrite, FileShare.None));
        Assert.Equal("token-1", NewStore().Get("session"));
        release.Join();

        release = ReleaseSoon(new FileStream(StorePath, FileMode.Open, FileAccess.ReadWrite, FileShare.None));
        NewStore().Set("vault", "key-1");
        release.Join();

        Assert.Equal(Map(("session", "token-1"), ("vault", "key-1")), NewStore().Read());
    }

    /// <summary>
    /// Lets go of a file lock after 150 ms, from a thread of its own. The test's thread waits inside the store's
    /// retries meanwhile (about 1.3 s in all), and a thread-pool task can be scheduled later than that on a busy
    /// machine: it once held the lock for the whole test on a hosted CI runner.
    /// </summary>
    private static Thread ReleaseSoon(FileStream holder)
    {
        var thread = new Thread(() =>
        {
            Thread.Sleep(150);
            holder.Dispose();
        })
        {
            IsBackground = true,
        };
        thread.Start();
        return thread;
    }

    [Fact]
    public void A_file_that_stays_locked_is_never_written_over()
    {
        var store = NewQuickStore();
        store.Set("session", "token-1");
        store.Set("vault", "key-1");
        var before = File.ReadAllBytes(StorePath);

        using (new FileStream(StorePath, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
        {
            Assert.Throws<StoreUnavailableException>(() => store.Read());
            Assert.Throws<StoreUnavailableException>(() => store.Get("session"));
            Assert.Throws<StoreUnavailableException>(() => store.Set("code", "code-1"));
            Assert.Throws<StoreUnavailableException>(() => store.Remove("session"));
            Assert.Throws<StoreUnavailableException>(() => NewQuickStore().Set("code", "code-1"));
        }

        Assert.Equal(before, File.ReadAllBytes(StorePath));
        Assert.Empty(CorruptCopies());
        Assert.Equal(Map(("session", "token-1"), ("vault", "key-1")), NewStore().Read());
        Assert.Contains("store-unreadable secure.json IOException", _trace);
    }

    [Fact]
    public async Task A_change_waits_for_another_process_holding_the_lock()
    {
        var store = NewStore();
        store.Set("session", "token-1");

        Task change;
        using (new FileStream(StorePath + ".lock", FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None))
        {
            change = Task.Run(() => store.Set("vault", "key-1"));
            await Task.Delay(250);
            Assert.False(change.IsCompleted);
            // Reads do not need the lock.
            Assert.Equal("token-1", NewStore().Get("session"));
        }
        await change.WaitAsync(TimeSpan.FromSeconds(10));

        Assert.Equal(Map(("session", "token-1"), ("vault", "key-1")), NewStore().Read());
    }

    [Fact]
    public void A_lock_held_past_the_timeout_fails_the_change_without_writing()
    {
        var store = NewQuickStore();
        store.Set("session", "token-1");
        var before = File.ReadAllBytes(StorePath);

        using (new FileStream(StorePath + ".lock", FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None))
        {
            Assert.Throws<StoreUnavailableException>(() => store.Set("vault", "key-1"));
        }

        Assert.Equal(before, File.ReadAllBytes(StorePath));
        Assert.Equal(Map(("session", "token-1")), NewStore().Read());
    }

    // (d) Concurrent writers

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Concurrent_writers_with_separate_instances_lose_no_keys(bool processLike)
    {
        const int Writers = 6;
        const int KeysEach = 15;
        var go = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var writers = Enumerable.Range(0, Writers).Select(w => Task.Run(async () =>
        {
            var store = processLike ? NewProcessLikeStore() : NewStore();
            await go.Task;
            for (var i = 0; i < KeysEach; i++)
            {
                store.Set($"w{w}-k{i}", $"v{w}-{i}");
                // A removal of a key of its own: read-modify-write must not touch the others' keys.
                store.Set($"w{w}-scratch", "x");
                Assert.True(store.Remove($"w{w}-scratch"));
            }
        })).ToArray();
        go.SetResult();
        await Task.WhenAll(writers).WaitAsync(TimeSpan.FromMinutes(2));

        var map = NewStore().Read();
        Assert.Equal(Writers * KeysEach, map.Count);
        for (var w = 0; w < Writers; w++)
        {
            for (var i = 0; i < KeysEach; i++)
            {
                Assert.Equal($"v{w}-{i}", map[$"w{w}-k{i}"]);
            }
        }
        Assert.Empty(Directory.GetFiles(_directory, "*.tmp"));
        Assert.Empty(CorruptCopies());
    }
}
