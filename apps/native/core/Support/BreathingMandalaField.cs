namespace Hz46.Core.Support;

/// <summary>One dot on the 7-petal Schumann harmonic hexagonal lattice.</summary>
public readonly record struct MandalaDot(
    float Dist,
    float Angle,
    float OutDist,
    float Swirl,
    float FlutterPhase,
    float FlutterFreq,
    float FlutterAmp,
    float Radius,
    float Alpha,
    byte R,
    byte G,
    byte B,
    bool IsAmbient);

/// <summary>Evaluated per-frame position and colour of one dot in normalized [-1, 1] canvas space.</summary>
public readonly record struct MandalaDotSample(
    float Nx,
    float Ny,
    float RadiusScale,
    float Alpha,
    byte R,
    byte G,
    byte B);

/// <summary>An interactive tap/click ripple radiating across the dot constellation.</summary>
public readonly record struct MandalaRipple(float X, float Y, float BornAtSec);

/// <summary>
/// Platform-neutral 7-petal Schumann harmonic dot mandala geometry, motion physics, and premultiplied BGRA8
/// software splat renderer shared by the MAUI Android and WinUI 3 breathing guides (mirrors
/// <c>apps/web/lib/resources/breathing-dotflow.ts</c>).
/// </summary>
public sealed class BreathingMandalaField
{
    public const int PetalCount = 7;
    public const float RippleDurationSec = 1.85f;
    private const float RippleSpeed = 0.92f;
    private const float RippleBand = 0.22f;

    // 7 harmonious 46Hz petal stops (anchored on #7CC8F2, #3FAEAE, #27786B and calm twilight hues).
    private static readonly (byte R, byte G, byte B)[] PetalPalette =
    [
        (124, 200, 242), // 46Hz luminous sky
        (88, 214, 204),  // aqua breath
        (68, 194, 178),  // 46Hz sea-teal
        (118, 224, 190), // tranquil mint
        (136, 204, 240), // calm cerulean
        (158, 184, 238), // twilight periwinkle
        (196, 234, 226), // warm pearl-jade
    ];

    private const byte PearlR = 242;
    private const byte PearlG = 251;
    private const byte PearlB = 249;

    private readonly MandalaDot[] _dots;

    /// <summary>Creates a deterministic 7-petal hexagonal dot field with spacing <paramref name="step"/>.</summary>
    public BreathingMandalaField(float step = 0.038f, int ambientCount = 48)
    {
        ArgumentOutOfRangeException.ThrowIfLessThanOrEqual(step, 0.005f);
        ArgumentOutOfRangeException.ThrowIfNegative(ambientCount);
        _dots = BuildDots(step, ambientCount);
    }

    public int DotCount => _dots.Length;

    public ReadOnlySpan<MandalaDot> Dots => _dots;

