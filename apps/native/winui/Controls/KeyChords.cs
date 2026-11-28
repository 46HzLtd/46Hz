using Microsoft.UI.Input;
using Microsoft.UI.Xaml.Input;
using Windows.System;
using Windows.UI.Core;

namespace Hz46.WinUI.Controls;

/// <summary>Key chords the editors handle themselves, because the control under the caret consumes the key.</summary>
public static class KeyChords
{
    /// <summary>Ctrl+Enter: review or submit from a multi-line box, which takes a bare Enter as a new line.</summary>
    public static bool IsControlEnter(KeyRoutedEventArgs e)
    {
        ArgumentNullException.ThrowIfNull(e);
        return e.Key == VirtualKey.Enter
            && InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Control).HasFlag(CoreVirtualKeyStates.Down);
    }
}
