namespace Hz46.Unseal.Core.Cli;

// The documents of `hz-unseal --json` (schema hz-unseal-v3, crates/hz-unseal/src/report.rs and the commands beside it).
// Property names are camelCase; times are RFC 3339 UTC strings. Unknown properties are ignored, so a newer hz-unseal
// that adds a field still parses. None of them ever carries an opened value, the passphrase or secret key material:
// hz-unseal prints none (opened records go only into the files --out names).

/// <summary>The envelope every command prints with <c>--json</c>.</summary>
public sealed class UnsealEnvelope<T>
    where T : class
{
    public string? Schema { get; init; }

    public string? Version { get; init; }

    public string? Command { get; init; }

    public bool Ok { get; init; }

    /// <summary>The command's facts; on a failure, what is known (<c>open --bundle</c>: every item's status).</summary>
    public T? Result { get; init; }

    public UnsealError? Error { get; init; }

    public IReadOnlyList<string>? Warnings { get; init; }
}

/// <summary>Why a command failed: a stable <see cref="Code"/> (the app's words come from <c>unseal.error.&lt;code&gt;</c>),
/// hz-unseal's own English sentence and the file at fault.</summary>
public sealed class UnsealError
{
    public string Code { get; init; } = string.Empty;

    public string Message { get; init; } = string.Empty;

    public string? Path { get; init; }
}

/// <summary>A command without facts of its own (<c>--version</c>).</summary>
public sealed class UnsealEmpty
{
}

/// <summary>One representative public key as <c>key-check</c> describes it.</summary>
public sealed class UnsealKey
{
    public string Fingerprint { get; init; } = string.Empty;

    public string EncryptionSubkey { get; init; } = string.Empty;

    public IReadOnlyList<string> UserIds { get; init; } = [];

    public string CreatedAt { get; init; } = string.Empty;

    public string? ExpiresAt { get; init; }

    public bool ExpiresSoon { get; init; }
}

public sealed class KeyCheckResult
{
    public IReadOnlyList<UnsealKey> Keys { get; init; } = [];

    public int ExpiryWarningDays { get; init; }
}

public sealed class SignerCheckResult
{
    public string Fingerprint { get; init; } = string.Empty;
}

/// <summary>The algorithms of a key, in hz-unseal's words (<c>SLH-DSA-SHAKE-256s (FIPS 205)</c>, <c>ML-KEM-1024 (FIPS 203)</c>).</summary>
public sealed class KeyAlgorithms
{
    public string Primary { get; init; } = string.Empty;

    public string Encryption { get; init; } = string.Empty;
}

public sealed class SecretSubkey
{
    public string Fingerprint { get; init; } = string.Empty;

    public string KeyId { get; init; } = string.Empty;

    public string Algorithm { get; init; } = string.Empty;
}

/// <summary>How the secret parts are protected (always pinned Argon2id + AES-256-GCM: hz-unseal refuses any other).</summary>
public sealed class KeyProtection
{
    public string Kdf { get; init; } = string.Empty;

    public int Version { get; init; }

    public int MemoryKib { get; init; }

    public int Iterations { get; init; }

    public int Parallelism { get; init; }

    public string Cipher { get; init; } = string.Empty;
}

/// <summary>
/// <c>key-info &lt;secret.asc&gt;</c>: the secret key file described without its passphrase (a file hz-unseal refuses
/// never gets here: <c>KEY_NOT_SECRET</c>, <c>KEY_UNPROTECTED</c>, <c>KEY_DAMAGED</c>, <c>KEY_CLASSICAL</c>, ...).
/// </summary>
public sealed class SecretKeyInfo
{
    public string Fingerprint { get; init; } = string.Empty;

    public string EncryptionSubkey { get; init; } = string.Empty;

    /// <summary>The encryption key's recipient id (64 hex SHA-256 of ML-KEM-1024 SPKI): what a sealed value names (<see cref="EncryptedTo.KeyId"/>).</summary>
    public string EncryptionKeyId { get; init; } = string.Empty;

    public IReadOnlyList<string> UserIds { get; init; } = [];

    public string CreatedAt { get; init; } = string.Empty;

    /// <summary>Keys hz-unseal makes never expire (<c>null</c>).</summary>
    public string? ExpiresAt { get; init; }

    public KeyAlgorithms Algorithms { get; init; } = new();

    public IReadOnlyList<SecretSubkey> Subkeys { get; init; } = [];

    public KeyProtection Protection { get; init; } = new();

    /// <summary>The file described (the path the app passed).</summary>
    public string? File { get; init; }

