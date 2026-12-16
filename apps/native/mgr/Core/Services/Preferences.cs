using Hz46.Mgr.Core.Cli;

namespace Hz46.Mgr.Core.Services;

/// <summary>
/// What the manager remembers between runs (never a secret or a value from the environment file): which files and
/// services it manages, and the Logs page's choices.
/// </summary>
public sealed class MgrPreferences
{
    /// <summary>The environment file chosen here; <c>null</c> uses the installed service's.</summary>
    public string? EnvFile { get; set; }

    /// <summary>The indexer config chosen here; <c>null</c> uses the installed service's.</summary>
    public string? IndexerConfig { get; set; }

    public string ServerServiceName { get; set; } = HzServerCli.DefaultServiceName;

    public string IndexerServiceName { get; set; } = HzIndexerCli.DefaultServiceName;

    /// <summary>The Logs page's program (<c>server</c>, <c>indexer</c>, <c>trial</c>).</summary>
    public string? LogSource { get; set; }

    /// <summary>The Logs page's level filter (<c>all</c>, <c>info</c>, <c>warn</c>, <c>error</c>).</summary>
    public string? LogFilter { get; set; }
}

/// <summary>Loads and saves <see cref="MgrPreferences"/>.</summary>
public interface IPreferencesStore
{
    MgrPreferences Current { get; }

    void Save();
}

/// <summary>
/// <see cref="MgrPreferences"/> as a JSON file in the operator's local application data. A missing or broken file gives
/// the defaults; a save replaces the file in one step.
/// </summary>
public sealed class JsonPreferencesStore : IPreferencesStore
{
    private readonly string _path;

    public JsonPreferencesStore(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        _path = path;
        Current = Load(path);
    }

    /// <summary><c>%LOCALAPPDATA%\46Hz\Hz46.Mgr\preferences.json</c>.</summary>
    public static string DefaultPath() =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "46Hz", "Hz46.Mgr", "preferences.json");

    public MgrPreferences Current { get; }

    public void Save()
    {
        try
        {
            var folder = Path.GetDirectoryName(_path);
            if (!string.IsNullOrEmpty(folder))
            {
                Directory.CreateDirectory(folder);
            }
            var temp = _path + ".tmp";
            File.WriteAllText(temp, MgrJson.Serialize(Current));
            File.Move(temp, _path, overwrite: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // Preferences are a convenience: a failed save keeps them for this run only.
        }
    }

    private static MgrPreferences Load(string path)
    {
        try
        {
            if (File.Exists(path) && MgrJson.DeserializePreferences(File.ReadAllText(path)) is { } loaded)
            {
                if (string.IsNullOrWhiteSpace(loaded.ServerServiceName))
                {
                    loaded.ServerServiceName = HzServerCli.DefaultServiceName;
                }
                if (string.IsNullOrWhiteSpace(loaded.IndexerServiceName))
                {
                    loaded.IndexerServiceName = HzIndexerCli.DefaultServiceName;
                }
                return loaded;
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
        }
        return new MgrPreferences();
    }
}

/// <summary>
/// The manager's command line: <c>--tools-dir &lt;folder&gt;</c> (where hz-server.exe and hz-indexer.exe are; the
/// default is next to the manager), <c>--env-file &lt;path&gt;</c> (the environment file for this run),
/// <c>--indexer-config &lt;path&gt;</c> (the indexer's <c>indexer.toml</c> for this run) and
/// <c>--preferences &lt;file&gt;</c> (where the preferences are kept instead of the operator's local application data:
/// <c>scripts/verify_mgr.ts</c> uses a throwaway file, so a check never reads or changes the operator's own).
/// </summary>
public sealed class MgrStartupOptions
{
    public string? ToolsDirectory { get; init; }

    public string? EnvFile { get; init; }

    public string? IndexerConfig { get; init; }

    public string? Language { get; init; }

    public string? PreferencesFile { get; init; }

    /// <summary>Parses the arguments after the program name; unknown arguments are ignored (the app must start).</summary>
    public static MgrStartupOptions Parse(IReadOnlyList<string> args)
    {
        ArgumentNullException.ThrowIfNull(args);
        string? tools = null;
        string? envFile = null;
        string? indexerConfig = null;
        string? preferences = null;
        string? language = null;
        for (var i = 0; i < args.Count; i++)
        {
            var arg = args[i];
            if (TryValue(arg, "--tools-dir", args, ref i, out var value))
            {
                tools = value;
            }
            else if (TryValue(arg, "--env-file", args, ref i, out value))
            {
                envFile = value;
            }
            else if (TryValue(arg, "--indexer-config", args, ref i, out value))
            {
                indexerConfig = value;
            }
            else if (TryValue(arg, "--preferences", args, ref i, out value))
            {
                preferences = value;
            }
            else if (TryValue(arg, "--lang", args, ref i, out value) && value is "ko-KR" or "en-US")
            {
                language = value;
            }
        }
        return new MgrStartupOptions
        {
            ToolsDirectory = tools,
            EnvFile = envFile,
            IndexerConfig = indexerConfig,
            PreferencesFile = preferences,
            Language = language,
        };
    }

    private static bool TryValue(string arg, string flag, IReadOnlyList<string> args, ref int index, out string? value)
    {
        value = null;
        if (arg == flag)
        {
            if (index + 1 < args.Count)
            {
                value = NonEmpty(args[++index]);
            }
            return true;
        }
        if (arg.StartsWith(flag + "=", StringComparison.Ordinal))
        {
            value = NonEmpty(arg[(flag.Length + 1)..]);
            return true;
        }
        return false;
    }

    private static string? NonEmpty(string value) => string.IsNullOrWhiteSpace(value) ? null : value.Trim();
}
