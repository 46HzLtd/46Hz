using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Processes;

namespace Hz46.Tests.Unseal;

public class UnsealCliTests
{
    private const string Sentinel = "sentinel-passphrase-9f2c41";

    [Fact]
    public void A_success_envelope_carries_its_result_version_and_warnings()
    {
        var run = ScriptedRunner.Ok(Envelopes.Ok("signer-check", """{"fingerprint":"DDC38D8AD8455038847DDFA6F520F59722FCB4CA"}""",
            """["key 1 expires within 90 days"]"""));
        var result = UnsealResult<SignerCheckResult>.From(run);
        Assert.Equal(UnsealOutcome.Success, result.Outcome);
        Assert.True(result.IsSuccess);
        Assert.Equal("DDC38D8AD8455038847DDFA6F520F59722FCB4CA", result.Value!.Fingerprint);
        Assert.Equal("1.0.0", result.Version);
        Assert.Single(result.Warnings);
    }

    [Fact]
    public void A_failed_bundle_keeps_the_code_path_message_and_every_items_status()
    {
        var run = ScriptedRunner.Exit(1, Envelopes.Failed("open-bundle", "NOT_RECIPIENT", "item 2 (b): not sealed to this key",
            @"C:\req\bundle.json",
            """{"request":{"documentNumber":"2026-1","agency":"A","ground":"WARRANT","createdAt":"2026-11-16T03:04:05Z"},"bundleSha256":"ab","signerFingerprint":"DD","keyFingerprint":"EE","outDir":"C:\\out","items":[{"position":1,"itemId":"a","kind":"ORIGIN","status":"MATCH","openedSha256":"00","encryptedTo":[{"algorithm":"ML-KEM-1024","keyId":"5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF","postQuantum":true,"version":4}]},{"position":2,"itemId":"b","kind":"TEXT","status":"FAILED","code":"NOT_RECIPIENT","message":"m","encryptedTo":[]}],"files":null}"""));
        var result = UnsealResult<OpenBundleResult>.From(run);
        Assert.Equal(UnsealOutcome.Failed, result.Outcome);
        Assert.False(result.IsSuccess);
        Assert.Equal("NOT_RECIPIENT", result.Error!.Code);
        Assert.Equal(@"C:\req\bundle.json", result.Error.Path);
        Assert.Equal(2, result.Value!.Items.Count);
        Assert.Equal("FAILED", result.Value.Items[1].Status);
        Assert.Equal("NOT_RECIPIENT", result.Value.Items[1].Code);
        Assert.Equal("ML-KEM-1024", result.Value.Items[0].EncryptedTo[0].Algorithm);
        Assert.Null(result.Value.Files);
    }

    [Fact]
    public void The_key_documents_read_as_hz_unseal_prints_them()
    {
        // Shapes copied from a real run of hz-unseal --json key-info and generate.
        var info = UnsealResult<SecretKeyInfo>.From(ScriptedRunner.Ok(Envelopes.Ok("key-info",
            """{"algorithms":{"encryption":"ML-KEM-1024 (FIPS 203)","primary":"SLH-DSA-SHAKE-256s (FIPS 205)"},"createdAt":"2026-11-23T11:43:39Z","encryptionKeyId":"5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF","encryptionSubkey":"5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF","expiresAt":null,"file":"D:\\key\\secret.asc","fingerprint":"470CB3CF33FA2E006F7607D295706CFBED9484910123456789ABCDEF01234567","protection":{"cipher":"AES-256-GCM","iterations":3,"kdf":"Argon2id","memoryKib":65536,"parallelism":1,"version":19},"subkeys":[{"algorithm":"ML-KEM-1024 (FIPS 203)","fingerprint":"5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF","keyId":"5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF"}],"transferCopy":"PRESENT","userIds":["Probe"]}""")));
        Assert.True(info.IsSuccess);
        Assert.Equal("5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF", info.Value!.EncryptionKeyId);
        Assert.Equal("Argon2id", info.Value.Protection.Kdf);
        Assert.Equal(65536, info.Value.Protection.MemoryKib);
        Assert.Equal(3, info.Value.Protection.Iterations);
        Assert.Equal("AES-256-GCM", info.Value.Protection.Cipher);
        Assert.Equal("PRESENT", info.Value.TransferCopy);
        Assert.Null(info.Value.ExpiresAt);
        Assert.Equal("ML-KEM-1024 (FIPS 203)", info.Value.Subkeys.Single().Algorithm);

        var generated = UnsealResult<GenerateResult>.From(ScriptedRunner.Ok(Envelopes.Ok("generate",
            """{"algorithms":{"encryption":"ML-KEM-1024 (FIPS 203)","primary":"SLH-DSA-SHAKE-256s (FIPS 205)"},"createdAt":"2026-11-23T11:43:39Z","encryptionKeyId":"5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF","encryptionSubkey":"5DCA6160C9F297D46D08388EE8615885EAF7832889ABCDEF0123456789ABCDEF","files":{"fingerprintCard":"fingerprint.txt","public":"public.asc","revocation":"revocation.asc","secret":"secret.asc","transferCopy":"secret-openssl.pem"},"fingerprint":"470CB3CF33FA2E006F7607D295706CFBED9484910123456789ABCDEF01234567","outDir":"D:\\key","selfCheck":true,"userId":"Probe"}""")));
        Assert.True(generated.IsSuccess);
        Assert.True(generated.Value!.SelfCheck);
        Assert.Equal("secret-openssl.pem", generated.Value.Files.TransferCopy);
        Assert.Equal("fingerprint.txt", generated.Value.Files.FingerprintCard);
    }

