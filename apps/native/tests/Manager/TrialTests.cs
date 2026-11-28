using Hz46.Mgr.Core.Logs;
using Hz46.Mgr.Core.Trial;

namespace Hz46.Tests.Manager;

public sealed class EnvFileTests
{
    [Fact]
    public void Parses_like_hz_platform()
    {
        var entries = EnvFile.Parse("﻿# comment\r\n\r\nHZ_ENV=production\r\n  HZ_BIND = 127.0.0.1:8787  \nHZ_QUOTED=\"  spaced  \"\nHZ_SINGLE='x=y#z'\nHZ_EMPTY=\nHZ_HASH=a#b\n");
        Assert.Equal(
        [
            new KeyValuePair<string, string>("HZ_ENV", "production"),
            new KeyValuePair<string, string>("HZ_BIND", "127.0.0.1:8787"),
            new KeyValuePair<string, string>("HZ_QUOTED", "  spaced  "),
            new KeyValuePair<string, string>("HZ_SINGLE", "x=y#z"),
            new KeyValuePair<string, string>("HZ_EMPTY", ""),
            new KeyValuePair<string, string>("HZ_HASH", "a#b"),
        ], entries);
    }

    [Theory]
    [InlineData("NOEQUALS", "line 1: expected KEY=VALUE")]
    [InlineData("1BAD=x", "line 1: `1BAD` is not a valid variable name")]
    [InlineData("export A=1", "line 1: `export A` is not a valid variable name")]
    [InlineData("A=1\n\nA=2", "line 3: `A` is set twice (first on line 1)")]
    public void Errors_name_the_line_never_the_value(string text, string message)
    {
        var error = Assert.Throws<EnvFileException>(() => EnvFile.Parse(text));
        Assert.Equal(message, error.Message);
    }

    [Fact]
    public void A_secret_value_never_appears_in_an_error()
    {
        var error = Assert.Throws<EnvFileException>(() => EnvFile.Parse("HZ_SESSION_SECRET=very-secret-value\nHZ_SESSION_SECRET=again-secret"));
        Assert.DoesNotContain("secret-value", error.Message, StringComparison.Ordinal);
        Assert.DoesNotContain("again-secret", error.Message, StringComparison.Ordinal);
    }
}

public sealed class TrialEnvironmentTests
{
    [Fact]
    public void The_trial_sees_the_file_and_the_service_defaults_and_logs_to_the_window()
    {
        var (set, removed) = TrialEnvironment.Build(
            [new("HZ_ENV", "production"), new("HZ_LOG_DIR", "logs"), new("HZ_SESSION_SECRET", "x")],
            ["PATH", "HZ_BIND", "GEMINI_API_KEY", "HZ_LOG_DIR", "HZ_ENV"],
            ["HZ_ENV", "HZ_BIND", "HZ_LOG_DIR", "GEMINI_API_KEY", "HZ_SESSION_SECRET"]);
        Assert.Equal("production", set["HZ_ENV"]);
        Assert.Equal("x", set["HZ_SESSION_SECRET"]);
        Assert.Equal("data/.settings.override.json", set["HZ_SETTINGS_OVERRIDE_PATH"]);
        Assert.False(set.ContainsKey("HZ_LOG_DIR"));
        // Inherited variables hz-server reads are removed (the service would not see the operator's own); the file's
        // own value wins over an inherited one, and unrelated variables stay.
        Assert.Contains("HZ_BIND", removed);
        Assert.Contains("GEMINI_API_KEY", removed);
        Assert.Contains("HZ_LOG_DIR", removed);
        Assert.DoesNotContain("PATH", removed);
        Assert.DoesNotContain("HZ_ENV", removed);
    }

    [Fact]
    public void Without_the_variable_list_inherited_hz_variables_are_removed()
    {
        var (set, removed) = TrialEnvironment.Build(
            [new("HZ_SETTINGS_OVERRIDE_PATH", "custom.json")],
            ["HZ_DATABASE_PATH", "TEMP"],
            knownVariables: null);
        Assert.Equal("custom.json", set["HZ_SETTINGS_OVERRIDE_PATH"]);
        Assert.Equal(["HZ_DATABASE_PATH"], removed);
    }
}

