using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using SQLite;

namespace Hz46.Core.Vault;

/// <summary>
/// The keepsake vault: an encrypted database in app data holding the user's own letters (kept automatically),
/// and the delivered replies and passage comments the user chose to keep. Readable offline. The 256-bit key is
/// generated once and kept in <see cref="ISecureStore"/>; tokens and migration codes are never stored here.
/// The file is in the SQLCipher 4 format (AES-256 pages with HMAC-SHA512, the raw 256-bit key), written and read by
/// SQLite3 Multiple Ciphers in its SQLCipher mode, so vaults made by earlier builds (SQLCipher 4.5) open unchanged.
/// Exported as a Markdown keepsake through <see cref="IKeepsakeFileSaver"/>; wiped by <see cref="EraseAsync"/>
/// (explicit "erase vault", or log out everywhere). Never logs letter text.
/// </summary>
public sealed class KeepsakeVaultService : IDisposable
{
    /// <summary><see cref="ISecureStore"/> key of the base64 database key.</summary>
    public const string KeyStoreKey = "hz46.vault.key.v1";

    /// <summary>Content type of <see cref="ExportAsync"/>.</summary>
    public const string ExportContentType = "text/markdown";

    private const int SchemaVersion = 1;
    private const int KeyBytes = 32;

    private static readonly string[] SidecarSuffixes = ["-wal", "-shm", "-journal"];

    /// <summary>Selects the SQLite3 Multiple Ciphers native library once (sqlite-net-base brings no provider).</summary>
    private static readonly Lazy<bool> NativeLibrary = new(() =>
    {
        SQLitePCL.Batteries_V2.Init();
        return true;
    }, LazyThreadSafetyMode.ExecutionAndPublication);

    private readonly ISecureStore _secureStore;
    private readonly LocaleCatalog _catalog;
    private readonly TimeProvider _time;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private SQLiteConnection? _connection;
    private bool _disposed;

    /// <param name="databasePath">Database file, e.g. <c>Path.Combine(FileSystem.AppDataDirectory, "vault.db")</c>.</param>
    /// <param name="secureStore">Holds the database key.</param>
    /// <param name="catalog">Copy for the export (default: the embedded locales).</param>
    /// <param name="timeProvider">Clock and local time zone for the export (default: system).</param>
    [DynamicDependency(DynamicallyAccessedMemberTypes.PublicProperties | DynamicallyAccessedMemberTypes.PublicConstructors, typeof(LetterRow))]
    [DynamicDependency(DynamicallyAccessedMemberTypes.PublicProperties | DynamicallyAccessedMemberTypes.PublicConstructors, typeof(ReplyRow))]
    [DynamicDependency(DynamicallyAccessedMemberTypes.PublicProperties | DynamicallyAccessedMemberTypes.PublicConstructors, typeof(CommentRow))]
    public KeepsakeVaultService(string databasePath, ISecureStore secureStore, LocaleCatalog? catalog = null,
        TimeProvider? timeProvider = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(databasePath);
        DatabasePath = Path.GetFullPath(databasePath);
        _secureStore = secureStore ?? throw new ArgumentNullException(nameof(secureStore));
        _catalog = catalog ?? LocaleCatalog.Embedded;
        _time = timeProvider ?? TimeProvider.System;
    }

    public string DatabasePath { get; }

    /// <summary>Whether a vault database exists on this device.</summary>
    public bool Exists => File.Exists(DatabasePath);

    /// <summary>The version of the loaded encryption library, e.g. <c>SQLite3 Multiple Ciphers 2.6.1</c> (proves
    /// encryption support).</summary>
    public Task<string> GetCipherVersionAsync(CancellationToken cancellationToken = default) =>
        RunAsync(connection => connection.ExecuteScalar<string>("SELECT sqlite3mc_version()") ?? string.Empty, cancellationToken);

