using System.Runtime.InteropServices;
using System.Text;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.Vault;
using Hz46.Tests.Support;
using Xunit.Abstractions;

namespace Hz46.Tests.Vault;

public sealed class KeepsakeVaultServiceTests(ITestOutputHelper output) : IDisposable
{
    private static readonly ServerOrigin Seoul = ServerOrigin.Parse("https://seoul.example.kr");
    private static readonly ServerOrigin Shanghai = ServerOrigin.Parse("https://shanghai.example.cn");

    private readonly string _directory = Path.Combine(Path.GetTempPath(), "hz46-vault-tests", Guid.NewGuid().ToString("N"));
    private readonly InMemorySecureStore _secureStore = new();
    private readonly ManualTimeProvider _clock = new();

    private string DatabasePath => Path.Combine(_directory, "vault.db");

    private KeepsakeVaultService NewVault() => new(DatabasePath, _secureStore, timeProvider: _clock);

    public void Dispose()
    {
        if (Directory.Exists(_directory))
        {
            Directory.Delete(_directory, recursive: true);
        }
    }

    private static VaultLetter Letter(string id, string text, int day, ServerOrigin? server = null) => new()
    {
        Server = (server ?? Seoul).Value,
        Id = id,
        ProcessedText = text,
        EmotionTags = ["lonely", "tired"],
        SituationTags = ["work"],
        Status = LetterStatus.Approved,
        RiskLevel = RiskLevel.Normal,
        DesiredReplyType = ReplyType.Comfort,
        Language = "ko_KR",
        CreatedAt = new DateTimeOffset(2026, 10, day, 9, 30, 0, TimeSpan.Zero),
    };

    [Fact]
    public async Task The_cipher_library_loads_on_this_machine_and_encrypts_the_file()
    {
        using var vault = NewVault();
        var cipherVersion = await vault.GetCipherVersionAsync();
        Assert.StartsWith("SQLite3 Multiple Ciphers ", cipherVersion, StringComparison.Ordinal);
        await vault.SaveLetterAsync(Letter("l1", "비밀스러운 마음의 문장", 1));
        await vault.CloseAsync();

        var bytes = await File.ReadAllBytesAsync(DatabasePath);
        Assert.True(bytes.Length >= 1024);
        Assert.NotEqual("SQLite format 3\0", Encoding.ASCII.GetString(bytes, 0, 16));
        var haystack = Encoding.UTF8.GetString(bytes);
        Assert.DoesNotContain("비밀스러운", haystack, StringComparison.Ordinal);
        Assert.DoesNotContain("vault_letters", haystack, StringComparison.Ordinal);

        // The RID-specific native build was the one loaded (win-arm64 on the native Windows on Arm dev machine).
        if (OperatingSystem.IsWindows())
        {
            var native = Path.Combine(AppContext.BaseDirectory, "runtimes", RuntimeInformation.RuntimeIdentifier, "native", "sqlite3mc.dll");
            Assert.True(File.Exists(native), native);
            Assert.Contains(System.Diagnostics.Process.GetCurrentProcess().Modules.Cast<System.Diagnostics.ProcessModule>(),
                m => string.Equals(m.FileName, native, StringComparison.OrdinalIgnoreCase));
        }
        output.WriteLine($"{cipherVersion} on {RuntimeInformation.RuntimeIdentifier} ({RuntimeInformation.ProcessArchitecture})");
    }

