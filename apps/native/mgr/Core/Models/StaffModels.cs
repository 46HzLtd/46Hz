using System.Globalization;

namespace Hz46.Mgr.Core.Models;

// `hz-server staff … --json` (crates/hz-server/src/staff_cli.rs).

/// <summary>
/// One staff account (<c>StaffAccountJson</c>): never a digest or a secret. Staff sign in to the web console with
/// three generated words alone (no login id). Newly issued words expire at <see cref="EnrollmentExpiresAt"/> unless
/// the holder signs in with them first; once signed in, they stay active until rotated on <c>/admin/account</c> or
/// reset.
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

    /// <summary>A development account (<c>admin</c> / <c>moderator</c> / <c>counselor</c> with public sign-in words).</summary>
    public bool DevSeeded { get; init; }

    /// <summary>Whether the account holds a set of sign-in words (active or waiting for first sign-in); <c>null</c> from an unknown format.</summary>
    public bool? HasWords { get; init; }

    /// <summary>The account holds newly issued words that have not been signed in with yet.</summary>
    public bool? EnrollmentPending { get; init; }

    /// <summary>When the account's unused sign-in words stop working (RFC 3339); <c>null</c> once signed in or when it holds none.</summary>
    public string? EnrollmentExpiresAt { get; init; }

    public string CreatedAt { get; init; } = string.Empty;

    public string? LastLoginAt { get; init; }

    public bool IsAdmin => Role == "ADMIN";

    public bool IsActive => Status == "ACTIVE";

    /// <summary>When the unused sign-in words expire, or <c>null</c> when active, absent, or unreadable.</summary>
    public DateTimeOffset? EnrollmentExpiry =>
        EnrollmentExpiresAt is { Length: > 0 } text
        && DateTimeOffset.TryParse(text, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)
            ? at
            : null;

    /// <summary>The account holds sign-in words that work at <paramref name="now"/> (active words, or unused words that
    /// have not expired; an unreadable expiry counts as working so hz-server stays the authority).</summary>
    public bool HasWorkingWordsAt(DateTimeOffset now) =>
        HasWords == true
        && (EnrollmentExpiresAt is not { Length: > 0 } || EnrollmentExpiry is not { } expiry || expiry > now);

    /// <summary>
    /// The account can sign in with its three words at <paramref name="now"/>. Counts as yes when
    /// <see cref="HasWords"/> is <c>null</c> so an unknown document format raises no false alarm.
    /// </summary>
    public bool CanSignInAt(DateTimeOffset now) =>
        HasWords is null || HasWorkingWordsAt(now);

    /// <summary>An ACTIVE ADMIN that can sign in to the staff console at <paramref name="now"/>.</summary>
    public bool IsUsableAdminAt(DateTimeOffset now) => IsAdmin && IsActive && CanSignInAt(now);
}

/// <summary><c>staff list --json</c>.</summary>
public sealed class StaffListReport
{
    public IReadOnlyList<StaffAccount> Accounts { get; init; } = [];

    /// <summary>At least one ACTIVE ADMIN account can sign in at <paramref name="now"/>.</summary>
    public bool HasUsableAdminAt(DateTimeOffset now) => Accounts.Any(a => a.IsUsableAdminAt(now));
}

/// <summary>
/// <c>staff add</c> / <c>staff reset --json</c>: the account and its three sign-in words, shown once. Unused words
/// expire after <c>staffEnrollmentDays</c>; once used to sign in, they stay active until rotated or reset. The words
/// exist only in this object, are shown once in a dialog and are never logged, saved or copied anywhere else;
/// <see cref="ToString"/> hides them so an accidental trace or exception message cannot carry them.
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