    /// <summary>Keeps (inserts or replaces) one of the user's letters.</summary>
    public Task SaveLetterAsync(VaultLetter letter, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(letter);
        var savedAt = Now();
        return RunAsync(connection => connection.Execute(
            """
            INSERT INTO vault_letters (server, id, processed_text, emotion_tags, situation_tags, status, risk_level,
                desired_reply_type, language, created_at, saved_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT (server, id) DO UPDATE SET processed_text = excluded.processed_text,
                emotion_tags = excluded.emotion_tags, situation_tags = excluded.situation_tags,
                status = excluded.status, risk_level = COALESCE(excluded.risk_level, vault_letters.risk_level),
                desired_reply_type = COALESCE(excluded.desired_reply_type, vault_letters.desired_reply_type),
                language = COALESCE(excluded.language, vault_letters.language), saved_at = excluded.saved_at
            """,
            letter.Server, letter.Id, letter.ProcessedText, Tags(letter.EmotionTags), Tags(letter.SituationTags),
            WireEnum.ToWire(letter.Status), Wire(letter.RiskLevel), Wire(letter.DesiredReplyType), letter.Language,
            letter.CreatedAt.ToUnixTimeMilliseconds(), savedAt), cancellationToken);
    }

    /// <summary>Keeps a delivered reply.</summary>
    public Task SaveReplyAsync(VaultReply reply, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(reply);
        var savedAt = Now();
        return RunAsync(connection => connection.Execute(
            """
            INSERT INTO vault_replies (server, id, letter_id, text, created_at, delivered_at, saved_at)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT (server, id) DO UPDATE SET text = excluded.text, delivered_at = excluded.delivered_at,
                saved_at = excluded.saved_at
            """,
            reply.Server, reply.Id, reply.LetterId, reply.Text, reply.CreatedAt.ToUnixTimeMilliseconds(),
            reply.DeliveredAt?.ToUnixTimeMilliseconds(), savedAt), cancellationToken);
    }

    /// <summary>Keeps a passage comment.</summary>
    public Task SaveCommentAsync(VaultComment comment, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(comment);
        var savedAt = Now();
        return RunAsync(connection => connection.Execute(
            """
            INSERT INTO vault_comments (server, id, letter_id, selected_text, content, created_at, saved_at)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT (server, id) DO UPDATE SET selected_text = excluded.selected_text,
                content = excluded.content, saved_at = excluded.saved_at
            """,
            comment.Server, comment.Id, comment.LetterId, comment.SelectedText, comment.Content,
            comment.CreatedAt.ToUnixTimeMilliseconds(), savedAt), cancellationToken);
    }

    /// <summary>Kept letters, newest first (all servers, or one).</summary>
    public Task<IReadOnlyList<VaultLetter>> GetLettersAsync(ServerOrigin? server = null, CancellationToken cancellationToken = default) =>
        RunAsync<IReadOnlyList<VaultLetter>>(connection =>
        {
            var rows = server is null
                ? connection.Query<LetterRow>("SELECT * FROM vault_letters ORDER BY created_at DESC, id")
                : connection.Query<LetterRow>(
                    "SELECT * FROM vault_letters WHERE server = ? ORDER BY created_at DESC, id", server.Value);
            return [.. rows.Select(ToLetter)];
        }, cancellationToken);

    /// <summary>One kept letter with its kept replies and comments, or <c>null</c>.</summary>
    public Task<VaultLetterEntry?> GetLetterAsync(ServerOrigin server, string letterId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentException.ThrowIfNullOrEmpty(letterId);
        return RunAsync(connection =>
        {
            var row = connection.Query<LetterRow>(
                "SELECT * FROM vault_letters WHERE server = ? AND id = ?", server.Value, letterId).FirstOrDefault();
            return row is null ? null : LoadEntry(connection, ToLetter(row));
        }, cancellationToken);
    }

    /// <summary>Every kept letter with its replies and comments (newest letter first).</summary>
    public Task<IReadOnlyList<VaultLetterEntry>> GetEntriesAsync(CancellationToken cancellationToken = default) =>
        RunAsync<IReadOnlyList<VaultLetterEntry>>(connection =>
            [.. connection.Query<LetterRow>("SELECT * FROM vault_letters ORDER BY created_at DESC, id")
                .Select(row => LoadEntry(connection, ToLetter(row)))], cancellationToken);

