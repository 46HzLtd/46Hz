using Hz46.Mgr.Core.Models;

namespace Hz46.Mgr.Core.Services;

/// <summary>
/// What the manager last learned about the installation, shared by the pages: the status documents of both programs
/// and the environment file in use. Only the Overview's refresh writes it; the other pages read it (and refresh it
/// themselves when it is empty).
/// </summary>
public sealed class InstallationState
{
    private readonly IPreferencesStore _preferences;
    private string? _startupEnvFile;
    private string? _startupIndexerConfig;

    public InstallationState(IPreferencesStore preferences, MgrStartupOptions options)
    {
        _preferences = preferences ?? throw new ArgumentNullException(nameof(preferences));
        ArgumentNullException.ThrowIfNull(options);
        _startupEnvFile = options.EnvFile;
        _startupIndexerConfig = options.IndexerConfig;
    }

    public ManageStatus? Server { get; private set; }

    public IndexerStatus? Indexer { get; private set; }

    public DateTimeOffset? UpdatedAt { get; private set; }

    /// <summary>The names hz-server reads (<c>config describe</c>), once known.</summary>
    public IReadOnlyCollection<string>? KnownVariables { get; private set; }

    /// <summary>The last <c>config describe</c> of the hz-server program next to the manager (the settings page's list).</summary>
    public DescribeReport? Description { get; private set; }

    public string ServerServiceName => _preferences.Current.ServerServiceName;

    public string IndexerServiceName => _preferences.Current.IndexerServiceName;

    /// <summary>The environment file chosen in the manager (command line, then preferences); <c>null</c>: the service's.</summary>
    public string? ChosenEnvFile => _startupEnvFile ?? _preferences.Current.EnvFile;

    /// <summary>The environment file in use: the chosen one, else the one the installed service names.</summary>
    public string? EnvFile => ChosenEnvFile ?? Server?.EnvFile;

    /// <summary>The indexer config chosen in the manager (command line, then preferences); <c>null</c>: the service's.</summary>
    public string? ChosenIndexerConfig => _startupIndexerConfig ?? _preferences.Current.IndexerConfig;

    public event EventHandler? Changed;

    public void Update(ManageStatus? server, IndexerStatus? indexer, DateTimeOffset at)
    {
        Server = server;
        Indexer = indexer;
        UpdatedAt = at;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    public void SetKnownVariables(IEnumerable<string> names)
    {
        ArgumentNullException.ThrowIfNull(names);
        KnownVariables = [.. names];
    }

    /// <summary>Keeps <paramref name="report"/> (and its variable names as <see cref="KnownVariables"/>).</summary>
    public void SetDescription(DescribeReport report)
    {
        ArgumentNullException.ThrowIfNull(report);
        Description = report;
        SetKnownVariables(report.Variables.Select(v => v.Name));
    }

    /// <summary>The described variable <paramref name="name"/>, when the description is known.</summary>
    public EnvVarDescription? Describe(string name) =>
        Description?.Variables.FirstOrDefault(v => string.Equals(v.Name, name, StringComparison.Ordinal));

    /// <summary>Remembers <paramref name="path"/> as the environment file (<c>null</c> or blank: back to the service's).</summary>
    public void ChooseEnvFile(string? path)
    {
        // A choice made here replaces the command line's --env-file for the rest of the run.
        _startupEnvFile = null;
        _preferences.Current.EnvFile = string.IsNullOrWhiteSpace(path) ? null : path.Trim();
        _preferences.Save();
        Changed?.Invoke(this, EventArgs.Empty);
    }

    /// <summary>Remembers <paramref name="path"/> as the indexer's <c>indexer.toml</c> (<c>null</c> or blank: the service's).</summary>
    public void ChooseIndexerConfig(string? path)
    {
        // A choice made here replaces the command line's --indexer-config for the rest of the run.
        _startupIndexerConfig = null;
        _preferences.Current.IndexerConfig = string.IsNullOrWhiteSpace(path) ? null : path.Trim();
        _preferences.Save();
        Changed?.Invoke(this, EventArgs.Empty);
    }
}
