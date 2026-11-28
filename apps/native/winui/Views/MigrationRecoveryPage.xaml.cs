using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace Hz46.WinUI.Views;

/// <summary>Transfer-code recovery (route <c>recover</c>, pushed on onboarding).</summary>
public sealed partial class MigrationRecoveryPage : HzPage
{
    public MigrationRecoveryPage()
    {
        Target = Vm;
        InitializeComponent();
    }

    public MigrationRecoveryViewModel Vm { get; } = App.GetService<MigrationRecoveryViewModel>();

    /// <summary>Letters and digits before the caret in the text the user last typed (hyphens do not count).</summary>
    private int _codeCharsBeforeCaret;

    /// <summary>
    /// The view model formats the code as it is typed (XXXX-XXXX, a pasted 46HZ- prefix removed), and setting the
    /// formatted text moves the caret. Before each change, remember where the user's caret is in letters and digits, so
    /// an edit in the middle keeps its place instead of the caret jumping to the end. The formatted echo of a change is
    /// told apart by already being the view model's text.
    /// </summary>
    private void CodeBox_TextChanging(TextBox sender, TextBoxTextChangingEventArgs args)
    {
        if (!string.Equals(sender.Text, Vm.CodePart ?? string.Empty, StringComparison.Ordinal))
        {
            _codeCharsBeforeCaret = CountCodeChars(sender.Text, sender.SelectionStart);
        }
    }

    private void CodeBox_TextChanged(object sender, TextChangedEventArgs e) =>
        CodeBox.SelectionStart = IndexAfterCodeChars(CodeBox.Text, _codeCharsBeforeCaret);

    /// <summary>The characters the view model keeps: OnboardingViewModel.FormatCodePart upper-cases (invariant) and then
    /// keeps A–Z and 0–9, so a dropped character, a Hangul syllable from the IME say, does not shift the caret, and one
    /// that upper-cases into the range (ı to I) still counts.</summary>
    private static bool IsCodeChar(char c) => char.ToUpperInvariant(c) is >= 'A' and <= 'Z' or >= '0' and <= '9';

    private static int CountCodeChars(string text, int end)
    {
        var count = 0;
        for (var i = 0; i < Math.Min(end, text.Length); i++)
        {
            if (IsCodeChar(text[i]))
            {
                count++;
            }
        }
        return count;
    }

    private static int IndexAfterCodeChars(string text, int count)
    {
        if (count <= 0)
        {
            return 0;
        }
        for (var i = 0; i < text.Length; i++)
        {
            if (IsCodeChar(text[i]) && --count == 0)
            {
                return i + 1;
            }
        }
        return text.Length;
    }

    private void CodeBox_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter && Vm.RecoverCommand.CanExecute(null))
        {
            Vm.RecoverCommand.Execute(null);
            e.Handled = true;
        }
    }
}
