using System.ComponentModel;
using System.Diagnostics;
using System.Numerics;
using System.Runtime.InteropServices.WindowsRuntime;
using Hz46.Core.Support;
using Hz46.Core.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.UI.Xaml.Shapes;
using Windows.Foundation;
using Windows.UI;
using Windows.UI.ViewManagement;

namespace Hz46.WinUI.Controls;

/// <summary>
/// Apple Vision Pro–inspired 7-petal Schumann harmonic dot mandala for WinUI 3.
/// Renders into a premultiplied BGRA8 <see cref="WriteableBitmap"/> backed by
/// <see cref="BreathingMandalaField"/>, layered over a calm twilight aperture and three
/// compositor-scaled concentric halo rings. Respects reduced motion and Windows High Contrast.
/// </summary>
public sealed class BreathingMandalaCanvas : Grid
{
    private const int BufferSize = 320;
    private static readonly float[] HaloBaseScales = [0.58f, 0.74f, 0.90f];

    private readonly BreathingMandalaField _field = new(step: 0.038f, ambientCount: 48);
    private readonly byte[] _pixels = new byte[BufferSize * BufferSize * 4];
    private readonly WriteableBitmap _bitmap = new(BufferSize, BufferSize);
    private readonly List<MandalaRipple> _ripples = [];
    private readonly AccessibilitySettings _accessibilitySettings = new();
    private readonly UISettings _uiSettings = new();

    private readonly Ellipse _aperture;
    private readonly Ellipse _glow;
    private readonly Ellipse[] _halos;
    private readonly Image _dotImage;

    private ExitSupportViewModel? _vm;
    private bool _renderingAttached;
    private long _lastTimestamp;
    private double _animTimeSec;

    public BreathingMandalaCanvas()
    {
        Width = 248;
        Height = 248;
        CornerRadius = new CornerRadius(124);

        _aperture = new Ellipse
        {
            StrokeThickness = 1,
            IsHitTestVisible = false,
        };

        _glow = new Ellipse
        {
            Width = 176,
            Height = 176,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            CenterPoint = new Vector3(88f, 88f, 0f),
            IsHitTestVisible = false,
            Fill = new RadialGradientBrush
            {
                Center = new Point(0.5, 0.5),
                GradientOrigin = new Point(0.5, 0.5),
                RadiusX = 0.5,
                RadiusY = 0.5,
                GradientStops =
                {
                    new GradientStop { Offset = 0.0, Color = Color.FromArgb(66, 124, 200, 242) },
                    new GradientStop { Offset = 0.52, Color = Color.FromArgb(30, 68, 194, 178) },
                    new GradientStop { Offset = 1.0, Color = Color.FromArgb(0, 68, 194, 178) },
                },
            },
        };

        _halos = new Ellipse[HaloBaseScales.Length];
        for (var i = 0; i < HaloBaseScales.Length; i++)
        {
            _halos[i] = new Ellipse
            {
                Width = 216,
                Height = 216,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
                CenterPoint = new Vector3(108f, 108f, 0f),
                Stroke = new SolidColorBrush(Color.FromArgb(62, 166, 226, 238)),
                StrokeThickness = 1,
                IsHitTestVisible = false,
            };
        }

        _dotImage = new Image
        {
            Source = _bitmap,
            Stretch = Stretch.Uniform,
            IsHitTestVisible = false,
        };

        Children.Add(_aperture);
        Children.Add(_glow);
        foreach (var halo in _halos)
        {
            Children.Add(halo);
        }
        Children.Add(_dotImage);

        ApplySurfaceBrushes();

        PointerPressed += OnMandalaPointerPressed;
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
        ActualThemeChanged += (_, _) =>
        {
            ApplySurfaceBrushes();
            RenderFrame();
        };
    }

    public void Attach(ExitSupportViewModel viewModel)
    {
        Detach();
        _vm = viewModel ?? throw new ArgumentNullException(nameof(viewModel));
        _vm.PropertyChanged += OnVmPropertyChanged;
        ApplySurfaceBrushes();
        RenderFrame();
        UpdateRenderLoop();
    }

