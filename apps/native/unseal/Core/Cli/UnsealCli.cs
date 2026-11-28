using Hz46.Unseal.Core.Processes;

namespace Hz46.Unseal.Core.Cli;

/// <summary>
/// The hz-unseal commands the app runs, always with <c>--json</c> and full paths (a relative path would depend on the
/// working folder; an absolute one never starts with <c>-</c>, so it is never read as an option). Every rule (the key,
/// the passphrase rule, the server signature, binding, hashes, the documents) is hz-unseal's: this class only passes
/// paths and reads the envelope.
/// </summary>
/// <remarks>
/// A passphrase travels only as the child's standard input (<see cref="ProcessRequest.StandardInput"/>, with
/// <c>--passphrase-stdin</c>), never in the arguments (a command line is visible in the process list), an environment
/// variable or a file. Nothing here keeps, logs or prints it.
/// </remarks>
public sealed class UnsealCli
{
    public const string ProgramName = "hz-unseal";

    /// <summary>The flag that makes hz-unseal read the passphrase from standard input (the only way the app uses).</summary>
    public const string PassphraseStdinFlag = "--passphrase-stdin";

    /// <summary>The checks are quick; a bundle of many items, a key on a slow USB stick or a backup may take a while.</summary>
    private static readonly TimeSpan QuickTimeout = TimeSpan.FromSeconds(60);
    private static readonly TimeSpan KeyTimeout = TimeSpan.FromMinutes(3);
    private static readonly TimeSpan BundleTimeout = TimeSpan.FromMinutes(5);

    private readonly IProcessRunner _runner;
    private readonly Func<string?> _locate;

    public UnsealCli(IProcessRunner runner, Func<string?> locate)
    {
        _runner = runner ?? throw new ArgumentNullException(nameof(runner));
        _locate = locate ?? throw new ArgumentNullException(nameof(locate));
    }

    public string? ProgramPath => _locate();

    public bool IsAvailable => ProgramPath is not null;

    public Task<UnsealResult<SelfTestResult>> SelfTestAsync(CancellationToken cancellationToken = default) =>
        RunAsync<SelfTestResult>(["selftest"], null, QuickTimeout, cancellationToken);

    public Task<UnsealResult<SignerCheckResult>> SignerCheckAsync(string signerFile, CancellationToken cancellationToken = default) =>
        RunAsync<SignerCheckResult>(["signer-check", Full(signerFile)], null, QuickTimeout, cancellationToken);

    public Task<UnsealResult<KeyCheckResult>> KeyCheckAsync(string publicKeyFile, CancellationToken cancellationToken = default) =>
        RunAsync<KeyCheckResult>(["key-check", Full(publicKeyFile)], null, QuickTimeout, cancellationToken);

    /// <summary>Describes a secret key file without its passphrase (and refuses a damaged or wrongly protected one).</summary>
    public Task<UnsealResult<SecretKeyInfo>> KeyInfoAsync(string secretFile, CancellationToken cancellationToken = default) =>
        RunAsync<SecretKeyInfo>(["key-info", Full(secretFile)], null, QuickTimeout, cancellationToken);

    /// <summary>
    /// Makes the seal key into the empty or new <paramref name="outDir"/> (five files) and checks it end to end. The new
    /// passphrase and its repetition go as two lines of standard input; hz-unseal compares them and applies its rule.
    /// </summary>
    public Task<UnsealResult<GenerateResult>> GenerateAsync(string outDir, string userId, string passphrase, string repeat,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(userId);
        ArgumentNullException.ThrowIfNull(passphrase);
        ArgumentNullException.ThrowIfNull(repeat);
        if (HasLineBreak(passphrase) || HasLineBreak(repeat))
        {
            return Task.FromResult(LineBreakRefused<GenerateResult>());
        }
        // The user id goes inline (--user-id=<text>): a name that looks like an option is still read as the value.
        return RunAsync<GenerateResult>(
            ["generate", "--out", Full(outDir), "--user-id=" + userId, PassphraseStdinFlag],
            passphrase + "\n" + repeat + "\n", KeyTimeout, cancellationToken);
    }

    /// <summary>Copies the key folder to the second drive's empty or new <paramref name="outDir"/>, compares it and drills the copy.</summary>
    public Task<UnsealResult<BackupResult>> BackupAsync(string secretFile, string outDir, string passphrase,
        CancellationToken cancellationToken = default) =>
        WithPassphraseAsync<BackupResult>(["backup", Full(secretFile), "--out", Full(outDir)], passphrase, KeyTimeout, cancellationToken);

