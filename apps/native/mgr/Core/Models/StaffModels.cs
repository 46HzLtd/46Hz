using System.Globalization;

namespace Hz46.Mgr.Core.Models;

// `hz-server staff … --json` (crates/hz-server/src/staff_cli.rs).

/// <summary>
/// One staff account (<c>StaffAccountJson</c>): never a digest or a secret. Staff sign in to the web console with a
/// passkey; the three words an admin or <c>staff add|reset</c> issues only enroll the first passkey, once, before they
/// expire. The passkey fields are <c>null</c> in the document of an hz-server from before passkeys (which never reaches a
/// matching manager in one release, but must not read as "nobody can sign in").
/// </summary>
public sealed class StaffAccount
{
    public string LoginId { get; init; } = string.Empty;

    public string DisplayName { get; init; } = string.Empty;

    /// <summary><c>ADMIN</c> | <c>MODERATOR</c> | <c>COUNSELOR</c> (another value from a newer hz-server is shown as it is).</summary>
    public string Role { get; init; } = string.Empty;

    /// <summary><c>ACTIVE</c> | <c>DISABLED</c>.</summary>
    public string Status { get; init; } = string.Empty;

    /// <summary>The representative's account (requests from authorities).</summary>
    public bool Representative { get; init; }

    /// <summary>A development account (<c>admin</c> / <c>moderator</c> / <c>counselor</c> with public enrollment words).</summary>
    public bool DevSeeded { get; init; }

    /// <summary>How many passkeys the account holds (it signs in with any of them); <c>null</c> from an older hz-server.</summary>
    public int? Passkeys { get; init; }

    /// <summary>No passkey yet: the holder still has to enroll one with the enrollment words.</summary>
    public bool? EnrollmentPending { get; init; }

    /// <summary>When the account's unused enrollment words stop working (RFC 3339); <c>null</c> when it holds none.</summary>
    public string? EnrollmentExpiresAt { get; init; }

    /// <summary>Older hz-server flag (<c>hasWords</c>) before passkeys; <c>null</c> in current passkey documents.</summary>
    public bool? HasWords { get; init; }

    public string CreatedAt { get; init; } = string.Empty;

    public string? LastLoginAt { get; init; }

    public bool IsAdmin => Role == "ADMIN";

    public bool IsActive => Status == "ACTIVE";

    /// <summary>The document says how the account signs in (an hz-server with passkeys).</summary>
    public bool KnowsPasskeys => Passkeys is not null;

    /// <summary>When the enrollment words expire, or <c>null</c> when the account holds none (or the time does not read).</summary>
    public DateTimeOffset? EnrollmentExpiry =>
        EnrollmentExpiresAt is { Length: > 0 } text
        && DateTimeOffset.TryParse(text, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)
            ? at
            : null;

    /// <summary>The account holds enrollment words that still work at <paramref name="now"/> (an unreadable expiry counts
    /// as working: hz-server, not the manager, decides when the words stop).</summary>
    public bool HasWordsAt(DateTimeOffset now) =>
        EnrollmentExpiresAt is { Length: > 0 } && (EnrollmentExpiry is not { } expiry || expiry > now);

    /// <summary>
    /// The account can sign in (with a passkey) or enroll one (with words that still work) at <paramref name="now"/>.
    /// An older hz-server's document without <see cref="Passkeys"/> falls back to <see cref="HasWords"/>, and counts
    /// as yes when both are <c>null</c> so an unknown format raises no false alarm.
    /// </summary>
    public bool CanSignInAt(DateTimeOffset now) =>
        Passkeys is { } count ? count > 0 || HasWordsAt(now) : HasWords ?? true;

    /// <summary>An ACTIVE ADMIN that can sign in to the staff console, or enroll its first passkey, at <paramref name="now"/>.</summary>
    public bool IsUsableAdminAt(DateTimeOffset now) => IsAdmin && IsActive && CanSignInAt(now);
}

/// <summary><c>staff list --json</c>.</summary>
public sealed class StaffListReport
{
    public IReadOnlyList<StaffAccount> Accounts { get; init; } = [];

    /// <summary>At least one ADMIN account can sign in (or enroll its first passkey) at <paramref name="now"/>.</summary>
    public bool HasUsableAdminAt(DateTimeOffset now) => Accounts.Any(a => a.IsUsableAdminAt(now));
}

/// <summary>
/// <c>staff add</c> / <c>staff reset --json</c>: the account and its three enrollment words, which enroll the holder's
/// first passkey once, before they expire. The words exist only in this object, are shown once in a dialog and are
/// never logged, saved or copied anywhere else; <see cref="ToString"/> hides them so an accidental trace or exception
/// message cannot carry them.
/// </summary>
public sealed class StaffWordsReport
{
    public StaffAccount Account { get; init; } = new();

    public string Words { get; init; } = string.Empty;

    public override string ToString() => $"StaffWordsReport {{ Account = {Account.LoginId}, Words = (hidden) }}";
}

/// <summary><c>staff disable</c> / <c>enable</c> / <c>representative --json</c>.</summary>
public sealed class StaffChangeReport
{
    public StaffAccount Account { get; init; } = new();

    public bool Changed { get; init; }
}

/// <summary>The role of a new account, as <c>staff add --role</c> spells it.</summary>
public enum StaffRole
{
    Admin,
    Moderator,

    /// <summary>Answers the letters of people aged 14 to 17 (the counselor pool) from the web console; it does not
    /// moderate. <c>--role counselor</c>, <c>COUNSELOR</c> in <c>staff list</c>.</summary>
    Counselor,
}