    /// <summary>Whether a reply is kept (drives the "keep in vault" toggle).</summary>
    public Task<bool> ContainsReplyAsync(ServerOrigin server, string replyId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        return RunAsync(connection => connection.ExecuteScalar<int>(
            "SELECT COUNT(*) FROM vault_replies WHERE server = ? AND id = ?", server.Value, replyId) > 0, cancellationToken);
    }

    /// <summary>Whether a comment is kept.</summary>
    public Task<bool> ContainsCommentAsync(ServerOrigin server, string commentId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        return RunAsync(connection => connection.ExecuteScalar<int>(
            "SELECT COUNT(*) FROM vault_comments WHERE server = ? AND id = ?", server.Value, commentId) > 0, cancellationToken);
    }

    /// <summary>Removes a kept letter and everything kept for it.</summary>
    public Task<bool> RemoveLetterAsync(ServerOrigin server, string letterId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        return RunAsync(connection =>
        {
            var removed = 0;
            connection.RunInTransaction(() =>
            {
                connection.Execute("DELETE FROM vault_replies WHERE server = ? AND letter_id = ?", server.Value, letterId);
                connection.Execute("DELETE FROM vault_comments WHERE server = ? AND letter_id = ?", server.Value, letterId);
                removed = connection.Execute("DELETE FROM vault_letters WHERE server = ? AND id = ?", server.Value, letterId);
            });
            return removed > 0;
        }, cancellationToken);
    }

    /// <summary>
    /// Stops keeping a letter's text while the server hides it (masked): the letter leaves the offline inbox, the
    /// letter page and the export. The replies and comments kept for it stay out of sight with it, and come back
    /// when the letter is kept again.
    /// </summary>
    public Task<bool> HideLetterAsync(ServerOrigin server, string letterId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentException.ThrowIfNullOrEmpty(letterId);
        return RunAsync(connection => connection.Execute(
            "DELETE FROM vault_letters WHERE server = ? AND id = ?", server.Value, letterId) > 0, cancellationToken);
    }

    /// <summary>Stops keeping one reply.</summary>
    public Task<bool> RemoveReplyAsync(ServerOrigin server, string replyId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        return RunAsync(connection => connection.Execute(
            "DELETE FROM vault_replies WHERE server = ? AND id = ?", server.Value, replyId) > 0, cancellationToken);
    }

    /// <summary>Stops keeping one comment.</summary>
    public Task<bool> RemoveCommentAsync(ServerOrigin server, string commentId, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        return RunAsync(connection => connection.Execute(
            "DELETE FROM vault_comments WHERE server = ? AND id = ?", server.Value, commentId) > 0, cancellationToken);
    }

    /// <summary>Removes everything kept from one server (e.g. after logging out everywhere on it).</summary>
    public Task<int> RemoveServerAsync(ServerOrigin server, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(server);
        return RunAsync(connection =>
        {
            var removed = 0;
            connection.RunInTransaction(() =>
            {
                connection.Execute("DELETE FROM vault_replies WHERE server = ?", server.Value);
                connection.Execute("DELETE FROM vault_comments WHERE server = ?", server.Value);
                removed = connection.Execute("DELETE FROM vault_letters WHERE server = ?", server.Value);
            });
            return removed;
        }, cancellationToken);
    }

    /// <summary>The whole vault as a Markdown keepsake in <paramref name="locale"/>.</summary>
    public async Task<string> ExportMarkdownAsync(string locale, CancellationToken cancellationToken = default)
    {
        var entries = await GetEntriesAsync(cancellationToken).ConfigureAwait(false);
        return KeepsakeMarkdown.Render(entries, LocaleCatalog.IsSupported(locale) ? locale : LocaleCatalog.DefaultLocale,
            _catalog, _time);
    }