    /// <summary>The restore drill on any copy of the key: seals, opens and verifies samples in memory; writes nothing.</summary>
    public Task<UnsealResult<PracticeResult>> PracticeAsync(string secretFile, string passphrase, CancellationToken cancellationToken = default) =>
        WithPassphraseAsync<PracticeResult>(["practice", Full(secretFile)], passphrase, KeyTimeout, cancellationToken);

    /// <summary>Checks a bundle's signed manifest and lists its items with the keys each one is sealed to (no secret).</summary>
    public Task<UnsealResult<BundleInfoResult>> BundleInfoAsync(string bundleFile, string signerFile, CancellationToken cancellationToken = default) =>
        RunAsync<BundleInfoResult>(["bundle-info", Full(bundleFile), "--signer", Full(signerFile)], null, BundleTimeout, cancellationToken);

    /// <summary>
    /// Opens every item of the bundle in memory with one unlock and, only when all match, writes the verified records and
    /// the documents into <paramref name="outDir"/> (never over a file).
    /// </summary>
    public Task<UnsealResult<OpenBundleResult>> OpenBundleAsync(string bundleFile, string signerFile, string secretFile, string outDir,
        string locale, string passphrase, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(locale);
        return WithPassphraseAsync<OpenBundleResult>(
            ["open", "--bundle", Full(bundleFile), "--signer", Full(signerFile), "--secret", Full(secretFile), "--out", Full(outDir),
             "--lang", locale],
            passphrase, BundleTimeout, cancellationToken);
    }

    private Task<UnsealResult<T>> WithPassphraseAsync<T>(IReadOnlyList<string> arguments, string passphrase, TimeSpan timeout,
        CancellationToken cancellationToken)
        where T : class
    {
        ArgumentNullException.ThrowIfNull(passphrase);
        if (HasLineBreak(passphrase))
        {
            return Task.FromResult(LineBreakRefused<T>());
        }
        return RunAsync<T>([.. arguments, PassphraseStdinFlag], passphrase + "\n", timeout, cancellationToken);
    }

    private async Task<UnsealResult<T>> RunAsync<T>(IReadOnlyList<string> arguments, string? standardInput, TimeSpan timeout,
        CancellationToken cancellationToken)
        where T : class
    {
        var program = _locate();
        if (program is null)
        {
            return UnsealResult<T>.Missing();
        }
        var request = new ProcessRequest(program, ["--json", .. arguments]) { Timeout = timeout, StandardInput = standardInput };
        var run = await _runner.RunAsync(request, cancellationToken).ConfigureAwait(false);
        return UnsealResult<T>.From(run);
    }

    /// <summary>Standard input carries the passphrase as one line: a line break would cut it (no passphrase hz-unseal makes has one).</summary>
    private static bool HasLineBreak(string value) => value.AsSpan().IndexOfAny('\r', '\n') >= 0;

    private static UnsealResult<T> LineBreakRefused<T>()
        where T : class =>
        UnsealResult<T>.Refused("PASSPHRASE_WEAK", "the passphrase holds a line break, which a passphrase cannot have");

    private static string Full(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        return Path.GetFullPath(path);
    }
}

/// <summary>
/// Finds <c>hz-unseal.exe</c>: the app runs the one of its own kit, never one from PATH. It looks in the folder given
/// with <c>--tools-dir</c>, else next to the app, else one folder up (the kit keeps the app in its own folder beside
/// hz-unseal.exe).
/// </summary>
public sealed class UnsealToolLocator
{
    private readonly string _appDirectory;
    private readonly string? _toolsDirectory;
    private readonly Func<string, bool> _fileExists;

    public UnsealToolLocator(string appDirectory, string? toolsDirectory = null, Func<string, bool>? fileExists = null)
    {
        ArgumentException.ThrowIfNullOrEmpty(appDirectory);
        _appDirectory = Path.GetFullPath(appDirectory);
        _toolsDirectory = string.IsNullOrWhiteSpace(toolsDirectory) ? null : Path.GetFullPath(toolsDirectory);
        _fileExists = fileExists ?? File.Exists;
    }

    public static string ExecutableName => OperatingSystem.IsWindows() ? UnsealCli.ProgramName + ".exe" : UnsealCli.ProgramName;

    /// <summary>The folders searched, in order.</summary>
    public IReadOnlyList<string> SearchFolders
    {
        get
        {
            if (_toolsDirectory is not null)
            {
                return [_toolsDirectory];
            }
            var folders = new List<string> { _appDirectory };
            if (Path.GetDirectoryName(_appDirectory.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)) is { Length: > 0 } parent)
            {
                folders.Add(parent);
            }
            return folders;
        }
    }

    public string? Find()
    {
        foreach (var folder in SearchFolders)
        {
            var candidate = Path.Combine(folder, ExecutableName);
            if (_fileExists(candidate))
            {
                return candidate;
            }
        }
        return null;
    }
}
