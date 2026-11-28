using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Core.ViewModels;

/// <summary>One choice of a <c>bool</c> or <c>choice</c> setting; <see cref="Value"/> <c>null</c> means "not set".</summary>
public sealed class SettingOption
{
    public SettingOption(string? value, string label)
    {
        Value = value;
        Label = label ?? string.Empty;
    }

    public string? Value { get; }

    public string Label { get; }

    public override string ToString() => Label;
}

/// <summary>A section of the Settings page (one <c>group</c> of <c>config describe</c>).</summary>
public sealed class SettingGroup
{
    public SettingGroup(string key, string title, string description, IReadOnlyList<SettingItem> items)
    {
        Key = key ?? string.Empty;
        Title = title ?? string.Empty;
        Description = description ?? string.Empty;
        Items = items ?? throw new ArgumentNullException(nameof(items));
    }

    public string Key { get; }

    public string Title { get; }

    public string Description { get; }

    public IReadOnlyList<SettingItem> Items { get; }
}

/// <summary>
/// One environment variable on the Settings page: its description from <c>config describe</c>, its value from
/// <c>config show</c> (for a secret only whether it is set) and the operator's unsaved edit. A secret is write-only: a new
/// value is typed into an empty box, kept here only until it is saved (then cleared), and never shown.
/// </summary>
public sealed partial class SettingItem : ObservableObject
{
    private readonly IMgrText _text;
    private string? _original;
    private bool _resetting;

    public SettingItem(EnvVarDescription description, IMgrText text, Func<SettingItem, Task> generate)
    {
        Description = description ?? throw new ArgumentNullException(nameof(description));
        _text = text ?? throw new ArgumentNullException(nameof(text));
        ArgumentNullException.ThrowIfNull(generate);
        Options = IsChoiceKind ? BuildOptions(null) : [];
        SelectedOption = Options.Count > 0 ? Options[0] : null;
        UndoCommand = new RelayCommand(ResetEdits);
        RemoveCommand = new RelayCommand(RequestRemove);
        GenerateCommand = new AsyncRelayCommand(() => generate(this));
    }

    /// <summary>The value changed by an edit (the page counts its unsaved changes).</summary>
    public event EventHandler? Changed;

    public EnvVarDescription Description { get; }

    public string Name => Description.Name;

    public string DescriptionText => Description.Description;

    public string Group => Description.Group;

    public EnvVarKind Kind => Description.KindValue;

    public bool IsSecret => Description.Secret || Kind == EnvVarKind.Secret;

    /// <summary>Edited in a text box: text, path, number, list (and a kind a newer server added).</summary>
    public bool IsTextKind => !IsSecret && Kind is EnvVarKind.Text or EnvVarKind.Path or EnvVarKind.Number or EnvVarKind.List;

    /// <summary>Edited in a combo box: <c>bool</c> and <c>choice</c>.</summary>
    public bool IsChoiceKind => !IsSecret && Kind is EnvVarKind.Bool or EnvVarKind.Choice;

    public bool CanGenerate => IsSecret && Description.CanGenerate;

    public bool IsRetired => Description.Retired;

    /// <summary>"Required in production · …" for the card.</summary>
    public string BadgesText
    {
        get
        {
            var badges = new List<string>();
            if (Description.RequiredInProduction)
            {
                badges.Add(_text.Get(TextKeys.BadgeRequired));
            }
            if (Description.ToolsOnly)
            {
                badges.Add(_text.Get(TextKeys.BadgeToolsOnly));
            }
            if (Description.Retired)
            {
                badges.Add(_text.Get(TextKeys.BadgeRetired));
            }
            return string.Join(" · ", badges);
        }
    }

    /// <summary>The text box's placeholder: the default, or what to type for a secret.</summary>
    public string PlaceholderText => IsSecret
        ? _text.Get(TextKeys.SecretPlaceholder)
        : Description.Default is { Length: > 0 } fallback
            ? _text.Format(TextKeys.SettingDefault, fallback)
            : _text.Get(TextKeys.SettingNoDefault);

    public IRelayCommand UndoCommand { get; }

    public IRelayCommand RemoveCommand { get; }

    public IAsyncRelayCommand GenerateCommand { get; }

    public string RemoveAccessibleName => _text.Format(TextKeys.SettingRemoveName, Name);

    public string GenerateAccessibleName => _text.Format(TextKeys.SettingGenerateName, Name);

