using System.Globalization;
using System.Xml.Linq;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;

namespace Hz46.Tests.Manager;

public sealed class ToolLocatorTests
{
    [Fact]
    public void Looks_next_to_the_manager_then_one_folder_up()
    {
        var app = Path.Combine(Path.GetTempPath(), "46Hz", "mgr");
        var up = Path.GetDirectoryName(Path.GetFullPath(app))!;
        var name = ToolLocator.ExecutableName(ToolLocator.ServerProgram);
        var files = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { Path.Combine(up, name) };
        var locator = new ToolLocator(app, fileExists: files.Contains);
        Assert.Equal(Path.Combine(up, name), locator.Find(ToolLocator.ServerProgram));
        Assert.Null(locator.Find(ToolLocator.IndexerProgram));

        files.Add(Path.Combine(Path.GetFullPath(app), name));
        Assert.Equal(Path.Combine(Path.GetFullPath(app), name), locator.Find(ToolLocator.ServerProgram));
        Assert.Contains(Path.Combine(up, name), locator.DescribeSearch(ToolLocator.ServerProgram), StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void A_tools_folder_is_the_only_place_searched()
    {
        var tools = Path.Combine(Path.GetTempPath(), "hz-tools");
        var locator = new ToolLocator(AppContext.BaseDirectory, tools, _ => false);
        Assert.Equal([Path.GetFullPath(tools)], locator.SearchFolders);
        Assert.Null(locator.Find(ToolLocator.ServerProgram));
    }

    [Fact]
    public void Executable_names_follow_the_platform()
    {
        var expected = OperatingSystem.IsWindows() ? "hz-indexer.exe" : "hz-indexer";
        Assert.Equal(expected, ToolLocator.ExecutableName(ToolLocator.IndexerProgram));
    }
}

public sealed class StartupAndPreferencesTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("hz46-mgr-prefs-").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    [Fact]
    public void The_command_line_names_the_tools_folder_and_the_env_file()
    {
        var options = MgrStartupOptions.Parse(["--tools-dir", @"C:\46Hz", "--unknown", "x", @"--env-file=D:\kr-2\hz-server.env"]);
        Assert.Equal(@"C:\46Hz", options.ToolsDirectory);
        Assert.Equal(@"D:\kr-2\hz-server.env", options.EnvFile);
        var empty = MgrStartupOptions.Parse(["--tools-dir"]);
        Assert.Null(empty.ToolsDirectory);
        Assert.Null(MgrStartupOptions.Parse(["--env-file=  "]).EnvFile);
    }

    [Fact]
    public void The_command_line_names_the_indexer_config_and_a_preferences_file()
    {
        var options = MgrStartupOptions.Parse(["--indexer-config", @"C:\46Hz\indexer\indexer.toml", @"--preferences=D:\check\preferences.json"]);
        Assert.Equal(@"C:\46Hz\indexer\indexer.toml", options.IndexerConfig);
        Assert.Equal(@"D:\check\preferences.json", options.PreferencesFile);
        Assert.Null(MgrStartupOptions.Parse([]).IndexerConfig);
        Assert.Null(MgrStartupOptions.Parse(["--preferences"]).PreferencesFile);
    }

    [Fact]
    public void The_indexer_config_comes_from_the_command_line_until_one_is_chosen()
    {
        var preferences = new MemoryPreferences();
        preferences.Current.IndexerConfig = @"C:\saved\indexer.toml";
        var state = new InstallationState(preferences, new MgrStartupOptions { IndexerConfig = @"C:\cmd\indexer.toml" });
        Assert.Equal(@"C:\cmd\indexer.toml", state.ChosenIndexerConfig);
        state.ChooseIndexerConfig(@"  C:\chosen\indexer.toml ");
        Assert.Equal(@"C:\chosen\indexer.toml", state.ChosenIndexerConfig);
        Assert.Equal(@"C:\chosen\indexer.toml", preferences.Current.IndexerConfig);
        Assert.Equal(1, preferences.Saves);
        state.ChooseIndexerConfig(" ");
        Assert.Null(state.ChosenIndexerConfig);
    }

    [Fact]
    public void Preferences_round_trip_and_a_broken_file_gives_defaults()
    {
        var path = Path.Combine(_dir, "sub", "preferences.json");
        var store = new JsonPreferencesStore(path);
        Assert.Equal(HzServerCli.DefaultServiceName, store.Current.ServerServiceName);
        store.Current.EnvFile = @"C:\46Hz\hz-server.env";
        store.Current.LogFilter = "warn";
        store.Save();

        var reloaded = new JsonPreferencesStore(path);
        Assert.Equal(@"C:\46Hz\hz-server.env", reloaded.Current.EnvFile);
        Assert.Equal("warn", reloaded.Current.LogFilter);
        Assert.Equal(HzIndexerCli.DefaultServiceName, reloaded.Current.IndexerServiceName);

        File.WriteAllText(path, "{ not json");
        var broken = new JsonPreferencesStore(path);
        Assert.Null(broken.Current.EnvFile);

        File.WriteAllText(path, """{ "serverServiceName": "", "envFile": "x.env" }""");
        var blankName = new JsonPreferencesStore(path);
        Assert.Equal(HzServerCli.DefaultServiceName, blankName.Current.ServerServiceName);
        Assert.Equal("x.env", blankName.Current.EnvFile);
    }

    [Fact]
    public void The_installation_state_prefers_a_chosen_file_over_the_service()
    {
        var preferences = new MemoryPreferences();
        var state = new InstallationState(preferences, new MgrStartupOptions { EnvFile = @"C:\cmd.env" });
        Assert.Equal(@"C:\cmd.env", state.EnvFile);
        state.ChooseEnvFile(@"  C:\chosen.env ");
        Assert.Equal(@"C:\chosen.env", state.EnvFile);
        Assert.Equal(1, preferences.Saves);
        state.ChooseEnvFile(null);
        Assert.Null(state.ChosenEnvFile);
        Assert.Null(state.EnvFile);
    }
}

public sealed class ResourcesTests
{
    [Fact]
    public void Every_text_key_is_in_the_resource_file()
    {
        var missing = TextKeys.All.Where(key => !ReswText.All.ContainsKey(key)).ToList();
        Assert.Empty(missing);
    }