    [Fact]
    public async Task The_file_stays_in_the_sqlcipher_4_format_earlier_builds_wrote()
    {
        using (var vault = NewVault())
        {
            await vault.SaveLetterAsync(Letter("l1", "형식이 바뀌면 옛 보관함을 못 열어요", 1));
        }
        var key = Convert.FromBase64String((await _secureStore.GetAsync(KeepsakeVaultService.KeyStoreKey))!);

        // The library's own default scheme (ChaCha20-Poly1305) cannot read it...
        using (var plain = new SQLite.SQLiteConnection(new SQLite.SQLiteConnectionString(DatabasePath, SQLite.SQLiteOpenFlags.ReadOnly,
            storeDateTimeAsTicks: true, key: key)))
        {
            Assert.Throws<SQLite.SQLiteException>(() => plain.ExecuteScalar<int>("SELECT COUNT(*) FROM sqlite_master"));
        }

        // ...the SQLCipher 4 settings with the raw key can, as SQLCipher 4.5 itself could.
        using var sqlcipher = new SQLite.SQLiteConnection(new SQLite.SQLiteConnectionString(DatabasePath, SQLite.SQLiteOpenFlags.ReadOnly,
            storeDateTimeAsTicks: true, key: key, preKeyAction: c =>
            {
                c.ExecuteScalar<string>("PRAGMA cipher = 'sqlcipher'");
                c.ExecuteScalar<int>("PRAGMA legacy = 4");
            }));
        Assert.Equal("형식이 바뀌면 옛 보관함을 못 열어요", sqlcipher.ExecuteScalar<string>("SELECT processed_text FROM vault_letters"));
        Assert.Equal(4096, sqlcipher.ExecuteScalar<int>("PRAGMA page_size"));
    }

    [Fact]
    public async Task Key_is_256_bits_in_secure_storage_and_generated_once()
    {
        using (var vault = NewVault())
        {
            await vault.SaveLetterAsync(Letter("l1", "첫 편지", 1));
        }
        var stored = await _secureStore.GetAsync(KeepsakeVaultService.KeyStoreKey);
        Assert.NotNull(stored);
        Assert.Equal(32, Convert.FromBase64String(stored).Length);
        Assert.Equal([KeepsakeVaultService.KeyStoreKey], _secureStore.Keys);

        using (var reopened = NewVault())
        {
            Assert.Single(await reopened.GetLettersAsync());
        }
        Assert.Equal(stored, await _secureStore.GetAsync(KeepsakeVaultService.KeyStoreKey));
    }

    [Fact]
    public async Task Letters_replies_and_comments_are_readable_offline_after_reopening()
    {
        using (var vault = NewVault())
        {
            await vault.SaveLetterAsync(Letter("l1", "오래된 편지", 1));
            await vault.SaveLetterAsync(Letter("l2", "새 편지", 5));
            await vault.SaveReplyAsync(new VaultReply
            {
                Server = Seoul.Value,
                Id = "r1",
                LetterId = "l2",
                Text = "따뜻한 답장이에요",
                CreatedAt = new DateTimeOffset(2026, 10, 6, 0, 0, 0, TimeSpan.Zero),
                DeliveredAt = new DateTimeOffset(2026, 10, 6, 1, 0, 0, TimeSpan.Zero),
            });
            await vault.SaveCommentAsync(new VaultComment
            {
                Server = Seoul.Value,
                Id = "c1",
                LetterId = "l2",
                SelectedText = "새 편지",
                Content = "이 문장이 좋아요",
                CreatedAt = new DateTimeOffset(2026, 10, 7, 0, 0, 0, TimeSpan.Zero),
            });
        }

        using var offline = NewVault();
        var letters = await offline.GetLettersAsync();
        Assert.Equal(["l2", "l1"], letters.Select(l => l.Id).ToArray());
        var newest = letters[0];
        Assert.Equal("새 편지", newest.ProcessedText);
        Assert.Equal(["lonely", "tired"], newest.EmotionTags.ToArray());
        Assert.Equal(["work"], newest.SituationTags.ToArray());
        Assert.Equal(LetterStatus.Approved, newest.Status);
        Assert.Equal(RiskLevel.Normal, newest.RiskLevel);
        Assert.Equal(ReplyType.Comfort, newest.DesiredReplyType);
        Assert.Equal(new DateTimeOffset(2026, 10, 5, 9, 30, 0, TimeSpan.Zero), newest.CreatedAt);

        var entry = await offline.GetLetterAsync(Seoul, "l2");
        Assert.NotNull(entry);
        Assert.Equal("따뜻한 답장이에요", Assert.Single(entry.Replies).Text);
        Assert.Equal("이 문장이 좋아요", Assert.Single(entry.Comments).Content);
        Assert.True(await offline.ContainsReplyAsync(Seoul, "r1"));
        Assert.True(await offline.ContainsCommentAsync(Seoul, "c1"));
        Assert.False(await offline.ContainsReplyAsync(Shanghai, "r1"));
        Assert.Null(await offline.GetLetterAsync(Shanghai, "l2"));
    }

