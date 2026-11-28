namespace Hz46.WinUI.Services;

/// <summary>A rectangle in physical pixels: a window's outer bounds or a display's work area.</summary>
internal readonly record struct PixelRect(int X, int Y, int Width, int Height)
{
    public int Right => X + Width;

    public int Bottom => Y + Height;

    public long Area => Width > 0 && Height > 0 ? (long)Width * Height : 0;

    /// <summary>The area <paramref name="other"/> shares with this rectangle.</summary>
    public long Overlap(PixelRect other)
    {
        long width = Math.Min(Right, other.Right) - Math.Max(X, other.X);
        long height = Math.Min(Bottom, other.Bottom) - Math.Max(Y, other.Y);
        return width > 0 && height > 0 ? width * height : 0;
    }

    /// <summary>The squared gap between the two rectangles (0 when they touch or overlap).</summary>
    public long GapSquared(PixelRect other)
    {
        long dx = Math.Max(0, Math.Max(other.X - Right, X - other.Right));
        long dy = Math.Max(0, Math.Max(other.Y - Bottom, Y - other.Bottom));
        return dx * dx + dy * dy;
    }
}

/// <summary>
/// Where the window opens: the bounds saved by the last session, kept on the display they mostly lie on, else the
/// default size centred on a work area. Pure arithmetic over physical pixels (the unit the bounds are saved in), so the
/// tests check it without a display; the window passes in the work areas of the displays it finds.
/// </summary>
internal static class WindowPlacement
{
    /// <summary>
    /// Less than this share of the saved window would show on the displays (a display that is gone, a resolution that
    /// shrank): the default placement instead of pushing a mostly hidden window into a corner.
    /// </summary>
    public const double MinimumVisibleShare = 0.5;

    /// <summary>The default size takes at most this share of the work area's width and height.</summary>
    public const double DefaultMaximumShare = 0.92;

    /// <summary>
    /// The saved bounds made to fit the display that shows most of them (else the nearest one): no larger than its work
    /// area and moved fully inside it, title bar included. <c>null</c> when less than
    /// <see cref="MinimumVisibleShare"/> of the window would show, or there is no display. The window's minimum size
    /// (<paramref name="minimumWidth"/> x <paramref name="minimumHeight"/>, which Windows enforces after the move) counts
    /// in the fit: bounds saved at a lower display scale would otherwise grow past the work area.
    /// </summary>
    public static PixelRect? Restore(PixelRect saved, IReadOnlyList<PixelRect> workAreas, int minimumWidth = 0, int minimumHeight = 0)
    {
        ArgumentNullException.ThrowIfNull(workAreas);
        if (saved.Area == 0)
        {
            return null;
        }
        PixelRect? best = null;
        long bestOverlap = -1;
        long bestGap = long.MaxValue;
        long shown = 0;
        foreach (var work in workAreas)
        {
            if (work.Area == 0)
            {
                continue;
            }
            var overlap = saved.Overlap(work);
            var gap = saved.GapSquared(work);
            shown += overlap;
            if (overlap > bestOverlap || (overlap == bestOverlap && gap < bestGap))
            {
                best = work;
                bestOverlap = overlap;
                bestGap = gap;
            }
        }
        if (best is not { } area)
        {
            return null;
        }
        // A window larger than the display counts as fully shown when it covers the display: it is shrunk to fit.
        if (shown < MinimumVisibleShare * Math.Min(saved.Area, area.Area))
        {
            return null;
        }
        var width = Math.Min(Math.Max(saved.Width, minimumWidth), area.Width);
        var height = Math.Min(Math.Max(saved.Height, minimumHeight), area.Height);
        var x = Math.Clamp(saved.X, area.X, area.Right - width);
        var y = Math.Clamp(saved.Y, area.Y, area.Bottom - height);
        return new PixelRect(x, y, width, height);
    }

    /// <summary>The preferred size (at most <see cref="DefaultMaximumShare"/> of the work area) centred on it.</summary>
    public static PixelRect Centered(PixelRect workArea, int preferredWidth, int preferredHeight)
    {
        var width = Math.Max(1, Math.Min(preferredWidth, (int)(workArea.Width * DefaultMaximumShare)));
        var height = Math.Max(1, Math.Min(preferredHeight, (int)(workArea.Height * DefaultMaximumShare)));
        return new PixelRect(workArea.X + (workArea.Width - width) / 2, workArea.Y + (workArea.Height - height) / 2, width, height);
    }
}
