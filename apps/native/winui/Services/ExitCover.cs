using Hz46.WinUI.Views;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media.Animation;

namespace Hz46.WinUI.Services;

/// <summary>
/// EXIT laid over the screen someone was using. A frame that goes to another page drops the one it showed and makes it
/// anew on the way back, so a half-written reply or comment was gone once the helplines had been opened. Here the page
/// only hides: its text, caret, scroll position and reservation are there again when EXIT closes. The page's view model
/// is told that it is out of sight and back, as on Android, where a page under another one lives on too, and the page says
/// nothing until then (<see cref="HzPage.SayInFront"/>).
/// </summary>
internal sealed class ExitCover
{
    private readonly Frame _under;
    private readonly Frame _over;

    /// <summary>The control last used on the covered page: focus goes back to it.</summary>
    private WeakReference<Control>? _lastUsed;

    /// <param name="under">The frame whose page is covered.</param>
    /// <param name="over">The frame EXIT shows in, in the same place; collapsed while EXIT is closed.</param>
    public ExitCover(Frame under, Frame over)
    {
        _under = under;
        _over = over;
        _under.GotFocus += (_, e) => _lastUsed = e.OriginalSource is Control control ? new WeakReference<Control>(control) : null;
    }

    public bool IsOpen { get; private set; }

    /// <summary>The frame's own page, under EXIT while that is open.</summary>
    public HzPage? Covered => _under.Content as HzPage;

    /// <summary>The page the user sees in this place: EXIT, else the frame's own page.</summary>
    public Page? Page => (IsOpen ? _over : _under).Content as Page;

    /// <summary>The control last used on the frame's page, while it can still take focus.</summary>
    public Control? LastUsed => _lastUsed is not null && _lastUsed.TryGetTarget(out var control) && control.IsLoaded ? control : null;

    public void Open(IReadOnlyDictionary<string, object> parameters)
    {
        if (!IsOpen)
        {
            IsOpen = true;
            Covered?.Cover();
        }
        _over.Visibility = Visibility.Visible;
        _over.Navigate(typeof(ExitSupportPage), parameters, new DrillInNavigationTransitionInfo());
        _over.BackStack.Clear();
        _under.Visibility = Visibility.Collapsed;
    }

    /// <summary>Takes EXIT away.</summary>
    /// <param name="returning">The covered page is used again; <c>false</c> when its frame goes to another page now.</param>
    public void Close(bool returning)
    {
        if (!IsOpen)
        {
            return;
        }
        IsOpen = false;
        (_over.Content as HzPage)?.Leave();
        _under.Visibility = Visibility.Visible;
        _over.Visibility = Visibility.Collapsed;
        // The page unloads with it, which ends its breathing guide.
        _over.Content = null;
        if (returning)
        {
            // Laid out again, the page's controls can take focus.
            _under.UpdateLayout();
            Covered?.Uncover();
        }
    }
}