    [Fact]
    public async Task Saving_again_updates_in_place_and_keeps_known_fields()
    {
        using var vault = NewVault();
        await vault.SaveLetterAsync(Letter("l1", "처음", 1));
        await vault.SaveLetterAsync(Letter("l1", "고친 문장", 1) with
        {
            Status = LetterStatus.Pending,
            RiskLevel = null,
            DesiredReplyType = null,
            EmotionTags = [],
        });
        var letter = Assert.Single(await vault.GetLettersAsync());
        Assert.Equal("고친 문장", letter.ProcessedText);
        Assert.Equal(LetterStatus.Pending, letter.Status);
        Assert.Equal(RiskLevel.Normal, letter.RiskLevel);
        Assert.Equal(ReplyType.Comfort, letter.DesiredReplyType);
        Assert.Empty(letter.EmotionTags);
    }

    [Fact]
    public async Task Removing_a_letter_removes_what_was_kept_for_it_and_servers_are_separate()
    {
        using var vault = NewVault();
        await vault.SaveLetterAsync(Letter("l1", "서울 편지", 1));
        await vault.SaveLetterAsync(Letter("l1", "上海的信", 2, Shanghai));
        await vault.SaveReplyAsync(new VaultReply
        {
            Server = Seoul.Value, Id = "r1", LetterId = "l1", Text = "답장", CreatedAt = DateTimeOffset.UnixEpoch,
        });

        Assert.Equal(2, (await vault.GetLettersAsync()).Count);
        Assert.Single(await vault.GetLettersAsync(Shanghai));

        Assert.True(await vault.RemoveLetterAsync(Seoul, "l1"));
        Assert.False(await vault.ContainsReplyAsync(Seoul, "r1"));
        Assert.False(await vault.RemoveLetterAsync(Seoul, "l1"));
        Assert.Equal("上海的信", Assert.Single(await vault.GetLettersAsync()).ProcessedText);

        Assert.Equal(1, await vault.RemoveServerAsync(Shanghai));
        Assert.Empty(await vault.GetLettersAsync());
    }

    [Fact]
    public async Task Hiding_a_letter_drops_its_text_and_keeps_its_replies_out_of_sight_until_it_returns()
    {
        using var vault = NewVault();
        await vault.SaveLetterAsync(Letter("l1", "가려질 편지", 1));
        await vault.SaveLetterAsync(Letter("l2", "남는 편지", 2));
        await vault.SaveReplyAsync(new VaultReply
        {
            Server = Seoul.Value, Id = "r1", LetterId = "l1", Text = "간직한 답장", CreatedAt = DateTimeOffset.UnixEpoch,
        });

        Assert.True(await vault.HideLetterAsync(Seoul, "l1"));
        Assert.False(await vault.HideLetterAsync(Seoul, "l1"));

        Assert.Null(await vault.GetLetterAsync(Seoul, "l1"));
        Assert.Equal(["l2"], (await vault.GetEntriesAsync()).Select(e => e.Letter.Id));
        var markdown = await vault.ExportMarkdownAsync("ko_KR");
        Assert.DoesNotContain("가려질 편지", markdown, StringComparison.Ordinal);
        Assert.DoesNotContain("간직한 답장", markdown, StringComparison.Ordinal);
        Assert.True(await vault.ContainsReplyAsync(Seoul, "r1"), "the user's choice to keep the reply survives");

        await vault.SaveLetterAsync(Letter("l1", "가려질 편지", 1));
        Assert.Single((await vault.GetLetterAsync(Seoul, "l1"))!.Replies);
    }

    [Fact]
    public async Task Erase_deletes_the_database_and_forgets_the_key()
    {
        using var vault = NewVault();
        await vault.SaveLetterAsync(Letter("l1", "지울 편지", 1));
        Assert.True(vault.Exists);

        await vault.EraseAsync();
        Assert.False(vault.Exists);
        Assert.False(File.Exists(DatabasePath + "-wal"));
        Assert.Null(await _secureStore.GetAsync(KeepsakeVaultService.KeyStoreKey));

        // The vault starts fresh with a new key afterwards.
        Assert.Empty(await vault.GetLettersAsync());
        Assert.NotNull(await _secureStore.GetAsync(KeepsakeVaultService.KeyStoreKey));
    }

