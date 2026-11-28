using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace Hz46.WinUI.Services;

/// <summary>
/// Keeps keyboard focus in place across the app's asynchronous commands. CommunityToolkit's async commands disable
/// their button while they run, and WinUI then moves focus away from it, usually to the title bar: a keyboard or
/// screen-reader user pressing Refresh, Start or Save lost their place. When the button is enabled again and focus has
/// not moved on since, the button gets it back. <see cref="DialogService"/> uses the same rule for the button that
/// opened a dialog.
/// </summary>
public static class FocusKeeper
{
    /// <summary>Long enough for a slow request; after that the user has surely moved on.</summary>
    private const long WaitMilliseconds = 30_000;

    /// <summary>The returns still waiting for their button to be enabled: where focus went, and whether the user used it.</summary>
    private static readonly System.Runtime.CompilerServices.ConditionalWeakTable<Control, Pending> Pendings = new();

    /// <summary>A return waiting for its button: the element focus went to, watched for the user using it.</summary>
    private sealed class Pending
    {
        private readonly KeyEventHandler _onKey;
        private readonly PointerEventHandler _onPointer;
        private readonly TextChangedEventHandler _onText;
        private readonly RoutedEventHandler _onPassword;
        private readonly TypedEventHandler<UIElement, LosingFocusEventArgs> _onLosing;
        private UIElement? _watched;

        public Pending(DependencyObject? landedOn)
        {
            _onKey = (_, _) => UserActed = true;
            _onPointer = (_, _) => UserActed = true;
            _onText = (_, _) => UserActed = true;
            _onPassword = (_, _) => UserActed = true;
            _onLosing = (_, _) => UserActed = true;
            LandOn(landedOn);
        }

        public DependencyObject? LandedOn { get; private set; }

        /// <summary>The user typed or clicked in the element focus went to, or focus left it: the return is off.</summary>
        public bool UserActed { get; set; }

        /// <summary>The return is over (the button was enabled again, unloaded, or a newer request replaced it).</summary>
        public bool Ended { get; private set; }

        /// <summary>Ends the return: set by <see cref="Return"/> (removes its handlers on the button).</summary>
        public Action? End { get; set; }

        /// <summary>Stops following where the focus change lands (set by <see cref="Track"/>).</summary>
        public Action? Untrack { get; set; }

        /// <summary>Marks the return as over and drops every handler it holds.</summary>
        public void Finish()
        {
            Ended = true;
            Untrack?.Invoke();
            Untrack = null;
            StopWatching();
        }

        /// <summary>Records where focus went and watches that element (not the title bar, which lives as long as the
        /// app and counts as lost focus).</summary>
        public void LandOn(DependencyObject? element)
        {
            if (Ended)
            {
                return;
            }
            StopWatching();
            LandedOn = element;
            _watched = element is UIElement watched && !IsInTitleBar(watched) ? watched : null;
            if (_watched is null)
            {
                return;
            }
            // handledEventsToo: a text box handles the keys typed into it.
            _watched.AddHandler(UIElement.KeyDownEvent, _onKey, true);
            _watched.AddHandler(UIElement.PointerPressedEvent, _onPointer, true);
            // Focus leaving the element (the user tabbing on, or the page moving it) ends the return as well.
            _watched.LosingFocus += _onLosing;
            // Text can also arrive with no key event on the box (an IME's composition, a paste from the context menu).
            switch (_watched)
            {
                case TextBox box:
                    box.TextChanged += _onText;
                    break;
                case PasswordBox box:
                    box.PasswordChanged += _onPassword;
                    break;
            }
        }

        public void StopWatching()
        {
            if (_watched is null)
            {
                return;
            }
            _watched.RemoveHandler(UIElement.KeyDownEvent, _onKey);
            _watched.RemoveHandler(UIElement.PointerPressedEvent, _onPointer);
            _watched.LosingFocus -= _onLosing;
            switch (_watched)
            {
                case TextBox box:
                    box.TextChanged -= _onText;
                    break;
                case PasswordBox box:
                    box.PasswordChanged -= _onPassword;
                    break;
            }
            _watched = null;
        }
    }