    public string UndoAccessibleName => _text.Format(TextKeys.SettingUndoName, Name);

    public string SecretBoxAccessibleName => _text.Format(TextKeys.SettingSecretBoxName, Name);

    // ───────────────────────────── the file's value ─────────────────────────────

    /// <summary>It is in the file with a non-empty value.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(StateText), nameof(CanRemove), nameof(HasChange), nameof(ChangeText), nameof(ReplaceWarningText))]
    public partial bool IsSet { get; private set; }

    /// <summary>The file's value; always <c>null</c> for a secret (hz-server never prints one).</summary>
    public string? OriginalValue => _original;

    /// <summary>A secret's state ("Set. The value is never shown."); empty for the other kinds.</summary>
    public string StateText => IsSecret ? _text.Get(IsSet ? TextKeys.SecretSet : TextKeys.SecretNotSet) : string.Empty;

    [ObservableProperty]
    public partial IReadOnlyList<SettingOption> Options { get; private set; } = [];

    // ───────────────────────────── the edit ─────────────────────────────

    /// <summary>The text box (text kinds); empty removes the variable, so its default applies.</summary>
    [ObservableProperty]
    public partial string Text { get; set; } = string.Empty;

    /// <summary>The combo box (bool and choice kinds).</summary>
    [ObservableProperty]
    public partial SettingOption? SelectedOption { get; set; }

    /// <summary>A secret's new value, typed into a password box that never shows it back. Cleared once saved.</summary>
    [ObservableProperty]
    public partial string NewSecret { get; set; } = string.Empty;

    /// <summary>A set secret will be removed from the file.</summary>
    [ObservableProperty]
    public partial bool RemoveRequested { get; private set; }

    /// <summary>The edit differs from the file.</summary>
    public bool HasChange
    {
        get
        {
            if (IsSecret)
            {
                return RemoveRequested ? IsSet : NewSecret.Trim().Length > 0;
            }
            if (IsChoiceKind)
            {
                return SelectedOption is { } option && !string.Equals(option.Value, _original, StringComparison.Ordinal);
            }
            return !string.Equals(Normalize(Text), _original, StringComparison.Ordinal);
        }
    }

    /// <summary>What <c>config set</c> receives for this variable (<c>null</c> removes it). Meaningful only with <see cref="HasChange"/>.</summary>
    public string? PendingValue
    {
        get
        {
            if (IsSecret)
            {
                return RemoveRequested ? null : NewSecret.Trim();
            }
            return IsChoiceKind ? SelectedOption?.Value : Normalize(Text);
        }
    }

    /// <summary>A set secret is about to be replaced or removed (what it protects stops working with the old value).</summary>
    public bool ReplacesSetSecret => IsSecret && IsSet && HasChange;

    public string ChangeText => !HasChange
        ? string.Empty
        : PendingValue is null
            ? _text.Get(TextKeys.ChangeRemove)
            : _text.Get(IsSecret ? TextKeys.ChangeNewSecret : TextKeys.ChangePending);

    /// <summary>Shown on the card while a set secret is being replaced; the session secret has its own, sharper warning.</summary>
    public string ReplaceWarningText => !ReplacesSetSecret
        ? string.Empty
        : _text.Get(Name == GeneratedSecrets.SessionSecret ? TextKeys.SessionSecretWarning : TextKeys.SecretReplaceWarning);

    /// <summary>A set secret can be removed (the button); other kinds are cleared in their own box.</summary>
    public bool CanRemove => IsSecret && IsSet && !RemoveRequested;

    // ───────────────────────────── the last check ─────────────────────────────

    /// <summary>What the last check said about this variable (an error first, else a warning).</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasFinding))]
    public partial string FindingText { get; private set; } = string.Empty;

    [ObservableProperty]
    public partial NoticeSeverity FindingSeverity { get; private set; }

    public bool HasFinding => FindingText.Length > 0;

    // ───────────────────────────── changes ─────────────────────────────

    partial void OnTextChanged(string value) => RaiseChanged();

    partial void OnSelectedOptionChanged(SettingOption? value) => RaiseChanged();

    partial void OnNewSecretChanged(string value)
    {
        if (value.Length > 0 && RemoveRequested)
        {
            // Typing a value means "replace", not "remove".
            RemoveRequested = false;
        }
        RaiseChanged();
    }

    partial void OnRemoveRequestedChanged(bool value) => RaiseChanged();

