using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>A role of the new-account form (a plain class: x:Bind casts to it two-way).</summary>
public sealed class StaffRoleChoice
{
    public StaffRoleChoice(StaffRole role, string label)
    {
        Role = role;
        Label = label ?? string.Empty;
    }

    public StaffRole Role { get; }

    public string Label { get; }

    public override string ToString() => Label;
}

/// <summary>One staff account on the Staff page, with its actions. It never holds sign-in words.</summary>
public sealed partial class StaffAccountItem : ObservableObject
{
    private readonly IMgrText _text;
    private readonly DateTimeOffset _now;

    /// <param name="now">When the list was read (whether unused sign-in words still work).</param>
    public StaffAccountItem(StaffAccount account, IMgrText text, DateTimeOffset now, Func<StaffAccountItem, Task> reset,
        Func<StaffAccountItem, Task> disable, Func<StaffAccountItem, Task> enable)
    {
        Account = account ?? throw new ArgumentNullException(nameof(account));
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _now = now;
        ArgumentNullException.ThrowIfNull(reset);
        ArgumentNullException.ThrowIfNull(disable);
        ArgumentNullException.ThrowIfNull(enable);
        ResetCommand = new AsyncRelayCommand(() => reset(this));
        DisableCommand = new AsyncRelayCommand(() => disable(this));
        EnableCommand = new AsyncRelayCommand(() => enable(this));
    }

    public StaffAccount Account { get; }

    public string LoginId => Account.LoginId;

    /// <summary>The display name, when it differs from the login id.</summary>
    public string DisplayName => string.Equals(Account.DisplayName, Account.LoginId, StringComparison.Ordinal) ? string.Empty : Account.DisplayName;

    public string RoleText => Account.Role switch
    {
        "ADMIN" => _text.Get(TextKeys.StaffRoleAdmin),
        "MODERATOR" => _text.Get(TextKeys.StaffRoleModerator),
        "COUNSELOR" => _text.Get(TextKeys.StaffRoleCounselor),
        _ => Account.Role,
    };

    public string StatusText => Account.Status switch
    {
        "ACTIVE" => _text.Get(TextKeys.StaffStatusActive),
        "DISABLED" => _text.Get(TextKeys.StaffStatusDisabled),
        _ => Account.Status,
    };

    /// <summary>"Admin · Active".</summary>
    public string RoleAndStatusText => RoleText + " · " + StatusText;

    /// <summary>
    /// How it signs in (active words, newly issued words waiting for first sign-in, expired words, or no words), the
    /// representative and a development account. When the server document omits <c>hasWords</c>, no sign-in state is
    /// added.
    /// </summary>
    public string DetailsText
    {
        get
        {
            var details = new List<string>();
            if (Account.HasWords is { } hasWords)
            {
                if (!hasWords)
                {
                    details.Add(_text.Get(TextKeys.StaffNeedsReset));
                }
                else if (Account.EnrollmentExpiresAt is { Length: > 0 } until)
                {
                    if (Account.EnrollmentExpiry is not { } expiry || expiry > _now)
                    {
                        details.Add(_text.Format(TextKeys.StaffEnrollmentPending, DisplayText.LocalTime(until)));
                    }
                    else
                    {
                        details.Add(_text.Format(TextKeys.StaffEnrollmentExpired, DisplayText.LocalTime(until)));
                    }
                }
                else
                {
                    details.Add(_text.Get(TextKeys.StaffWordsActive));
                }
            }
            if (Account.Representative)
            {
                details.Add(_text.Get(TextKeys.StaffRepresentative));
            }
            if (Account.DevSeeded)
            {
                details.Add(_text.Get(TextKeys.StaffDevSeeded));
            }
            return string.Join(" · ", details);
        }
    }

    public string LastLoginText => Account.LastLoginAt is { Length: > 0 } at
        ? _text.Format(TextKeys.StaffLastLogin, DisplayText.LocalTime(at))
        : _text.Get(TextKeys.StaffNeverSignedIn);

