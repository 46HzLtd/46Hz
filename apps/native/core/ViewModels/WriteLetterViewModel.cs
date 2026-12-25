using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Safety;

namespace Hz46.Core.ViewModels;

/// <summary>A writing spark suggested by the server.</summary>
public sealed record SparkItem(string Id, string Text, string Prompt);

/// <summary>
/// Letter editor (spec §4.3): live counter (UTF-16 units like the web, minimum from config), writing sparks
/// (hidden when the server disables them), the advisory on-device safety preview (PII and crisis lexicon,
/// debounced) and <c>POST /letters/preview</c> → review screen.
/// </summary>
public sealed partial class WriteLetterViewModel : ViewModelBase, IRecipient<LetterSubmittedMessage>, IRecipient<LetterDiscardedMessage>,
    IRecipient<LetterboxLeftMessage>, IRecipient<ConsentRenewedMessage>
{
    public static readonly TimeSpan SafetyDebounce = TimeSpan.FromMilliseconds(350);

    private static readonly (string Id, string Key)[] MoodKeys =
    [
        ("burnout", LocaleKeys.WriteAiSparksMoodBurnout),
        ("anxious", LocaleKeys.WriteAiSparksMoodAnxious),
        ("lonely", LocaleKeys.WriteAiSparksMoodLonely),
        ("ashamed", LocaleKeys.WriteAiSparksMoodAshamed),
    ];

    private readonly HzApiClient _api;
    private readonly ServerConfigService _config;
    private readonly OfflineSafetyPreview _safety;
    private readonly INavigator _navigator;
    private readonly IClipboard _clipboard;
    private readonly IMainThread _mainThread;
    private readonly TimeProvider _time;
    private ITimer? _debounce;

    /// <summary>Counts the letterboxes left: a preview asked for in one never opens in the next.</summary>
    private int _left;

    public WriteLetterViewModel(HzApiClient api, ServerConfigService config, OfflineSafetyPreview safety, INavigator navigator,
        IMainThread mainThread, IMessenger messenger, I18nService i18n, IClipboard clipboard, TimeProvider? timeProvider = null)
        : base(i18n)
    {
        _api = api ?? throw new ArgumentNullException(nameof(api));
        _config = config ?? throw new ArgumentNullException(nameof(config));
        _safety = safety ?? throw new ArgumentNullException(nameof(safety));
        _navigator = navigator ?? throw new ArgumentNullException(nameof(navigator));
        _mainThread = mainThread ?? throw new ArgumentNullException(nameof(mainThread));
        _clipboard = clipboard;
        _time = timeProvider ?? TimeProvider.System;
        ArgumentNullException.ThrowIfNull(messenger);
        messenger.Register<LetterSubmittedMessage>(this);
        messenger.Register<LetterDiscardedMessage>(this);
        messenger.Register<LetterboxLeftMessage>(this);
        messenger.Register<ConsentRenewedMessage>(this);
        Moods = [.. MoodKeys.Select(m => new OptionItem<string>(i18n, m.Id, m.Key))];
        SelectedMood = Moods[0];
        Prompts = [.. new[] { LocaleKeys.WritePrompt1, LocaleKeys.WritePrompt2, LocaleKeys.WritePrompt3, LocaleKeys.WritePrompt4 }
            .Select(k => new OptionItem<string>(i18n, k, k))];
    }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CharacterCount), nameof(CounterText), nameof(CanReview), nameof(IsTooShort), nameof(LengthHint))]
    [NotifyCanExecuteChangedFor(nameof(ReviewCommand))]
    public partial string Text { get; set; } = string.Empty;

    /// <summary>UTF-16 code units, like the web's <c>value.length</c>.</summary>
    public int CharacterCount => Text.Trim().Length;

    public string LengthHint => LetterPresentation.LengthHint(I18n, _config, Text);

    public string OperatorTrust => LetterPresentation.Trust(I18n, _config);

    /// <summary>Who sees what is written, and, unless the server says that AI is off, that an AI company gets the masked
    /// text too.</summary>
    public string PrivacyAssuranceText => _config.MayUseAi
        ? T(LocaleKeys.WritePrivacyAssurance) + "\n" + T(LocaleKeys.WritePrivacyAssuranceAi)
        : T(LocaleKeys.WritePrivacyAssurance);

    [ObservableProperty]
    public partial bool ShowTrust { get; private set; }

    [RelayCommand]
    private void ToggleTrust() => ShowTrust = !ShowTrust;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSpamNotice))]
    public partial string? SpamNotice { get; private set; }

    public bool HasSpamNotice => SpamNotice is not null;

    [ObservableProperty]
    public partial string? CopyStatus { get; private set; }

    [RelayCommand]
    private async Task CopyOriginalAsync()
    {
        try
        {
            await _clipboard.SetTextAsync(Text);
            CopyStatus = T(LocaleKeys.WriteSpamClipboardCopied);
        }
        catch (Exception)
        {
            CopyStatus = T(LocaleKeys.WriteSpamDeviceFallback);
        }
    }

    public int MinLength => _config.LetterMin;

    public int MaxLength => _config.LetterMax;

    public string CounterText => F(LocaleKeys.WriteCounter, ("current", CharacterCount), ("min", MinLength));

    public bool IsTooShort => CharacterCount < MinLength;

    public bool CanReview => !IsTooShort && CharacterCount <= MaxLength && !IsBusy;

    // ---- safety preview (advisory; the server decides) ----

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(PiiLabelsText))]
    public partial IReadOnlyList<string> PiiLabelKeys { get; private set; } = [];

    public string PiiLabelsText => string.Join(", ", PiiLabelKeys.Select(T));

    [ObservableProperty]
    public partial bool ShowPiiWarning { get; private set; }

    [ObservableProperty]
    public partial bool ShowCrisisWarning { get; private set; }

    [ObservableProperty]
    public partial bool ShowSensitiveWarning { get; private set; }

    [ObservableProperty]
    public partial bool HasSafetyNotes { get; private set; }

    // ---- writing sparks ----

    public bool SparksEnabled => _config.WritingSparksEnabled;

    public IReadOnlyList<OptionItem<string>> Moods { get; }

    public IReadOnlyList<OptionItem<string>> Prompts { get; }

    [ObservableProperty]
    public partial OptionItem<string> SelectedMood { get; set; }

    public ObservableCollection<SparkItem> Sparks { get; } = [];

    [ObservableProperty]
    public partial IReadOnlyList<string> SuggestedTags { get; private set; } = [];

    [ObservableProperty]
    public partial bool IsLoadingSparks { get; private set; }

    /// <summary>Said beside the button when a fetch brought no first lines (AI off, failing or out of ideas), else
    /// <c>null</c>: a press must not end in silence.</summary>
    public string? SparksStatus => HasNoSparks ? T(LocaleKeys.WriteAiSparksNone) : null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(SparksStatus))]
    public partial bool HasNoSparks { get; private set; }

    public override async Task OnAppearingAsync()
    {
        await _config.GetAsync();
        OnPropertyChanged(nameof(OperatorTrust));
        OnPropertyChanged(nameof(PrivacyAssuranceText));
        OnPropertyChanged(nameof(LengthHint));
        OnPropertyChanged(nameof(MaxLength));
        OnPropertyChanged(nameof(IsTooShort));
        ReviewCommand.NotifyCanExecuteChanged();
        OnPropertyChanged(nameof(SparksEnabled));
        OnPropertyChanged(nameof(MinLength));
        OnPropertyChanged(nameof(CounterText));
        OnPropertyChanged(nameof(CanReview));
    }

    public override void OnDisappearing()
    {
        if (_debounce is null)
        {
            return;
        }
        // The last words typed are looked at now, not dropped: the letter comes back with its note.
        _debounce.Dispose();
        _debounce = null;
        AssessNow();
    }

    partial void OnTextChanged(string value)
    {
        SpamNotice = CopyStatus = null;
        _debounce?.Dispose();
        _debounce = _time.CreateTimer(_ => _mainThread.BeginInvoke(AssessNow), null, SafetyDebounce, Timeout.InfiniteTimeSpan);
    }

    partial void OnSelectedMoodChanged(OptionItem<string> value)
    {
        foreach (var mood in Moods)
        {
            mood.IsSelected = ReferenceEquals(mood, value);
        }
    }

    protected override void OnPropertyChanged(System.ComponentModel.PropertyChangedEventArgs e)
    {
        base.OnPropertyChanged(e);
        if (e.PropertyName == nameof(IsBusy))
        {
            OnPropertyChanged(nameof(CanReview));
            ReviewCommand.NotifyCanExecuteChanged();
        }
    }

    /// <summary>Runs the on-device preview for the current text.</summary>
    public void AssessNow()
    {
        if (string.IsNullOrWhiteSpace(Text))
        {
            PiiLabelKeys = [];
            ShowPiiWarning = ShowCrisisWarning = ShowSensitiveWarning = HasSafetyNotes = false;
            return;
        }
        var assessment = _safety.Assess(LineEnds.Unix(Text), I18n.CurrentLocale);
        PiiLabelKeys = assessment.PiiLabelKeys;
        ShowPiiWarning = assessment.HasPii;
        ShowCrisisWarning = assessment.IsCrisis;
        ShowSensitiveWarning = !assessment.IsCrisis && assessment.Risk == RiskLevel.Sensitive;
        HasSafetyNotes = ShowPiiWarning || ShowCrisisWarning || ShowSensitiveWarning;
    }

    [RelayCommand]
    private void InsertPrompt(OptionItem<string>? prompt)
    {
        if (prompt is not null)
        {
            Insert(prompt.Label);
        }
    }

    [RelayCommand]
    private void SelectMood(OptionItem<string>? mood)
    {
        if (mood is not null)
        {
            SelectedMood = mood;
        }
    }

    /// <summary>Fetches sparks for the selected mood; when none come, old sparks stay and <see cref="SparksStatus"/> says
    /// so (as on the web).</summary>
    [RelayCommand]
    private async Task GetSparksAsync()
    {
        if (IsLoadingSparks)
        {
            return;
        }
        IsLoadingSparks = true;
        HasNoSparks = false;
        var came = false;
        try
        {
            var response = await _api.GetWritingSparksAsync(new WritingSparksRequest
            {
                Language = I18n.CurrentLocale,
                Mood = SelectedMood.Value,
            });
            Sparks.Clear();
            foreach (var spark in response.Sparks)
            {
                Sparks.Add(new SparkItem(spark.Id, spark.Text, spark.Prompt));
            }
            SuggestedTags = [.. response.SuggestedEmotionTags.Select(I18n.FormatTag)];
            came = Sparks.Count > 0;
        }
        catch (ApiException)
        {
        }
        catch (InvalidOperationException)
        {
        }
        finally
        {
            HasNoSparks = !came;
            IsLoadingSparks = false;
        }
    }

    [RelayCommand]
    private void InsertSpark(SparkItem? spark)
    {
        if (spark is not null)
        {
            Insert(spark.Text);
        }
    }

    [RelayCommand(CanExecute = nameof(CanReview))]
    private async Task ReviewAsync()
    {
        if (!CanReview) return;
        var submitted = Text;
        var left = _left;
        SpamNotice = null;
        AssessNow();
        LetterDraft? draft = null;
        await RunAsync(async () => draft = await _api.PreviewLetterAsync(new PreviewRequest
        {
            RawText = LineEnds.Unix(submitted),
            Language = I18n.CurrentLocale,
        }), ex =>
        {
            if (ex.Code != ErrorCode.SpamDetected) return false;
            SpamNotice = T(ex.Fields.FirstOrDefault()?.Code switch
            {
                "spam_links" => LocaleKeys.WriteSpamReasonLinks,
                "spam_repetitive" => LocaleKeys.WriteSpamReasonRepetitive,
                "spam_duplicate" => LocaleKeys.WriteSpamReasonDuplicate,
                "spam_ai" => LocaleKeys.WriteSpamReasonAi,
                _ => LocaleKeys.WriteSpamReasonGeneric,
            });
            return true;
        });
        if (HasSpamNotice && Text == submitted) await CopyOriginalAsync();
        if (draft is not null && left == _left)
        {
            await _navigator.GoToAsync(AppRoutes.Review, new Dictionary<string, object> { [NavParams.Draft] = draft });
        }
    }

    [RelayCommand]
    private Task OpenExitAsync() => _navigator.GoToAsync(AppRoutes.Exit);

    public void Receive(LetterSubmittedMessage message) => Clear();

    public void Receive(LetterDiscardedMessage message) => Clear();

    public void Receive(ConsentRenewedMessage message) => DropConsentError();

    public void Receive(LetterboxLeftMessage message)
    {
        _left++;
        Clear();
    }

    private void Clear()
    {
        Text = string.Empty;
        SpamNotice = null;
        CopyStatus = null;
        Sparks.Clear();
        SuggestedTags = [];
        HasNoSparks = false;
        AssessNow();
    }

    private void Insert(string snippet)
    {
        Text = string.IsNullOrWhiteSpace(Text) ? snippet + " " : Text.TrimEnd() + "\n" + snippet + " ";
    }
}
