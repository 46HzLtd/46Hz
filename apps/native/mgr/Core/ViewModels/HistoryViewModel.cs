using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>Whose configuration history the page shows.</summary>
public enum HistoryProgram
{
    Server,
    Indexer,
}

/// <summary>A program of the history page's combo box.</summary>
public sealed class HistoryProgramChoice
{
    public HistoryProgramChoice(HistoryProgram program, string label)
    {
        Program = program;
        Label = label ?? string.Empty;
    }

    public HistoryProgram Program { get; }

    public string Label { get; }

    public override string ToString() => Label;
}

/// <summary>One record of the configuration history (names of the changed settings, never values).</summary>
public sealed class HistoryEntryItem
{
    public HistoryEntryItem(HistoryEntry entry, IMgrText text)
    {
        Entry = entry ?? throw new ArgumentNullException(nameof(entry));
        ArgumentNullException.ThrowIfNull(text);
        WhenText = text.Format(TextKeys.HistoryEntryWhen, DisplayText.LocalTime(entry.RecordedAt), entry.User);
        FilesText = entry.ChangedFiles.Count == 0 ? string.Empty : text.Format(TextKeys.HistoryEntryFiles, string.Join(", ", entry.ChangedFiles));
        VariablesText = entry.ChangedVariables.Count == 0
            ? string.Empty
            : text.Format(TextKeys.HistoryEntryVariables, string.Join(", ", entry.ChangedVariables));
        AccessibleText = text.Format(TextKeys.HistoryEntryAccessible, entry.ShortId, DisplayText.LocalTime(entry.RecordedAt), entry.User, entry.Summary);
    }

    public HistoryEntry Entry { get; }

    public string Id => Entry.Id;

    public string ShortId => Entry.ShortId;

    public string Summary => Entry.Summary;

    /// <summary>"2026-11-16 12:03 by SERVER\Administrator".</summary>
    public string WhenText { get; }

    public string FilesText { get; }

    public string VariablesText { get; }

    public string AccessibleText { get; }

    /// <summary>A list item's name for a screen reader (WinUI names a list item by its data's text).</summary>
    public override string ToString() => AccessibleText;
}

/// <summary>The kind of one line of the shown difference.</summary>
public enum DiffLineKind
{
    File,
    Hunk,
    Context,
    Added,
    Removed,
}

/// <summary>One line of the shown difference (a file heading, a hunk heading or a line of the file).</summary>
public sealed class DiffLineItem
{
    public DiffLineItem(DiffLineKind kind, string text, string accessibleText)
    {
        Kind = kind;
        Text = text ?? string.Empty;
        AccessibleText = accessibleText ?? string.Empty;
    }

    public DiffLineKind Kind { get; }

    /// <summary>As shown: <c>+</c>, <c>-</c> or a space before a line of the file, like a unified diff.</summary>
    public string Text { get; }

    public string AccessibleText { get; }

    /// <summary>A list item's name for a screen reader.</summary>
    public override string ToString() => AccessibleText;
}

/// <summary>
/// Configuration history: the local Git repository hz-server (or hz-indexer) records every configuration change in.
/// The list (<c>config history</c>), what a record changed against the one before it (<c>config diff</c>), a snapshot now
/// (<c>config snapshot</c>) and, after a confirmation, bringing a record's values back (<c>config restore</c>). Secrets
/// are recorded only as <c>set</c> and a fingerprint, so a restore never brings a secret back: they keep their current
/// values.
/// </summary>
public sealed partial class HistoryViewModel : PageViewModelBase
{
    public const int EntryLimit = 200;

    private readonly HzServerCli _server;
    private readonly HzIndexerCli _indexer;
    private readonly InstallationState _state;
    private readonly IMgrDialogs _dialogs;
    private readonly TimeProvider _time;
    private readonly bool _ready;
    private bool _loaded;
    private int _diffVersion;

    public HistoryViewModel(HzServerCli server, HzIndexerCli indexer, InstallationState state, IMgrText text, IMgrDialogs dialogs,
        TimeProvider? time = null)
        : base(text)
    {
        _server = server ?? throw new ArgumentNullException(nameof(server));
        _indexer = indexer ?? throw new ArgumentNullException(nameof(indexer));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _time = time ?? TimeProvider.System;
        var programs = new List<HistoryProgramChoice> { new(HistoryProgram.Server, Text.Get(TextKeys.LogSourceServer)) };
        if (_indexer.IsAvailable)
        {
            programs.Add(new(HistoryProgram.Indexer, Text.Get(TextKeys.LogSourceIndexer)));
        }
        Programs = programs;
        SelectedProgram = Programs[0];
        _ready = true;
    }