    /// <summary>Takes the file's state from <c>config show</c>; an unsaved edit is kept (and compared with the new value).</summary>
    public void ApplyShown(ShownVariable? shown)
    {
        var hadChange = HasChange;
        IsSet = shown?.Set ?? false;
        _original = IsSecret ? null : Normalize(shown?.Value);
        if (IsChoiceKind)
        {
            var wanted = hadChange ? SelectedOption?.Value : _original;
            var options = BuildOptions(_original ?? wanted);
            _resetting = true;
            // A new list only when the values differ: a combo box clears its selection when its list is replaced.
            if (!options.Select(o => o.Value).SequenceEqual(Options.Select(o => o.Value)))
            {
                Options = options;
            }
            SelectedOption = Options.FirstOrDefault(o => string.Equals(o.Value, wanted, StringComparison.Ordinal)) ?? Options[0];
            _resetting = false;
        }
        if (!hadChange)
        {
            ResetEdits();
        }
        else
        {
            RaiseChanged();
        }
    }

    /// <summary>Back to the file's value (the Undo button, Discard, after a save).</summary>
    public void ResetEdits()
    {
        _resetting = true;
        Text = _original ?? string.Empty;
        if (IsChoiceKind)
        {
            SelectedOption = Options.FirstOrDefault(o => string.Equals(o.Value, _original, StringComparison.Ordinal)) ?? Options[0];
        }
        NewSecret = string.Empty;
        RemoveRequested = false;
        _resetting = false;
        RaiseChanged();
    }

    private void RequestRemove()
    {
        if (!IsSecret || !IsSet)
        {
            return;
        }
        NewSecret = string.Empty;
        RemoveRequested = true;
    }

    public void SetFinding(string message, NoticeSeverity severity)
    {
        FindingSeverity = severity;
        FindingText = message ?? string.Empty;
    }

    public void ClearFinding()
    {
        FindingText = string.Empty;
        FindingSeverity = NoticeSeverity.Informational;
    }

    private void RaiseChanged()
    {
        OnPropertyChanged(nameof(HasChange));
        OnPropertyChanged(nameof(PendingValue));
        OnPropertyChanged(nameof(ChangeText));
        OnPropertyChanged(nameof(ReplaceWarningText));
        OnPropertyChanged(nameof(ReplacesSetSecret));
        OnPropertyChanged(nameof(CanRemove));
        if (!_resetting)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    /// <summary>"Not set (default: …)", then the accepted values, then the file's value when hz-server does not know it.</summary>
    private List<SettingOption> BuildOptions(string? current)
    {
        var options = new List<SettingOption>
        {
            new(null, Description.Default is { Length: > 0 } fallback
                ? _text.Format(TextKeys.SettingOptionDefault, fallback)
                : _text.Get(TextKeys.SettingOptionNotSet)),
        };
        IEnumerable<string> values = Kind == EnvVarKind.Bool ? ["true", "false"] : Description.Choices;
        options.AddRange(values.Select(v => new SettingOption(v, v)));
        if (current is not null && !options.Any(o => string.Equals(o.Value, current, StringComparison.Ordinal)))
        {
            options.Add(new SettingOption(current, _text.Format(TextKeys.SettingOptionUnknown, current)));
        }
        return options;
    }

    /// <summary>hz-server trims values when it reads the file; an empty value is no value.</summary>
    private static string? Normalize(string? value)
    {
        var trimmed = value?.Trim();
        return string.IsNullOrEmpty(trimmed) ? null : trimmed;
    }

    /// <summary>Never the value: a secret's edit must not reach a trace.</summary>
    public override string ToString() => $"SettingItem {{ Name = {Name}, IsSet = {IsSet}, HasChange = {HasChange} }}";
}

/// <summary>
/// The Settings page: the environment file of hz-server, edited variable by variable. The list, the groups and the
/// descriptions come from <c>config describe</c> (nothing is hard-coded); the values from <c>config show</c> (a secret only
/// as set or not). Check runs <c>config check --stdin</c> with the unsaved changes; Save runs that check first, asks for
/// confirmation (with the session-secret warning where it applies) and then <c>config set --stdin</c>, which records the
/// configuration history. A running service needs a restart afterwards: the page says so and offers it.
/// </summary>
/// <remarks>
/// Secrets travel only on standard input. The web console's live settings (limits, AI model, prompts) are not here: they
/// belong to <c>/admin/settings</c>.
/// </remarks>
public sealed partial class SettingsViewModel : PageViewModelBase
{
    private readonly HzServerCli _server;
    private readonly InstallationState _state;
    private readonly IMgrDialogs _dialogs;
    private readonly IMgrNavigator _navigator;
    private readonly TimeProvider _time;
    private readonly List<SettingItem> _items = [];
    private DescribeReport? _builtFrom;
    private string? _loadedEnvFile;
    private DateTimeOffset? _savedAt;