    /// <summary>
    /// Whether the user has left focus where it went when <paramref name="control"/> was disabled by its running command:
    /// still on that element and unused, or nowhere. A page that moves focus when the command's work is done (the coach's
    /// results, the expanded letter, the reloaded list) asks this first, while the command is still running (before the
    /// button is enabled again, which ends the watch), so it never pulls focus away from where the user went: the title
    /// bar (Back, EXIT) counts as a place the user went, unless that is where focus was put.
    /// </summary>
    public static bool IsUntouched(Control control)
    {
        ArgumentNullException.ThrowIfNull(control);
        if (control.XamlRoot is not { } root || FocusManager.GetFocusedElement(root) is not DependencyObject focused)
        {
            return true;
        }
        return Pendings.TryGetValue(control, out var pending) && !pending.UserActed && ReferenceEquals(focused, pending.LandedOn);
    }

    /// <summary>
    /// Cancels the return to <paramref name="control"/>: the page moves focus on itself (to the coach's results, the new
    /// sparks). Otherwise the button, enabled again before the page's queued move ran, could take focus first, and focus
    /// would visit it on the way (read out, scrolled to).
    /// </summary>
    public static void Release(Control control)
    {
        ArgumentNullException.ThrowIfNull(control);
        if (Pendings.TryGetValue(control, out var pending))
        {
            pending.UserActed = true;
        }
    }

    /// <summary>Starts watching focus in the whole app (called once, by <see cref="MainWindow"/>).</summary>
    public static void Attach() => FocusManager.LosingFocus += OnLosingFocus;

    /// <summary>
    /// A focused button was disabled by its running command. WinUI moves focus on to the next tab stop, which is often
    /// the next action (Put back in the letterbox, Log out, Erase): one more Enter from a user who thinks the first did
    /// nothing would trigger it. Focus goes back instead, to the control before the button on the same page (usually the
    /// field the user just filled in), and returns to the button when it is enabled again.
    /// </summary>
    private static void OnLosingFocus(object? sender, LosingFocusEventArgs e)
    {
        if (e.OldFocusedElement is not Control { IsEnabled: false } control)
        {
            return;
        }
        // "Previous" from the first control of a page can wrap around to the page's last control: only a control that
        // really comes before the button counts, otherwise WinUI's own choice stands.
        if (PageOf(control) is { IsLoaded: true } page
            && PreviousOn(page) is { } previous
            && !ReferenceEquals(previous, control)
            && ComesBefore(page, previous, control)
            && e.TrySetNewFocusedElement(previous))
        {
            Track(Return(control, previous), e.CorrelationId);
            return;
        }
        Track(Return(control, e.NewFocusedElement), e.CorrelationId);
    }

    /// <summary>
    /// Records where this focus change (<paramref name="correlationId"/>) really ends: the element asked for can pass
    /// focus on while getting it (a RadioButtons group hands it to its selected button), and the watch must be on the
    /// element the user then has. Only this change's GotFocus counts, never a later one the user makes; the handler goes
    /// when it has been seen or when the return ends.
    /// </summary>
    private static void Track(Pending? pending, Guid correlationId)
    {
        if (pending is null)
        {
            return;
        }
        void OnGotFocus(object? sender, FocusManagerGotFocusEventArgs e)
        {
            if (e.CorrelationId != correlationId)
            {
                return;
            }
            FocusManager.GotFocus -= OnGotFocus;
            pending.Untrack = null;
            if (!pending.UserActed && !ReferenceEquals(e.NewFocusedElement, pending.LandedOn))
            {
                pending.LandOn(e.NewFocusedElement);
            }
        }
        FocusManager.GotFocus += OnGotFocus;
        pending.Untrack = () => FocusManager.GotFocus -= OnGotFocus;
    }