    public string CreatedText => _text.Format(TextKeys.StaffCreated, DisplayText.LocalTime(Account.CreatedAt));

    public bool IsActive => Account.IsActive;

    public bool CanDisable => Account.IsActive;

    public bool CanEnable => !Account.IsActive;

    /// <summary>The page is not busy (the buttons follow it).</summary>
    [ObservableProperty]
    public partial bool CanAct { get; set; } = true;

    public IAsyncRelayCommand ResetCommand { get; }

    public IAsyncRelayCommand DisableCommand { get; }

    public IAsyncRelayCommand EnableCommand { get; }

    public string ResetAccessibleName => _text.Format(TextKeys.StaffResetName, LoginId);

    public string DisableAccessibleName => _text.Format(TextKeys.StaffDisableName, LoginId);

    public string EnableAccessibleName => _text.Format(TextKeys.StaffEnableName, LoginId);

    /// <summary>The whole card for a screen reader.</summary>
    public string AccessibleText => string.Join(", ",
        new[] { LoginId, DisplayName, RoleText, StatusText, DetailsText, LastLoginText }.Where(s => s.Length > 0));
}

/// <summary>
/// The Staff page: the staff accounts (<c>staff list</c>) and each account's three-word sign-in state, a new account
/// (<c>staff add</c>), new sign-in words (<c>staff reset</c>: the old words stop working and every session ends) and
/// disable / enable. Staff sign in to the web console with three generated words alone (no login id); unused words
/// expire until their first sign-in, and after that stay active until rotated on <c>/admin/account</c> or reset. They
/// come back only in the answer of the command that issued them and are shown once in a dialog; the page keeps them
/// nowhere. The words are keyed with the server's <c>HZ_SESSION_SECRET</c>, so every command runs with the environment
/// file. When the running server is another version than the programs here, the page waits for a restart instead of
/// touching that server's database.
/// </summary>
public sealed partial class StaffViewModel : PageViewModelBase
{
    private readonly HzServerCli _server;
    private readonly InstallationState _state;
    private readonly IMgrDialogs _dialogs;
    private readonly TimeProvider _time;
    private bool _loaded;

    public StaffViewModel(HzServerCli server, InstallationState state, IMgrText text, IMgrDialogs dialogs, TimeProvider? time = null)
        : base(text)
    {
        _server = server ?? throw new ArgumentNullException(nameof(server));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _time = time ?? TimeProvider.System;
        Roles =
        [
            new(StaffRole.Moderator, Text.Get(TextKeys.StaffRoleModerator)),
            new(StaffRole.Counselor, Text.Get(TextKeys.StaffRoleCounselor)),
            new(StaffRole.Admin, Text.Get(TextKeys.StaffRoleAdmin)),
        ];
        SelectedRole = Roles[0];
    }

    public ObservableCollection<StaffAccountItem> Accounts { get; } = [];

