using System.ComponentModel;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Controls;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace Hz46.WinUI.Views;

/// <summary>
/// Write (section <c>write</c>, design spec 8.3.7 (7)). The view model is Hz46.Core's <see cref="WriteLetterViewModel"/>;
/// this page adds the two-column layout, the mood choice kept in step with the view model, the item buttons, and keeps
/// screen-reader announcements and keyboard focus in step with the safety preview and the writing sparks.
/// </summary>
public sealed partial class WriteLetterPage : HzPage
{
    /// <summary>Content width from which the helper panel (<see cref="HelperWidth"/>) sits beside the editor.</summary>
    private const double TwoColumnMinWidth = 860;

    private const double HelperWidth = 340;

    /// <summary>Safety notes that appeared while the preview was already open, read out together.</summary>
    private readonly List<string> _newSafetyNotes = [];

    private bool _syncing;

    /// <summary>The first spark shown when a fetch started: a failed fetch keeps the old sparks, which are not new.</summary>
    private SparkItem? _firstSparkBeforeFetch;

    public WriteLetterPage()
    {
        Target = Vm;
        InitializeComponent();
        Vm.PropertyChanged += Vm_PropertyChanged;
    }

    public WriteLetterViewModel Vm { get; } = App.GetService<WriteLetterViewModel>();

    public static Visibility HasItems(IReadOnlyList<string>? items) =>
        items is { Count: > 0 } ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>The safety preview's message: the notes that apply, one per line.</summary>
    public static string SafetyNotesText(bool pii, string? piiFound, string? piiLabels, bool sensitive, string? sensitiveNote,
        bool crisis, string? crisisNote)
    {
        var lines = new List<string>(4);
        void Add(bool shown, string? line)
        {
            if (shown && !string.IsNullOrEmpty(line))
            {
                lines.Add(line);
            }
        }
        Add(pii, piiFound);
        Add(pii, piiLabels);
        Add(sensitive, sensitiveNote);
        Add(crisis, crisisNote);
        return string.Join('\n', lines);
    }

    /// <summary>Ctrl+Enter in the editor reviews the letter. The multi-line box takes Enter itself (a new line) before
    /// the button's accelerator could see it, so the editor forwards the chord.</summary>
    private void LetterBox_PreviewKeyDown(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        if (KeyChords.IsControlEnter(e))
        {
            e.Handled = true;
            Run(Vm.ReviewCommand, null);
        }
    }

    /// <summary>Ctrl+Enter elsewhere on the page.</summary>
    private void Review_Invoked(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args) => RunShortcut(args, Vm.ReviewCommand);