    /// <summary>
    /// Evaluates every visible dot for a single frame into <paramref name="destination"/> with zero heap allocations.
    /// Returns the number of samples written.
    /// </summary>
    public int Evaluate(
        double energy,
        double timeSec,
        ReadOnlySpan<MandalaRipple> ripples,
        bool reducedMotion,
        Span<MandalaDotSample> destination)
    {
        var e = reducedMotion ? 0.14 : Math.Clamp(energy, 0.0, 1.0);
        var t = reducedMotion ? 0.0 : Math.Max(0.0, timeSec);
        var uRelease = Math.Clamp((e - 0.28) / 0.72, 0.0, 1.0);
        var release = uRelease * uRelease * (3.0 - (2.0 * uRelease));
        var bloomScale = 0.84 + (e * 0.32);
        var baseRot = (t * 0.09) + (e * 0.38);
        var shimmerWeight = reducedMotion ? 0.0 : 0.18 + (0.82 * e);

        var written = 0;
        var limit = Math.Min(_dots.Length, destination.Length);
        for (var i = 0; i < _dots.Length && written < limit; i++)
        {
            var dot = _dots[i];
            if (reducedMotion && dot.IsAmbient)
            {
                continue;
            }

            var rNorm = (dot.Dist * bloomScale) + (release * dot.OutDist);
            var theta = dot.Angle + baseRot + (release * dot.Swirl);
            var shimmer = shimmerWeight * dot.FlutterAmp;

            var nx = (Math.Cos(theta) * rNorm) + (shimmer > 0 ? Math.Cos((t * dot.FlutterFreq) + dot.FlutterPhase) * shimmer : 0);
            var ny = (Math.Sin(theta) * rNorm) + (shimmer > 0 ? Math.Sin((t * dot.FlutterFreq * 0.83) + (dot.FlutterPhase * 1.3)) * shimmer : 0);

            var rippleBoost = 0.0;
            if (!reducedMotion && !ripples.IsEmpty)
            {
                for (var k = 0; k < ripples.Length; k++)
                {
                    var age = t - ripples[k].BornAtSec;
                    if (age < 0 || age >= RippleDurationSec)
                    {
                        continue;
                    }
                    var dx = nx - ripples[k].X;
                    var dy = ny - ripples[k].Y;
                    var d = Math.Sqrt((dx * dx) + (dy * dy));
                    var waveR = age * RippleSpeed;
                    var delta = d - waveR;
                    if (Math.Abs(delta) < RippleBand)
                    {
                        var life = 1.0 - (age / RippleDurationSec);
                        var wave = Math.Exp(-(delta * delta) / (RippleBand * RippleBand * 0.22)) * life * life;
                        if (d > 0.0001)
                        {
                            var push = wave * 0.085;
                            nx += (dx / d) * push;
                            ny += (dy / d) * push;
                        }
                        rippleBoost = Math.Min(1.0, rippleBoost + (wave * 0.7));
                    }
                }
            }

            var twinkle = dot.IsAmbient && !reducedMotion
                ? 0.65 + (0.35 * Math.Sin((t * 1.4) + dot.FlutterPhase))
                : 1.0;
            var alpha = Math.Min(1.0, (dot.Alpha * twinkle * (dot.IsAmbient ? 0.72 + (e * 0.45) : 0.86 + (e * 0.16))) + (rippleBoost * 0.35));
            var lift = (e * 0.16) + (rippleBoost * 0.65);

            var r = (byte)Math.Clamp((int)Math.Round(dot.R + ((PearlR - dot.R) * lift)), 0, 255);
            var g = (byte)Math.Clamp((int)Math.Round(dot.G + ((PearlG - dot.G) * lift)), 0, 255);
            var b = (byte)Math.Clamp((int)Math.Round(dot.B + ((PearlB - dot.B) * lift)), 0, 255);
            var radScale = dot.Radius * (1.0 + (e * 0.12) + (rippleBoost * 0.25));

            destination[written++] = new MandalaDotSample(
                (float)nx,
                (float)ny,
                (float)radScale,
                (float)alpha,
                r,
                g,
                b);
        }

        return written;
    }