    [Fact]
    public void Every_code_string_is_a_text_key()
    {
        // Entries without a dot are read by code: each must be a TextKeys name (no dead strings).
        var orphans = ReswText.All.Keys.Where(name => !name.Contains('.', StringComparison.Ordinal) && !TextKeys.All.Contains(name)).ToList();
        Assert.Empty(orphans);
    }

    [Fact]
    public void Every_string_formats_with_its_placeholders()
    {
        var args = Enumerable.Range(0, 5).Select(i => (object)("v" + i)).ToArray();
        foreach (var (name, value) in ReswText.All)
        {
            var formatted = string.Format(CultureInfo.InvariantCulture, value, args);
            Assert.False(string.IsNullOrWhiteSpace(formatted), name);
        }
    }

    [Fact]
    public void Every_staff_role_has_its_english_label()
    {
        // A role the manager can create is named on the Staff page (StaffRole<Name>, in the manager's own resw).
        var text = new ReswText();
        foreach (var role in Enum.GetValues<Hz46.Mgr.Core.Models.StaffRole>())
        {
            var key = "StaffRole" + role;
            Assert.Contains(key, TextKeys.All);
            Assert.Equal(role.ToString(), text.Get(key));
        }
    }

    [Fact]
    public void The_resource_file_has_no_duplicate_names()
    {
        var names = XDocument.Load(ReswText.ReswPath).Root!.Elements("data").Select(d => (string)d.Attribute("name")!).ToList();
        Assert.Equal(names.Count, names.Distinct(StringComparer.Ordinal).Count());
    }

    [Fact]
    public void A_broken_template_does_not_throw()
    {
        var text = new BrokenText();
        Assert.Contains("x", text.Format("any", "x"), StringComparison.Ordinal);
    }

    [Fact]
    public void Durations_and_sizes_read_naturally()
    {
        var text = new ReswText();
        Assert.Equal("42 s", DisplayText.Duration(text, 42));
        Assert.Equal("12 min", DisplayText.Duration(text, 12 * 60 + 5));
        Assert.Equal("5 h 12 min", DisplayText.Duration(text, 5 * 3600 + 12 * 60));
        Assert.Equal("1 d 2 h", DisplayText.Duration(text, 93784));
        Assert.Equal("512 B", DisplayText.Bytes(512));
        Assert.Equal("1.5 GB", DisplayText.Bytes(1536L * 1024 * 1024));
        Assert.Equal(string.Empty, DisplayText.LocalTime(null));
        Assert.Equal("not a time", DisplayText.LocalTime("not a time"));
    }

    private sealed class BrokenText : IMgrText
    {
        public string Get(string key) => "{0} {1";
    }
}