    /// <summary><c>PRESENT</c> or <c>MISSING</c>: whether the OpenSSL emergency copy <c>secret-openssl.pem</c> lies beside it.</summary>
    public string? TransferCopy { get; init; }
}

/// <summary>The names of the five files <c>generate</c> writes.</summary>
public sealed class GeneratedFiles
{
    public string Secret { get; init; } = string.Empty;

    public string TransferCopy { get; init; } = string.Empty;

    public string Public { get; init; } = string.Empty;

    public string Revocation { get; init; } = string.Empty;

    public string FingerprintCard { get; init; } = string.Empty;
}

/// <summary><c>generate --out &lt;dir&gt; --user-id &lt;text&gt;</c>: the new key, made, written and checked end to end.</summary>
public sealed class GenerateResult
{
    public string OutDir { get; init; } = string.Empty;

    public GeneratedFiles Files { get; init; } = new();

    public string Fingerprint { get; init; } = string.Empty;

    public string EncryptionSubkey { get; init; } = string.Empty;

    public string EncryptionKeyId { get; init; } = string.Empty;

    public string UserId { get; init; } = string.Empty;

    public string CreatedAt { get; init; } = string.Empty;

    public KeyAlgorithms Algorithms { get; init; } = new();

    public bool SelfCheck { get; init; }
}

/// <summary><c>practice &lt;secret.asc&gt;</c>: the restore drill passed (it writes nothing).</summary>
public sealed class PracticeResult
{
    public string Fingerprint { get; init; } = string.Empty;

    public string EncryptionSubkey { get; init; } = string.Empty;

    public string EncryptionKeyId { get; init; } = string.Empty;

    /// <summary>The formats of the samples it opened (<c>46hz-origin-v4</c>, <c>46hz-copy-v4</c>, <c>46hz-text-v3</c>, <c>46hz-raw-v1</c>).</summary>
    public IReadOnlyList<string> Formats { get; init; } = [];

    /// <summary><c>CHECKED</c>: the transfer copy beside the key holds the same key.</summary>
    public string TransferCopy { get; init; } = string.Empty;
}

/// <summary>One file <c>backup</c> wrote into the second drive's folder.</summary>
public sealed class BackupFile
{
    public string Name { get; init; } = string.Empty;

    /// <summary><c>COPIED</c> byte for byte, or <c>WRITTEN</c> anew from the key (it was missing beside the source).</summary>
    public string Status { get; init; } = string.Empty;

    public string Sha256 { get; init; } = string.Empty;
}

/// <summary><c>backup &lt;secret.asc&gt; --out &lt;dir&gt;</c>: the five files copied, compared and drilled on the copy.</summary>
public sealed class BackupResult
{
    public string OutDir { get; init; } = string.Empty;

    public string Fingerprint { get; init; } = string.Empty;

    public IReadOnlyList<BackupFile> Files { get; init; } = [];

    /// <summary><c>COPIED</c> or <c>WRITTEN</c> (the transfer copy was missing beside the source).</summary>
    public string TransferCopy { get; init; } = string.Empty;

    /// <summary>The drill on the copy.</summary>
    public PracticeResult? Practice { get; init; }
}

/// <summary>The request a bundle answers (the clear manifest: no person, address or text).</summary>
public sealed class BundleRequest
{
    /// <summary>The ground of a bundle that answers the person the records are about; there is no agency then.</summary>
    public const string OwnRecordsGround = "SUBJECT_REQUEST";

    public bool IsOwnRecords => Ground == OwnRecordsGround;

    public string DocumentNumber { get; init; } = string.Empty;

    public string Agency { get; init; } = string.Empty;

    /// <summary><c>WARRANT</c>, <c>COURT_APPROVED_REQUEST</c>, <c>COURT_ORDER</c>, <c>EMERGENCY</c>, <c>PRESERVATION</c>, <c>SUBJECT_REQUEST</c> (the person asked for their own records).</summary>
    public string Ground { get; init; } = string.Empty;

    public string CreatedAt { get; init; } = string.Empty;
}

/// <summary>One recipient entry of a sealed value: who it is sealed to (read without decrypting).</summary>
public sealed class EncryptedTo
{
    /// <summary>4 is what the pure post-quantum v4 seal writes (0 for legacy OpenPGP).</summary>
    public int Version { get; init; }

    /// <summary>The recipient key id (64 hex SHA-256 of ML-KEM-1024 SPKI); <c>null</c> for legacy formats.</summary>
    public string? KeyId { get; init; }

    /// <summary>The KEM algorithm name: <c>ML-KEM-1024</c> for v4, <c>OpenPGP</c> for legacy seals.</summary>
    public string? Algorithm { get; init; }

