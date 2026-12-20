using System.ComponentModel;
using System.Diagnostics;
using Hz46.Core.Support;
using Hz46.Core.ViewModels;
using Hz46.Maui.Controls;

namespace Hz46.Maui.Views;

public partial class ExitSupportPage : HzPage
{
    private readonly ExitSupportViewModel _vm;
    private readonly BreathingMandalaDrawable _drawable = new();
    private IDispatcherTimer? _frameTimer;
    private long _lastTimestamp;
    private double _animTimeSec;

    public ExitSupportPage(ExitSupportViewModel viewModel)
        : base(viewModel, exitShortcut: false)
    {
        _vm = viewModel;
        InitializeComponent();
        MandalaView.Drawable = _drawable;
        _vm.PropertyChanged += OnVmPropertyChanged;
    }

    protected override void OnAppearing()
    {
        base.OnAppearing();
        SyncVisualOnce();
        UpdateAnimationLoop();
    }

    protected override void OnDisappearing()
    {
        StopAnimationLoop();
        _drawable.ClearRipples();
        base.OnDisappearing();
    }

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(ExitSupportViewModel.IsBreathing)
            or nameof(ExitSupportViewModel.AnimationsEnabled)
            or nameof(ExitSupportViewModel.Phase))
        {
            SyncVisualOnce();
            UpdateAnimationLoop();
        }
    }

    private void OnMandalaTouch(object? sender, TouchEventArgs e)
    {
        if (!_vm.AnimationsEnabled || e.Touches.Length == 0)
        {
            return;
        }
        var w = MandalaView.Width;
        var h = MandalaView.Height;
        if (w <= 0 || h <= 0)
        {
            return;
        }
        var pt = e.Touches[0];
        var nx = (float)(((pt.X / w) * 2.0) - 1.0);
        var ny = (float)(((pt.Y / h) * 2.0) - 1.0);
        _drawable.AddRipple(nx, ny);
        MandalaView.Invalidate();
        UpdateAnimationLoop();
    }

    private void SyncVisualOnce()
    {
        var state = _vm.SampleBreathingState();
        _drawable.ReducedMotion = !_vm.AnimationsEnabled;
        _drawable.Energy = BreathingCadence.SmoothEnergy(state);
        _drawable.TimeSec = _animTimeSec;
        MandalaView.Invalidate();
    }

    private void UpdateAnimationLoop()
    {
        var shouldAnimate = IsShowing && _vm.AnimationsEnabled && (_vm.IsBreathing || _drawable.HasActiveRipples);
        if (!shouldAnimate)
        {
            StopAnimationLoop();
            return;
        }

        if (_frameTimer is null)
        {
            _frameTimer = Dispatcher.CreateTimer();
            _frameTimer.Interval = TimeSpan.FromMilliseconds(16);
            _frameTimer.IsRepeating = true;
            _frameTimer.Tick += OnAnimationTick;
        }

        if (!_frameTimer.IsRunning)
        {
            _lastTimestamp = Stopwatch.GetTimestamp();
            _frameTimer.Start();
        }
    }

    private void StopAnimationLoop()
    {
        _frameTimer?.Stop();
    }

    private void OnAnimationTick(object? sender, EventArgs e)
    {
        if (!IsShowing || !_vm.AnimationsEnabled)
        {
            StopAnimationLoop();
            return;
        }

        var now = Stopwatch.GetTimestamp();
        var deltaSec = Math.Min(0.1, Stopwatch.GetElapsedTime(_lastTimestamp, now).TotalSeconds);
        _lastTimestamp = now;
        _animTimeSec += Math.Max(0.0, deltaSec);

        var state = _vm.SampleBreathingState();
        _drawable.ReducedMotion = false;
        _drawable.Energy = BreathingCadence.SmoothEnergy(state);
        _drawable.TimeSec = _animTimeSec;
        MandalaView.Invalidate();

        if (!_vm.IsBreathing && !_drawable.HasActiveRipples)
        {
            StopAnimationLoop();
        }
    }
}