    public SettingsViewModel(HzServerCli server, InstallationState state, IMgrText text, IMgrDialogs dialogs, IMgrNavigator navigator,
        TimeProvider? time = null)
        : base(text)
    {
        _server = server ?? throw new ArgumentNullException(nameof(server));
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _dialogs = dialogs ?? throw new ArgumentNullException(nameof(dialogs));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _time = time ?? TimeProvider.System;
    }

    /// <summary>The sections, in <c>config describe</c> order.</summary>
    public ObservableCollection<SettingGroup> Groups { get; } = [];

    /// <summary>Every variable (retired ones included), for the tests and the save.</summary>
    public IReadOnlyList<SettingItem> Items => _items;

    public SettingItem? Item(string name) => _items.FirstOrDefault(i => i.Name == name);

    [ObservableProperty]
    public partial string EnvFileText { get; private set; } = string.Empty;

    /// <summary>There is no environment file to edit yet: the page points to First-run setup.</summary>
    [ObservableProperty]
    public partial bool NeedsSetup { get; private set; }

    /// <summary>The file was read: the editors are live.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave), nameof(CanCheck))]
    public partial bool IsLoaded { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(PendingText), nameof(CanSave), nameof(CanDiscard))]
    public partial int PendingCount { get; private set; }

    public string PendingText => PendingCount == 0 ? string.Empty : Text.Format(TextKeys.SettingsPending, PendingCount);

    /// <summary>A saved change waits for a restart of the running service.</summary>
    [ObservableProperty]
    public partial bool IsRestartNeeded { get; private set; }

    [ObservableProperty]
    public partial string RestartText { get; private set; } = string.Empty;

    public bool CanSave => IsIdle && IsLoaded && PendingCount > 0;

    public bool CanCheck => IsIdle && IsLoaded;

    public bool CanDiscard => IsIdle && PendingCount > 0;

    protected override void OnBusyChanged()
    {
        OnPropertyChanged(nameof(CanSave));
        OnPropertyChanged(nameof(CanCheck));
        OnPropertyChanged(nameof(CanDiscard));
    }

    // ───────────────────────────── life cycle ─────────────────────────────

    /// <summary>The page appeared: the file is read the first time (or when another file was chosen meanwhile).</summary>
    public async Task OnAppearingAsync()
    {
        await EnsureServerStatusAsync(_server, _state, _time);
        if (_items.Count == 0 || !IsLoaded || !string.Equals(_state.EnvFile, _loadedEnvFile, StringComparison.OrdinalIgnoreCase))
        {
            await LoadAsync();
        }
        else if (IsRestartNeeded)
        {
            await CheckRestartAsync();
        }
    }

    [RelayCommand]
    private Task RefreshAsync()
    {
        ClearResults();
        return LoadAsync();
    }

