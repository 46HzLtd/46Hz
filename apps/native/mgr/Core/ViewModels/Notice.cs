namespace Hz46.Mgr.Core.ViewModels;

/// <summary>How serious a notice is; the values match WinUI's <c>InfoBarSeverity</c>.</summary>
public enum NoticeSeverity
{
    Informational = 0,
    Success = 1,
    Warning = 2,
    Error = 3,
}

/// <summary>One notice of the Overview, shown as an <c>InfoBar</c>.</summary>
public sealed class Notice
{
    public Notice(string id, NoticeSeverity severity, string title, string message)
    {
        Id = id ?? throw new ArgumentNullException(nameof(id));
        Severity = severity;
        Title = title ?? string.Empty;
        Message = message ?? string.Empty;
    }

    /// <summary>What the notice is about (stable, for tests and for keeping one notice per topic).</summary>
    public string Id { get; }

    public NoticeSeverity Severity { get; }

    public string Title { get; }

    public string Message { get; }

    /// <summary>The title and the message, for a screen reader.</summary>
    public string AccessibleText => string.IsNullOrEmpty(Message) ? Title : Title + ". " + Message;

    public override string ToString() => $"{Severity} {Id}: {Title} {Message}";
}

/// <summary>The stable ids of the Overview's notices.</summary>
public static class NoticeIds
{
    public const string Action = "action";
    public const string ServerMissing = "server-missing";
    public const string ServerStatusFailed = "server-status-failed";
    public const string ServiceUnsupported = "service-unsupported";
    public const string ServiceQueryFailed = "service-query-failed";
    public const string ServiceNotInstalled = "service-not-installed";
    public const string ServerWarning = "server-warning";
    public const string HealthDegraded = "health-degraded";
    public const string HealthNoAnswer = "health-no-answer";
    public const string EnvFileUnknown = "env-file-unknown";
    public const string ConfigError = "config-error";
    public const string ConfigWarning = "config-warning";
    public const string ConfigCheckFailed = "config-check-failed";
    public const string SealKeys = "seal-keys";
    public const string SealNotConfigured = "seal-not-configured";
    public const string SealFailures = "seal-failures";
    public const string NoAddress = "no-address";
    public const string SealKeyExpiring = "seal-key-expiring";
    public const string PendingMasking = "pending-masking";
    public const string OriginUnavailable = "origin-unavailable";
    public const string NoAdmin = "no-admin";
    public const string StaffUnavailable = "staff-unavailable";
    public const string StaffSkipped = "staff-skipped";
    public const string Clock = "clock";
    public const string Disk = "disk";
    public const string IndexerConfig = "indexer-config";
    public const string IndexerWarning = "indexer-warning";
    public const string IndexerHealth = "indexer-health";
    public const string IndexerStatusFailed = "indexer-status-failed";

    // The other pages (Settings, First-run setup, Staff, Seal and records, Configuration history).

    /// <summary>The outcome of the operator's last action on a page.</summary>
    public const string Result = "result";

    /// <summary>What a change means beyond itself (hz-server's own words).</summary>
    public const string ChangeWarning = "change-warning";

    /// <summary>The configuration history did not record a change (the change itself stands).</summary>
    public const string HistoryWarning = "history-warning";

    /// <summary>A check found something to fix after or before a change.</summary>
    public const string Finding = "finding";

    public const string NoEnvFile = "no-env-file";
    public const string EnvFileMissing = "env-file-missing";
    public const string CommandFailed = "command-failed";
    public const string UnknownVariable = "unknown-variable";
    public const string RestartNeeded = "restart-needed";
    public const string VersionDiffers = "version-differs";
    public const string SealWarning = "seal-warning";
    public const string ServiceEnvFileDiffers = "service-env-file-differs";

    // The Indexer page.

    /// <summary>hz-indexer.exe is not next to the manager.</summary>
    public const string IndexerMissing = "indexer-missing";

    /// <summary>The running indexer signs with another key (or not at all) than its indexer.toml says.</summary>
    public const string IndexerKeyDiffers = "indexer-key-differs";

    /// <summary>A configuration file could not be read or is too large to edit here.</summary>
    public const string IndexerFile = "indexer-file";
}
