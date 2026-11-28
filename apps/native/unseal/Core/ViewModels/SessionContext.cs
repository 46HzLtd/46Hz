using Hz46.Unseal.Core.Session;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>What the representative came to do.</summary>
public enum WizardMode
{
    /// <summary>Open an authority's request bundle and write the documents.</summary>
    Bundle,

    /// <summary>The restore drill: seal samples to the real key and open them.</summary>
    Practice,

    /// <summary>Make the seal key, copy its fingerprint card and back it up to a second USB drive.</summary>
    CreateKey,
}

/// <summary>
/// The session the steps share: the mode, the current <see cref="UnsealSession"/> (the chosen key and bundle) and the
/// server stamp's public key (which outlives a change of secret key). Nothing in it needs wiping: hz-unseal reads the
/// key where it lies and opens everything in memory.
/// </summary>
public sealed class SessionContext
{
    public WizardMode Mode { get; private set; }

    public UnsealSession? Current { get; private set; }

    public string? SignerFile { get; private set; }

    public string? SignerFingerprint { get; private set; }

    /// <summary>Raised when another secret key was chosen (or the choice failed): later steps start over.</summary>
    public event EventHandler? KeyChanged;

    /// <summary>Raised when the bundle or the stamp it was checked with changed: the check starts over.</summary>
    public event EventHandler? BundleChanged;

    /// <summary>Starts a new session in <paramref name="mode"/> (forgetting any earlier one).</summary>
    public UnsealSession Start(WizardMode mode)
    {
        Mode = mode;
        SignerFile = null;
        SignerFingerprint = null;
        Current = new UnsealSession();
        return Current;
    }

    /// <summary>Forgets the session (the documents it wrote stay where they are).</summary>
    public void End()
    {
        Current = null;
        SignerFile = null;
        SignerFingerprint = null;
    }

    /// <summary>Another secret key: later steps start over.</summary>
    public void OnKeyChanged() => KeyChanged?.Invoke(this, EventArgs.Empty);

    /// <summary>The stamp the bundle is checked with; a different one means the bundle must be checked again.</summary>
    public void SetSigner(string? file, string? fingerprint)
    {
        var changed = !string.Equals(SignerFingerprint, fingerprint, StringComparison.OrdinalIgnoreCase);
        SignerFile = file;
        SignerFingerprint = fingerprint;
        if (changed && Current is { Bundle: not null } session)
        {
            session.Bundle = null;
            session.BundleFile = null;
            BundleChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    /// <summary>A newly checked bundle (or none): the check step starts over.</summary>
    public void OnBundleChanged() => BundleChanged?.Invoke(this, EventArgs.Empty);
}