    [Fact]
    public async Task A_wrong_or_missing_key_never_opens_the_vault_and_erase_recovers()
    {
        using (var vault = NewVault())
        {
            await vault.SaveLetterAsync(Letter("l1", "잠긴 편지", 1));
        }

        await _secureStore.SetAsync(KeepsakeVaultService.KeyStoreKey, Convert.ToBase64String(new byte[32]));
        using (var wrongKey = NewVault())
        {
            var error = await Assert.ThrowsAsync<KeepsakeVaultUnavailableException>(() => wrongKey.GetLettersAsync());
            Assert.Equal(VaultUnavailableReason.KeyRejected, error.Reason);
        }

        await _secureStore.RemoveAsync(KeepsakeVaultService.KeyStoreKey);
        using var missingKey = NewVault();
        var missing = await Assert.ThrowsAsync<KeepsakeVaultUnavailableException>(() => missingKey.GetLettersAsync());
        Assert.Equal(VaultUnavailableReason.KeyMissing, missing.Reason);
        Assert.Null(await _secureStore.GetAsync(KeepsakeVaultService.KeyStoreKey));

        await missingKey.EraseAsync();
        Assert.Empty(await missingKey.GetLettersAsync());
    }

    [Fact]
    public async Task Export_renders_a_localized_markdown_keepsake_through_the_saver()
    {
        using var vault = NewVault();
        await vault.SaveLetterAsync(Letter("l1", "# 제목처럼 보이는 줄\n둘째 줄", 1));
        await vault.SaveReplyAsync(new VaultReply
        {
            Server = Seoul.Value, Id = "r1", LetterId = "l1", Text = "곁에 있을게요", CreatedAt = DateTimeOffset.UnixEpoch,
        });
        await vault.SaveCommentAsync(new VaultComment
        {
            Server = Seoul.Value, Id = "c1", LetterId = "l1", SelectedText = "둘째 줄", Content = "마음에 남아요",
            CreatedAt = DateTimeOffset.UnixEpoch,
        });

        var catalog = LocaleCatalog.Embedded;
        var markdown = await vault.ExportMarkdownAsync("ko_KR");
        Assert.StartsWith("# " + catalog.Translate("ko_KR", LocaleKeys.VaultExportTitle), markdown, StringComparison.Ordinal);
        Assert.Contains(catalog.Translate("ko_KR", LocaleKeys.VaultExportPrivacyNote), markdown, StringComparison.Ordinal);
        Assert.Contains(@"\# 제목처럼 보이는 줄", markdown, StringComparison.Ordinal);
        Assert.Contains("둘째 줄", markdown, StringComparison.Ordinal);
        Assert.Contains("곁에 있을게요", markdown, StringComparison.Ordinal);
        Assert.Contains("> 둘째 줄", markdown, StringComparison.Ordinal);
        Assert.Contains("마음에 남아요", markdown, StringComparison.Ordinal);
        Assert.Contains(catalog.Translate("ko_KR", "letter.status.APPROVED"), markdown, StringComparison.Ordinal);
        Assert.Contains("lonely, tired, work", markdown, StringComparison.Ordinal);
        Assert.DoesNotContain("{", markdown, StringComparison.Ordinal);

        var english = await vault.ExportMarkdownAsync("en_US");
        Assert.Contains(catalog.Translate("en_US", LocaleKeys.VaultExportTitle), english, StringComparison.Ordinal);

        var saver = new RecordingSaver(accept: true);
        Assert.True(await vault.ExportAsync(saver, "en_US"));
        Assert.Equal(KeepsakeVaultService.ExportContentType, saver.ContentType);
        Assert.Equal(catalog.Translate("en_US", LocaleKeys.VaultExportFileName) + "-20261103.md", saver.FileName);
        Assert.Equal(english, saver.Content);
        Assert.False(await vault.ExportAsync(new RecordingSaver(accept: false), "ko_KR"));
    }