    /// <summary>Exactly what the v4 seal writes: version 4, <c>ML-KEM-1024</c>, a real key id.</summary>
    public bool PostQuantum { get; init; }
}

/// <summary>One item of a bundle as <c>bundle-info</c> lists it.</summary>
public sealed class BundleInfoItem
{
    public int Position { get; init; }

    public string ItemId { get; init; } = string.Empty;

    /// <summary><c>ORIGIN</c>, <c>TEXT</c> or <c>SEALED_COPY</c>.</summary>
    public string Kind { get; init; } = string.Empty;

    /// <summary><c>LETTER</c>, <c>REPLY</c> or <c>COMMENT</c>.</summary>
    public string TargetType { get; init; } = string.Empty;

    public string TargetId { get; init; } = string.Empty;

    public string BoundAt { get; init; } = string.Empty;

    public IReadOnlyList<EncryptedTo> EncryptedTo { get; init; } = [];

    /// <summary>The sealed value is an encrypted envelope hz-unseal could inspect.</summary>
    public bool Readable { get; init; }

    /// <summary>Sealed to a legacy / classical / hybrid OpenPGP key: hz-unseal cannot open it.</summary>
    public bool SealedClassical { get; init; }

    /// <summary><c>46hz-bundle-v2</c>: this item carries a receipt-time <c>46hz-raw-v1</c> sealed original text.</summary>
    public bool HasRawSealed { get; init; }

    /// <summary><c>46hz-bundle-v2</c>: this item carries a confirm-time <c>46hz-raw-v1</c> sealed edited text.</summary>
    public bool HasEditSealed { get; init; }
}

/// <summary><c>bundle-info &lt;bundle.json&gt; --signer &lt;signer.asc&gt;</c>: the signed manifest and who each item is sealed to.</summary>
public sealed class BundleInfoResult
{
    public BundleRequest Request { get; init; } = new();

    public string BundleSha256 { get; init; } = string.Empty;

    public string SignerFingerprint { get; init; } = string.Empty;

    public string? SignedAt { get; init; }

    /// <summary>The representative keys the server sealed to (primary key fingerprints).</summary>
    public IReadOnlyList<string> Recipients { get; init; } = [];

    public IReadOnlyList<BundleInfoItem> Items { get; init; } = [];
}

/// <summary>How one item stands after <c>open --bundle</c>.</summary>
public sealed class BundleItemStatus
{
    public int Position { get; init; }

    public string ItemId { get; init; } = string.Empty;

    public string Kind { get; init; } = string.Empty;

    /// <summary><c>MATCH</c> or <c>FAILED</c>.</summary>
    public string Status { get; init; } = string.Empty;

    public string? OpenedSha256 { get; init; }

    public string? SignedAt { get; init; }

    /// <summary>A sealed copy that also holds replies or comments other people wrote on the deleted letter.</summary>
    public bool OthersWriting { get; init; }

    /// <summary>Why it failed (<c>NOT_RECIPIENT</c>, <c>SEALED_CLASSICAL</c>, <c>MISMATCH</c>, ...).</summary>
    public string? Code { get; init; }

    public string? Message { get; init; }

    public IReadOnlyList<EncryptedTo> EncryptedTo { get; init; } = [];
}

public sealed class WrittenFiles
{
    public IReadOnlyList<string> Records { get; init; } = [];

    public string Provision { get; init; } = string.Empty;

    /// <summary><c>null</c> for a person's own records: no agency received them.</summary>
    public string? Request { get; init; }

    /// <summary><c>null</c> for a person's own records.</summary>
    public string? Receipt { get; init; }
}

/// <summary>
/// <c>open --bundle</c>: every item opened in memory with one unlock and checked against the signed manifest; the
/// records and documents are written only when every item matches.
/// </summary>
public sealed class OpenBundleResult
{
    public BundleRequest Request { get; init; } = new();

    public string BundleSha256 { get; init; } = string.Empty;

    public string SignerFingerprint { get; init; } = string.Empty;

    public string KeyFingerprint { get; init; } = string.Empty;

    public string OutDir { get; init; } = string.Empty;

    public IReadOnlyList<BundleItemStatus> Items { get; init; } = [];

    /// <summary>What was written; <c>null</c> when anything failed (then nothing was).</summary>
    public WrittenFiles? Files { get; init; }
}

public sealed class SelfTestResult
{
    public IReadOnlyList<string> Formats { get; init; } = [];

    public bool Bundle { get; init; }

    /// <summary>A transfer copy was made and reopened.</summary>
    public bool TransferCopy { get; init; }
}
