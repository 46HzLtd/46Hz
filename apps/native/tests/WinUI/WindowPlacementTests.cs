using Hz46.WinUI.Services;

namespace Hz46.Tests.WinUI;

/// <summary>The WinUI window's restore placement (physical pixels).</summary>
public sealed class WindowPlacementTests
{
    /// <summary>A 1920 x 1080 display with the taskbar at the bottom.</summary>
    private static readonly PixelRect Primary = new(0, 0, 1920, 1032);

    /// <summary>A 2560 x 1440 display to the right of it, its taskbar at the top.</summary>
    private static readonly PixelRect Right = new(1920, 48, 2560, 1392);

    private static void AssertInside(PixelRect area, PixelRect rect)
    {
        Assert.InRange(rect.X, area.X, area.Right - rect.Width);
        Assert.InRange(rect.Y, area.Y, area.Bottom - rect.Height);
        Assert.True(rect.Width <= area.Width && rect.Height <= area.Height, $"{rect} is larger than {area}");
    }

    [Fact]
    public void Bounds_inside_a_display_are_kept()
    {
        var saved = new PixelRect(200, 100, 1200, 800);
        Assert.Equal(saved, WindowPlacement.Restore(saved, [Primary, Right]));
        var onRight = new PixelRect(2400, 300, 1600, 1000);
        Assert.Equal(onRight, WindowPlacement.Restore(onRight, [Primary, Right]));
        // Exactly the work area is inside it.
        Assert.Equal(Primary, WindowPlacement.Restore(Primary, [Primary]));
    }

    [Fact]
    public void Partly_off_screen_bounds_move_fully_inside()
    {
        // Three quarters on the right edge of a single display.
        var restored = WindowPlacement.Restore(new PixelRect(1020, 100, 1200, 800), [Primary]);
        Assert.Equal(new PixelRect(720, 100, 1200, 800), restored);

        // The title bar above the top of the display: it comes back to the top of the work area.
        restored = WindowPlacement.Restore(new PixelRect(300, -250, 1200, 800), [Primary]);
        Assert.Equal(new PixelRect(300, 0, 1200, 800), restored);

        // Below a top taskbar: the title bar is moved out from under it.
        restored = WindowPlacement.Restore(new PixelRect(2000, 10, 1200, 800), [Primary, Right]);
        Assert.Equal(new PixelRect(2000, 48, 1200, 800), restored);

        // Off the left and bottom edges.
        restored = WindowPlacement.Restore(new PixelRect(-200, 400, 1000, 800), [Primary]);
        Assert.NotNull(restored);
        AssertInside(Primary, restored.Value);
        Assert.Equal(new PixelRect(0, 232, 1000, 800), restored);
    }

    [Fact]
    public void Oversized_bounds_shrink_to_the_work_area()
    {
        // Saved on a larger display, restored on a smaller one.
        var restored = WindowPlacement.Restore(new PixelRect(-10, -10, 2560, 1440), [Primary]);
        Assert.Equal(Primary, restored);

        // Too tall only: the width and the left edge stay.
        restored = WindowPlacement.Restore(new PixelRect(100, 0, 1200, 1300), [Primary]);
        Assert.Equal(new PixelRect(100, 0, 1200, 1032), restored);
    }

    [Fact]
    public void The_minimum_size_counts_in_the_fit()
    {
        // Saved at 100 %, restored at 200 %: Windows grows the window to its minimum (360 x 560 DIP) after the move, so
        // the fit uses that size and the grown window still ends inside the work area.
        var restored = WindowPlacement.Restore(new PixelRect(1400, 500, 500, 500), [Primary], minimumWidth: 720, minimumHeight: 1120);
        Assert.Equal(new PixelRect(1200, 0, 720, 1032), restored);
        // A larger saved size is kept.
        Assert.Equal(new PixelRect(200, 100, 1200, 800), WindowPlacement.Restore(new PixelRect(200, 100, 1200, 800), [Primary], 720, 560));
    }

    [Fact]
    public void Bounds_across_two_displays_go_to_the_one_showing_most()
    {
        // 1500 px on the right display, 300 px on the primary.
        var restored = WindowPlacement.Restore(new PixelRect(1620, 200, 1800, 900), [Primary, Right]);
        Assert.NotNull(restored);
        AssertInside(Right, restored.Value);
        Assert.Equal(new PixelRect(1920, 200, 1800, 900), restored);
    }

    [Fact]
    public void Mostly_hidden_bounds_fall_back_to_the_default()
    {
        // The right display is gone: the window would show only its left 300 px.
        Assert.Null(WindowPlacement.Restore(new PixelRect(1620, 200, 1200, 800), [Primary]));
        // Entirely off every display, or one pixel touching it.
        Assert.Null(WindowPlacement.Restore(new PixelRect(5000, 5000, 1200, 800), [Primary, Right]));
        Assert.Null(WindowPlacement.Restore(new PixelRect(1919, 1031, 1200, 800), [Primary]));
        // No display, or nothing saved.
        Assert.Null(WindowPlacement.Restore(new PixelRect(0, 0, 1200, 800), []));
        Assert.Null(WindowPlacement.Restore(new PixelRect(0, 0, 0, 800), [Primary]));
    }

    [Fact]
    public void Half_shown_bounds_are_kept_and_moved_inside()
    {
        var restored = WindowPlacement.Restore(new PixelRect(1320, 200, 1200, 800), [Primary]);
        Assert.Equal(new PixelRect(720, 200, 1200, 800), restored);
    }

    [Fact]
    public void The_default_is_centred_and_fits_the_work_area()
    {
        Assert.Equal(new PixelRect(360, 116, 1200, 800), WindowPlacement.Centered(Primary, 1200, 800));
        // 200 % on a small display: at most 92 % of the work area.
        var small = new PixelRect(0, 0, 1366, 728);
        var centred = WindowPlacement.Centered(small, 2400, 1600);
        Assert.Equal(new PixelRect(55, 29, 1256, 669), centred);
        AssertInside(small, centred);
        AssertInside(Right, WindowPlacement.Centered(Right, 2400, 1600));
    }
}