    [Fact]
    public void A_usage_error_is_a_failure_with_exit_code_2()
    {
        var result = UnsealResult<UnsealEmpty>.From(ScriptedRunner.Exit(2, Envelopes.Failed("usage", "USAGE", "unknown command `x`")));
        Assert.Equal(UnsealOutcome.Failed, result.Outcome);
        Assert.Equal("USAGE", result.Error!.Code);
    }

    [Theory]
    [InlineData("")]
    [InlineData("hz-unseal: something in text")]
    [InlineData("""{"schema":"hz-unseal-v1","ok":true,"result":{}}""")]
    [InlineData("""{"schema":"hz-unseal-v2","ok":true,"result":{}}""")]
    [InlineData("""{"schema":"hz-unseal-v4","ok":true,"result":{}}""")]
    [InlineData("""{"schema":"hz-unseal-v3","ok":true}""")]
    public void Anything_but_an_hz_unseal_v3_envelope_is_invalid_output(string stdout)
    {
        var result = UnsealResult<UnsealEmpty>.From(ScriptedRunner.Ok(stdout));
        Assert.Equal(UnsealOutcome.InvalidOutput, result.Outcome);
        Assert.NotNull(result.Detail);
    }

    [Fact]
    public void A_failure_without_an_error_code_is_invalid_output()
    {
        // Exit 1 with ok:false, as a real failure: only the empty code makes it unreadable.
        var result = UnsealResult<UnsealEmpty>.From(ScriptedRunner.Exit(1, """{"schema":"hz-unseal-v3","ok":false,"error":{"code":"","message":"x"}}"""));
        Assert.Equal(UnsealOutcome.InvalidOutput, result.Outcome);
        Assert.Equal(UnsealOutcome.Failed,
            UnsealResult<UnsealEmpty>.From(ScriptedRunner.Exit(1, """{"schema":"hz-unseal-v3","ok":false,"error":{"code":"IO","message":"x"}}""")).Outcome);
    }

    [Fact]
    public void Ok_with_a_failing_exit_code_is_invalid_output()
    {
        var result = UnsealResult<UnsealEmpty>.From(ScriptedRunner.Exit(1, Envelopes.Ok("version", "{}")));
        Assert.Equal(UnsealOutcome.InvalidOutput, result.Outcome);
    }

    [Fact]
    public void Timeouts_and_start_failures_have_their_own_outcomes()
    {
        Assert.Equal(UnsealOutcome.TimedOut,
            UnsealResult<UnsealEmpty>.From(new ProcessResult { ExitCode = -1, StandardOutput = "", StandardError = "", TimedOut = true }).Outcome);
        var start = UnsealResult<UnsealEmpty>.From(new ProcessResult
        {
            ExitCode = -1, StandardOutput = "", StandardError = "access denied", FailedToStart = true,
        });
        Assert.Equal(UnsealOutcome.StartFailed, start.Outcome);
        Assert.Equal("access denied", start.Detail);
    }

    [Fact]
    public async Task Commands_pass_json_first_and_full_paths_only()
    {
        var runner = new ScriptedRunner(_ => ScriptedRunner.Ok(Envelopes.Ok("x", "{}")));
        var cli = new UnsealCli(runner, () => @"C:\kit\hz-unseal.exe");
        await cli.KeyInfoAsync("secret.asc");
        await cli.BundleInfoAsync("bundle.json", "signer.asc");
        await cli.OpenBundleAsync("bundle.json", "signer.asc", "secret.asc", "docs", "ko_KR", Sentinel);
        await cli.PracticeAsync("secret.asc", Sentinel);
        await cli.BackupAsync("secret.asc", "copy", Sentinel);
        await cli.GenerateAsync("key", "-looks like an option", Sentinel, Sentinel);

        Assert.All(runner.Requests, request =>
        {
            Assert.Equal(@"C:\kit\hz-unseal.exe", request.FileName);
            Assert.Equal("--json", request.Arguments[0]);
        });
        Assert.Equal(["key-info", Path.GetFullPath("secret.asc")], runner.Requests[0].Arguments.Skip(1));
        Assert.Equal(["bundle-info", Path.GetFullPath("bundle.json"), "--signer", Path.GetFullPath("signer.asc")],
            runner.Requests[1].Arguments.Skip(1));
        Assert.Equal(
            ["open", "--bundle", Path.GetFullPath("bundle.json"), "--signer", Path.GetFullPath("signer.asc"), "--secret",
             Path.GetFullPath("secret.asc"), "--out", Path.GetFullPath("docs"), "--lang", "ko_KR", "--passphrase-stdin"],
            runner.Requests[2].Arguments.Skip(1));
        Assert.Equal(["practice", Path.GetFullPath("secret.asc"), "--passphrase-stdin"], runner.Requests[3].Arguments.Skip(1));
        Assert.Equal(["backup", Path.GetFullPath("secret.asc"), "--out", Path.GetFullPath("copy"), "--passphrase-stdin"],
            runner.Requests[4].Arguments.Skip(1));
        // The user id goes inline, so a name that starts with "-" is still read as the value.
        Assert.Equal(["generate", "--out", Path.GetFullPath("key"), "--user-id=-looks like an option", "--passphrase-stdin"],
            runner.Requests[5].Arguments.Skip(1));
    }

