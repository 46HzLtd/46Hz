using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>The operator's text for a command that gave no document (or no usable answer).</summary>
public static class CliFailure
{
    public static string Describe<T>(IMgrText text, CliResult<T> result)
        where T : class
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(result);
        return Describe(text, result.Outcome, result.Message, result.ExitCode);
    }

    public static string Describe(IMgrText text, CliTextResult result)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(result);
        return Describe(text, result.Outcome, result.Message, result.ExitCode);
    }

    private static string Describe(IMgrText text, CliOutcome outcome, string? message, int exitCode) => outcome switch
    {
        CliOutcome.ToolMissing => text.Format(TextKeys.FailureToolMissing, message ?? "-"),
        CliOutcome.TimedOut => text.Get(TextKeys.FailureTimedOut),
        CliOutcome.InvalidOutput => text.Format(TextKeys.FailureInvalidOutput, message ?? "-"),
        CliOutcome.StartFailed => text.Format(TextKeys.FailureStartFailed, message ?? "-"),
        _ => message ?? text.Format(TextKeys.FailureExitCode, exitCode),
    };
}

/// <summary>
/// What the manager's pages share: a busy state with its text (the page disables its actions while a command runs), and
/// notices shown as <c>InfoBar</c>s: the result of the operator's last action on top, then what the page found, most
/// serious first. Every rule stays in hz-server: the pages only run its commands and show their documents.
/// </summary>
public abstract partial class PageViewModelBase : ObservableObject
{
    private readonly List<Notice> _results = [];
    private readonly List<Notice> _status = [];
    private int _busy;

    protected PageViewModelBase(IMgrText text)
    {
        Text = text ?? throw new ArgumentNullException(nameof(text));
    }

    protected IMgrText Text { get; }

    /// <summary>The notices: action results first (in the order given), then the page's findings by severity.</summary>
    public ObservableCollection<Notice> Notices { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    /// <summary>What the page is doing right now, next to its progress ring.</summary>
    [ObservableProperty]
    public partial string BusyText { get; private set; } = string.Empty;

    partial void OnIsBusyChanged(bool value) => OnBusyChanged();

    /// <summary>Raises the page's own "can …" properties when <see cref="IsBusy"/> changes.</summary>
    protected virtual void OnBusyChanged()
    {
    }

    protected void BeginBusy(string text)
    {
        BusyText = text;
        if (++_busy == 1)
        {
            IsBusy = true;
        }
    }

    protected void EndBusy()
    {
        if (--_busy <= 0)
        {
            _busy = 0;
            IsBusy = false;
            BusyText = string.Empty;
        }
    }

    /// <summary>Replaces the page's findings (what it read), keeping the last action's result.</summary>
    protected void SetStatusNotices(IEnumerable<Notice> notices)
    {
        ArgumentNullException.ThrowIfNull(notices);
        _status.Clear();
        _status.AddRange(notices);
        RebuildNotices();
    }

    protected void AddStatusNotice(Notice notice)
    {
        ArgumentNullException.ThrowIfNull(notice);
        _status.Add(notice);
        RebuildNotices();
    }

    /// <summary>Replaces the result of the last action (several notices: what changed, what it means, what failed).</summary>
    protected void SetResultNotices(IEnumerable<Notice> notices)
    {
        ArgumentNullException.ThrowIfNull(notices);
        _results.Clear();
        _results.AddRange(notices);
        RebuildNotices();
    }

    protected void SetResult(Notice notice) => SetResultNotices([notice]);

    protected void ClearResults()
    {
        _results.Clear();
        RebuildNotices();
    }

    private void RebuildNotices()
    {
        var ordered = _results.Concat(_status
            .Select((notice, index) => (notice, index))
            .OrderByDescending(n => n.notice.Severity)
            .ThenBy(n => n.index)
            .Select(n => n.notice)).ToList();
        Notices.Clear();
        foreach (var notice in ordered)
        {
            Notices.Add(notice);
        }
    }

    protected string FailureText<T>(CliResult<T> result)
        where T : class => CliFailure.Describe(Text, result);

    protected string FailureText(CliTextResult result) => CliFailure.Describe(Text, result);

    /// <summary>One notice per finding of a configuration check, titled with the variable it names.</summary>
    protected IEnumerable<Notice> FindingNotices(IEnumerable<ConfigFinding> findings, string id, NoticeSeverity severity, string titleKey)
    {
        ArgumentNullException.ThrowIfNull(findings);
        foreach (var finding in findings)
        {
            var subject = finding.Variable ?? Text.Get(TextKeys.TheFile);
            yield return new Notice(id, severity, Text.Format(titleKey, subject), finding.Message);
        }
    }

    /// <summary>
    /// The status of the hz-server service when no page has read it yet (the Overview normally has): it is read once
    /// and shared through <paramref name="state"/>.
    /// </summary>
    protected static async Task EnsureServerStatusAsync(HzServerCli server, InstallationState state, TimeProvider time)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(time);
        if (state.Server is not null || !server.IsAvailable)
        {
            return;
        }
        var result = await server.ManageStatusAsync(state.ServerServiceName, state.ChosenEnvFile);
        if (result.Value is { } status)
        {
            state.Update(status, state.Indexer, time.GetUtcNow());
        }
    }

    /// <summary>Reads the service's status again (after a change) and shares it; <c>null</c> when it could not be read.</summary>
    protected static async Task<ManageStatus?> RefreshServerStatusAsync(HzServerCli server, InstallationState state, TimeProvider time)
    {
        ArgumentNullException.ThrowIfNull(server);
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(time);
        if (!server.IsAvailable)
        {
            return null;
        }
        var result = await server.ManageStatusAsync(state.ServerServiceName, state.ChosenEnvFile);
        if (result.Value is { } status)
        {
            state.Update(status, state.Indexer, time.GetUtcNow());
            return status;
        }
        return null;
    }
}
