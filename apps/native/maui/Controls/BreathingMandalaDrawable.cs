using Hz46.Core.Support;

namespace Hz46.Maui.Controls;

/// <summary>
/// Skia-backed 7-petal Schumann harmonic dot mandala for the MAUI EXIT breathing guide.
/// Renders a calm twilight sanctuary aperture, three concentric halo waves, and luminous
/// hex-lattice dots that bloom on inhale, hover weightlessly on hold, and gather on exhale.
/// </summary>
public sealed class BreathingMandalaDrawable : IDrawable
{
    private static readonly float[] HaloBaseScales = [0.56f, 0.72f, 0.88f];

    private readonly BreathingMandalaField _field = new(step: 0.052f, ambientCount: 36);
    private readonly MandalaDotSample[] _samples;
    private readonly List<MandalaRipple> _ripples = [];

    public BreathingMandalaDrawable()
    {
        _samples = new MandalaDotSample[_field.DotCount];
    }

    public double Energy { get; set; } = 0.08;

    public double TimeSec { get; set; }

    public bool ReducedMotion { get; set; }

    public bool HasActiveRipples
    {
        get
        {
            PruneRipples();
            return _ripples.Count > 0;
        }
    }

    public void AddRipple(float nx, float ny)
    {
        if (ReducedMotion)
        {
            return;
        }
        PruneRipples();
        if (_ripples.Count >= 4)
        {
            _ripples.RemoveAt(0);
        }
        _ripples.Add(new MandalaRipple(Math.Clamp(nx, -1f, 1f), Math.Clamp(ny, -1f, 1f), (float)TimeSec));
    }

    public void ClearRipples() => _ripples.Clear();

    public void Draw(ICanvas canvas, RectF dirtyRect)
    {
        var size = MathF.Min(dirtyRect.Width, dirtyRect.Height);
        if (size <= 4f)
        {
            return;
        }

        var cx = dirtyRect.Center.X;
        var cy = dirtyRect.Center.Y;
        var half = size * 0.5f;
        var e = ReducedMotion ? 0.14 : Math.Clamp(Energy, 0.0, 1.0);

        canvas.SaveState();
        canvas.Antialias = true;

        // Soft twilight sanctuary circular aperture so luminous pearls glow calmly in light and dark mode.
        var apertureRadius = half - 2f;
        var backdrop = new RadialGradientPaint
        {
            Center = new Point(0.5, 0.45),
            Radius = 0.56,
            GradientStops =
            [
                new PaintGradientStop(0f, Color.FromArgb("#153238")),
                new PaintGradientStop(0.68f, Color.FromArgb("#09161A")),
                new PaintGradientStop(1f, Color.FromArgb("#050D10")),
            ],
        };
        canvas.SetFillPaint(backdrop, new RectF(cx - apertureRadius, cy - apertureRadius, apertureRadius * 2f, apertureRadius * 2f));
        canvas.FillCircle(cx, cy, apertureRadius);

        // Delicate translucent border ring.
        canvas.StrokeSize = 1f;
        canvas.StrokeColor = Color.FromRgba(124, 200, 242, 46);
        canvas.DrawCircle(cx, cy, apertureRadius);

        // Soft breathing central nebula glow.
        var glowRadius = half * (float)(0.48 + (e * 0.28));
        var glowAlpha = (float)(ReducedMotion ? 0.16 : 0.12 + (e * 0.18));
        var glow = new RadialGradientPaint
        {
            Center = new Point(0.5, 0.5),
            Radius = 0.5,
            GradientStops =
            [
                new PaintGradientStop(0f, Color.FromRgba(124 / 255f, 200 / 255f, 242 / 255f, glowAlpha)),
                new PaintGradientStop(0.55f, Color.FromRgba(68 / 255f, 194 / 255f, 178 / 255f, glowAlpha * 0.45f)),
                new PaintGradientStop(1f, Colors.Transparent),
            ],
        };
        canvas.SetFillPaint(glow, new RectF(cx - glowRadius, cy - glowRadius, glowRadius * 2f, glowRadius * 2f));
        canvas.FillCircle(cx, cy, glowRadius);

        // Three whisper-thin concentric halo waves.
        for (var i = 0; i < HaloBaseScales.Length; i++)
        {
            var haloScale = ReducedMotion
                ? HaloBaseScales[i]
                : HaloBaseScales[i] + ((float)e * (0.12f + (i * 0.04f)));
            var haloR = MathF.Min(apertureRadius - 2f, half * haloScale);
            var haloAlpha = ReducedMotion
                ? 0.12f - (i * 0.03f)
                : MathF.Max(0.03f, (0.22f - (i * 0.055f)) * (0.5f + ((float)e * 0.65f)));
            canvas.StrokeSize = 1f;
            canvas.StrokeColor = Color.FromRgba(166 / 255f, 226 / 255f, 238 / 255f, haloAlpha);
            canvas.DrawCircle(cx, cy, haloR);
        }

        // Clip softly to the sanctuary circle and draw the 7-petal luminous dot constellation.
        PruneRipples();
        ReadOnlySpan<MandalaRipple> ripples = _ripples.Count > 0 ? _ripples.ToArray() : ReadOnlySpan<MandalaRipple>.Empty;
        var count = _field.Evaluate(e, TimeSec, ripples, ReducedMotion, _samples);

        var dotStageRadius = apertureRadius * 0.96f;
        var baseDotR = MathF.Max(1.4f, size * 0.0085f);

        for (var i = 0; i < count; i++)
        {
            var s = _samples[i];
            var px = cx + (s.Nx * dotStageRadius);
            var py = cy + (s.Ny * dotStageRadius);
            var dx = px - cx;
            var dy = py - cy;
            if ((dx * dx) + (dy * dy) > (apertureRadius - 3f) * (apertureRadius - 3f))
            {
                continue;
            }

            var rad = baseDotR * s.RadiusScale;
            var r = s.R / 255f;
            var g = s.G / 255f;
            var b = s.B / 255f;

            // Soft bokeh skirt + luminous pearl core.
            canvas.FillColor = Color.FromRgba(r, g, b, s.Alpha * 0.28f);
            canvas.FillCircle(px, py, rad * 1.9f);

            canvas.FillColor = Color.FromRgba(r, g, b, s.Alpha);
            canvas.FillCircle(px, py, rad);
        }

        canvas.RestoreState();
    }

    private void PruneRipples()
    {
        for (var i = _ripples.Count - 1; i >= 0; i--)
        {
            var age = (float)TimeSec - _ripples[i].BornAtSec;
            if (age < 0f || age >= BreathingMandalaField.RippleDurationSec)
            {
                _ripples.RemoveAt(i);
            }
        }
    }
}
