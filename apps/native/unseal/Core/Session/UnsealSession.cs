using Hz46.Unseal.Core.Cli;

namespace Hz46.Unseal.Core.Session;

/// <summary>
/// One run of the wizard: the chosen secret key (its path and what <c>key-info</c> said of it, never a copy of the
/// file), the checked bundle and where the documents went. It holds no passphrase, no key material and no opened value:
/// hz-unseal reads the key from its own place and opens everything in memory, so nothing of a run is left to wipe but
/// the documents it was for, which stay.
/// </summary>
public sealed class UnsealSession
{
    /// <summary>The chosen secret key file, where it lies (on the USB drive).</summary>
    public string? SecretFile { get; set; }

    /// <summary>What <c>key-info</c> said of <see cref="SecretFile"/>.</summary>
    public SecretKeyInfo? Key { get; set; }

    public string? BundleFile { get; set; }

    /// <summary>The bundle as <c>bundle-info</c> checked it.</summary>
    public BundleInfoResult? Bundle { get; set; }

    /// <summary>Where the verified records and the documents were written.</summary>
    public string? OutputFolder { get; set; }

    /// <summary>Forgets the key (another one was chosen, or none).</summary>
    public void ClearKey()
    {
        SecretFile = null;
        Key = null;
    }
}
