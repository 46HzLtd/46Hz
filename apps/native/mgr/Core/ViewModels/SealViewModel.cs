using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>One key file of the origin seal: the server's signing key or one of the representative's public keys.</summary>
public sealed class SealKeyItem
{
    public SealKeyItem(string role, string path, string fingerprint, string expiry, string state, bool hasProblem)
    {
        Role = role ?? string.Empty;
        Path = path ?? string.Empty;
        FingerprintText = fingerprint ?? string.Empty;
        ExpiryText = expiry ?? string.Empty;
        StateText = state ?? string.Empty;
        HasProblem = hasProblem;
    }

    public string Role { get; }

    public string Path { get; }

    public string FingerprintText { get; }

    public string ExpiryText { get; }

    public string StateText { get; }

    public bool HasProblem { get; }

    public NoticeSeverity StateSeverity => HasProblem ? NoticeSeverity.Warning : NoticeSeverity.Informational;

    public string AccessibleText => string.Join(", ", new[] { Role, Path, FingerprintText, ExpiryText, StateText }.Where(s => s.Length > 0));
}

/// <summary>One row of the origin record counts (one seal state).</summary>
public sealed class SealCountRow
{
    public SealCountRow(string state, string label, long last24Hours, long last30Days, long allTime, string accessibleText)
    {
        State = state ?? string.Empty;
        StateLabel = label ?? string.Empty;
        Last24Hours = last24Hours;
        Last30Days = last30Days;
        AllTime = allTime;
        AccessibleText = accessibleText ?? string.Empty;
    }

    public string State { get; }

    public string StateLabel { get; }

    public long Last24Hours { get; }

    public long Last30Days { get; }

    public long AllTime { get; }

    public string Last24Text => DisplayText.Number(Last24Hours);

    public string Last30Text => DisplayText.Number(Last30Days);

    public string AllTimeText => DisplayText.Number(AllTime);

    /// <summary>A failed seal or a missing address in the last 30 days.</summary>
    public bool IsProblem => State is OriginStatsReport.Failed or OriginStatsReport.NoAddress && Last30Days > 0;

    public string AccessibleText { get; }
}

/// <summary>
/// Seal and records: the origin seal keys as <c>seal status</c> reports them (fingerprints, expiry, file permissions) and
/// the origin records as <c>origin stats</c> counts them (per seal state for 24 hours, 30 days and in all, the newest
/// failure, the retention). There is deliberately no way to open a seal here: the opening key exists only on the
/// representative's offline PC, and neither the server nor this manager has code to open one.
/// </summary>
public sealed partial class SealViewModel : PageViewModelBase
{
    /// <summary>The order of the rows; a state a newer server adds comes after them.</summary>
    private static readonly string[] StateOrder =
        [OriginStatsReport.Sealed, OriginStatsReport.NoKey, OriginStatsReport.NoAddress, OriginStatsReport.Failed];

    private readonly HzServerCli _server;
    private readonly InstallationState _state;
    private readonly TimeProvider _time;
    private bool _loaded;

    public SealViewModel(HzServerCli server, InstallationState state, IMgrText text, TimeProvider? time = null)
        : base(text)
    {
        _server = server ?? throw new ArgumentNullException(nameof(server));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _time = time ?? TimeProvider.System;
    }

    public ObservableCollection<SealKeyItem> Keys { get; } = [];

    public ObservableCollection<SealCountRow> Counts { get; } = [];

    [ObservableProperty]
    public partial string SealStateText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool SealOk { get; private set; }

    [ObservableProperty]
    public partial string RetentionText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string NewestFailedText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string CountedAtText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial bool HasCounts { get; private set; }

    public async Task OnAppearingAsync()
    {
        if (!_loaded)
        {
            await LoadAsync();
        }
    }

    [RelayCommand]
    private Task RefreshAsync() => LoadAsync();

    /// <summary><c>seal status</c> (the key files only) and <c>origin stats</c> (the database, read only).</summary>
    public async Task LoadAsync()
    {
        BeginBusy(Text.Get(TextKeys.BusyLoadingSeal));
        try
        {
            await EnsureServerStatusAsync(_server, _state, _time);
            var status = new List<Notice>();
            Keys.Clear();
            Counts.Clear();
            HasCounts = false;
            if (!_server.IsAvailable)
            {
                status.Add(new Notice(NoticeIds.ServerMissing, NoticeSeverity.Error, Text.Get(TextKeys.ServerMissingTitle),
                    Text.Format(TextKeys.ServerMissingMessage, ToolLocator.ExecutableName(ToolLocator.ServerProgram))));
                SetStatusNotices(status);
                return;
            }
            if (_state.EnvFile is not { } envFile)
            {
                SealStateText = string.Empty;
                status.Add(new Notice(NoticeIds.NoEnvFile, NoticeSeverity.Informational, Text.Get(TextKeys.NoEnvFileTitle),
                    Text.Get(TextKeys.NoEnvFileMessage)));
                SetStatusNotices(status);
                return;
            }

            var seal = await _server.SealStatusAsync(envFile);
            if (seal.Value is { } report)
            {
                ApplySeal(report, status);
            }
            else
            {
                SealOk = false;
                SealStateText = string.Empty;
                status.Add(new Notice(NoticeIds.CommandFailed, NoticeSeverity.Error, Text.Get(TextKeys.SealStatusFailedTitle), FailureText(seal)));
            }

            var origin = await _server.OriginStatsAsync(envFile);
            if (origin.Value is { } stats)
            {
                ApplyCounts(stats, status);
            }
            else
            {
                RetentionText = string.Empty;
                NewestFailedText = string.Empty;
                CountedAtText = string.Empty;
                status.Add(new Notice(NoticeIds.OriginUnavailable, NoticeSeverity.Informational, Text.Get(TextKeys.OriginUnavailableTitle),
                    FailureText(origin)));
            }
            SetStatusNotices(status);
            _loaded = true;
        }
        finally
        {
            EndBusy();
        }
    }

