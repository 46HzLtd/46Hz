using System.Text;
using Hz46.Core.Generated;
using Hz46.Core.Session;

namespace Hz46.Core.Vault;

/// <summary>One of the user's own letters kept on this device (the processed, anonymized text — never the raw
/// draft, a token or a migration code).</summary>
public sealed record VaultLetter
{
    /// <summary>Origin of the server the letter lives on (<see cref="ServerOrigin.Value"/>).</summary>
    public required string Server { get; init; }

    public required string Id { get; init; }

    public required string ProcessedText { get; init; }

    public IReadOnlyList<string> EmotionTags { get; init; } = [];

    public IReadOnlyList<string> SituationTags { get; init; } = [];

    public required LetterStatus Status { get; init; }

    public RiskLevel? RiskLevel { get; init; }

    public ReplyType? DesiredReplyType { get; init; }

    public string? Language { get; init; }

    public required DateTimeOffset CreatedAt { get; init; }

    /// <summary>A letter from the caller's inbox; <c>null</c> when the server masked its text.</summary>
    public static VaultLetter? FromInbox(ServerOrigin server, InboxLetter letter)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentNullException.ThrowIfNull(letter);
        return letter.Masked || letter.ProcessedText is null
            ? null
            : new VaultLetter
            {
                Server = server.Value,
                Id = letter.Id,
                ProcessedText = letter.ProcessedText,
                EmotionTags = letter.EmotionTags,
                SituationTags = letter.SituationTags,
                Status = letter.Status,
                RiskLevel = letter.RiskLevel,
                DesiredReplyType = letter.DesiredReplyType,
                CreatedAt = letter.CreatedAt,
            };
    }

    /// <summary>The author's view of a letter; <c>null</c> when it is not the caller's or is masked.</summary>
    public static VaultLetter? FromDetail(ServerOrigin server, LetterDetailResponse letter)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentNullException.ThrowIfNull(letter);
        return !letter.IsAuthor || letter.Masked || letter.ProcessedText is null
            ? null
            : new VaultLetter
            {
                Server = server.Value,
                Id = letter.Id,
                ProcessedText = letter.ProcessedText,
                EmotionTags = letter.EmotionTags,
                SituationTags = letter.SituationTags,
                Status = letter.Status,
                RiskLevel = letter.RiskLevel,
                DesiredReplyType = letter.DesiredReplyType,
                Language = letter.Language,
                CreatedAt = letter.CreatedAt,
            };
    }

    /// <summary>
    /// A letter right after <c>POST /letters</c> (kept automatically); <c>null</c> when the server hides its text, or
    /// is too old to say (the inbox keeps it once it shows the letter unmasked).
    /// </summary>
    public static VaultLetter? FromConfirmed(ServerOrigin server, ConfirmedLetter letter, DateTimeOffset createdAt,
        ReplyType? desiredReplyType = null, string? language = null)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentNullException.ThrowIfNull(letter);
        return letter.Masked is not false ? null : new VaultLetter
        {
            Server = server.Value,
            Id = letter.Id,
            ProcessedText = letter.ProcessedText,
            Status = letter.Status,
            RiskLevel = letter.RiskLevel,
            DesiredReplyType = desiredReplyType,
            Language = language,
            CreatedAt = createdAt,
        };
    }
}

/// <summary>A delivered reply to one of the user's letters, kept by choice.</summary>
public sealed record VaultReply
{
    public required string Server { get; init; }

    public required string Id { get; init; }

    public required string LetterId { get; init; }

    public required string Text { get; init; }

    public required DateTimeOffset CreatedAt { get; init; }

    public DateTimeOffset? DeliveredAt { get; init; }

    public static VaultReply From(ServerOrigin server, ReceivedReplyDto reply)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentNullException.ThrowIfNull(reply);
        return new VaultReply
        {
            Server = server.Value,
            Id = reply.Id,
            LetterId = reply.LetterId,
            Text = reply.CoachedText,
            CreatedAt = reply.CreatedAt,
            DeliveredAt = reply.DeliveredAt,
        };
    }

    public static VaultReply From(ServerOrigin server, string letterId, ReplyView reply)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentException.ThrowIfNullOrEmpty(letterId);
        ArgumentNullException.ThrowIfNull(reply);
        return new VaultReply
        {
            Server = server.Value,
            Id = reply.Id,
            LetterId = letterId,
            Text = reply.CoachedText,
            CreatedAt = reply.CreatedAt,
            DeliveredAt = reply.DeliveredAt,
        };
    }
}

/// <summary>A passage comment (quote + note) on one of the user's letters, kept by choice.</summary>
public sealed record VaultComment
{
    public required string Server { get; init; }

    public required string Id { get; init; }

    public required string LetterId { get; init; }

    public required string SelectedText { get; init; }

    public required string Content { get; init; }

    public required DateTimeOffset CreatedAt { get; init; }

    public static VaultComment From(ServerOrigin server, string letterId, CommentView comment)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentException.ThrowIfNullOrEmpty(letterId);
        ArgumentNullException.ThrowIfNull(comment);
        return new VaultComment
        {
            Server = server.Value,
            Id = comment.Id,
            LetterId = letterId,
            SelectedText = comment.SelectedText,
            Content = comment.Content,
            CreatedAt = comment.CreatedAt,
        };
    }
}

/// <summary>A kept letter with the replies and comments kept for it (oldest first).</summary>
public sealed record VaultLetterEntry(VaultLetter Letter, IReadOnlyList<VaultReply> Replies, IReadOnlyList<VaultComment> Comments);

/// <summary>Where an exported keepsake file goes (MAUI: a save dialog / share sheet).</summary>
public interface IKeepsakeFileSaver
{
    /// <summary>Saves <paramref name="content"/>; <c>false</c> when the user cancelled.</summary>
    Task<bool> SaveAsync(string suggestedFileName, string contentType, Stream content, CancellationToken cancellationToken = default);
}

/// <summary>Why the vault cannot be opened.</summary>
public enum VaultUnavailableReason
{
    /// <summary>The database exists but its key is gone from secure storage (e.g. restored from a backup).</summary>
    KeyMissing,

    /// <summary>The stored key does not open the database.</summary>
    KeyRejected,

    /// <summary>The SQLite library loaded without the cipher extension (SQLite3 Multiple Ciphers in SQLCipher mode).</summary>
    CipherUnavailable,
}

/// <summary>The vault cannot be opened; the only way forward is <see cref="KeepsakeVaultService.EraseAsync"/>.</summary>
public sealed class KeepsakeVaultUnavailableException(VaultUnavailableReason reason, Exception? inner = null)
    : Exception($"The keepsake vault cannot be opened ({reason}).", inner)
{
    public VaultUnavailableReason Reason { get; } = reason;
}

/// <summary>UPPER_SNAKE wire names of the generated API enums (stable storage values).</summary>
internal static class WireEnum
{
    public static string ToWire<T>(T value) where T : struct, Enum
    {
        var name = value.ToString();
        var output = new StringBuilder(name.Length + 4);
        for (var i = 0; i < name.Length; i++)
        {
            if (i > 0 && char.IsUpper(name[i]))
            {
                output.Append('_');
            }
            output.Append(char.ToUpperInvariant(name[i]));
        }
        return output.ToString();
    }

    public static T? Parse<T>(string? wire) where T : struct, Enum =>
        wire is not null && Enum.TryParse<T>(wire.Replace("_", string.Empty, StringComparison.Ordinal), ignoreCase: true, out var value)
            ? value
            : null;
}
