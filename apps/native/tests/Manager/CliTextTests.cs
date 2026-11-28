using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Processes;
using Hz46.Mgr.Core.Setup;
using Hz46.Mgr.Core.ViewModels;

namespace Hz46.Tests.Manager;

public sealed class CliTextResultTests
{
    [Fact]
    public void Success_keeps_the_output_and_splits_notes_from_warnings()
    {
        var result = CliTextResult.From(new ProcessResult
        {
            ExitCode = 0,
            StandardOutput = "installed the service `hz-server`\r\nlogs: C:\\46Hz\\logs\r\n",
            StandardError = "warning: other users can read C:\\46Hz\\keys\nnote line\n",
        }, ToolLocator.ServerProgram);

        Assert.True(result.IsSuccess);
        Assert.Equal("installed the service `hz-server`\nlogs: C:\\46Hz\\logs", result.Output);
        Assert.Equal("installed the service `hz-server`", result.FirstLine);
        Assert.Equal(["other users can read C:\\46Hz\\keys"], result.Warnings);
        Assert.Equal("note line", result.Message);
    }

    [Fact]
    public void Failures_and_usage_errors_keep_the_program_message()
    {
        var failure = CliTextResult.From(FakeProcessRunner.Error(1, "hz-server: origin seal keys: the file is missing\n"), ToolLocator.ServerProgram);
        Assert.Equal(CliOutcome.Failure, failure.Outcome);
        Assert.Equal("origin seal keys: the file is missing", failure.Message);

        var usage = CliTextResult.From(FakeProcessRunner.Error(2, "hz-server: --json belongs to start, stop, restart and status\nusage: ..."),
            ToolLocator.ServerProgram);
        Assert.Equal(CliOutcome.Usage, usage.Outcome);
        Assert.Equal("--json belongs to start, stop, restart and status", usage.Message);

        var timedOut = CliTextResult.From(new ProcessResult { ExitCode = -1, StandardOutput = "", StandardError = "", TimedOut = true },
            ToolLocator.ServerProgram);
        Assert.Equal(CliOutcome.TimedOut, timedOut.Outcome);
    }

    [Fact]
    public async Task Install_and_signing_key_run_without_json()
    {
        var runner = new FakeProcessRunner();
        runner.On(["service", "install"], FakeProcessRunner.Ok("installed the service `hz-server`\n"));
        runner.On(["seal-signing-key"], FakeProcessRunner.Ok(PageDocs.Fingerprint('C') + "\n"));
        var cli = new HzServerCli(runner, () => Docs.Server);

        var install = await cli.ServiceInstallAsync(@"C:\46Hz\hz-server.env", "hz-server");
        var key = await cli.SealSigningKeyAsync(@"C:\46Hz\keys\seal-signing.asc");

        Assert.True(install.IsSuccess);
        Assert.Equal(["service", "install", "--env-file", @"C:\46Hz\hz-server.env", "--name", "hz-server"], runner.Runs[0].Arguments);
        Assert.Equal(["seal-signing-key", @"C:\46Hz\keys\seal-signing.asc"], runner.Runs[1].Arguments);
        Assert.DoesNotContain(runner.Runs, r => r.Arguments.Contains("--json"));
        Assert.Equal(PageDocs.Fingerprint('C'), key.FirstLine);
        Assert.All(runner.Runs, r => Assert.Null(r.StandardInput));
    }

    [Fact]
    public async Task A_missing_program_runs_no_plain_command()
    {
        var runner = new FakeProcessRunner();
        var cli = new HzServerCli(runner, () => null);
        var result = await cli.ServiceInstallAsync(@"C:\46Hz\hz-server.env", null);
        Assert.Equal(CliOutcome.ToolMissing, result.Outcome);
        Assert.Empty(runner.Runs);
        Assert.Contains("hz-server", CliFailure.Describe(new ReswText(), result), StringComparison.Ordinal);
    }

    [Fact]
    public void Generate_is_offered_for_the_known_secrets_unless_describe_says_otherwise()
    {
        Assert.True(new EnvVarDescription { Name = "HZ_SESSION_SECRET", Kind = "secret", Secret = true }.CanGenerate);
        Assert.False(new EnvVarDescription { Name = "DATABASE_URL", Kind = "secret", Secret = true }.CanGenerate);
        Assert.False(new EnvVarDescription { Name = "HZ_SESSION_SECRET", Kind = "secret", Secret = true, Generatable = false }.CanGenerate);
        Assert.True(new EnvVarDescription { Name = "HZ_FUTURE_TOKEN", Kind = "secret", Secret = true, Generatable = true }.CanGenerate);
    }

    [Fact]
    public void A_newer_describe_with_the_generatable_flag_parses()
    {
        var parsed = MgrJson.TryParse<DescribeReport>("""
            { "program": "hz-server", "version": "1.1.0", "variables": [
              { "name": "HZ_MCP_TOKEN", "group": "mcp", "kind": "secret", "secret": true, "requiredInProduction": false,
                "default": null, "choices": [], "toolsOnly": false, "retired": false, "description": "d", "generatable": false } ] }
            """, out var report, out _);
        Assert.True(parsed);
        Assert.False(report!.Variables[0].CanGenerate);
    }