    /// <summary>
    /// Renders an antialiased frame into a premultiplied BGRA8 pixel buffer (WinUI <c>WriteableBitmap</c> layout).
    /// </summary>
    public void RenderBgra8(
        Span<byte> bgraPixels,
        int width,
        int height,
        double energy,
        double timeSec,
        ReadOnlySpan<MandalaRipple> ripples,
        bool reducedMotion,
        bool highContrast = false,
        byte hcR = PearlR,
        byte hcG = PearlG,
        byte hcB = PearlB)
    {
        if (width <= 0 || height <= 0 || bgraPixels.Length < width * height * 4)
        {
            return;
        }
        bgraPixels.Clear();

        Span<MandalaDotSample> samples = _dots.Length <= 1400
            ? stackalloc MandalaDotSample[_dots.Length]
            : new MandalaDotSample[_dots.Length];
        var count = Evaluate(energy, timeSec, ripples, reducedMotion, samples);

        var cx = width * 0.5f;
        var cy = height * 0.5f;
        var half = Math.Min(width, height) * 0.5f;
        var baseDotPx = Math.Max(1.6f, half * 0.0175f);

        for (var i = 0; i < count; i++)
        {
            var s = samples[i];
            var px = cx + (s.Nx * half);
            var py = cy + (s.Ny * half);
            var dotPx = baseDotPx * s.RadiusScale;
            var limit = dotPx * 1.45f;

            var minX = Math.Max(0, (int)MathF.Floor(px - limit));
            var maxX = Math.Min(width - 1, (int)MathF.Ceiling(px + limit));
            var minY = Math.Max(0, (int)MathF.Floor(py - limit));
            var maxY = Math.Min(height - 1, (int)MathF.Ceiling(py + limit));
            if (minX > maxX || minY > maxY)
            {
                continue;
            }

            float dr = highContrast ? hcR : s.R;
            float dg = highContrast ? hcG : s.G;
            float db = highContrast ? hcB : s.B;
            var invR2 = 1f / (dotPx * dotPx);

            for (var iy = minY; iy <= maxY; iy++)
            {
                var dy = iy + 0.5f - py;
                var dy2 = dy * dy;
                var rowBase = iy * width;

                for (var ix = minX; ix <= maxX; ix++)
                {
                    var dx = ix + 0.5f - px;
                    var normD2 = ((dx * dx) + dy2) * invR2;
                    if (normD2 > 2.1f)
                    {
                        continue;
                    }

                    var sa = MathF.Exp(-normD2 * 2.35f) * s.Alpha;
                    if (sa <= 0.004f)
                    {
                        continue;
                    }

                    // Premultiplied BGRA8 over-blend with slight luminous lift where pearls overlap.
                    var idx = (rowBase + ix) << 2;
                    var da = bgraPixels[idx + 3] / 255f;
                    var keep = 1f - (sa * 0.72f);
                    var outA = MathF.Min(1f, sa + (da * (1f - sa)));
                    var outB = MathF.Min(255f, (db * sa) + (bgraPixels[idx] * keep));
                    var outG = MathF.Min(255f, (dg * sa) + (bgraPixels[idx + 1] * keep));
                    var outR = MathF.Min(255f, (dr * sa) + (bgraPixels[idx + 2] * keep));

                    var maxChannel = outA * 255f;
                    bgraPixels[idx] = (byte)MathF.Min(maxChannel, outB);
                    bgraPixels[idx + 1] = (byte)MathF.Min(maxChannel, outG);
                    bgraPixels[idx + 2] = (byte)MathF.Min(maxChannel, outR);
                    bgraPixels[idx + 3] = (byte)MathF.Round(maxChannel);
                }
            }
        }
    }

