using System.ComponentModel;
using Hz46.Core.Generated;
using Hz46.Core.ViewModels;
using Hz46.WinUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace Hz46.WinUI.Views;

/// <summary>
/// Reply composer (route <c>compose</c>, design spec 8.3.7 (10)). The view model is Hz46.Core's
/// <see cref="ReplyComposerViewModel"/> (the lease, its countdown and announcements, the coach); this page adds the
/// two-column layout, the item buttons, and keeping keyboard focus in step when the lease ends or the coach opens and
/// closes.
/// </summary>
public sealed partial class ReplyComposerPage : HzPage
{
    /// <summary>Content width from which the letter and the composition sit side by side.</summary>
    private const double TwoColumnMinWidth = 860;

    private bool _focusInCompose;
    private bool _focusInLeaseEnded;
    private bool _focusInCoach;

    public ReplyComposerPage()
    {
        Target = Vm;
        InitializeComponent();
        Vm.PropertyChanging += OnViewModelChanging;
        Vm.PropertyChanged += OnViewModelChanged;
        Unloaded += (_, _) =>
        {
            Vm.PropertyChanging -= OnViewModelChanging;
            Vm.PropertyChanged -= OnViewModelChanged;
            Vm.Dispose();
        };
    }

    public ReplyComposerViewModel Vm { get; } = App.GetService<ReplyComposerViewModel>();

    public static Visibility HasLetter(ClaimLetter? letter) => letter is null ? Visibility.Collapsed : Visibility.Visible;

    /// <summary>The share of the lease still left, in percent.</summary>
    public static double LeaseProgress(long remainingSeconds, int leaseMinutes) =>
        leaseMinutes <= 0 ? 0 : Math.Clamp(remainingSeconds * 100.0 / (leaseMinutes * 60.0), 0, 100);

    /// <summary>One tone meter (0 empathy, 1 gentleness, 2 non-judgmental) in percent; the server sends 0–1 or 0–100.</summary>
    public static double Metric(ToneMetrics? metrics, int which)
    {
        if (metrics is null)
        {
            return 0;
        }
        var value = which switch
        {
            0 => metrics.Empathy,
            1 => metrics.Gentleness,
            _ => metrics.NonJudgmental,
        };
        return Math.Clamp(value <= 1 ? value * 100 : value, 0, 100);
    }

    /// <summary>Notes, before a change hides or replaces a part of the page, whether that part holds keyboard focus.</summary>
    private void OnViewModelChanging(object? sender, PropertyChangingEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(ReplyComposerViewModel.State):
                _focusInCompose = HasFocusWithin(ComposePanel);
                // Open the letter again disables itself while it runs, so focus has usually left the bar by the time
                // the claim answers: a running reclaim counts as focus in the bar if the user left focus where it went.
                _focusInLeaseEnded = HasFocusWithin(LeaseEndedBar) || (Vm.ReclaimCommand.IsRunning && FocusKeeper.IsUntouched(ReclaimButton));
                break;
            case nameof(ReplyComposerViewModel.IsCoachOpen):
                _focusInCoach = HasFocusWithin(CoachCard) || HasFocusWithin(FinalReplyCard);
                break;
        }
    }

    private void OnViewModelChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(ReplyComposerViewModel.State) when (Vm.IsLeaseEnded ? _focusInCompose : _focusInLeaseEnded):
                // The lease ended while the user was writing: to Open the letter again. Reclaiming went through: back to
                // the reply (the draft is kept), or to the way on that another outcome shows.
                FocusKeeper.Release(ReclaimButton);
                MoveFocusSoon(ActionFor(Vm.State));
                break;
            case nameof(ReplyComposerViewModel.IsCoachOpen) when Vm.IsCoachOpen:
                // The coach's results open below the draft: focus goes to the first reframing (else the card's Close),
                // which also brings the card into view. The list was just filled, so its first item is looked up once
                // the card shows. Not if the user went on while the coach ran: the editor stays editable, and moving
                // focus out of it mid-word would send the next Space to "apply", replacing the final text.
                if (FocusStillAtCoach())
                {
                    FocusKeeper.Release(CoachButton);
                    DispatcherQueue.TryEnqueue(() => MoveFocusSoon(FirstReframingButton(), CoachCloseButton));
                }
                else
                {
                    Say(Strings.ReplyReframingTitle);
                }
                break;
            case nameof(ReplyComposerViewModel.IsCoachOpen) when _focusInCoach:
                // Close hid the card under the focus: back to the action that opened it.
                MoveFocusSoon(CoachButton, ReplyBox);
                break;
        }
    }

    /// <summary>
    /// Whether focus is still where pressing Coach left it: on Coach, or where the busy Coach button handed it (the
    /// editor) with no key or click there since (reading the draft with the arrow keys counts as having moved on).
    /// </summary>
    private bool FocusStillAtCoach() => HasFocusWithin(CoachButton) || FocusKeeper.IsUntouched(CoachButton);

    /// <summary>The control that carries on from <paramref name="state"/>: the editor, or the shown banner's button.</summary>
    private Control? ActionFor(ComposerState state) => state switch
    {
        ComposerState.Writing => ReplyBox,
        ComposerState.LeaseEnded => ReclaimButton,
        ComposerState.ReservedByOther => ReservedBackButton,
        ComposerState.TooManyHeld => HeldBackButton,
        ComposerState.AlreadyReplied => RepliedBackButton,
        ComposerState.ResonanceFull => FullBackButton,
        ComposerState.Unavailable => UnavailableBackButton,
        _ => null,
    };

    /// <summary>The first reframing's apply button, created if the list has not laid it out yet.</summary>
    private Button? FirstReframingButton() =>
        ReframingList.ItemsSourceView is { Count: > 0 } ? FindButton(ReframingList.GetOrCreateElement(0)) : null;

    private static Button? FindButton(DependencyObject? element)
    {
        if (element is Button button)
        {
            return button;
        }
        if (element is null)
        {
            return null;
        }
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(element); i++)
        {
            if (FindButton(VisualTreeHelper.GetChild(element, i)) is { } found)
            {
                return found;
            }
        }
        return null;
    }

    private void RootGrid_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        var twoColumns = e.NewSize.Width >= TwoColumnMinWidth;
        ComposeColumn.Width = twoColumns ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
        // The spacing stays even beside a zero-width column: one column takes the whole width.
        RootGrid.ColumnSpacing = twoColumns ? 24 : 0;
        Grid.SetColumn(ComposePanel, twoColumns ? 1 : 0);
        Grid.SetRow(ComposePanel, twoColumns ? 1 : 2);
    }

    private void ApplyReframing_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is ReframingItem reframing)
        {
            Run(Vm.ApplyReframingCommand, reframing);
        }
    }
}