    public IReadOnlyList<StaffRoleChoice> Roles { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanAdd))]
    public partial string NewLoginId { get; set; } = string.Empty;

    [ObservableProperty]
    public partial string NewDisplayName { get; set; } = string.Empty;

    [ObservableProperty]
    public partial StaffRoleChoice? SelectedRole { get; set; }

    /// <summary>The accounts can be read and changed (an environment file, the same version running).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanAdd))]
    public partial bool IsAvailable { get; private set; }

    [ObservableProperty]
    public partial string SummaryText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial string EmptyText { get; private set; } = string.Empty;

    public bool CanAdd => IsIdle && IsAvailable && !string.IsNullOrWhiteSpace(NewLoginId);

    protected override void OnBusyChanged()
    {
        OnPropertyChanged(nameof(CanAdd));
        foreach (var account in Accounts)
        {
            account.CanAct = IsIdle && IsAvailable;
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

    /// <summary><c>staff list</c> with the environment file in use.</summary>
    public async Task LoadAsync()
    {
        BeginBusy(Text.Get(TextKeys.BusyLoadingStaff));
        try
        {
            await EnsureServerStatusAsync(_server, _state, _time);
            var status = new List<Notice>();
            if (!Usable(status, out var envFile))
            {
                Accounts.Clear();
                SummaryText = string.Empty;
                EmptyText = string.Empty;
                IsAvailable = false;
                SetStatusNotices(status);
                return;
            }
            var result = await _server.StaffListAsync(envFile);
            if (result.Value is not { } list)
            {
                Accounts.Clear();
                SummaryText = string.Empty;
                EmptyText = string.Empty;
                IsAvailable = false;
                status.Add(new Notice(NoticeIds.CommandFailed, NoticeSeverity.Error, Text.Get(TextKeys.StaffUnavailableTitle), FailureText(result)));
                SetStatusNotices(status);
                return;
            }
            IsAvailable = true;
            Accounts.Clear();
            var now = _time.GetUtcNow();
            foreach (var account in list.Accounts)
            {
                Accounts.Add(new StaffAccountItem(account, Text, now, ResetAsync, DisableAsync, EnableAsync) { CanAct = IsIdle });
            }
            SummaryText = Text.Format(TextKeys.StaffSummary, list.Accounts.Count, list.Accounts.Count(a => a.IsUsableAdminAt(now)));
            EmptyText = list.Accounts.Count == 0 ? Text.Get(TextKeys.StaffEmpty) : string.Empty;
            if (!list.HasUsableAdminAt(now))
            {
                status.Add(new Notice(NoticeIds.NoAdmin, NoticeSeverity.Warning, Text.Get(TextKeys.NoAdminTitle), Text.Get(TextKeys.StaffNoAdminMessage)));
            }
            SetStatusNotices(status);
            _loaded = true;
        }
        finally
        {
            EndBusy();
        }
    }

    /// <summary>An environment file is known and the running server is the version of the programs here.</summary>
    private bool Usable(List<Notice> status, out string envFile)
    {
        envFile = _state.EnvFile ?? string.Empty;
        if (!_server.IsAvailable)
        {
            status.Add(new Notice(NoticeIds.ServerMissing, NoticeSeverity.Error, Text.Get(TextKeys.ServerMissingTitle),
                Text.Format(TextKeys.ServerMissingMessage, ToolLocator.ExecutableName(ToolLocator.ServerProgram))));
            return false;
        }
        if (envFile.Length == 0)
        {
            status.Add(new Notice(NoticeIds.NoEnvFile, NoticeSeverity.Informational, Text.Get(TextKeys.NoEnvFileTitle),
                Text.Get(TextKeys.NoEnvFileMessage)));
            return false;
        }
        if (_state.Server?.RunningVersionDiffers == true)
        {
            status.Add(new Notice(NoticeIds.VersionDiffers, NoticeSeverity.Warning, Text.Get(TextKeys.StaffVersionTitle),
                Text.Get(TextKeys.StaffSkippedMessage)));
            return false;
        }
        return true;
    }

    // ───────────────────────────── add ─────────────────────────────

    /// <summary><c>staff add</c>; the new account's three sign-in words are shown once.</summary>
    [RelayCommand]
    private async Task AddAsync()
    {
        if (!CanAdd)
        {
            return;
        }
        var envFile = _state.EnvFile;
        if (envFile is null)
        {
            return;
        }
        var loginId = NewLoginId.Trim();
        var displayName = string.IsNullOrWhiteSpace(NewDisplayName) ? null : NewDisplayName.Trim();
        var role = SelectedRole?.Role ?? StaffRole.Moderator;
        BeginBusy(Text.Get(TextKeys.BusyAddingStaff));
        try
        {
            var result = await _server.StaffAddAsync(loginId, role, displayName, envFile);
            if (result.Value is not { } report || !result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.StaffAddFailedTitle), FailureText(result)));
                return;
            }
            NewLoginId = string.Empty;
            NewDisplayName = string.Empty;
            await _dialogs.ShowOnceAsync(Text.Format(TextKeys.WordsTitle, report.Account.LoginId), Text.Get(TextKeys.WordsAddedMessage),
                report.Words, Text.Get(TextKeys.WordsClose));
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.StaffAddedTitle, report.Account.LoginId),
                Text.Get(TextKeys.StaffAddedMessage)));
        }
        finally
        {
            EndBusy();
        }
        await LoadAsync();
    }

    // ───────────────────────────── per account ─────────────────────────────

    /// <summary><c>staff reset</c> after a confirmation: the account's old words stop working and its
    /// sessions end; the new sign-in words are shown once.</summary>
    public async Task ResetAsync(StaffAccountItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (IsBusy || !IsAvailable || _state.EnvFile is not { } envFile)
        {
            return;
        }
        if (!await _dialogs.ConfirmAsync(Text.Format(TextKeys.ResetConfirmTitle, item.LoginId), Text.Format(TextKeys.ResetConfirmMessage, item.LoginId),
            Text.Get(TextKeys.ResetConfirmAccept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        BeginBusy(Text.Format(TextKeys.BusyResettingWords, item.LoginId));
        try
        {
            var result = await _server.StaffResetAsync(item.LoginId, envFile);
            if (result.Value is not { } report || !result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.StaffResetFailedTitle, item.LoginId),
                    FailureText(result)));
                return;
            }
            await _dialogs.ShowOnceAsync(Text.Format(TextKeys.WordsTitle, report.Account.LoginId), Text.Get(TextKeys.WordsResetMessage),
                report.Words, Text.Get(TextKeys.WordsClose));
            var message = Text.Get(TextKeys.StaffResetMessage);
            if (!report.Account.IsActive)
            {
                message += " " + Text.Get(TextKeys.StaffResetDisabled);
            }
            SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.StaffResetTitle, report.Account.LoginId), message));
        }
        finally
        {
            EndBusy();
        }
        await LoadAsync();
    }

    /// <summary><c>staff disable</c> after a confirmation (hz-server refuses to disable the last active admin).</summary>
    public async Task DisableAsync(StaffAccountItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (IsBusy || !IsAvailable || _state.EnvFile is not { } envFile)
        {
            return;
        }
        if (!await _dialogs.ConfirmAsync(Text.Format(TextKeys.DisableConfirmTitle, item.LoginId), Text.Format(TextKeys.DisableConfirmMessage, item.LoginId),
            Text.Get(TextKeys.DisableConfirmAccept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        await ChangeAsync(item, TextKeys.BusyDisabling, TextKeys.StaffDisabledTitle, () => _server.StaffDisableAsync(item.LoginId, envFile));
    }

    /// <summary><c>staff enable</c> (an account with no working sign-in words needs new words
    /// first: hz-server says so).</summary>
    public async Task EnableAsync(StaffAccountItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (IsBusy || !IsAvailable || _state.EnvFile is not { } envFile)
        {
            return;
        }
        await ChangeAsync(item, TextKeys.BusyEnabling, TextKeys.StaffEnabledTitle, () => _server.StaffEnableAsync(item.LoginId, envFile));
    }

    private async Task ChangeAsync(StaffAccountItem item, string busyKey, string doneKey, Func<Task<CliResult<StaffChangeReport>>> run)
    {
        BeginBusy(Text.Format(busyKey, item.LoginId));
        try
        {
            var result = await run();
            if (result.Value is { } report && result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(doneKey, report.Account.LoginId),
                    report.Changed ? string.Empty : Text.Get(TextKeys.StaffUnchangedMessage)));
            }
            else
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.StaffChangeFailedTitle, item.LoginId),
                    FailureText(result)));
            }
        }
        finally
        {
            EndBusy();
        }
        await LoadAsync();
    }
}
