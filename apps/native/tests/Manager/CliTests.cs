using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Processes;

namespace Hz46.Tests.Manager;

public sealed class CliResultTests
{
    [Fact]
    public void Exit_zero_with_a_document_is_success()
    {
        var result = CliResult<CheckReport>.From(FakeProcessRunner.Ok(Docs.CheckValid), "hz-server");
        Assert.Equal(CliOutcome.Success, result.Outcome);
        Assert.True(result.Value!.Valid);
        Assert.Null(result.Message);
    }

    [Fact]
    public void Exit_one_with_a_document_is_a_rejection_that_explains_itself()
    {
        var result = CliResult<CheckReport>.From(FakeProcessRunner.Ok(Docs.CheckInvalid, exitCode: 1), "hz-server");
        Assert.Equal(CliOutcome.Rejected, result.Outcome);
        Assert.False(result.IsSuccess);
        Assert.True(result.HasValue);
        Assert.Equal("HZ_MIGRATION_CODE_PEPPER", result.Value!.Errors[0].Variable);
        Assert.Null(result.Value.Warnings[0].Variable);
    }

    [Fact]
    public void Failures_and_usage_errors_keep_the_message_without_prefix_or_usage()
    {
        var failure = CliResult<ServiceControlReport>.From(
            FakeProcessRunner.Error(1, "hz-server: access denied: run this from an elevated (Run as administrator) prompt\n"), "hz-server");
        Assert.Equal(CliOutcome.Failure, failure.Outcome);
        Assert.Equal("access denied: run this from an elevated (Run as administrator) prompt", failure.Message);

        var usage = CliResult<ServiceControlReport>.From(
            FakeProcessRunner.Error(2, "hz-server: unknown option `--x`\nusage: hz-server config describe [--json]\n       hz-server ..."), "hz-server");
        Assert.Equal(CliOutcome.Usage, usage.Outcome);
        Assert.Equal("unknown option `--x`", usage.Message);

        var indexer = CliResult<IndexerStatus>.From(
            FakeProcessRunner.Error(2, "hz-indexer: --limit must be 1 to 1000\n\nusage:\n  hz-indexer [--config <path>] [serve]"), "hz-indexer");
        Assert.Equal("--limit must be 1 to 1000", indexer.Message);
    }