    /// <summary>Exports the Markdown keepsake through <paramref name="saver"/>; <c>false</c> when cancelled.</summary>
    public async Task<bool> ExportAsync(IKeepsakeFileSaver saver, string locale, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(saver);
        var markdown = await ExportMarkdownAsync(locale, cancellationToken).ConfigureAwait(false);
        using var content = new MemoryStream(Encoding.UTF8.GetBytes(markdown), writable: false);
        var fileName = KeepsakeMarkdown.FileName(locale, _catalog, _time);
        return await saver.SaveAsync(fileName, ExportContentType, content, cancellationToken).ConfigureAwait(false);
    }

    /// <summary>
    /// Wipes the vault: closes the database, deletes the file (and SQLite side files) and forgets the key.
    /// Works even when the vault cannot be opened.
    /// </summary>
    public async Task EraseAsync(CancellationToken cancellationToken = default)
    {
        await _gate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            CloseConnection();
            foreach (var path in SidecarSuffixes.Select(suffix => DatabasePath + suffix).Prepend(DatabasePath))
            {
                if (File.Exists(path))
                {
                    File.Delete(path);
                }
            }
            await _secureStore.RemoveAsync(KeyStoreKey, cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>Closes the database (it reopens on the next call).</summary>
    public async Task CloseAsync()
    {
        await _gate.WaitAsync().ConfigureAwait(false);
        try
        {
            CloseConnection();
        }
        finally
        {
            _gate.Release();
        }
    }

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }
        _disposed = true;
        CloseConnection();
        _gate.Dispose();
    }

    private long Now() => _time.GetUtcNow().ToUnixTimeMilliseconds();

    private static string Tags(IReadOnlyList<string> tags)
    {
        using var buffer = new MemoryStream();
        using (var writer = new Utf8JsonWriter(buffer))
        {
            writer.WriteStartArray();
            foreach (var tag in tags)
            {
                writer.WriteStringValue(tag);
            }
            writer.WriteEndArray();
        }
        return Encoding.UTF8.GetString(buffer.ToArray());
    }

    private static IReadOnlyList<string> ParseTags(string? json)
    {
        if (string.IsNullOrEmpty(json))
        {
            return [];
        }
        using var document = JsonDocument.Parse(json);
        return [.. document.RootElement.EnumerateArray().Select(e => e.GetString()).OfType<string>()];
    }

    private static string? Wire<T>(T? value) where T : struct, Enum => value is { } v ? WireEnum.ToWire(v) : null;

    private static VaultLetter ToLetter(LetterRow row) => new()
    {
        Server = row.Server,
        Id = row.Id,
        ProcessedText = row.ProcessedText,
        EmotionTags = ParseTags(row.EmotionTags),
        SituationTags = ParseTags(row.SituationTags),
        Status = WireEnum.Parse<LetterStatus>(row.Status) ?? LetterStatus.Pending,
        RiskLevel = WireEnum.Parse<RiskLevel>(row.RiskLevel),
        DesiredReplyType = WireEnum.Parse<ReplyType>(row.DesiredReplyType),
        Language = row.Language,
        CreatedAt = DateTimeOffset.FromUnixTimeMilliseconds(row.CreatedAt),
    };

    private static VaultLetterEntry LoadEntry(SQLiteConnection connection, VaultLetter letter)
    {
        var replies = connection.Query<ReplyRow>(
                "SELECT * FROM vault_replies WHERE server = ? AND letter_id = ? ORDER BY created_at, id", letter.Server, letter.Id)
            .Select(row => new VaultReply
            {
                Server = row.Server,
                Id = row.Id,
                LetterId = row.LetterId,
                Text = row.Text,
                CreatedAt = DateTimeOffset.FromUnixTimeMilliseconds(row.CreatedAt),
                DeliveredAt = row.DeliveredAt is { } delivered ? DateTimeOffset.FromUnixTimeMilliseconds(delivered) : null,
            });
        var comments = connection.Query<CommentRow>(
                "SELECT * FROM vault_comments WHERE server = ? AND letter_id = ? ORDER BY created_at, id", letter.Server, letter.Id)
            .Select(row => new VaultComment
            {
                Server = row.Server,
                Id = row.Id,
                LetterId = row.LetterId,
                SelectedText = row.SelectedText,
                Content = row.Content,
                CreatedAt = DateTimeOffset.FromUnixTimeMilliseconds(row.CreatedAt),
            });
        return new VaultLetterEntry(letter, [.. replies], [.. comments]);
    }