    private void RootGrid_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        var twoColumns = e.NewSize.Width >= TwoColumnMinWidth;
        HelperColumn.Width = twoColumns ? new GridLength(HelperWidth) : new GridLength(0);
        // The spacing stays even beside a zero-width column: one column takes the whole width.
        RootGrid.ColumnSpacing = twoColumns ? 24 : 0;
        Grid.SetColumn(HelperPanel, twoColumns ? 1 : 0);
        Grid.SetRow(HelperPanel, twoColumns ? 1 : 2);
    }

    /// <summary>Follows the mood, announces a safety note that appears while the preview is open (the preview sets its
    /// flags before HasSafetyNotes, so a true HasSafetyNotes here means the InfoBar was already open and will not read
    /// its message out again), and announces a sparks fetch and moves focus to its result.</summary>
    private void Vm_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(WriteLetterViewModel.SelectedMood):
                ShowMood();
                break;
            case nameof(WriteLetterViewModel.ShowPiiWarning) when Vm.ShowPiiWarning && Vm.HasSafetyNotes:
                AnnounceSafetyNote($"{Strings.SafetyPreviewPiiFound} {Vm.PiiLabelsText}");
                break;
            case nameof(WriteLetterViewModel.ShowSensitiveWarning) when Vm.ShowSensitiveWarning && Vm.HasSafetyNotes:
                AnnounceSafetyNote(Strings.SafetyPreviewSensitive);
                break;
            case nameof(WriteLetterViewModel.ShowCrisisWarning) when Vm.ShowCrisisWarning && Vm.HasSafetyNotes:
                AnnounceSafetyNote(Strings.SafetyPreviewCrisis);
                break;
            case nameof(WriteLetterViewModel.IsLoadingSparks) when Vm.IsLoadingSparks:
                _firstSparkBeforeFetch = Vm.Sparks.Count > 0 ? Vm.Sparks[0] : null;
                AnnounceWhenShown(SparksLoadingText);
                break;
            case nameof(WriteLetterViewModel.IsLoadingSparks):
                if (Vm.SparksStatus is { } status)
                {
                    Say(status);
                }
                // New sparks: on to the first one, unless the user went elsewhere (the letter box) while they loaded.
                if (Vm.Sparks.Count > 0 && !ReferenceEquals(Vm.Sparks[0], _firstSparkBeforeFetch) && FocusIsAtSparks())
                {
                    FocusKeeper.Release(GetSparksButton);
                    MoveFocusSoon(FirstSparkButton());
                }
                _firstSparkBeforeFetch = null;
                break;
        }
    }

    // ---- safety preview ----

    /// <summary>Queues a note for announcement; one assessment can add two notes, which are read out together.</summary>
    private void AnnounceSafetyNote(string note)
    {
        _newSafetyNotes.Add(note);
        if (_newSafetyNotes.Count > 1)
        {
            return;
        }
        DispatcherQueue.TryEnqueue(() =>
        {
            var text = string.Join(' ', _newSafetyNotes);
            _newSafetyNotes.Clear();
            Say(text);
        });
    }

    // ---- writing sparks: the mood ----

    private void ShowMood()
    {
        _syncing = true;
        try
        {
            MoodChoices.SelectedItem = Vm.SelectedMood;
        }
        finally
        {
            _syncing = false;
        }
    }

    private void MoodChoices_Loaded(object sender, RoutedEventArgs e) => ShowMood();

    private void MoodChoices_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncing && MoodChoices.SelectedItem is OptionItem<string> mood && !ReferenceEquals(mood, Vm.SelectedMood))
        {
            Vm.SelectMoodCommand.Execute(mood);
        }
    }

    // ---- writing sparks: fetching ----

    /// <summary>
    /// Whether focus is still where pressing Get Sparks left it: on the button, or where the busy button handed it (the
    /// mood choices before it) with no key or click there since, or nowhere. Arrowing to another mood while the sparks
    /// load counts as having moved on, so focus is not pulled to the first spark, where the next Space would insert it.
    /// Asked while the command still runs (IsLoadingSparks turns false inside it), when the focus keeper still knows.
    /// </summary>
    private bool FocusIsAtSparks() => IsLoaded && (HasFocusWithin(GetSparksButton) || FocusKeeper.IsUntouched(GetSparksButton));

    /// <summary>The first spark's insert button (the item template is a card whose panel holds it), created if the
    /// repeater has not laid the new sparks out yet.</summary>
    private Button? FirstSparkButton() =>
        SparksRepeater.GetOrCreateElement(0) is Border { Child: Panel panel } ? panel.Children.OfType<Button>().FirstOrDefault() : null;

    // ---- item buttons ----

    private void InsertPrompt_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is OptionItem<string> prompt)
        {
            Run(Vm.InsertPromptCommand, prompt);
            FocusLetterEnd();
        }
    }

    private void InsertSpark_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is SparkItem spark)
        {
            Run(Vm.InsertSparkCommand, spark);
            FocusLetterEnd();
        }
    }

    /// <summary>Back to the letter with the caret after the inserted text, where the writer goes on.</summary>
    private void FocusLetterEnd()
    {
        LetterBox.Focus(FocusState.Programmatic);
        LetterBox.Select(LetterBox.Text.Length, 0);
    }
}