    /// <summary>Whether <paramref name="first"/> comes before <paramref name="second"/> in a depth-first walk of
    /// <paramref name="root"/> (the pages set no TabIndex, so this is their tab order).</summary>
    private static bool ComesBefore(DependencyObject root, DependencyObject first, DependencyObject second)
    {
        var stack = new Stack<DependencyObject>();
        stack.Push(root);
        while (stack.Count > 0)
        {
            var current = stack.Pop();
            if (ReferenceEquals(current, first))
            {
                return true;
            }
            if (ReferenceEquals(current, second))
            {
                return false;
            }
            for (var i = VisualTreeHelper.GetChildrenCount(current) - 1; i >= 0; i--)
            {
                stack.Push(VisualTreeHelper.GetChild(current, i));
            }
        }
        return false;
    }

    /// <summary>
    /// The focus candidate before the focused element on <paramref name="page"/>, or null when WinUI cannot search
    /// there. <c>FindNextElement</c> throws <see cref="ArgumentException"/> when the search root is not (or no longer)
    /// in the live tree, which happens while a page is replaced and its disabled button still holds focus: this handler
    /// runs for every focus change in the app, so that must end as "no candidate", never as a crash.
    /// </summary>
    private static DependencyObject? PreviousOn(Page page)
    {
        try
        {
            return FocusManager.FindNextElement(FocusNavigationDirection.Previous, new FindNextElementOptions { SearchRoot = page });
        }
        catch (ArgumentException)
        {
            return null;
        }
    }

    private static Page? PageOf(DependencyObject element)
    {
        for (var current = VisualTreeHelper.GetParent(element); current is not null; current = VisualTreeHelper.GetParent(current))
        {
            if (current is Page page and not Views.ShellPage)
            {
                return page;
            }
        }
        return null;
    }

    /// <summary>
    /// Gives <paramref name="control"/> focus back once it is enabled again, if focus is then nowhere, in the title bar,
    /// or still where WinUI put it (<paramref name="landedOn"/>) and the user has not used that element meanwhile. Focus
    /// is often sent back into the field before the button, and a user who goes on typing there (fixing the address a
    /// failed Add rejected, say) must not have focus pulled out mid-word, where the next Space would press the button.
    /// </summary>
    public static void ReturnWhenEnabled(Control? control, DependencyObject? landedOn = null) => _ = Return(control, landedOn);

    private static Pending? Return(Control? control, DependencyObject? landedOn)
    {
        if (control is null || control.IsEnabled)
        {
            return null;
        }
        // A second request for a button already waiting (the dialog service, after a confirm its command awaited)
        // replaces the first, which ends, and keeps knowing where focus went.
        if (Pendings.TryGetValue(control, out var waiting))
        {
            landedOn ??= waiting.LandedOn;
            waiting.End?.Invoke();
        }
        var requested = Environment.TickCount64;
        var pending = new Pending(landedOn);
        Pendings.AddOrUpdate(control, pending);

        void OnEnabledChanged(object sender, DependencyPropertyChangedEventArgs e)
        {
            if (!control.IsEnabled)
            {
                return;
            }
            StopWatching();
            if (pending.UserActed || !control.IsLoaded || Environment.TickCount64 - requested > WaitMilliseconds || control.XamlRoot is not { } root)
            {
                return;
            }
            var focused = FocusManager.GetFocusedElement(root) as DependencyObject;
            if (focused is null || ReferenceEquals(focused, pending.LandedOn) || IsInTitleBar(focused))
            {
                control.Focus(FocusState.Programmatic);
            }
        }

        void OnUnloaded(object sender, RoutedEventArgs e) => StopWatching();

        void StopWatching()
        {
            control.IsEnabledChanged -= OnEnabledChanged;
            control.Unloaded -= OnUnloaded;
            pending.Finish();
            if (Pendings.TryGetValue(control, out var current) && ReferenceEquals(current, pending))
            {
                Pendings.Remove(control);
            }
        }

        control.IsEnabledChanged += OnEnabledChanged;
        control.Unloaded += OnUnloaded;
        pending.End = StopWatching;
        return pending;
    }

    /// <summary>Whether <paramref name="element"/> is in the window's title bar (where WinUI puts a lost focus).</summary>
    public static bool IsInTitleBar(DependencyObject? element)
    {
        for (var current = element; current is not null; current = VisualTreeHelper.GetParent(current))
        {
            if (current is TitleBar)
            {
                return true;
            }
        }
        return false;
    }
}
