using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using Windows.UI.Text;
using Windows.UI.ViewManagement;

namespace Hz46.WinUI.Controls;

/// <summary>
/// Renders a letter comparison (<see cref="DiffSegment"/> runs from <see cref="TextDiff"/>) into a RichTextBlock:
/// removed runs struck through, added runs underlined, both in the letter's semibold face and, outside high contrast,
/// the accent text colour. Used by the letter detail and the review before sending.
/// </summary>
public static class DiffText
{
    /// <param name="target">The block to fill (its style gives the letter face and leading).</param>
    /// <param name="segments">The runs of one side of the comparison.</param>
    /// <param name="changedInk">The brush for changed runs; <c>null</c> keeps the text colour (high contrast marks
    /// changes by decoration alone).</param>
    public static void Fill(RichTextBlock target, IReadOnlyList<DiffSegment> segments, Brush? changedInk)
    {
        ArgumentNullException.ThrowIfNull(target);
        ArgumentNullException.ThrowIfNull(segments);
        var strong = (FontFamily)Application.Current.Resources["HzLetterStrongFontFamily"];
        var paragraph = new Paragraph();
        foreach (var segment in segments)
        {
            var run = new Run { Text = segment.Text };
            if (segment.IsChanged)
            {
                run.FontFamily = strong;
                run.TextDecorations = segment.Kind == DiffKind.Removed ? TextDecorations.Strikethrough : TextDecorations.Underline;
                if (changedInk is not null)
                {
                    run.Foreground = changedInk;
                }
            }
            paragraph.Inlines.Add(run);
        }
        target.Blocks.Clear();
        target.Blocks.Add(paragraph);
    }

    /// <summary>The ink for changed runs: <paramref name="accent"/>, or none while a high-contrast theme is on.</summary>
    public static Brush? ChangedInk(Brush accent) => new AccessibilitySettings().HighContrast ? null : accent;
}