    public void Detach()
    {
        StopRenderLoop();
        if (_vm is not null)
        {
            _vm.PropertyChanged -= OnVmPropertyChanged;
            _vm = null;
        }
        _ripples.Clear();
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        ApplySurfaceBrushes();
        RenderFrame();
        UpdateRenderLoop();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        StopRenderLoop();
        _ripples.Clear();
    }

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(ExitSupportViewModel.IsBreathing)
            or nameof(ExitSupportViewModel.AnimationsEnabled)
            or nameof(ExitSupportViewModel.Phase))
        {
            RenderFrame();
            UpdateRenderLoop();
        }
    }

    private void OnMandalaPointerPressed(object sender, PointerRoutedEventArgs e)
    {
        if (_vm is not null && !_vm.AnimationsEnabled)
        {
            return;
        }
        var w = ActualWidth;
        var h = ActualHeight;
        if (w <= 0 || h <= 0)
        {
            return;
        }
        var pt = e.GetCurrentPoint(this).Position;
        var nx = (float)(((pt.X / w) * 2.0) - 1.0);
        var ny = (float)(((pt.Y / h) * 2.0) - 1.0);
        PruneRipples();
        if (_ripples.Count >= 4)
        {
            _ripples.RemoveAt(0);
        }
        _ripples.Add(new MandalaRipple(Math.Clamp(nx, -1f, 1f), Math.Clamp(ny, -1f, 1f), (float)_animTimeSec));
        RenderFrame();
        UpdateRenderLoop();
    }

    private void ApplySurfaceBrushes()
    {
        if (_accessibilitySettings.HighContrast)
        {
            var fg = _uiSettings.GetColorValue(UIColorType.Foreground);
            _aperture.Fill = null;
            _aperture.Stroke = new SolidColorBrush(fg);
            _aperture.StrokeThickness = 2;
            _glow.Visibility = Visibility.Collapsed;
            foreach (var halo in _halos)
            {
                halo.Visibility = Visibility.Collapsed;
            }
            return;
        }

        _aperture.Fill = new RadialGradientBrush
        {
            Center = new Point(0.5, 0.44),
            GradientOrigin = new Point(0.5, 0.44),
            RadiusX = 0.56,
            RadiusY = 0.56,
            GradientStops =
            {
                new GradientStop { Offset = 0.0, Color = Color.FromArgb(255, 21, 50, 56) },
                new GradientStop { Offset = 0.68, Color = Color.FromArgb(255, 9, 22, 26) },
                new GradientStop { Offset = 1.0, Color = Color.FromArgb(255, 5, 13, 16) },
            },
        };
        _aperture.Stroke = new SolidColorBrush(Color.FromArgb(52, 124, 200, 242));
        _aperture.StrokeThickness = 1;
        _glow.Visibility = Visibility.Visible;
        foreach (var halo in _halos)
        {
            halo.Visibility = Visibility.Visible;
        }
    }

    private void UpdateRenderLoop()
    {
        var animationsEnabled = _vm?.AnimationsEnabled ?? true;
        var isBreathing = _vm?.IsBreathing ?? false;
        PruneRipples();
        var shouldRun = IsLoaded && animationsEnabled && (isBreathing || _ripples.Count > 0);
        if (shouldRun)
        {
            StartRenderLoop();
        }
        else
        {
            StopRenderLoop();
        }
    }

    private void StartRenderLoop()
    {
        if (_renderingAttached)
        {
            return;
        }
        _lastTimestamp = Stopwatch.GetTimestamp();
        CompositionTarget.Rendering += OnCompositionRendering;
        _renderingAttached = true;
    }

    private void StopRenderLoop()
    {
        if (!_renderingAttached)
        {
            return;
        }
        CompositionTarget.Rendering -= OnCompositionRendering;
        _renderingAttached = false;
    }

    private void OnCompositionRendering(object? sender, object e)
    {
        if (!IsLoaded || (_vm is not null && !_vm.AnimationsEnabled))
        {
            StopRenderLoop();
            return;
        }

        var now = Stopwatch.GetTimestamp();
        var deltaSec = Math.Min(0.1, Stopwatch.GetElapsedTime(_lastTimestamp, now).TotalSeconds);
        _lastTimestamp = now;
        _animTimeSec += Math.Max(0.0, deltaSec);

        RenderFrame();

        PruneRipples();
        if (_vm is not null && !_vm.IsBreathing && _ripples.Count == 0)
        {
            StopRenderLoop();
        }
    }

    private void RenderFrame()
    {
        var reduced = _vm is not null && !_vm.AnimationsEnabled;
        var energy = _vm is null ? 0.08 : BreathingCadence.SmoothEnergy(_vm.SampleBreathingState());
        var e = reduced ? 0.14 : Math.Clamp(energy, 0.0, 1.0);
        var highContrast = _accessibilitySettings.HighContrast;

        if (!highContrast)
        {
            var glowScale = (float)(reduced ? 0.90 : 0.78 + (e * 0.36));
            _glow.Scale = new Vector3(glowScale, glowScale, 1f);
            _glow.Opacity = reduced ? 0.45 : 0.32 + (e * 0.55);

            for (var i = 0; i < _halos.Length; i++)
            {
                var hs = reduced
                    ? HaloBaseScales[i]
                    : HaloBaseScales[i] + ((float)e * (0.14f + (i * 0.05f)));
                _halos[i].Scale = new Vector3(hs, hs, 1f);
                _halos[i].Opacity = reduced
                    ? 0.38 - (i * 0.08)
                    : Math.Max(0.08, (0.72 - (i * 0.18)) * (0.48 + (e * 0.62)));
            }
        }

        PruneRipples();
        ReadOnlySpan<MandalaRipple> ripples = _ripples.Count > 0 ? _ripples.ToArray() : ReadOnlySpan<MandalaRipple>.Empty;

        byte hcR = 242;
        byte hcG = 251;
        byte hcB = 249;
        if (highContrast)
        {
            var fg = _uiSettings.GetColorValue(UIColorType.Foreground);
            hcR = fg.R;
            hcG = fg.G;
            hcB = fg.B;
        }

        _field.RenderBgra8(_pixels, BufferSize, BufferSize, e, _animTimeSec, ripples, reduced, highContrast, hcR, hcG, hcB);

        using var stream = _bitmap.PixelBuffer.AsStream();
        stream.Position = 0;
        stream.Write(_pixels, 0, _pixels.Length);
        _bitmap.Invalidate();
    }

    private void PruneRipples()
    {
        for (var i = _ripples.Count - 1; i >= 0; i--)
        {
            var age = (float)_animTimeSec - _ripples[i].BornAtSec;
            if (age < 0f || age >= BreathingMandalaField.RippleDurationSec)
            {
                _ripples.RemoveAt(i);
            }
        }
    }
}