public sealed class TrialRunServiceTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("hz46-mgr-trial-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    private string EnvFilePath(string text)
    {
        var path = Path.Combine(_dir, "hz-server.env");
        File.WriteAllText(path, text);
        return path;
    }

    [Fact]
    public void Starts_hz_server_serve_in_the_env_file_folder_and_keeps_its_output()
    {
        var factory = new FakeTrialFactory();
        using var trial = new TrialRunService(factory);
        var states = new List<TrialState>();
        trial.StateChanged += (_, _) => states.Add(trial.State);

        trial.Start(Docs.Server, EnvFilePath("HZ_ENV=development\nHZ_BIND=127.0.0.1:4700\n"), ["HZ_ENV", "HZ_BIND"]);

        var process = Assert.Single(factory.Started);
        Assert.Equal(Docs.Server, process.Info.FileName);
        Assert.Equal(["serve"], process.Info.Arguments);
        Assert.Equal(_dir, process.Info.WorkingDirectory);
        Assert.Equal("127.0.0.1:4700", process.Info.Environment["HZ_BIND"]);
        Assert.True(process.Reading);
        Assert.Equal(TrialState.Running, trial.State);
        Assert.Equal(4242, trial.ProcessId);
        // The start information never prints the values it carries.
        Assert.DoesNotContain("127.0.0.1:4700", process.Info.ToString(), StringComparison.Ordinal);

        process.Emit("2026-11-16T03:00:00Z  INFO hz_server::serve: listening addr=127.0.0.1:4700");
        process.Emit("   continuation");
        var lines = trial.Snapshot();
        Assert.Equal(2, lines.Count);
        Assert.Equal(LogLevel.Info, lines[1].Level);

        process.Exit(2);
        Assert.Equal(TrialState.Exited, trial.State);
        Assert.Equal(2, trial.ExitCode);
        Assert.Equal([TrialState.Running, TrialState.Exited], states);
    }

    [Fact]
    public async Task Stop_asks_the_process_and_one_trial_runs_at_a_time()
    {
        var factory = new FakeTrialFactory();
        using var trial = new TrialRunService(factory);
        var env = EnvFilePath("HZ_ENV=development\n");
        trial.Start(Docs.Server, env, null);
        Assert.Throws<InvalidOperationException>(() => trial.Start(Docs.Server, env, null));

        await trial.StopAsync();
        Assert.True(factory.Started[0].StopRequested);
        Assert.Equal(TrialState.Exited, trial.State);

        // A new run replaces the old output.
        trial.Start(Docs.Server, env, null);
        Assert.Equal(2, factory.Started.Count);
        Assert.True(factory.Started[0].Disposed);
        Assert.Empty(trial.Snapshot());
    }

    [Fact]
    public void Output_is_bounded()
    {
        var factory = new FakeTrialFactory();
        using var trial = new TrialRunService(factory);
        trial.Start(Docs.Server, EnvFilePath("HZ_ENV=development\n"), null);
        for (var i = 0; i < TrialRunService.MaxLines + 10; i++)
        {
            factory.Started[0].Emit($"2026-11-16T03:00:00Z  INFO a: {i}");
        }
        var lines = trial.Snapshot();
        Assert.Equal(TrialRunService.MaxLines, lines.Count);
        Assert.Equal((TrialRunService.MaxLines + 9).ToString(System.Globalization.CultureInfo.InvariantCulture), lines[^1].Message);
    }

    [Fact]
    public void A_broken_env_file_starts_nothing()
    {
        var factory = new FakeTrialFactory();
        using var trial = new TrialRunService(factory);
        Assert.Throws<EnvFileException>(() => trial.Start(Docs.Server, EnvFilePath("NOT AN ENTRY\n"), null));
        Assert.Throws<FileNotFoundException>(() => trial.Start(Docs.Server, Path.Combine(_dir, "missing.env"), null));
        Assert.Empty(factory.Started);
        Assert.Equal(TrialState.Idle, trial.State);
    }
}