    public IReadOnlyList<HistoryProgramChoice> Programs { get; }

    /// <summary>More than one program to choose from (hz-indexer.exe is next to the manager).</summary>
    public bool HasProgramChoice => Programs.Count > 1;

    [ObservableProperty]
    public partial HistoryProgramChoice? SelectedProgram { get; set; }

    public HistoryProgram CurrentProgram => (SelectedProgram ?? Programs[0]).Program;

    /// <summary>Newest first.</summary>
    public ObservableCollection<HistoryEntryItem> Entries { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanRestore), nameof(HasSelection))]
    public partial HistoryEntryItem? SelectedEntry { get; set; }

    public bool HasSelection => SelectedEntry is not null;

    /// <summary>The selected record's difference, replaced as a whole.</summary>
    [ObservableProperty]
    public partial IReadOnlyList<DiffLineItem> DiffLines { get; private set; } = [];

    [ObservableProperty]
    public partial string DiffHeaderText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string HistoryDirText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string EmptyText { get; private set; } = string.Empty;

    /// <summary>The loading of the selected record's difference (the tests wait on it).</summary>
    public Task DiffTask { get; private set; } = Task.CompletedTask;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanRestore), nameof(CanSnapshot))]
    public partial bool IsAvailable { get; private set; }

    public bool CanRestore => IsIdle && IsAvailable && SelectedEntry is not null;

    public bool CanSnapshot => IsIdle && IsAvailable;

    protected override void OnBusyChanged()
    {
        OnPropertyChanged(nameof(CanRestore));
        OnPropertyChanged(nameof(CanSnapshot));
    }

    partial void OnSelectedProgramChanged(HistoryProgramChoice? value)
    {
        if (_ready && value is not null && _loaded)
        {
            ClearResults();
            _ = LoadAsync();
        }
    }

    partial void OnSelectedEntryChanged(HistoryEntryItem? value)
    {
        if (_ready)
        {
            DiffTask = LoadDiffAsync(value);
        }
    }

    public async Task OnAppearingAsync()
    {
        if (!_loaded)
        {
            await LoadAsync();
        }
    }

    [RelayCommand]
    private Task RefreshAsync()
    {
        ClearResults();
        return LoadAsync();
    }

    /// <summary><c>config history</c> of the selected program.</summary>
    public async Task LoadAsync()
    {
        BeginBusy(Text.Get(TextKeys.BusyLoadingHistory));
        try
        {
            _loaded = true;
            var status = new List<Notice>();
            var selectedId = SelectedEntry?.Id;
            Entries.Clear();
            SelectedEntry = null;
            var target = await TargetAsync(status);
            if (target is null)
            {
                IsAvailable = false;
                HistoryDirText = string.Empty;
                EmptyText = string.Empty;
                SetStatusNotices(status);
                return;
            }
            var result = CurrentProgram == HistoryProgram.Indexer
                ? await _indexer.HistoryAsync(target, EntryLimit)
                : await _server.HistoryAsync(target, EntryLimit);
            if (result.Value is not { } report)
            {
                IsAvailable = false;
                status.Add(new Notice(NoticeIds.CommandFailed, NoticeSeverity.Error, Text.Get(TextKeys.HistoryFailedTitle), FailureText(result)));
                SetStatusNotices(status);
                return;
            }
            IsAvailable = true;
            HistoryDirText = Text.Format(TextKeys.HistoryDir, report.HistoryDir);
            foreach (var entry in report.Entries)
            {
                Entries.Add(new HistoryEntryItem(entry, Text));
            }
            EmptyText = Entries.Count == 0 ? Text.Get(TextKeys.HistoryEmpty) : string.Empty;
            SetStatusNotices(status);
            SelectedEntry = Entries.FirstOrDefault(e => e.Id == selectedId) ?? Entries.FirstOrDefault();
        }
        finally
        {
            EndBusy();
        }
    }

    /// <summary>
    /// What the commands are run with: hz-server's environment file (the history is next to it), or hz-indexer's config
    /// file (the one chosen here, else the installed service's). <c>null</c> (with a notice) when it is not known.
    /// </summary>
    private async Task<string?> TargetAsync(List<Notice> status)
    {
        if (CurrentProgram == HistoryProgram.Indexer)
        {
            if (_state.ChosenIndexerConfig is { } chosen)
            {
                return chosen;
            }
            if (_state.Indexer is null)
            {
                var result = await _indexer.ManageStatusAsync(null, _state.IndexerServiceName);
                if (result.Value is { } indexer)
                {
                    _state.Update(_state.Server, indexer, _time.GetUtcNow());
                }
                else
                {
                    status.Add(new Notice(NoticeIds.IndexerStatusFailed, NoticeSeverity.Warning, Text.Get(TextKeys.IndexerStatusFailedTitle),
                        FailureText(result)));
                    return null;
                }
            }
            return _state.Indexer is { Config: { Length: > 0 } config } ? config : null;
        }
        if (!_server.IsAvailable)
        {
            status.Add(new Notice(NoticeIds.ServerMissing, NoticeSeverity.Error, Text.Get(TextKeys.ServerMissingTitle),
                Text.Format(TextKeys.ServerMissingMessage, ToolLocator.ExecutableName(ToolLocator.ServerProgram))));
            return null;
        }
        await EnsureServerStatusAsync(_server, _state, _time);
        if (_state.EnvFile is not { } envFile)
        {
            status.Add(new Notice(NoticeIds.NoEnvFile, NoticeSeverity.Informational, Text.Get(TextKeys.NoEnvFileTitle),
                Text.Get(TextKeys.NoEnvFileMessage)));
            return null;
        }
        return envFile;
    }

    private string? CurrentTarget => CurrentProgram == HistoryProgram.Indexer
        ? _state.ChosenIndexerConfig ?? (_state.Indexer is { Config: { Length: > 0 } config } ? config : null)
        : _state.EnvFile;

    // ───────────────────────────── difference ─────────────────────────────

    /// <summary><c>config diff</c> of <paramref name="item"/> (a newer selection wins over an older, slower one).</summary>
    public async Task LoadDiffAsync(HistoryEntryItem? item)
    {
        var version = ++_diffVersion;
        if (item is null)
        {
            DiffLines = [];
            DiffHeaderText = string.Empty;
            return;
        }
        var target = CurrentTarget;
        BeginBusy(Text.Format(TextKeys.BusyLoadingDiff, item.ShortId));
        try
        {
            var result = CurrentProgram == HistoryProgram.Indexer
                ? await _indexer.DiffAsync(target, item.Id)
                : await _server.DiffAsync(item.Id, target);
            if (version != _diffVersion)
            {
                return;
            }
            if (result.Value is not { } report)
            {
                DiffLines = [];
                DiffHeaderText = string.Empty;
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.DiffFailedTitle, item.ShortId), FailureText(result)));
                return;
            }
            var entry = report.Entry;
            DiffHeaderText = Text.Format(TextKeys.DiffHeader, entry.ShortId, DisplayText.LocalTime(entry.RecordedAt), entry.User, entry.Source);
            DiffLines = Lines(report);
        }
        finally
        {
            EndBusy();
        }
    }

    /// <summary>The difference as lines: each file's heading, each hunk's heading, the lines with +, - or a space.</summary>
    public IReadOnlyList<DiffLineItem> Lines(DiffReport report)
    {
        ArgumentNullException.ThrowIfNull(report);
        var lines = new List<DiffLineItem>();
        if (report.Files.Count == 0)
        {
            var none = Text.Get(TextKeys.DiffNoChanges);
            lines.Add(new DiffLineItem(DiffLineKind.Context, none, none));
            return lines;
        }
        foreach (var file in report.Files)
        {
            var heading = Text.Format(file.Change switch
            {
                "added" => TextKeys.DiffFileAdded,
                "removed" => TextKeys.DiffFileRemoved,
                _ => TextKeys.DiffFileModified,
            }, file.File);
            lines.Add(new DiffLineItem(DiffLineKind.File, heading, heading));
            foreach (var hunk in file.Hunks)
            {
                var hunkText = Text.Format(TextKeys.DiffHunkHeader, Number(hunk.OldStart), Number(hunk.OldLines), Number(hunk.NewStart),
                    Number(hunk.NewLines));
                lines.Add(new DiffLineItem(DiffLineKind.Hunk, hunkText, hunkText));
                foreach (var line in hunk.Lines)
                {
                    var (kind, prefix, accessibleKey) = line.Kind switch
                    {
                        "added" => (DiffLineKind.Added, "+ ", TextKeys.DiffAddedAccessible),
                        "removed" => (DiffLineKind.Removed, "- ", TextKeys.DiffRemovedAccessible),
                        _ => (DiffLineKind.Context, "  ", TextKeys.DiffContextAccessible),
                    };
                    lines.Add(new DiffLineItem(kind, prefix + line.Text, Text.Format(accessibleKey, line.Text)));
                }
            }
        }
        return lines;
    }

    private static string Number(int value) => value.ToString(CultureInfo.InvariantCulture);

    // ───────────────────────────── restore / snapshot ─────────────────────────────

    /// <summary>
    /// <c>config restore</c> of the selected record after a confirmation: the non-secret values come back (secrets keep
    /// their current values); the restore is recorded as a new record.
    /// </summary>
    [RelayCommand]
    private async Task RestoreAsync()
    {
        if (!CanRestore || SelectedEntry is not { } item || CurrentTarget is not { } target)
        {
            return;
        }
        var indexer = CurrentProgram == HistoryProgram.Indexer;
        var when = DisplayText.LocalTime(item.Entry.RecordedAt);
        if (!await _dialogs.ConfirmAsync(Text.Format(TextKeys.RestoreConfirmTitle, item.ShortId),
            Text.Format(indexer ? TextKeys.RestoreConfirmMessageIndexer : TextKeys.RestoreConfirmMessageServer, when),
            Text.Get(TextKeys.RestoreConfirmAccept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        BeginBusy(Text.Format(TextKeys.BusyRestoring, item.ShortId));
        try
        {
            if (indexer)
            {
                SetResultNotices(IndexerRestoreNotices(item, await _indexer.RestoreAsync(target, item.Id)));
            }
            else
            {
                SetResultNotices(ServerRestoreNotices(item, await _server.RestoreAsync(item.Id, target)));
            }
        }
        finally
        {
            EndBusy();
        }
        await ReloadKeepingResultsAsync();
    }

    private List<Notice> ServerRestoreNotices(HistoryEntryItem item, CliResult<RestoreReport> result)
    {
        var notices = new List<Notice>();
        if (result.Value is not { } report || !result.IsSuccess)
        {
            notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.RestoreFailedTitle, item.ShortId), FailureText(result)));
            return notices;
        }
        var parts = new List<string>();
        if (report.RestoredVariables.Count > 0)
        {
            parts.Add(Text.Format(TextKeys.RestoredSetBack, string.Join(", ", report.RestoredVariables)));
        }
        if (report.RemovedVariables.Count > 0)
        {
            parts.Add(Text.Format(TextKeys.RestoredRemoved, string.Join(", ", report.RemovedVariables)));
        }
        if (report.SettingsFileRestored)
        {
            parts.Add(Text.Get(TextKeys.RestoredSettingsFile));
        }
        if (parts.Count == 0)
        {
            parts.Add(Text.Get(TextKeys.RestoredNothing));
        }
        if (report.History.ShortId is { } id)
        {
            parts.Add(Text.Format(TextKeys.SavedRecorded, id));
        }
        notices.Add(new Notice(NoticeIds.Result, report.Check.Valid ? NoticeSeverity.Success : NoticeSeverity.Warning,
            Text.Format(TextKeys.RestoredTitle, item.ShortId), string.Join(" ", parts)));
        if (report.SecretsNotRestored.Count > 0)
        {
            notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Informational, Text.Get(TextKeys.RestoredSecretsTitle),
                Text.Format(TextKeys.RestoredSecrets, string.Join(", ", report.SecretsNotRestored))));
        }
        if (report.RestartRequired && (report.Changed.Count > 0 || report.SettingsFileRestored))
        {
            notices.Add(new Notice(NoticeIds.RestartNeeded, NoticeSeverity.Warning, Text.Get(TextKeys.RestartNeededTitle),
                Text.Format(TextKeys.RestartBannerMessage, _state.ServerServiceName)));
        }
        notices.AddRange(report.Warnings.Select(w =>
            new Notice(NoticeIds.ChangeWarning, NoticeSeverity.Warning, Text.Get(TextKeys.ChangeWarningTitle), w)));
        if (report.History.Warning is { } historyWarning)
        {
            notices.Add(new Notice(NoticeIds.HistoryWarning, NoticeSeverity.Warning, Text.Get(TextKeys.HistoryWarningTitle), historyWarning));
        }
        notices.AddRange(FindingNotices(report.Check.Errors, NoticeIds.Finding, NoticeSeverity.Error, TextKeys.ConfigErrorTitle));
        return notices;
    }

    private List<Notice> IndexerRestoreNotices(HistoryEntryItem item, CliResult<IndexerWriteReport> result)
    {
        var notices = new List<Notice>();
        if (result.Value is not { } report)
        {
            notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.RestoreFailedTitle, item.ShortId), FailureText(result)));
            return notices;
        }
        if (!result.IsSuccess)
        {
            // The indexer writes nothing when the result would not pass its check.
            notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.RestoreRejectedTitle, item.ShortId),
                result.Message ?? Text.Get(TextKeys.CheckInvalidMessage)));
            notices.AddRange(report.Check.Errors.Select(e => new Notice(NoticeIds.Finding, NoticeSeverity.Error,
                Text.Format(TextKeys.IndexerFindingTitle, e.Key ?? e.Code), e.Message)));
            return notices;
        }
        var message = report.Written.Count == 0
            ? Text.Get(TextKeys.RestoredNothing)
            : Text.Format(TextKeys.RestoredWritten, string.Join(", ", report.Written.Select(path => Path.GetFileName(path))));
        if (report.History?.ShortId is { } id)
        {
            message += " " + Text.Format(TextKeys.SavedRecorded, id);
        }
        notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.RestoredTitle, item.ShortId), message));
        if (report.RestartRequired && report.Written.Count > 0)
        {
            notices.Add(new Notice(NoticeIds.RestartNeeded, NoticeSeverity.Warning, Text.Get(TextKeys.RestartNeededTitle),
                Text.Format(TextKeys.RestartBannerMessage, _state.IndexerServiceName)));
        }
        if (report.History?.Warning is { } historyWarning)
        {
            notices.Add(new Notice(NoticeIds.HistoryWarning, NoticeSeverity.Warning, Text.Get(TextKeys.HistoryWarningTitle), historyWarning));
        }
        notices.AddRange(report.Check.Warnings.Select(w => new Notice(NoticeIds.Finding, NoticeSeverity.Warning,
            Text.Format(TextKeys.IndexerFindingTitle, w.Key ?? w.Code), w.Message)));
        return notices;
    }

    /// <summary><c>config snapshot</c>: the files (and for hz-server the web console's live settings) as they are now.</summary>
    [RelayCommand]
    private async Task SnapshotAsync()
    {
        if (!CanSnapshot || CurrentTarget is not { } target)
        {
            return;
        }
        BeginBusy(Text.Get(TextKeys.BusySnapshot));
        try
        {
            if (CurrentProgram == HistoryProgram.Indexer)
            {
                var result = await _indexer.SnapshotAsync(target);
                SetResultNotices(SnapshotNotices(result.Value, result.Value is null ? FailureText(result) : null));
            }
            else
            {
                var result = await _server.SnapshotAsync(target);
                SetResultNotices(SnapshotNotices(result.Value, result.Value is null ? FailureText(result) : null));
            }
        }
        finally
        {
            EndBusy();
        }
        await ReloadKeepingResultsAsync();
    }

    private List<Notice> SnapshotNotices(HistoryOutcome? outcome, string? failure)
    {
        if (outcome is null)
        {
            return [new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SnapshotFailedTitle), failure ?? string.Empty)];
        }
        var notices = new List<Notice>
        {
            outcome.ShortId is { } id
                ? new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Get(TextKeys.SnapshotDoneTitle), Text.Format(TextKeys.SnapshotRecorded, id))
                : new Notice(NoticeIds.Result, NoticeSeverity.Informational, Text.Get(TextKeys.SnapshotDoneTitle), Text.Get(TextKeys.SnapshotNothing)),
        };
        if (outcome.Warning is { } warning)
        {
            notices.Add(new Notice(NoticeIds.HistoryWarning, NoticeSeverity.Warning, Text.Get(TextKeys.HistoryWarningTitle), warning));
        }
        return notices;
    }

    /// <summary>The list again after a change, keeping the change's result on top.</summary>
    private Task ReloadKeepingResultsAsync() => LoadAsync();
}