    [Fact]
    public async Task A_status_from_a_newer_server_is_kept_and_exported_with_a_neutral_label()
    {
        using var vault = NewVault();
        await vault.SaveLetterAsync(Letter("l1", "새 상태의 편지", 1) with { Status = LetterStatus.Unrecognized });

        Assert.Equal(LetterStatus.Unrecognized, Assert.Single(await vault.GetLettersAsync()).Status);
        var markdown = await vault.ExportMarkdownAsync("ko_KR");
        Assert.Contains(LocaleCatalog.Embedded.Translate("ko_KR", LocaleKeys.StatusUnrecognized), markdown, StringComparison.Ordinal);
        Assert.DoesNotContain("status.", markdown, StringComparison.Ordinal);
    }

    [Fact]
    public async Task Export_of_an_empty_vault_says_so()
    {
        using var vault = NewVault();
        var markdown = await vault.ExportMarkdownAsync("zh_CN");
        Assert.Contains(LocaleCatalog.Embedded.Translate("zh_CN", LocaleKeys.VaultExportEmpty), markdown, StringComparison.Ordinal);
    }

    [Fact]
    public void Dto_mapping_keeps_only_the_authors_unmasked_letters()
    {
        var inbox = new InboxLetter
        {
            Id = "l9",
            CreatedAt = DateTimeOffset.UnixEpoch,
            DesiredReplyType = ReplyType.Advice,
            EmotionTags = ["calm"],
            SituationTags = [],
            Masked = false,
            MaxReplies = 7,
            ProcessedText = "보관할 편지",
            ReplyCount = 0,
            RiskLevel = RiskLevel.Normal,
            Status = LetterStatus.Pending,
        };
        var kept = VaultLetter.FromInbox(Seoul, inbox);
        Assert.NotNull(kept);
        Assert.Equal(Seoul.Value, kept.Server);
        Assert.Equal("보관할 편지", kept.ProcessedText);
        Assert.Null(VaultLetter.FromInbox(Seoul, inbox with { Masked = true, ProcessedText = null }));

        var sent = new ConfirmedLetter
        {
            Id = "l10", Masked = false, ProcessedText = "확정된 편지", RiskLevel = RiskLevel.Normal, Status = LetterStatus.Pending,
        };
        var confirmed = VaultLetter.FromConfirmed(Seoul, sent, DateTimeOffset.UnixEpoch, ReplyType.JustBeingHeard, "ko_KR");
        Assert.NotNull(confirmed);
        Assert.Equal(RiskLevel.Normal, confirmed.RiskLevel);
        Assert.Equal(ReplyType.JustBeingHeard, confirmed.DesiredReplyType);
        // Held for review (masked), or an older server that does not say: not kept.
        Assert.Null(VaultLetter.FromConfirmed(Seoul, sent with { Masked = true, RiskLevel = RiskLevel.Sensitive }, DateTimeOffset.UnixEpoch));
        Assert.Null(VaultLetter.FromConfirmed(Seoul, sent with { Masked = null }, DateTimeOffset.UnixEpoch));

        var reply = VaultReply.From(Seoul, new ReceivedReplyDto
        {
            Id = "r9", LetterId = "l9", CoachedText = "답장", CreatedAt = DateTimeOffset.UnixEpoch,
            DeliveredAt = DateTimeOffset.UnixEpoch, FeedbackGiven = false,
        });
        Assert.Equal("l9", reply.LetterId);
        Assert.Equal("답장", reply.Text);
    }

    private sealed class RecordingSaver(bool accept) : IKeepsakeFileSaver
    {
        public string? FileName { get; private set; }

        public string? ContentType { get; private set; }

        public string? Content { get; private set; }

        public async Task<bool> SaveAsync(string suggestedFileName, string contentType, Stream content,
            CancellationToken cancellationToken = default)
        {
            FileName = suggestedFileName;
            ContentType = contentType;
            using var reader = new StreamReader(content, Encoding.UTF8);
            Content = await reader.ReadToEndAsync(cancellationToken);
            return accept;
        }
    }
}