    [Fact]
    public void Timeouts_start_failures_and_foreign_output_are_told_apart()
    {
        var timedOut = CliResult<ManageStatus>.From(new ProcessResult
        {
            ExitCode = -1,
            StandardOutput = string.Empty,
            StandardError = string.Empty,
            TimedOut = true,
        }, "hz-server");
        Assert.Equal(CliOutcome.TimedOut, timedOut.Outcome);

        var notStarted = CliResult<ManageStatus>.From(new ProcessResult
        {
            ExitCode = -1,
            StandardOutput = string.Empty,
            StandardError = "The system cannot find the file specified.",
            FailedToStart = true,
        }, "hz-server");
        Assert.Equal(CliOutcome.StartFailed, notStarted.Outcome);
        Assert.Contains("cannot find", notStarted.Message, StringComparison.Ordinal);

        // An older hz-server without --json prints text: never parsed as a document.
        var text = CliResult<ManageStatus>.From(FakeProcessRunner.Ok("hz-server 0.9.0\nservice hz-server: running"), "hz-server");
        Assert.Equal(CliOutcome.InvalidOutput, text.Outcome);

        var broken = CliResult<ManageStatus>.From(FakeProcessRunner.Ok("{ \"program\": "), "hz-server");
        Assert.Equal(CliOutcome.InvalidOutput, broken.Outcome);
        Assert.DoesNotContain("program", broken.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void A_parse_error_never_repeats_the_output()
    {
        // The output of `staff add` holds enrollment words: a broken document must not leak them into a message.
        var output = "{ \"account\": { \"loginId\": \"lead\" }, \"words\": \"abacus river stone\", ";
        var result = CliResult<StaffWordsReport>.From(FakeProcessRunner.Ok(output), "hz-server");
        Assert.Equal(CliOutcome.InvalidOutput, result.Outcome);
        Assert.DoesNotContain("abacus", result.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void Error_text_drops_only_the_program_prefix_and_usage()
    {
        Assert.Null(CliErrorText.From("  \n", "hz-server"));
        Assert.Equal("first\nsecond", CliErrorText.From("hz-server: first\nsecond\nusage: hz-server x", "hz-server"));
        Assert.Equal("hz-indexer: not mine", CliErrorText.From("hz-indexer: not mine", "hz-server"));
    }
}

public sealed class HzServerCliTests
{
    private static (HzServerCli Cli, FakeProcessRunner Runner) Create(string? program = Docs.Server)
    {
        var runner = new FakeProcessRunner();
        return (new HzServerCli(runner, () => program), runner);
    }

    [Fact]
    public async Task Every_command_asks_for_json_with_the_documented_arguments()
    {
        var (cli, runner) = Create();
        runner.OnJson([], "{}");
        await cli.ManageStatusAsync("kr-1", @"C:\46Hz\hz-server.env");
        await cli.ServiceAsync(ServiceAction.Restart, "kr-1", @"C:\46Hz\hz-server.env");
        await cli.ServiceAsync(ServiceAction.Stop, null, @"C:\ignored.env");
        await cli.SealStatusAsync(null);
        await cli.OriginStatsAsync(@"C:\46Hz\hz-server.env");
        await cli.DescribeAsync();
        await cli.ShowAsync("a.env");
        await cli.HistoryAsync("a.env", 5);
        await cli.DiffAsync("1a2b3c4", null);
        await cli.RestoreAsync("1a2b3c4", "a.env");
        await cli.SnapshotAsync(null);
        await cli.GenerateSecretAsync("HZ_SESSION_SECRET", "a.env", replace: true);
        await cli.StaffListAsync("a.env");
        await cli.StaffAddAsync("lead", StaffRole.Admin, "Lead Kim", "a.env");
        await cli.StaffResetAsync("lead", null);
        await cli.StaffDisableAsync("sol", null);
        await cli.StaffEnableAsync("sol", null);
        await cli.StaffRepresentativeAsync("lead", clear: true, null);
        await cli.BackupAsync(@"D:\backups", "a.env");

        string[][] expected =
        [
            ["manage", "status", "--name", "kr-1", "--env-file", @"C:\46Hz\hz-server.env", "--json"],
            ["service", "restart", "--name", "kr-1", "--env-file", @"C:\46Hz\hz-server.env", "--json"],
            ["service", "stop", "--json"],
            ["seal", "status", "--json"],
            ["origin", "stats", "--env-file", @"C:\46Hz\hz-server.env", "--json"],
            ["config", "describe", "--json"],
            ["config", "show", "--env-file", "a.env", "--json"],
            ["config", "history", "--limit", "5", "--env-file", "a.env", "--json"],
            ["config", "diff", "1a2b3c4", "--json"],
            ["config", "restore", "1a2b3c4", "--env-file", "a.env", "--json"],
            ["config", "snapshot", "--json"],
            ["config", "generate-secret", "HZ_SESSION_SECRET", "--env-file", "a.env", "--replace", "--json"],
            ["staff", "list", "--env-file", "a.env", "--json"],
            ["staff", "add", "lead", "--role", "admin", "--name", "Lead Kim", "--env-file", "a.env", "--json"],
            ["staff", "reset", "lead", "--json"],
            ["staff", "disable", "sol", "--json"],
            ["staff", "enable", "sol", "--json"],
            ["staff", "representative", "lead", "--clear", "--json"],
            ["backup", "--out", @"D:\backups", "--env-file", "a.env", "--json"],
        ];
        Assert.Equal(expected.Length, runner.Runs.Count);
        for (var i = 0; i < expected.Length; i++)
        {
            Assert.Equal(expected[i], runner.Runs[i].Arguments);
            Assert.Equal(Docs.Server, runner.Runs[i].FileName);
        }
    }

    [Theory]
    [InlineData(StaffRole.Admin, "admin")]
    [InlineData(StaffRole.Moderator, "moderator")]
    [InlineData(StaffRole.Counselor, "counselor")]
    public async Task Staff_add_names_each_role_as_hz_server_spells_it(StaffRole role, string spelled)
    {
        var (cli, runner) = Create();
        runner.OnJson([], "{}");

        await cli.StaffAddAsync("ana", role, null, null);

        Assert.Equal(["staff", "add", "ana", "--role", spelled, "--json"], runner.Runs.Single().Arguments);
    }

    [Fact]
    public async Task A_role_this_build_cannot_spell_is_refused_and_never_sent_as_another()
    {
        var (cli, runner) = Create();
        runner.OnJson([], "{}");

        await Assert.ThrowsAsync<ArgumentOutOfRangeException>(() => cli.StaffAddAsync("ana", (StaffRole)99, null, null));

        Assert.Empty(runner.Runs);
    }

    [Fact]
    public async Task Secrets_travel_on_standard_input_never_in_the_arguments()
    {
        var (cli, runner) = Create();
        runner.OnJson(["config", "set"], """{ "envFile": "a.env", "changed": ["HZ_SESSION_SECRET"], "written": true, "restartRequired": true, "warnings": [], "check": { "envFile": "a.env", "environment": "production", "valid": true, "errors": [], "warnings": [], "proposed": [] }, "history": { "dir": "d", "recorded": true, "id": "0123456789abcdef", "changedFiles": ["hz-server.env"], "warning": null } }""");
        runner.OnJson(["config", "check"], Docs.CheckValid);
        const string Secret = "s3cret-value-that-must-not-leak-0123456789";

        var set = await cli.SetAsync("a.env", new Dictionary<string, string?> { ["HZ_SESSION_SECRET"] = Secret, ["HZ_OLD"] = null });
        Assert.True(set.IsSuccess);
        Assert.Equal("0123456", set.Value!.History.ShortId);
        var check = await cli.CheckAsync("a.env", new Dictionary<string, string?> { ["HZ_SESSION_SECRET"] = Secret });
        Assert.True(check.IsSuccess);

        foreach (var run in runner.Runs)
        {
            Assert.DoesNotContain(run.Arguments, a => a.Contains(Secret, StringComparison.Ordinal));
            Assert.DoesNotContain(Secret, run.ToString(), StringComparison.Ordinal);
            Assert.Contains("--stdin", run.Arguments);
        }
        Assert.Equal("{\"HZ_SESSION_SECRET\":\"" + Secret + "\",\"HZ_OLD\":null}", runner.Runs[0].StandardInput);
    }

    [Fact]
    public async Task A_check_without_changes_reads_no_standard_input()
    {
        var (cli, runner) = Create();
        runner.OnJson(["config", "check"], Docs.CheckInvalid, exitCode: 1);
        var result = await cli.CheckAsync("a.env");
        Assert.Equal(CliOutcome.Rejected, result.Outcome);
        Assert.Null(runner.Runs[0].StandardInput);
        Assert.DoesNotContain("--stdin", runner.Runs[0].Arguments);
    }

    [Fact]
    public async Task A_missing_program_runs_nothing()
    {
        var (cli, runner) = Create(program: null);
        Assert.False(cli.IsAvailable);
        var result = await cli.ManageStatusAsync(null, null);
        Assert.Equal(CliOutcome.ToolMissing, result.Outcome);
        Assert.Empty(runner.Runs);
    }

    [Fact]
    public async Task Service_actions_get_timeouts_longer_than_the_service_waits()
    {
        var (cli, runner) = Create();
        runner.OnJson([], "{}");
        await cli.ServiceAsync(ServiceAction.Start, null, null);
        await cli.ServiceAsync(ServiceAction.Stop, null, null);
        await cli.ServiceAsync(ServiceAction.Restart, null, null);
        // hz-server waits 120 s for a start and about a minute for a stop.
        Assert.True(runner.Runs[0].Timeout > TimeSpan.FromSeconds(120));
        Assert.True(runner.Runs[1].Timeout > TimeSpan.FromSeconds(62));
        Assert.True(runner.Runs[2].Timeout >= runner.Runs[0].Timeout + runner.Runs[1].Timeout);
    }

    [Fact]
    public async Task Manage_status_parses_the_documented_shape()
    {
        var (cli, runner) = Create();
        runner.OnJson(["manage", "status"], Docs.ManageStatus(runningVersion: "0.9.0", warnings: "[\"the running server is version 0.9.0\"]"));
        var status = (await cli.ManageStatusAsync(null, null)).Value!;
        Assert.Equal("hz-server", status.Program);
        Assert.Equal(ServiceDisplayState.Running, status.Service.DisplayState);
        Assert.Equal(5120u, status.Service.ProcessId);
        Assert.Equal(@"NT SERVICE\hz-server", status.Service.Account);
        Assert.Equal(@"C:\46Hz\hz-server.env", status.EnvFile);
        Assert.True(status.Health.Ok);
        Assert.Equal(93784ul, status.Health.UptimeSeconds);
        Assert.Equal(11, status.Health.SchemaVersion);
        Assert.Equal("http://127.0.0.1:8787", status.Health.Origin);
        Assert.True(status.RunningVersionDiffers);
        Assert.Single(status.Warnings);
        Assert.Equal(@"C:\46Hz\logs\hz-server.2026-11-16.log", status.TodayLog);
    }

    [Fact]
    public async Task Service_control_reads_the_snapshot_flattened_into_it()
    {
        var (cli, runner) = Create();
        runner.OnJson(["service", "start"], """
            {
              "action": "start",
              "service": { "name": "hz-server", "supported": true, "installed": true, "state": "running", "processId": 77,
                "account": "NT SERVICE\\hz-server", "displayName": "46Hz server (hz-server)", "startType": "auto",
                "commandLine": "\"C:\\46Hz\\hz-server.exe\" service run", "exitCode": 0, "serviceExitCode": null, "error": null },
              "snapshot": { "effectiveSettings": true, "dir": "C:\\46Hz\\data\\config-history", "recorded": true,
                "id": "89abcdef0123456789abcdef0123456789abcdef", "changedFiles": ["effective-settings.json"], "warning": null }
            }
            """);
        var report = (await cli.ServiceAsync(ServiceAction.Start, null, null)).Value!;
        Assert.Equal("start", report.Action);
        Assert.Equal(ServiceDisplayState.Running, report.Service.DisplayState);
        Assert.True(report.Snapshot!.EffectiveSettings);
        Assert.Equal("89abcde", report.Snapshot.ShortId);
        Assert.Equal(["effective-settings.json"], report.Snapshot.ChangedFiles);
    }

    [Fact]
    public async Task Origin_stats_seal_status_and_describe_parse()
    {
        var (cli, runner) = Create();
        runner.OnJson(["origin", "stats"], Docs.OriginStats(failed30: 3, failed24: 1, noAddress30: 5, expiresSoon: true));
        runner.OnJson(["seal", "status"], """
            {
              "envFile": "C:\\46Hz\\hz-server.env", "environment": "production", "configured": true, "ok": false,
              "signingKey": { "path": "C:\\46Hz\\keys\\signing.asc", "exists": true, "readableByOthers": true, "fingerprint": null },
              "publicKeys": [{ "path": "C:\\46Hz\\keys\\rep.asc", "exists": false, "fingerprint": null, "expiresAt": null, "expiresSoon": false }],
              "error": "the representative's key file is missing", "warnings": ["other users can read the signing key file"]
            }
            """);
        runner.OnJson(["config", "describe"], """
            {
              "program": "hz-server", "version": "1.0.0",
              "variables": [
                { "name": "HZ_ENV", "group": "server", "kind": "choice", "secret": false, "requiredInProduction": false,
                  "default": "development", "choices": ["development", "production"], "toolsOnly": false, "retired": false,
                  "description": "production refuses weak configuration" },
                { "name": "HZ_SESSION_SECRET", "group": "secrets", "kind": "secret", "secret": true, "requiredInProduction": true,
                  "default": null, "choices": [], "toolsOnly": false, "retired": false, "description": "staff sign-in key" },
                { "name": "HZ_FUTURE", "group": "new", "kind": "duration", "secret": false, "requiredInProduction": false,
                  "default": null, "choices": [], "toolsOnly": true, "retired": false, "description": "a kind this manager does not know" }
              ]
            }
            """);

        var stats = (await cli.OriginStatsAsync("a.env")).Value!;
        Assert.Equal(3u, stats.RetentionMonths);
        Assert.Equal(3, stats.CountOf(OriginStatsReport.Failed).Last30Days);
        Assert.Equal(1, stats.CountOf(OriginStatsReport.Failed).Last24Hours);
        Assert.Equal(5, stats.CountOf(OriginStatsReport.NoAddress).Last30Days);
        Assert.Equal(0, stats.CountOf("UNHEARD_OF").AllTime);
        Assert.True(stats.Seal!.Recipients[0].ExpiresSoon);
        Assert.Equal("2026-11-15T22:10:00.000Z", stats.NewestFailedAt);

        var seal = (await cli.SealStatusAsync("a.env")).Value!;
        Assert.False(seal.Ok);
        Assert.True(seal.SigningKey!.ReadableByOthers);
        Assert.False(seal.PublicKeys[0].Exists);

        var described = (await cli.DescribeAsync()).Value!;
        Assert.Equal(EnvVarKind.Choice, described.Variables[0].KindValue);
        Assert.Equal("development", described.Variables[0].Default);
        Assert.Equal(EnvVarKind.Secret, described.Variables[1].KindValue);
        Assert.True(described.Variables[1].RequiredInProduction);
        // An unknown kind from a newer server is edited as text.
        Assert.Equal(EnvVarKind.Text, described.Variables[2].KindValue);
    }

    [Fact]
    public async Task Config_show_history_diff_and_restore_parse()
    {
        var (cli, runner) = Create();
        runner.OnJson(["config", "show"], """
            { "envFile": "C:\\46Hz\\hz-server.env", "variables": [
              { "name": "HZ_SESSION_SECRET", "set": true, "value": null, "secret": true, "known": true },
              { "name": "HZ_BIND", "set": true, "value": "127.0.0.1:8787", "secret": false, "known": true },
              { "name": "HZ_TYPO", "set": true, "value": null, "secret": true, "known": false } ] }
            """);
        runner.OnJson(["config", "history"], """
            { "historyDir": "C:\\46Hz\\data\\config-history", "exists": true, "entries": [
              { "id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "shortId": "aaaaaaa", "parent": null,
                "recordedAt": "2026-11-16T02:00:00Z", "user": "SERVER\\Administrator", "source": "config set",
                "summary": "config set: HZ_BIND", "changedFiles": ["hz-server.env"], "changedVariables": ["HZ_BIND"] } ] }
            """);
        runner.OnJson(["config", "diff"], """
            { "historyDir": "d", "entry": { "id": "a", "shortId": "a", "parent": "b", "recordedAt": "2026-11-16T02:00:00Z",
                "user": "u", "source": "config set", "summary": "s", "changedFiles": [], "changedVariables": [] },
              "files": [{ "file": "hz-server.env", "change": "modified", "hunks": [{ "oldStart": 1, "oldLines": 1, "newStart": 1,
                "newLines": 1, "lines": [{ "kind": "removed", "text": "HZ_BIND=0.0.0.0:8787" }, { "kind": "added", "text": "HZ_BIND=127.0.0.1:8787" }] }] }] }
            """);
        runner.OnJson(["config", "restore"], """
            { "record": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "restoredVariables": ["HZ_BIND"], "removedVariables": [],
              "secretsNotRestored": ["HZ_SESSION_SECRET"], "settingsFileRestored": false,
              "envFile": "a.env", "changed": ["HZ_BIND"], "written": true, "restartRequired": true, "warnings": [],
              "check": { "envFile": "a.env", "environment": "production", "valid": true, "errors": [], "warnings": [], "proposed": [] },
              "history": { "dir": "d", "recorded": true, "id": "cccccccccc", "changedFiles": ["hz-server.env"], "warning": null } }
            """);

        var show = (await cli.ShowAsync("a.env")).Value!;
        Assert.Null(show.Variables[0].Value);
        Assert.True(show.Variables[0].Set);
        Assert.Equal("127.0.0.1:8787", show.Variables[1].Value);
        Assert.False(show.Variables[2].Known);

        var history = (await cli.HistoryAsync("a.env")).Value!;
        Assert.Equal(["HZ_BIND"], history.Entries[0].ChangedVariables);
        Assert.Null(history.Entries[0].Parent);

        var diff = (await cli.DiffAsync("aaaaaaa", "a.env")).Value!;
        Assert.Equal("modified", diff.Files[0].Change);
        Assert.Equal("added", diff.Files[0].Hunks[0].Lines[1].Kind);

        var restore = (await cli.RestoreAsync("aaaaaaa", "a.env")).Value!;
        Assert.Equal(["HZ_SESSION_SECRET"], restore.SecretsNotRestored);
        Assert.True(restore.RestartRequired);
        Assert.True(restore.Check.Valid);
        Assert.Equal("ccccccc", restore.History.ShortId);
    }

    [Fact]
    public async Task Staff_documents_parse_and_words_stay_out_of_text()
    {
        var (cli, runner) = Create();
        runner.OnJson(["staff", "list"], Docs.StaffList(("lead", "ADMIN", "ACTIVE", 2), ("sol", "MODERATOR", "DISABLED", 1)));
        runner.OnJson(["staff", "add"], """
            { "account": { "loginId": "mira", "displayName": "Mira", "role": "MODERATOR", "status": "ACTIVE",
                "representative": false, "devSeeded": false, "passkeys": 0, "enrollmentPending": true,
                "enrollmentExpiresAt": "2026-11-23T01:00:00Z", "createdAt": "2026-11-16T01:00:00.000Z", "lastLoginAt": null },
              "words": "abacus river stone" }
            """);
        runner.OnJson(["staff", "disable"], """
            { "account": { "loginId": "sol", "displayName": "sol", "role": "MODERATOR", "status": "DISABLED",
                "representative": false, "devSeeded": false, "passkeys": 1, "enrollmentPending": false,
                "enrollmentExpiresAt": null, "createdAt": "2026-11-16T01:00:00.000Z", "lastLoginAt": null }, "changed": false }
            """);

        var list = (await cli.StaffListAsync(null)).Value!;
        Assert.True(list.HasUsableAdminAt(Now));
        Assert.Equal(2, list.Accounts[0].Passkeys);
        Assert.False(list.Accounts[0].EnrollmentPending);
        Assert.Null(list.Accounts[0].EnrollmentExpiresAt);
        Assert.False(list.Accounts[1].IsActive);

        var added = (await cli.StaffAddAsync("mira", StaffRole.Moderator, null, null)).Value!;
        Assert.Equal("abacus river stone", added.Words);
        Assert.DoesNotContain("abacus", added.ToString(), StringComparison.Ordinal);
        Assert.Equal(["staff", "add", "mira", "--role", "moderator", "--json"], runner.RunsOf("staff", "add").Single().Arguments);
        Assert.Equal(0, added.Account.Passkeys);
        Assert.True(added.Account.EnrollmentPending);
        Assert.Equal(new DateTimeOffset(2026, 11, 23, 1, 0, 0, TimeSpan.Zero), added.Account.EnrollmentExpiry);

        var disabled = (await cli.StaffDisableAsync("sol", null)).Value!;
        Assert.False(disabled.Changed);
        Assert.Equal("DISABLED", disabled.Account.Status);
    }

    private static readonly DateTimeOffset Now = new(2026, 11, 21, 12, 0, 0, TimeSpan.Zero);

    private static StaffAccount Admin(int? passkeys, string? wordsUntil = null, string status = "ACTIVE", string role = "ADMIN") =>
        new() { Role = role, Status = status, Passkeys = passkeys, EnrollmentPending = passkeys == 0, EnrollmentExpiresAt = wordsUntil };

    [Fact]
    public void A_usable_admin_is_active_and_has_a_passkey_or_enrollment_words_that_still_work()
    {
        Assert.True(Admin(passkeys: 1).IsUsableAdminAt(Now));
        // Words waiting for the first passkey count until they expire.
        Assert.True(Admin(passkeys: 0, wordsUntil: "2026-11-28T12:00:00Z").IsUsableAdminAt(Now));
        Assert.False(Admin(passkeys: 0, wordsUntil: "2026-11-21T11:59:59Z").IsUsableAdminAt(Now));
        Assert.False(Admin(passkeys: 0).IsUsableAdminAt(Now));
        // A development account keeps its public words next to its passkeys.
        Assert.True(Admin(passkeys: 2, wordsUntil: "2026-11-01T00:00:00Z").IsUsableAdminAt(Now));
        Assert.False(Admin(passkeys: 1, status: "DISABLED").IsUsableAdminAt(Now));
        Assert.False(Admin(passkeys: 1, role: "MODERATOR").IsUsableAdminAt(Now));
        Assert.False(Admin(passkeys: 1, role: "COUNSELOR").IsUsableAdminAt(Now));

        Assert.False(new StaffListReport { Accounts = [Admin(passkeys: 0), Admin(passkeys: 1, role: "MODERATOR")] }.HasUsableAdminAt(Now));
        Assert.False(new StaffListReport { Accounts = [Admin(passkeys: 1, role: "COUNSELOR")] }.HasUsableAdminAt(Now));
        Assert.True(new StaffListReport { Accounts = [Admin(passkeys: 0), Admin(passkeys: 1)] }.HasUsableAdminAt(Now));
        Assert.False(new StaffListReport().HasUsableAdminAt(Now));
    }

    [Fact]
    public async Task An_older_hz_server_without_passkey_fields_reads_has_words_and_defaults_to_yes_when_absent()
    {
        // A words-era document (totpEnabled, locked, hasWords; no passkeys): fall back to hasWords when present, and
        // treat an unknown format (both null) as usable so no false alarm is raised.
        var (cli, runner) = Create();
        runner.OnJson(["staff", "list"], """
            { "accounts": [ { "loginId": "lead", "displayName": "lead", "role": "ADMIN", "status": "ACTIVE", "totpEnabled": true,
                "locked": false, "representative": true, "devSeeded": false, "hasWords": true,
                "createdAt": "2026-11-16T01:00:00.000Z", "lastLoginAt": null } ] }
            """);

        var withWords = (await cli.StaffListAsync(null)).Value!;
        var lead = Assert.Single(withWords.Accounts);
        Assert.Null(lead.Passkeys);
        Assert.True(lead.HasWords);
        Assert.False(lead.KnowsPasskeys);
        Assert.True(lead.CanSignInAt(Now));
        Assert.True(lead.IsUsableAdminAt(Now));
        Assert.True(withWords.HasUsableAdminAt(Now));

        runner.OnJson(["staff", "list"], """
            { "accounts": [ { "loginId": "admin", "displayName": "admin", "role": "ADMIN", "status": "ACTIVE", "totpEnabled": false,
                "locked": false, "representative": false, "devSeeded": true, "hasWords": false,
                "createdAt": "2026-11-16T01:00:00.000Z", "lastLoginAt": null } ] }
            """);

        var withoutWords = (await cli.StaffListAsync(null)).Value!;
        var emptied = Assert.Single(withoutWords.Accounts);
        Assert.Null(emptied.Passkeys);
        Assert.False(emptied.HasWords);
        Assert.False(emptied.CanSignInAt(Now));
        Assert.False(emptied.IsUsableAdminAt(Now));
        Assert.False(withoutWords.HasUsableAdminAt(Now));

        runner.OnJson(["staff", "list"], """
            { "accounts": [ { "loginId": "future", "displayName": "future", "role": "ADMIN", "status": "ACTIVE",
                "representative": false, "devSeeded": false,
                "createdAt": "2026-11-16T01:00:00.000Z", "lastLoginAt": null } ] }
            """);

        var unknownFormat = (await cli.StaffListAsync(null)).Value!;
        var unknown = Assert.Single(unknownFormat.Accounts);
        Assert.Null(unknown.Passkeys);
        Assert.Null(unknown.HasWords);
        Assert.True(unknown.CanSignInAt(Now));
        Assert.True(unknown.IsUsableAdminAt(Now));
        Assert.True(unknownFormat.HasUsableAdminAt(Now));
    }
}

public sealed class HzIndexerCliTests
{
    [Fact]
    public async Task Commands_put_the_config_first_and_ask_for_json()
    {
        var runner = new FakeProcessRunner();
        runner.OnJson([], "{}");
        var cli = new HzIndexerCli(runner, () => Docs.Indexer);
        await cli.ManageStatusAsync(@"C:\46Hz\indexer.toml", "kr-indexer");
        await cli.ServiceAsync(ServiceAction.Start, null, null);
        await cli.CheckAsync(null);
        await cli.WriteAsync("indexer.toml", IndexerConfigFile.Servers, "[[server]]\n", dryRun: true);
        await cli.HistoryAsync(null, 3);
        await cli.DiffAsync(null, "abc1234");
        await cli.RestoreAsync(null, "abc1234");
        await cli.SnapshotAsync(null);

        string[][] expected =
        [
            ["--config", @"C:\46Hz\indexer.toml", "manage", "status", "--name", "kr-indexer", "--json"],
            ["service", "start", "--json"],
            ["config", "check", "--json"],
            ["--config", "indexer.toml", "config", "write", "servers", "--stdin", "--dry-run", "--json"],
            ["config", "history", "--limit", "3", "--json"],
            ["config", "diff", "abc1234", "--json"],
            ["config", "restore", "abc1234", "--json"],
            ["config", "snapshot", "--json"],
        ];
        for (var i = 0; i < expected.Length; i++)
        {
            Assert.Equal(expected[i], runner.Runs[i].Arguments);
        }
        Assert.Equal("[[server]]\n", runner.Runs[3].StandardInput);
    }

    [Fact]
    public async Task Status_and_a_refused_write_parse()
    {
        var runner = new FakeProcessRunner();
        runner.OnJson(["manage", "status"], """
            {
              "program": "hz-indexer", "version": "1.0.0",
              "service": { "name": "hz-indexer", "supported": true, "installed": true, "state": "running", "processId": 9,
                "account": "NT SERVICE\\hz-indexer", "displayName": "46Hz indexer", "startType": "auto", "commandLine": null,
                "exitCode": 0, "serviceExitCode": null, "error": null },
              "config": "C:\\46Hz\\indexer.toml", "configExists": true, "configError": null, "bind": "0.0.0.0:4647",
              "health": { "url": "http://127.0.0.1:4647/api/v1/health", "ok": true, "httpStatus": 200,
                "body": { "status": "ok", "service": "46hz-indexer", "name": "46Hz", "version": "1.0.0", "ready": true,
                  "uptimeSeconds": 600, "generatedAt": "2026-11-16T03:00:00Z",
                  "servers": { "total": 3, "online": 2, "degraded": 1, "offline": 0 }, "signing": true, "keyId": "k1" },
                "error": null },
              "logDir": "C:\\46Hz\\logs", "todayLog": "C:\\46Hz\\logs\\hz-indexer.2026-11-16.log",
              "configHistoryDir": "C:\\46Hz\\config-history", "warnings": []
            }
            """);
        runner.OnJson(["config", "write"], """
            { "written": [], "dryRun": false, "restartRequired": false,
              "check": { "config": "C:\\46Hz\\indexer.toml", "valid": false, "bind": null, "servers": null, "signing": null,
                "errors": [{ "key": "bind", "code": "CONFIG", "message": "bind must be host:port" }], "warnings": [] },
              "history": null }
            """, exitCode: 1);
        var cli = new HzIndexerCli(runner, () => Docs.Indexer);

        var status = (await cli.ManageStatusAsync(null, null)).Value!;
        Assert.Equal(ServiceDisplayState.Running, status.Service.DisplayState);
        var body = status.Health!.ReadBody()!;
        Assert.True(body.Ready);
        Assert.Equal(3, body.ServersTotal);
        Assert.Equal(2, body.ServersOnline);
        Assert.Equal("k1", body.KeyId);
        Assert.Equal(600ul, body.UptimeSeconds);

        var refused = await cli.WriteAsync(null, IndexerConfigFile.Indexer, "bind = 4647\n", dryRun: false);
        Assert.Equal(CliOutcome.Rejected, refused.Outcome);
        Assert.Empty(refused.Value!.Written);
        Assert.Equal("bind", refused.Value.Check.Errors[0].Key);
        Assert.Null(refused.Value.History);
    }

    [Fact]
    public void A_health_body_of_unexpected_types_reads_leniently()
    {
        var element = System.Text.Json.JsonDocument.Parse("""{ "status": 5, "servers": "many", "ready": "yes" }""").RootElement;
        var body = IndexerHealthBody.From(element);
        Assert.Null(body.Status);
        Assert.Equal(0, body.ServersTotal);
        Assert.False(body.Ready);
    }
}

public sealed class ServiceStatesTests
{
    [Theory]
    [InlineData(true, true, "running", ServiceDisplayState.Running)]
    [InlineData(true, true, "stopped", ServiceDisplayState.Stopped)]
    [InlineData(true, true, "start_pending", ServiceDisplayState.Starting)]
    [InlineData(true, true, "stop_pending", ServiceDisplayState.Stopping)]
    [InlineData(true, true, "pause_pending", ServiceDisplayState.Paused)]
    [InlineData(true, true, "something_new", ServiceDisplayState.Unknown)]
    [InlineData(true, false, null, ServiceDisplayState.NotInstalled)]
    [InlineData(false, false, null, ServiceDisplayState.Unsupported)]
    public void States_map_to_what_the_manager_shows(bool supported, bool installed, string? state, ServiceDisplayState expected)
    {
        var report = new ServiceStatusReport { Name = "hz-server", Supported = supported, Installed = installed, State = state };
        Assert.Equal(expected, report.DisplayState);
    }

    [Fact]
    public void A_service_manager_error_is_unknown_and_controls_follow_the_state()
    {
        Assert.Equal(ServiceDisplayState.Unknown, new ServiceStatusReport { Supported = true, Error = "access denied" }.DisplayState);
        Assert.True(ServiceStates.CanStart(ServiceDisplayState.Stopped));
        Assert.False(ServiceStates.CanStart(ServiceDisplayState.Running));
        Assert.True(ServiceStates.CanStop(ServiceDisplayState.Starting));
        Assert.False(ServiceStates.CanStop(ServiceDisplayState.NotInstalled));
        Assert.True(ServiceStates.CanRestart(ServiceDisplayState.Running));
        Assert.False(ServiceStates.CanRestart(ServiceDisplayState.Stopped));
        Assert.True(ServiceStates.IsActive(ServiceDisplayState.Stopping));
        Assert.False(ServiceStates.IsActive(ServiceDisplayState.Stopped));
    }
}