    private async Task<T> RunAsync<T>(Func<SQLiteConnection, T> work, CancellationToken cancellationToken)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        await _gate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            var connection = await OpenAsync(cancellationToken).ConfigureAwait(false);
            return await Task.Run(() => work(connection), cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    private async Task<SQLiteConnection> OpenAsync(CancellationToken cancellationToken)
    {
        if (_connection is not null)
        {
            return _connection;
        }
        var key = await GetOrCreateKeyAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            _connection = await Task.Run(() => Open(key), cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            CryptographicOperations.ZeroMemory(key);
        }
        return _connection;
    }

    private SQLiteConnection Open(byte[] key)
    {
        var directory = Path.GetDirectoryName(DatabasePath);
        if (!string.IsNullOrEmpty(directory))
        {
            Directory.CreateDirectory(directory);
        }
        _ = NativeLibrary.Value;
        var options = new SQLiteConnectionString(
            DatabasePath,
            SQLiteOpenFlags.ReadWrite | SQLiteOpenFlags.Create | SQLiteOpenFlags.FullMutex,
            storeDateTimeAsTicks: true,
            key: key,
            preKeyAction: UseSqlCipher4);
        var connection = new SQLiteConnection(options);
        try
        {
            try
            {
                // The first read decrypts page 1: a wrong key fails here (SQLITE_NOTADB).
                connection.ExecuteScalar<int>("SELECT COUNT(*) FROM sqlite_master");
            }
            catch (SQLiteException e)
            {
                throw new KeepsakeVaultUnavailableException(VaultUnavailableReason.KeyRejected, e);
            }
            Migrate(connection);
            return connection;
        }
        catch
        {
            connection.Dispose();
            throw;
        }
    }

    /// <summary>
    /// Runs before the key is applied: the SQLCipher scheme with the SQLCipher 4 settings (the library's own default
    /// is ChaCha20-Poly1305, which cannot read the existing vaults). A library without these pragmas (plain SQLite
    /// would accept the key and store the file in clear) is refused.
    /// </summary>
    private static void UseSqlCipher4(SQLiteConnection connection)
    {
        string? cipher;
        try
        {
            cipher = connection.ExecuteScalar<string>("PRAGMA cipher = 'sqlcipher'");
            _ = connection.ExecuteScalar<int>("PRAGMA legacy = 4");
        }
        catch (SQLiteException e)
        {
            throw new KeepsakeVaultUnavailableException(VaultUnavailableReason.CipherUnavailable, e);
        }
        if (!string.Equals(cipher, "sqlcipher", StringComparison.OrdinalIgnoreCase))
        {
            throw new KeepsakeVaultUnavailableException(VaultUnavailableReason.CipherUnavailable);
        }
    }

    private static void Migrate(SQLiteConnection connection)
    {
        var version = connection.ExecuteScalar<int>("PRAGMA user_version");
        if (version >= SchemaVersion)
        {
            return;
        }
        connection.RunInTransaction(() =>
        {
            connection.Execute(
                """
                CREATE TABLE IF NOT EXISTS vault_letters (
                    server TEXT NOT NULL, id TEXT NOT NULL, processed_text TEXT NOT NULL,
                    emotion_tags TEXT NOT NULL, situation_tags TEXT NOT NULL, status TEXT NOT NULL,
                    risk_level TEXT, desired_reply_type TEXT, language TEXT,
                    created_at INTEGER NOT NULL, saved_at INTEGER NOT NULL,
                    PRIMARY KEY (server, id))
                """);
            connection.Execute(
                """
                CREATE TABLE IF NOT EXISTS vault_replies (
                    server TEXT NOT NULL, id TEXT NOT NULL, letter_id TEXT NOT NULL, text TEXT NOT NULL,
                    created_at INTEGER NOT NULL, delivered_at INTEGER, saved_at INTEGER NOT NULL,
                    PRIMARY KEY (server, id))
                """);
            connection.Execute(
                """
                CREATE TABLE IF NOT EXISTS vault_comments (
                    server TEXT NOT NULL, id TEXT NOT NULL, letter_id TEXT NOT NULL, selected_text TEXT NOT NULL,
                    content TEXT NOT NULL, created_at INTEGER NOT NULL, saved_at INTEGER NOT NULL,
                    PRIMARY KEY (server, id))
                """);
            connection.Execute("CREATE INDEX IF NOT EXISTS vault_replies_letter ON vault_replies (server, letter_id)");
            connection.Execute("CREATE INDEX IF NOT EXISTS vault_comments_letter ON vault_comments (server, letter_id)");
            connection.Execute($"PRAGMA user_version = {SchemaVersion.ToString(CultureInfo.InvariantCulture)}");
        });
    }

    private async Task<byte[]> GetOrCreateKeyAsync(CancellationToken cancellationToken)
    {
        var stored = await _secureStore.GetAsync(KeyStoreKey, cancellationToken).ConfigureAwait(false);
        if (stored is not null)
        {
            var key = new byte[KeyBytes];
            if (Convert.TryFromBase64String(stored, key, out var written) && written == KeyBytes)
            {
                return key;
            }
            throw new KeepsakeVaultUnavailableException(VaultUnavailableReason.KeyRejected);
        }
        if (File.Exists(DatabasePath))
        {
            // Never mint a new key for an existing database: it could not be opened anyway.
            throw new KeepsakeVaultUnavailableException(VaultUnavailableReason.KeyMissing);
        }
        var fresh = RandomNumberGenerator.GetBytes(KeyBytes);
        await _secureStore.SetAsync(KeyStoreKey, Convert.ToBase64String(fresh), cancellationToken).ConfigureAwait(false);
        return fresh;
    }

    private void CloseConnection()
    {
        _connection?.Dispose();
        _connection = null;
    }

    [Table("vault_letters")]
    internal sealed class LetterRow
    {
        [Column("server")] public string Server { get; set; } = string.Empty;
        [Column("id")] public string Id { get; set; } = string.Empty;
        [Column("processed_text")] public string ProcessedText { get; set; } = string.Empty;
        [Column("emotion_tags")] public string EmotionTags { get; set; } = "[]";
        [Column("situation_tags")] public string SituationTags { get; set; } = "[]";
        [Column("status")] public string Status { get; set; } = string.Empty;
        [Column("risk_level")] public string? RiskLevel { get; set; }
        [Column("desired_reply_type")] public string? DesiredReplyType { get; set; }
        [Column("language")] public string? Language { get; set; }
        [Column("created_at")] public long CreatedAt { get; set; }
        [Column("saved_at")] public long SavedAt { get; set; }
    }

    [Table("vault_replies")]
    internal sealed class ReplyRow
    {
        [Column("server")] public string Server { get; set; } = string.Empty;
        [Column("id")] public string Id { get; set; } = string.Empty;
        [Column("letter_id")] public string LetterId { get; set; } = string.Empty;
        [Column("text")] public string Text { get; set; } = string.Empty;
        [Column("created_at")] public long CreatedAt { get; set; }
        [Column("delivered_at")] public long? DeliveredAt { get; set; }
        [Column("saved_at")] public long SavedAt { get; set; }
    }

    [Table("vault_comments")]
    internal sealed class CommentRow
    {
        [Column("server")] public string Server { get; set; } = string.Empty;
        [Column("id")] public string Id { get; set; } = string.Empty;
        [Column("letter_id")] public string LetterId { get; set; } = string.Empty;
        [Column("selected_text")] public string SelectedText { get; set; } = string.Empty;
        [Column("content")] public string Content { get; set; } = string.Empty;
        [Column("created_at")] public long CreatedAt { get; set; }
        [Column("saved_at")] public long SavedAt { get; set; }
    }
}