    [Fact]
    public async Task The_passphrase_goes_only_to_standard_input_one_line_per_entry()
    {
        var runner = new ScriptedRunner(_ => ScriptedRunner.Ok(Envelopes.Ok("x", "{}")));
        var cli = new UnsealCli(runner, () => @"C:\kit\hz-unseal.exe");
        await cli.SelfTestAsync();
        await cli.KeyInfoAsync("secret.asc");
        await cli.PracticeAsync("secret.asc", Sentinel);
        await cli.OpenBundleAsync("bundle.json", "signer.asc", "secret.asc", "docs", "en_US", Sentinel);
        await cli.BackupAsync("secret.asc", "copy", Sentinel);
        await cli.GenerateAsync("key", "Rep", Sentinel, Sentinel + "x");

        Assert.Null(runner.Requests[0].StandardInput);
        Assert.Null(runner.Requests[1].StandardInput);
        Assert.Equal(Sentinel + "\n", runner.Requests[2].StandardInput);
        Assert.Equal(Sentinel + "\n", runner.Requests[3].StandardInput);
        Assert.Equal(Sentinel + "\n", runner.Requests[4].StandardInput);
        // A new passphrase goes twice; hz-unseal compares the two lines.
        Assert.Equal(Sentinel + "\n" + Sentinel + "x\n", runner.Requests[5].StandardInput);
        Assert.All(runner.Requests, request =>
        {
            Assert.DoesNotContain(request.Arguments, argument => argument.Contains(Sentinel, StringComparison.Ordinal));
            Assert.DoesNotContain(Sentinel, request.ToString(), StringComparison.Ordinal);
        });
    }

    [Theory]
    [InlineData("two\nlines")]
    [InlineData("carriage\rreturn")]
    public async Task A_passphrase_with_a_line_break_is_refused_before_anything_runs(string passphrase)
    {
        var runner = new ScriptedRunner(_ => throw new InvalidOperationException("must not run"));
        var cli = new UnsealCli(runner, () => @"C:\kit\hz-unseal.exe");
        var practice = await cli.PracticeAsync("secret.asc", passphrase);
        var generate = await cli.GenerateAsync("key", "Rep", "a long enough passphrase", passphrase);
        Assert.Equal("PASSPHRASE_WEAK", practice.Error!.Code);
        Assert.Equal("PASSPHRASE_WEAK", generate.Error!.Code);
        Assert.DoesNotContain(passphrase, practice.Error.Message, StringComparison.Ordinal);
        Assert.Empty(runner.Requests);
    }

    [Fact]
    public async Task A_missing_program_never_runs()
    {
        var runner = new ScriptedRunner(_ => throw new InvalidOperationException("must not run"));
        var cli = new UnsealCli(runner, () => null);
        var result = await cli.SelfTestAsync();
        Assert.Equal(UnsealOutcome.ToolMissing, result.Outcome);
        Assert.False(cli.IsAvailable);
        Assert.Empty(runner.Requests);
    }

    [Fact]
    public void The_locator_looks_next_to_the_app_then_one_folder_up_never_in_path()
    {
        var app = Path.Combine(Path.GetTempPath(), "kit", "Hz46.Unseal");
        var parent = Path.GetDirectoryName(app)!;
        var exe = UnsealToolLocator.ExecutableName;
        var locator = new UnsealToolLocator(app, fileExists: path => path == Path.Combine(parent, exe));
        Assert.Equal([app, parent], locator.SearchFolders);
        Assert.Equal(Path.Combine(parent, exe), locator.Find());

        var tools = Path.Combine(Path.GetTempPath(), "tools");
        var pinned = new UnsealToolLocator(app, tools, path => true);
        Assert.Equal([tools], pinned.SearchFolders);
        Assert.Null(new UnsealToolLocator(app, fileExists: _ => false).Find());
    }
}