    /// <summary>Reads <c>config describe</c> (once) and <c>config show</c>; unsaved edits survive a reload.</summary>
    public async Task LoadAsync()
    {
        BeginBusy(Text.Get(TextKeys.BusyLoadingSettings));
        try
        {
            var status = new List<Notice>();
            if (!_server.IsAvailable)
            {
                Unload();
                status.Add(new Notice(NoticeIds.ServerMissing, NoticeSeverity.Error, Text.Get(TextKeys.ServerMissingTitle),
                    Text.Format(TextKeys.ServerMissingMessage, ToolLocator.ExecutableName(ToolLocator.ServerProgram))));
                SetStatusNotices(status);
                return;
            }
            if (_state.Description is null)
            {
                var described = await _server.DescribeAsync();
                if (described.Value is not { } report)
                {
                    Unload();
                    status.Add(new Notice(NoticeIds.CommandFailed, NoticeSeverity.Error, Text.Get(TextKeys.DescribeFailedTitle),
                        FailureText(described)));
                    SetStatusNotices(status);
                    return;
                }
                _state.SetDescription(report);
            }
            BuildItems(_state.Description!);

            var envFile = _state.EnvFile;
            if (envFile is null)
            {
                Unload();
                EnvFileText = Text.Get(TextKeys.EnvFileNone);
                status.Add(new Notice(NoticeIds.NoEnvFile, NoticeSeverity.Informational, Text.Get(TextKeys.NoEnvFileTitle),
                    Text.Get(TextKeys.NoEnvFileMessage)));
                SetStatusNotices(status);
                return;
            }
            EnvFileText = Text.Format(TextKeys.SettingsEnvFile, envFile);
            if (!File.Exists(envFile))
            {
                Unload();
                status.Add(new Notice(NoticeIds.EnvFileMissing, NoticeSeverity.Warning, Text.Get(TextKeys.EnvFileMissingTitle),
                    Text.Format(TextKeys.EnvFileMissingMessage, envFile)));
                SetStatusNotices(status);
                return;
            }
            var shown = await _server.ShowAsync(envFile);
            if (shown.Value is not { } show)
            {
                Unload();
                status.Add(new Notice(NoticeIds.CommandFailed, NoticeSeverity.Error, Text.Get(TextKeys.ShowFailedTitle), FailureText(shown)));
                SetStatusNotices(status);
                return;
            }
            ApplyShow(show, status);
            _loadedEnvFile = envFile;
            NeedsSetup = false;
            IsLoaded = true;
            SetStatusNotices(status);
            if (IsRestartNeeded)
            {
                await CheckRestartAsync();
            }
        }
        finally
        {
            EndBusy();
        }
    }

    private void Unload()
    {
        IsLoaded = false;
        NeedsSetup = true;
        _loadedEnvFile = null;
        Groups.Clear();
        UpdatePending();
    }

    /// <summary>One item per described variable (kept across reloads, so edits survive).</summary>
    private void BuildItems(DescribeReport report)
    {
        if (ReferenceEquals(report, _builtFrom))
        {
            return;
        }
        var previous = new Dictionary<string, SettingItem>(StringComparer.Ordinal);
        foreach (var item in _items)
        {
            item.Changed -= OnItemChanged;
            previous.TryAdd(item.Name, item);
        }
        _items.Clear();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (var variable in report.Variables)
        {
            if (!seen.Add(variable.Name))
            {
                continue;
            }
            var item = previous.TryGetValue(variable.Name, out var kept) && kept.Kind == variable.KindValue
                ? kept
                : new SettingItem(variable, Text, GenerateAsync);
            item.Changed += OnItemChanged;
            _items.Add(item);
        }
        _builtFrom = report;
    }

    private void ApplyShow(ShowReport show, List<Notice> status)
    {
        var byName = new Dictionary<string, ShownVariable>(StringComparer.Ordinal);
        foreach (var variable in show.Variables)
        {
            byName.TryAdd(variable.Name, variable);
        }
        foreach (var item in _items)
        {
            item.ApplyShown(byName.GetValueOrDefault(item.Name));
        }
        foreach (var unknown in show.Variables.Where(v => !v.Known))
        {
            status.Add(new Notice(NoticeIds.UnknownVariable, NoticeSeverity.Warning, Text.Format(TextKeys.UnknownVariableTitle, unknown.Name),
                Text.Get(TextKeys.UnknownVariableMessage)));
        }
        BuildGroups();
        UpdatePending();
    }

    /// <summary>The sections in describe order; a retired variable appears only while it is still in the file.</summary>
    private void BuildGroups()
    {
        Groups.Clear();
        foreach (var key in _items.Select(i => i.Group).Distinct(StringComparer.Ordinal))
        {
            var items = _items.Where(i => i.Group == key && (!i.IsRetired || i.IsSet || i.HasChange)).ToList();
            if (items.Count > 0)
            {
                Groups.Add(new SettingGroup(key, GroupTitle(key), GroupDescription(key), items));
            }
        }
    }

    private string GroupTitle(string key) => key switch
    {
        "server" => Text.Get(TextKeys.GroupServer),
        "secrets" => Text.Get(TextKeys.GroupSecrets),
        "storage" => Text.Get(TextKeys.GroupStorage),
        "paths" => Text.Get(TextKeys.GroupPaths),
        "seal" => Text.Get(TextKeys.GroupSeal),
        "proxy" => Text.Get(TextKeys.GroupProxy),
        "mcp" => Text.Get(TextKeys.GroupMcp),
        "ai" => Text.Get(TextKeys.GroupAi),
        "logging" => Text.Get(TextKeys.GroupLogging),
        "retired" => Text.Get(TextKeys.GroupRetired),
        // A group a newer server added: its own name.
        _ => key.Length == 0 ? Text.Get(TextKeys.GroupOther) : char.ToUpperInvariant(key[0]) + key[1..],
    };

