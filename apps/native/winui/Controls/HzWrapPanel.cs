using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;

namespace Hz46.WinUI.Controls;

/// <summary>
/// Lays its children out left to right and starts a new line when the next one does not fit, so a row of buttons
/// never clips its last button in a narrow window or at a large text size (the toolkit's WrapPanel lives in a
/// package this app does not reference). Collapsed children take no space. Tab order is the child order.
/// </summary>
public sealed partial class HzWrapPanel : Panel
{
    public static readonly DependencyProperty HorizontalSpacingProperty = DependencyProperty.Register(
        nameof(HorizontalSpacing), typeof(double), typeof(HzWrapPanel), new PropertyMetadata(8d, OnSpacingChanged));

    public static readonly DependencyProperty VerticalSpacingProperty = DependencyProperty.Register(
        nameof(VerticalSpacing), typeof(double), typeof(HzWrapPanel), new PropertyMetadata(8d, OnSpacingChanged));

    /// <summary>Space between two children on a line (DIP).</summary>
    public double HorizontalSpacing
    {
        get => (double)GetValue(HorizontalSpacingProperty);
        set => SetValue(HorizontalSpacingProperty, value);
    }

    /// <summary>Space between two lines (DIP).</summary>
    public double VerticalSpacing
    {
        get => (double)GetValue(VerticalSpacingProperty);
        set => SetValue(VerticalSpacingProperty, value);
    }

    private static void OnSpacingChanged(DependencyObject d, DependencyPropertyChangedEventArgs e) => ((HzWrapPanel)d).InvalidateMeasure();

    protected override Size MeasureOverride(Size availableSize)
    {
        var childLimit = new Size(availableSize.Width, double.PositiveInfinity);
        foreach (var child in Children)
        {
            child.Measure(childLimit);
        }
        return Flow(availableSize.Width, arrange: false);
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        Flow(finalSize.Width, arrange: true);
        return finalSize;
    }

    /// <summary>Places the visible children line by line; returns the size they need.</summary>
    private Size Flow(double width, bool arrange)
    {
        double x = 0, y = 0, lineHeight = 0, widest = 0;
        var lineStart = 0;
        for (var i = 0; i < Children.Count; i++)
        {
            var size = Children[i].DesiredSize;
            if (Children[i].Visibility == Visibility.Collapsed)
            {
                continue;
            }
            if (x > 0 && x + HorizontalSpacing + size.Width > width)
            {
                if (arrange)
                {
                    ArrangeLine(lineStart, i, y, lineHeight);
                }
                widest = Math.Max(widest, x);
                y += lineHeight + VerticalSpacing;
                x = 0;
                lineHeight = 0;
                lineStart = i;
            }
            x += (x > 0 ? HorizontalSpacing : 0) + size.Width;
            lineHeight = Math.Max(lineHeight, size.Height);
        }
        if (arrange)
        {
            ArrangeLine(lineStart, Children.Count, y, lineHeight);
        }
        widest = Math.Max(widest, x);
        return new Size(double.IsInfinity(width) ? widest : Math.Min(widest, width), y + lineHeight);
    }

    /// <summary>Arranges children [start, end) on one line, each at its desired width and the line's height.</summary>
    private void ArrangeLine(int start, int end, double y, double lineHeight)
    {
        double x = 0;
        for (var i = start; i < end; i++)
        {
            var child = Children[i];
            if (child.Visibility == Visibility.Collapsed)
            {
                continue;
            }
            var size = child.DesiredSize;
            child.Arrange(new Rect(x, y, size.Width, lineHeight));
            x += size.Width + HorizontalSpacing;
        }
    }
}