    private void ApplySeal(SealStatus report, List<Notice> status)
    {
        SealOk = report.Configured && report.Ok;
        SealStateText = !report.Configured
            ? Text.Get(TextKeys.SealStateNotConfiguredText)
            : report.Ok
                ? Text.Get(TextKeys.SealStateOkText)
                : Text.Format(TextKeys.SealStateBroken, report.Error ?? "-");

        if (report.SigningKey is { } signing)
        {
            var (state, problem) = !signing.Exists
                ? (Text.Get(TextKeys.SealKeyFileMissing), true)
                : signing.ReadableByOthers
                    ? (Text.Get(TextKeys.SealKeyReadable), true)
                    : (Text.Get(TextKeys.SealKeyPresent), false);
            Keys.Add(new SealKeyItem(Text.Get(TextKeys.SealSigningRole), signing.Path, Fingerprint(signing.Fingerprint), string.Empty, state, problem));
        }
        for (var i = 0; i < report.PublicKeys.Count; i++)
        {
            var key = report.PublicKeys[i];
            var expiry = !key.Exists || key.Fingerprint is null
                ? string.Empty
                : key.ExpiresAt is null
                    ? Text.Get(TextKeys.KeyNoExpiry)
                    : Text.Format(key.ExpiresSoon ? TextKeys.KeyExpiresSoon : TextKeys.KeyExpires, DisplayText.LocalTime(key.ExpiresAt));
            var (state, problem) = !key.Exists
                ? (Text.Get(TextKeys.SealKeyFileMissing), true)
                : key.ExpiresSoon
                    ? (Text.Get(TextKeys.SealKeyExpiresSoonState), true)
                    : (Text.Get(TextKeys.SealKeyPresent), false);
            Keys.Add(new SealKeyItem(Text.Format(TextKeys.SealPublicRole, i + 1), key.Path, Fingerprint(key.Fingerprint), expiry, state, problem));
        }

        if (!report.Configured)
        {
            status.Add(new Notice(NoticeIds.SealNotConfigured, NoticeSeverity.Warning, Text.Get(TextKeys.SealNotConfiguredTitle),
                Text.Get(TextKeys.SealNotConfiguredMessage)));
        }
        else if (report.Error is { } error)
        {
            status.Add(new Notice(NoticeIds.SealKeys, NoticeSeverity.Error, Text.Get(TextKeys.SealKeysTitle), error));
        }
        foreach (var warning in report.Warnings)
        {
            status.Add(new Notice(NoticeIds.SealWarning, NoticeSeverity.Warning, Text.Get(TextKeys.SealWarningTitle), warning));
        }
    }

    private void ApplyCounts(OriginStatsReport stats, List<Notice> status)
    {
        RetentionText = Text.Format(TextKeys.RetentionValue, stats.RetentionMonths);
        NewestFailedText = stats.NewestFailedAt is { Length: > 0 } newest
            ? Text.Format(TextKeys.NewestFailed, DisplayText.LocalTime(newest))
            : Text.Get(TextKeys.NoFailures);
        CountedAtText = stats.GeneratedAt is { Length: > 0 } at ? Text.Format(TextKeys.CountedAt, DisplayText.LocalTime(at)) : string.Empty;
        var states = StateOrder.Concat(stats.Counts.Select(c => c.SealState).Where(s => !StateOrder.Contains(s))).Distinct(StringComparer.Ordinal);
        foreach (var state in states)
        {
            var count = stats.CountOf(state);
            var label = DisplayText.SealState(Text, state);
            Counts.Add(new SealCountRow(state, label, count.Last24Hours, count.Last30Days, count.AllTime,
                Text.Format(TextKeys.SealCountAccessible, label, DisplayText.Number(count.Last24Hours), DisplayText.Number(count.Last30Days),
                    DisplayText.Number(count.AllTime))));
        }
        HasCounts = Counts.Count > 0;
        if (stats.SealError is { } sealError && SealOk)
        {
            // The keys load from the files, but the server's own load disagrees (a key that expired since, ...).
            status.Add(new Notice(NoticeIds.SealKeys, NoticeSeverity.Error, Text.Get(TextKeys.SealKeysTitle), sealError));
        }
        var failed = stats.CountOf(OriginStatsReport.Failed);
        if (failed.Last30Days > 0)
        {
            status.Add(new Notice(NoticeIds.SealFailures, NoticeSeverity.Error,
                Text.Format(TextKeys.SealFailuresTitle, DisplayText.Number(failed.Last30Days)),
                Text.Format(TextKeys.SealFailuresMessage, DisplayText.Number(failed.Last24Hours),
                    DisplayText.LocalTime(stats.NewestFailedAt) is { Length: > 0 } newestFailure ? newestFailure : "-")));
        }
        var noAddress = stats.CountOf(OriginStatsReport.NoAddress);
        if (noAddress.Last30Days > 0)
        {
            status.Add(new Notice(NoticeIds.NoAddress, NoticeSeverity.Warning,
                Text.Format(TextKeys.NoAddressTitle, DisplayText.Number(noAddress.Last30Days)),
                Text.Format(TextKeys.NoAddressMessage, DisplayText.Number(noAddress.Last24Hours))));
        }
    }

    private string Fingerprint(string? fingerprint) =>
        DisplayText.Fingerprint(fingerprint) is { Length: > 0 } f ? f : Text.Get(TextKeys.NotAvailable);
}
