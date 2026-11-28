using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Hz46.WinUI.Controls;

/// <summary>
/// Gives a button whose content is plain text a wrapping text template, so a long label (a large text size, a narrow
/// window, a long translation) breaks onto a second line instead of being cut off: the Fluent button template shows
/// string content on a single line. Other content (icons, panels) keeps its own presentation. The app's button styles
/// set this as their ContentTemplateSelector (Themes/Styles.xaml); the button's accessible name still comes from its
/// text.
/// </summary>
public sealed partial class WrappingTextSelector : DataTemplateSelector
{
    /// <summary>The template for text content (a wrapping TextBlock bound to the content).</summary>
    public DataTemplate? TextTemplate { get; set; }

    protected override DataTemplate? SelectTemplateCore(object item) => item is string ? TextTemplate : null;

    protected override DataTemplate? SelectTemplateCore(object item, DependencyObject container) => SelectTemplateCore(item);
}
