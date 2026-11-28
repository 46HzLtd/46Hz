namespace Hz46.Mgr.Core.Cli;

/// <summary>
/// Finds <c>hz-server.exe</c> and <c>hz-indexer.exe</c>: the manager runs the programs of its own installation, never
/// one from PATH. It looks in the folder given with <c>--tools-dir</c>, else next to the manager, else one folder up (the
/// Windows zip may keep the manager in a <c>mgr\</c> folder beside the programs).
/// </summary>
public sealed class ToolLocator
{
    public const string ServerProgram = "hz-server";
    public const string IndexerProgram = "hz-indexer";

    private readonly string _appDirectory;
    private readonly string? _toolsDirectory;
    private readonly Func<string, bool> _fileExists;

    public ToolLocator(string appDirectory, string? toolsDirectory = null, Func<string, bool>? fileExists = null)
    {
        ArgumentException.ThrowIfNullOrEmpty(appDirectory);
        _appDirectory = Path.GetFullPath(appDirectory);
        _toolsDirectory = string.IsNullOrWhiteSpace(toolsDirectory) ? null : Path.GetFullPath(toolsDirectory);
        _fileExists = fileExists ?? File.Exists;
    }

    /// <summary>The executable file name of a program on this system (<c>hz-server.exe</c> on Windows).</summary>
    public static string ExecutableName(string program) =>
        OperatingSystem.IsWindows() ? program + ".exe" : program;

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

    /// <summary>The full path of <paramref name="program"/>, or <c>null</c> when it is in none of the folders.</summary>
    public string? Find(string program)
    {
        var name = ExecutableName(program);
        foreach (var folder in SearchFolders)
        {
            var candidate = Path.Combine(folder, name);
            if (_fileExists(candidate))
            {
                return candidate;
            }
        }
        return null;
    }

    /// <summary>Where the manager looked, for the "not found" message.</summary>
    public string DescribeSearch(string program) =>
        string.Join(", ", SearchFolders.Select(folder => Path.Combine(folder, ExecutableName(program))));
}