    private static MandalaDot[] BuildDots(float step, int ambientCount)
    {
        uint seed = 0x46072026u;
        float NextFloat()
        {
            seed += 0x6D2B79F5u;
            var t = seed;
            t = (t ^ (t >> 15)) * (t | 1u);
            t ^= t + ((t ^ (t >> 7)) * (t | 61u));
            return (t ^ (t >> 14)) / 4294967296f;
        }

        static float Smoothstep(float e0, float e1, float x)
        {
            var u = Math.Clamp((x - e0) / (e1 - e0), 0f, 1f);
            return u * u * (3f - (2f * u));
        }

        const float petalCenterRadius = 0.295f;
        const float petalAxisA = 0.265f;
        const float petalAxisB = 0.148f;
        Span<(float Cx, float Cy, float Cos, float Sin, byte R, byte G, byte B)> petals =
            stackalloc (float, float, float, float, byte, byte, byte)[PetalCount];
        for (var k = 0; k < PetalCount; k++)
        {
            var theta = (-MathF.PI * 0.5f) + (k * MathF.PI * 2f / PetalCount);
            var cos = MathF.Cos(theta);
            var sin = MathF.Sin(theta);
            var rgb = PetalPalette[k % PetalPalette.Length];
            petals[k] = (cos * petalCenterRadius, sin * petalCenterRadius, cos, sin, rgb.R, rgb.G, rgb.B);
        }

        var list = new List<MandalaDot>(1024);
        var dy = step * (MathF.Sqrt(3f) * 0.5f);
        var bound = petalCenterRadius + petalAxisA + step;

        var row = 0;
        for (var gy = -bound; gy <= bound; gy += dy, row++)
        {
            var xOffset = (row & 1) == 1 ? step * 0.5f : 0f;
            for (var gx = -bound; gx <= bound; gx += step)
            {
                var x = gx + xOffset + ((NextFloat() - 0.5f) * step * 0.14f);
                var y = gy + ((NextFloat() - 0.5f) * step * 0.14f);

                var totalWeight = 0f;
                var rSum = 0f;
                var gSum = 0f;
                var bSum = 0f;
                var hits = 0;
                var peakRim = 0f;

                for (var k = 0; k < PetalCount; k++)
                {
                    var p = petals[k];
                    var dx = x - p.Cx;
                    var py = y - p.Cy;
                    var u = (dx * p.Cos) + (py * p.Sin);
                    var v = (-dx * p.Sin) + (py * p.Cos);
                    var ua = u / petalAxisA;
                    var vb = v / petalAxisB;
                    var d = MathF.Sqrt((ua * ua) + (vb * vb));
                    if (d >= 1f)
                    {
                        continue;
                    }

                    hits++;
                    var rim = Smoothstep(0.64f, 0.92f, d) * (1f - Smoothstep(0.92f, 1f, d));
                    var body = 0.28f * (1f - (0.35f * d * d));
                    var w = body + (rim * 0.82f);
                    if (rim > peakRim)
                    {
                        peakRim = rim;
                    }

                    totalWeight += w;
                    rSum += p.R * w;
                    gSum += p.G * w;
                    bSum += p.B * w;
                }

                if (hits == 0 || totalWeight < 0.22f)
                {
                    continue;
                }

                var r = rSum / totalWeight;
                var g = gSum / totalWeight;
                var b = bSum / totalWeight;
                var lift = MathF.Min(0.52f, ((hits - 1) * 0.18f) + (peakRim * 0.28f));

                var dist = MathF.Sqrt((x * x) + (y * y));
                var angle = MathF.Atan2(y, x);
                var radialFactor = MathF.Min(1f, dist / 0.56f);

                list.Add(new MandalaDot(
                    dist,
                    angle,
                    0.08f + (radialFactor * 0.16f) + (NextFloat() * 0.08f),
                    ((NextFloat() - 0.5f) * 0.24f) + ((radialFactor - 0.35f) * 0.14f),
                    NextFloat() * MathF.PI * 2f,
                    0.65f + (NextFloat() * 0.9f),
                    0.006f + (NextFloat() * 0.014f),
                    0.80f + MathF.Min(0.52f, (peakRim * 0.42f) + ((hits - 1) * 0.10f)) + (NextFloat() * 0.08f),
                    MathF.Min(0.96f, 0.38f + (totalWeight * 0.42f) + ((hits - 1) * 0.07f)),
                    (byte)Math.Clamp((int)MathF.Round(r + ((PearlR - r) * lift)), 0, 255),
                    (byte)Math.Clamp((int)MathF.Round(g + ((PearlG - g) * lift)), 0, 255),
                    (byte)Math.Clamp((int)MathF.Round(b + ((PearlB - b) * lift)), 0, 255),
                    false));
            }
        }

        for (var i = 0; i < ambientCount; i++)
        {
            var angle = (i / (float)Math.Max(1, ambientCount) * MathF.PI * 2f) + ((NextFloat() - 0.5f) * 0.24f);
            var dist = 0.58f + (NextFloat() * 0.26f);
            var rgb = PetalPalette[i % PetalPalette.Length];
            list.Add(new MandalaDot(
                dist,
                angle,
                0.07f + (NextFloat() * 0.11f),
                (NextFloat() - 0.5f) * 0.3f,
                NextFloat() * MathF.PI * 2f,
                0.45f + (NextFloat() * 0.7f),
                0.015f + (NextFloat() * 0.022f),
                0.65f + (NextFloat() * 0.45f),
                0.18f + (NextFloat() * 0.24f),
                (byte)MathF.Round((rgb.R * 0.85f) + (PearlR * 0.15f)),
                (byte)MathF.Round((rgb.G * 0.85f) + (PearlG * 0.15f)),
                (byte)MathF.Round((rgb.B * 0.85f) + (PearlB * 0.15f)),
                true));
        }

        return [.. list];
    }
}