    [Fact]
    public void Fingerprints_are_grouped_and_seal_states_named()
    {
        var text = new ReswText();
        Assert.Equal("AAAA BBBB CCCC DDDD", DisplayText.Fingerprint("aaaabbbbccccdddd"));
        Assert.Equal("not hex", DisplayText.Fingerprint("not hex"));
        Assert.Equal(string.Empty, DisplayText.Fingerprint(null));
        Assert.Equal("Sealed", DisplayText.SealState(text, OriginStatsReport.Sealed));
        Assert.Equal("NEW_STATE", DisplayText.SealState(text, "NEW_STATE"));
    }
}

public sealed class PublicKeyFilesTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("hz46-mgr-keys-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    private string Write(string name, string text)
    {
        var path = Path.Combine(_dir, name);
        File.WriteAllText(path, text);
        return path;
    }

    [Fact]
    public void A_secret_key_is_recognised_armored_or_binary()
    {
        Assert.Equal(PublicKeyFileCheck.Ok, PublicKeyFiles.Inspect(Write("rep.asc", "-----BEGIN 46HZ SEAL PUBLIC KEY V4-----\nabc\n-----END 46HZ SEAL PUBLIC KEY V4-----\n")));
        Assert.Equal(PublicKeyFileCheck.SecretKey, PublicKeyFiles.Inspect(Write("secret-v4.asc", "-----BEGIN 46HZ SEAL SECRET KEY V4-----\nabc\n-----END 46HZ SEAL SECRET KEY V4-----\n")));
        Assert.Equal(PublicKeyFileCheck.SecretKey, PublicKeyFiles.Inspect(Write("signer-v4.asc", "-----BEGIN 46HZ SERVER SIGNER SECRET V4-----\nabc\n-----END 46HZ SERVER SIGNER SECRET V4-----\n")));
        Assert.Equal(PublicKeyFileCheck.SecretKey, PublicKeyFiles.Inspect(Write("secret-openssl.pem", "-----BEGIN ENCRYPTED PRIVATE KEY-----\nabc\n-----END ENCRYPTED PRIVATE KEY-----\n")));
        Assert.Equal(PublicKeyFileCheck.SecretKey, PublicKeyFiles.Inspect(Write("plain-priv.pem", "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\n")));
        Assert.Equal(PublicKeyFileCheck.SecretKey, PublicKeyFiles.Inspect(Write("secret.asc", "-----BEGIN PGP PRIVATE KEY BLOCK-----\nabc\n")));
        var binary = Path.Combine(_dir, "secret.gpg");
        File.WriteAllBytes(binary, [0x95, 0x01, 0x02]);
        Assert.Equal(PublicKeyFileCheck.SecretKey, PublicKeyFiles.Inspect(binary));
        File.WriteAllBytes(binary, [0xC5, 0x01]);
        Assert.Equal(PublicKeyFileCheck.SecretKey, PublicKeyFiles.Inspect(binary));
        // A binary public key packet (tag 6) is not refused here: seal status judges it.
        File.WriteAllBytes(binary, [0x99, 0x01]);
        Assert.Equal(PublicKeyFileCheck.Ok, PublicKeyFiles.Inspect(binary));
        Assert.Equal(PublicKeyFileCheck.Missing, PublicKeyFiles.Inspect(Path.Combine(_dir, "none.asc")));
    }

    [Fact]
    public void Secret_key_packet_tags_are_5_and_7_in_both_formats()
    {
        Assert.True(PublicKeyFiles.IsSecretKeyPacket(0x94));
        Assert.True(PublicKeyFiles.IsSecretKeyPacket(0x9C));
        Assert.True(PublicKeyFiles.IsSecretKeyPacket(0xC7));
        Assert.False(PublicKeyFiles.IsSecretKeyPacket(0x98));
        Assert.False(PublicKeyFiles.IsSecretKeyPacket(0xC6));
        Assert.False(PublicKeyFiles.IsSecretKeyPacket((byte)'-'));
    }

    [Fact]
    public void Import_copies_once_and_never_overwrites_a_different_file()
    {
        var source = Write("rep.asc", "-----BEGIN PGP PUBLIC KEY BLOCK-----\none\n");
        var keys = Path.Combine(_dir, "install", "keys");

        var copied = PublicKeyFiles.ImportInto(source, keys);
        Assert.Equal(Path.Combine(keys, "rep.asc"), copied);
        Assert.Equal(File.ReadAllText(source), File.ReadAllText(copied));
        // The same content again: the copy is reused.
        Assert.Equal(copied, PublicKeyFiles.ImportInto(source, keys));
        // A file already in the folder is used where it is.
        Assert.Equal(copied, PublicKeyFiles.ImportInto(copied, keys));

        File.WriteAllText(source, "-----BEGIN PGP PUBLIC KEY BLOCK-----\ntwo\n");
        Assert.Throws<IOException>(() => PublicKeyFiles.ImportInto(source, keys));
        Assert.Contains("one", File.ReadAllText(copied), StringComparison.Ordinal);
    }
}