    private string GroupDescription(string key) => key switch
    {
        "secrets" => Text.Get(TextKeys.GroupSecretsDescription),
        "paths" => Text.Get(TextKeys.GroupPathsDescription),
        "seal" => Text.Get(TextKeys.GroupSealDescription),
        "ai" => Text.Get(TextKeys.GroupAiDescription),
        "retired" => Text.Get(TextKeys.GroupRetiredDescription),
        _ => string.Empty,
    };

    private void OnItemChanged(object? sender, EventArgs e) => UpdatePending();

    private void UpdatePending() => PendingCount = _items.Count(i => i.HasChange);

    /// <summary>The unsaved changes, in page order: what <c>config check --stdin</c> and <c>config set --stdin</c> receive.</summary>
    public Dictionary<string, string?> PendingChanges()
    {
        var changes = new Dictionary<string, string?>(StringComparer.Ordinal);
        foreach (var item in _items.Where(i => i.HasChange))
        {
            changes[item.Name] = item.PendingValue;
        }
        return changes;
    }

    // ───────────────────────────── check ─────────────────────────────

    /// <summary>The production checks on the file as it would be with the unsaved changes.</summary>
    [RelayCommand]
    private async Task CheckAsync()
    {
        if (!IsLoaded || _loadedEnvFile is not { } envFile || IsBusy)
        {
            return;
        }
        BeginBusy(Text.Get(TextKeys.BusyChecking));
        try
        {
            var changes = PendingChanges();
            var result = await _server.CheckAsync(envFile, changes.Count > 0 ? changes : null);
            if (result.Value is not { } report)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.ConfigCheckFailedTitle), FailureText(result)));
                return;
            }
            SetResultNotices(CheckNotices(report, changes.Keys.ToList()));
        }
        finally
        {
            EndBusy();
        }
    }

    /// <summary>Marks the cards the findings name; the rest become notices. The first notice says whether it passes.</summary>
    private List<Notice> CheckNotices(CheckReport report, IReadOnlyList<string> proposed)
    {
        var notices = new List<Notice>();
        if (report.Valid)
        {
            notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Get(TextKeys.CheckValidTitle),
                proposed.Count > 0 ? Text.Format(TextKeys.CheckValidProposed, string.Join(", ", proposed)) : Text.Get(TextKeys.CheckValidMessage)));
        }
        else
        {
            notices.Add(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.CheckInvalidTitle),
                Text.Get(TextKeys.CheckInvalidMessage)));
        }
        notices.AddRange(ApplyFindings(report));
        return notices;
    }

    /// <summary>Puts each finding on its card (an error before a warning); returns those no card shows.</summary>
    private List<Notice> ApplyFindings(CheckReport report)
    {
        foreach (var item in _items)
        {
            item.ClearFinding();
        }
        var loose = new List<Notice>();
        foreach (var (findings, severity, titleKey) in new[]
        {
            (report.Errors, NoticeSeverity.Error, TextKeys.ConfigErrorTitle),
            (report.Warnings, NoticeSeverity.Warning, TextKeys.ConfigWarningTitle),
        })
        {
            foreach (var finding in findings)
            {
                var item = finding.Variable is { } name ? Item(name) : null;
                if (item is not null && Groups.Any(g => g.Items.Contains(item)))
                {
                    if (!item.HasFinding)
                    {
                        item.SetFinding(finding.Message, severity);
                    }
                    // Errors are also listed on top: a card may be far down the page.
                    if (severity == NoticeSeverity.Error)
                    {
                        loose.Add(new Notice(NoticeIds.Finding, severity, Text.Format(titleKey, item.Name), finding.Message));
                    }
                }
                else
                {
                    loose.AddRange(FindingNotices([finding], NoticeIds.Finding, severity, titleKey));
                }
            }
        }
        return loose;
    }

    // ───────────────────────────── save ─────────────────────────────

    /// <summary>Check, confirm (what changes, what it invalidates, whether it would start), then <c>config set</c>.</summary>
    [RelayCommand]
    private async Task SaveAsync()
    {
        if (!IsLoaded || _loadedEnvFile is not { } envFile || IsBusy)
        {
            return;
        }
        var changes = PendingChanges();
        if (changes.Count == 0)
        {
            return;
        }
        CheckReport check;
        BeginBusy(Text.Get(TextKeys.BusyChecking));
        try
        {
            var result = await _server.CheckAsync(envFile, changes);
            if (result.Value is not { } report)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SaveFailedTitle),
                    Text.Get(TextKeys.ConfigCheckFailedTitle) + ": " + FailureText(result)));
                return;
            }
            check = report;
            ApplyFindings(check);
        }
        finally
        {
            EndBusy();
        }

        if (!await _dialogs.ConfirmAsync(Text.Get(TextKeys.SaveConfirmTitle), SaveMessage(envFile, changes, check),
            Text.Get(TextKeys.SaveConfirmAccept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }

        BeginBusy(Text.Get(TextKeys.BusySaving));
        try
        {
            var result = await _server.SetAsync(envFile, changes);
            if (result.Value is not { } report || !result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Get(TextKeys.SaveFailedTitle), FailureText(result)));
                return;
            }
            foreach (var item in _items)
            {
                // The typed secrets are written: drop them from memory now.
                item.ResetEdits();
            }
            await AfterWriteAsync(report, Text.Get(TextKeys.SavedTitle));
        }
        finally
        {
            EndBusy();
        }
        await LoadAsync();
    }

    private string SaveMessage(string envFile, IReadOnlyDictionary<string, string?> changes, CheckReport check)
    {
        var parts = new List<string> { Text.Format(TextKeys.SaveConfirmMessage, envFile, string.Join(", ", changes.Keys)) };
        var replaced = _items.Where(i => i.ReplacesSetSecret).Select(i => i.Name).ToList();
        if (replaced.Contains(GeneratedSecrets.SessionSecret))
        {
            parts.Add(Text.Get(TextKeys.SessionSecretWarning));
        }
        var others = replaced.Where(n => n != GeneratedSecrets.SessionSecret).ToList();
        if (others.Count > 0)
        {
            parts.Add(Text.Format(TextKeys.SaveConfirmSecret, string.Join(", ", others)));
        }
        if (!check.Valid)
        {
            var first = check.Errors.FirstOrDefault();
            var reason = first is null ? "-" : (first.Variable is { } v ? v + ": " : string.Empty) + first.Message;
            parts.Add(Text.Format(TextKeys.SaveConfirmInvalid, reason));
        }
        if (ServiceStates.IsActive(_state.Server?.Service.DisplayState ?? ServiceDisplayState.Unknown))
        {
            parts.Add(Text.Get(TextKeys.SaveConfirmRestart));
        }
        return string.Join("\n\n", parts);
    }

    /// <summary>
    /// What a write did: the names changed and the history record, hz-server's warnings, the check of the result, and
    /// whether the running service needs a restart.
    /// </summary>
    private async Task AfterWriteAsync(WriteReport report, string title)
    {
        var notices = new List<Notice>();
        var message = report.Changed.Count == 0
            ? Text.Get(TextKeys.SavedNothing)
            : Text.Format(TextKeys.SavedMessage, string.Join(", ", report.Changed));
        if (report.History.ShortId is { } id)
        {
            message += " " + Text.Format(TextKeys.SavedRecorded, id);
        }
        notices.Add(new Notice(NoticeIds.Result, report.Check.Valid ? NoticeSeverity.Success : NoticeSeverity.Warning, title, message));
        notices.AddRange(report.Warnings.Select(w =>
            new Notice(NoticeIds.ChangeWarning, NoticeSeverity.Warning, Text.Get(TextKeys.ChangeWarningTitle), w)));
        if (report.History.Warning is { } historyWarning)
        {
            notices.Add(new Notice(NoticeIds.HistoryWarning, NoticeSeverity.Warning, Text.Get(TextKeys.HistoryWarningTitle), historyWarning));
        }
        if (!report.Check.Valid)
        {
            var first = report.Check.Errors.FirstOrDefault();
            notices.Add(new Notice(NoticeIds.Finding, NoticeSeverity.Error, Text.Get(TextKeys.SavedInvalidTitle),
                first is null ? Text.Get(TextKeys.CheckInvalidMessage) : (first.Variable is { } v ? v + ": " : string.Empty) + first.Message));
        }
        ApplyFindings(report.Check);
        if (report.RestartRequired && report.Changed.Count > 0)
        {
            var status = await RefreshServerStatusAsync(_server, _state, _time);
            if (ServiceStates.IsActive(status?.Service.DisplayState ?? ServiceDisplayState.Unknown))
            {
                _savedAt = _time.GetUtcNow();
                IsRestartNeeded = true;
                RestartText = Text.Format(TextKeys.RestartBannerMessage, _state.ServerServiceName);
            }
        }
        SetResultNotices(notices);
    }

    [RelayCommand]
    private void Discard()
    {
        foreach (var item in _items)
        {
            item.ResetEdits();
            item.ClearFinding();
        }
        ClearResults();
        UpdatePending();
    }

    // ───────────────────────────── generate a secret ─────────────────────────────

    /// <summary>
    /// <c>config generate-secret</c>: hz-server makes the value and writes it; nobody sees it. Replacing a set secret
    /// asks first (and names what stops working).
    /// </summary>
    public async Task GenerateAsync(SettingItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (!IsLoaded || _loadedEnvFile is not { } envFile || IsBusy || !item.CanGenerate)
        {
            return;
        }
        if (item.IsSet)
        {
            var warning = item.Name == GeneratedSecrets.SessionSecret
                ? Text.Get(TextKeys.SessionSecretWarning)
                : item.DescriptionText;
            if (!await _dialogs.ConfirmAsync(Text.Format(TextKeys.GenerateConfirmTitle, item.Name),
                Text.Format(TextKeys.GenerateConfirmMessage, warning), Text.Get(TextKeys.GenerateConfirmAccept), Text.Get(TextKeys.DialogCancel)))
            {
                return;
            }
        }
        BeginBusy(Text.Format(TextKeys.BusyGenerating, item.Name));
        try
        {
            var result = await _server.GenerateSecretAsync(item.Name, envFile, replace: item.IsSet);
            if (result.Value is not { } report || !result.IsSuccess)
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.GenerateFailedTitle, item.Name),
                    FailureText(result)));
                return;
            }
            // A value typed into the box is replaced by the generated one.
            item.ResetEdits();
            await AfterWriteAsync(report, Text.Format(TextKeys.GeneratedTitle, item.Name));
        }
        finally
        {
            EndBusy();
        }
        await LoadAsync();
    }

    // ───────────────────────────── restart ─────────────────────────────

    [RelayCommand]
    private async Task RestartServiceAsync()
    {
        var name = _state.ServerServiceName;
        if (IsBusy || !await _dialogs.ConfirmAsync(Text.Get(TextKeys.RestartConfirmTitle), Text.Format(TextKeys.RestartConfirmMessage, name),
            Text.Get(TextKeys.RestartConfirmAccept), Text.Get(TextKeys.DialogCancel)))
        {
            return;
        }
        BeginBusy(Text.Format(TextKeys.BusyRestarting, name));
        try
        {
            var result = await _server.ServiceAsync(ServiceAction.Restart, name, _state.ChosenEnvFile);
            if (result.Value is { } report && result.IsSuccess)
            {
                IsRestartNeeded = false;
                _savedAt = null;
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Success, Text.Format(TextKeys.ServiceRestarted, name),
                    report.Snapshot?.ShortId is { } id ? Text.Format(TextKeys.SnapshotRecorded, id) : string.Empty));
            }
            else
            {
                SetResult(new Notice(NoticeIds.Result, NoticeSeverity.Error, Text.Format(TextKeys.ServiceRestartFailed, name), FailureText(result)));
            }
            await RefreshServerStatusAsync(_server, _state, _time);
        }
        finally
        {
            EndBusy();
        }
    }

    /// <summary>The banner goes once the service was restarted after the save (or stopped: a start reads the file anyway).</summary>
    private async Task CheckRestartAsync()
    {
        if (!IsRestartNeeded || _savedAt is not { } savedAt)
        {
            return;
        }
        var status = await RefreshServerStatusAsync(_server, _state, _time);
        if (status is null)
        {
            return;
        }
        var state = status.Service.DisplayState;
        var restartedAfterSave = status.Health.UptimeSeconds is { } up
            && _time.GetUtcNow() - TimeSpan.FromSeconds((double)up) > savedAt;
        if (!ServiceStates.IsActive(state) || restartedAfterSave)
        {
            IsRestartNeeded = false;
            _savedAt = null;
        }
    }

    [RelayCommand]
    private void OpenSetup() => _navigator.Navigate(MgrPages.Setup);
}
