namespace Hz46.Unseal.Core.ViewModels;

/// <summary>
/// What a step's password fields held, read once right before the hz-unseal call that needs it. It is handed straight
/// to <see cref="Cli.UnsealCli"/>, which passes it on the child's standard input only; nothing stores, logs or shows it,
/// and <see cref="ToString"/> never prints it.
/// </summary>
public sealed class PassphraseInput
{
    public PassphraseInput(string passphrase, string? repeat = null)
    {
        Passphrase = passphrase ?? string.Empty;
        Repeat = repeat;
    }

    public string Passphrase { get; }

    /// <summary>The second field of a new passphrase (typed twice); <c>null</c> for an existing key.</summary>
    public string? Repeat { get; }

    public override string ToString() => "PassphraseInput(<redacted>)";
}

/// <summary>
/// A step's password field(s): the view's <c>PasswordBox</c>es behind a small adapter. The view model reads them only
/// in the command that calls hz-unseal (never as an observable property), and the read clears them at once.
/// </summary>
public interface IPassphraseEntry
{
    /// <summary>Reads what was typed and clears the field(s).</summary>
    PassphraseInput Take();
}

/// <summary>The passphrase rule as the screens tell it; hz-unseal applies it (<c>PASSPHRASE_WEAK</c>).</summary>
public static class PassphraseRule
{
    /// <summary>The fewest characters of a new passphrase: hz-unseal's <c>MIN_CHARS</c> (crates/hz-unseal/src/passphrase.rs).</summary>
    public const int MinChars = 16;

    /// <summary>Characters as hz-unseal counts them (Unicode scalar values, not UTF-16 units).</summary>
    public static int CharCount(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        return value.EnumerateRunes().Count();
    }
}
