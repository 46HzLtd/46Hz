using CommunityToolkit.Mvvm.ComponentModel;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Vault;

namespace Hz46.Core.ViewModels;

/// <summary>
/// Observable object whose computed, translated properties refresh on a locale switch: the
/// <see cref="I18nService"/> holds only a weak reference to it, so short-lived items do not leak.
/// </summary>
public abstract class LocalizedObject : ObservableObject
{
    protected LocalizedObject(I18nService i18n)
    {
        I18n = i18n ?? throw new ArgumentNullException(nameof(i18n));
        var weak = new WeakReference<LocalizedObject>(this);
        EventHandler<LocaleChangedEventArgs>? handler = null;
        handler = (_, _) =>
        {
            if (weak.TryGetTarget(out var target))
            {
                target.OnLocaleChanged();
            }
            else
            {
                i18n.LocaleChanged -= handler;
            }
        };
        i18n.LocaleChanged += handler;
    }

    public I18nService I18n { get; }

    /// <summary>Called after the locale changed: by default every binding of this object refreshes.</summary>
    protected virtual void OnLocaleChanged() => OnPropertyChanged(string.Empty);

    protected string T(string key) => I18n[key];

    protected string F(string key, params (string Name, object? Value)[] values) => I18n.Format(key, values);
}

/// <summary>
/// Base of the screen view models: busy state, an error / notice banner held as locale keys (translated on
/// read, so a language switch re-renders them), and <see cref="RunAsync"/> which maps
/// <see cref="ApiException"/> to <c>error.&lt;CODE&gt;</c> keys — server prose is never shown.
/// </summary>
public abstract partial class ViewModelBase : LocalizedObject, INavigationTarget
{
    private int _busy;

    protected ViewModelBase(I18nService i18n)
        : base(i18n)
    {
    }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsIdle))]
    public partial bool IsBusy { get; private set; }

    public bool IsIdle => !IsBusy;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ErrorText), nameof(HasError))]
    public partial string? ErrorKey { get; set; }

    public string? ErrorText => ErrorKey is null ? null : T(ErrorKey);

    public bool HasError => ErrorKey is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(NoticeText), nameof(HasNotice))]
    public partial string? NoticeKey { get; set; }

    public string? NoticeText => NoticeKey is null ? null : T(NoticeKey);

    public bool HasNotice => NoticeKey is not null;

    /// <summary>
    /// Shows <paramref name="key"/> as the notice, clearing the current one first. The screen (WinUI's and MAUI's
    /// HzPage) announces its notice to screen readers whenever it changes to a new one while the screen shows, and when
    /// the screen appears with one; the same notice again, or a new one replacing a shown one, is then said again too.
    /// A view model never announces a notice itself, so it is heard once.
    /// </summary>
    protected void ShowNotice(string key)
    {
        NoticeKey = null;
        NoticeKey = key;
    }

    public virtual void ApplyParameters(IReadOnlyDictionary<string, object> parameters)
    {
        ArgumentNullException.ThrowIfNull(parameters);
        if (parameters.TryGetValue(NavParams.Notice, out var notice) && notice is string key)
        {
            NoticeKey = key;
        }
    }

    public virtual Task OnAppearingAsync() => Task.CompletedTask;

    public virtual void OnDisappearing()
    {
    }

    /// <summary>The person this page was opened for has left the letterbox (<see cref="LetterboxLeftMessage"/>) and the
    /// view model has forgotten them. Android keeps a pushed page on its tab: when it shows again, it only goes back.</summary>
    protected bool IsAbandoned { get; set; }

    /// <summary>The consent was given meanwhile: the error that asked for it no longer holds.</summary>
    protected void DropConsentError()
    {
        if (ErrorKey == LocaleKeys.ErrorConsentRequired)
        {
            ErrorKey = null;
        }
    }

    /// <summary>The locale key for an API failure (transport problems get the offline copy).</summary>
    public static string ErrorKeyFor(ApiException error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Transport is ApiTransportFailure.Unreachable or ApiTransportFailure.Timeout or ApiTransportFailure.CircuitOpen
            ? LocaleKeys.CommonOffline
            : error.LocaleKey;
    }

    /// <summary>True when the failure means the server could not be reached (offline fallbacks apply).</summary>
    public static bool IsOfflineError(ApiException error) =>
        error.Transport is ApiTransportFailure.Unreachable or ApiTransportFailure.Timeout or ApiTransportFailure.CircuitOpen;

    /// <summary>
    /// Runs <paramref name="action"/> with the busy flag set and the error banner cleared. An
    /// <see cref="ApiException"/> is offered to <paramref name="handle"/> first (return <c>true</c> when handled),
    /// otherwise it becomes <see cref="ErrorKey"/>. Other failures show <c>common.errorFallback</c>; nothing is logged.
    /// </summary>
    protected async Task<bool> RunAsync(Func<Task> action, Func<ApiException, bool>? handle = null, bool clearNotice = false)
    {
        ArgumentNullException.ThrowIfNull(action);
        BeginBusy();
        ErrorKey = null;
        if (clearNotice)
        {
            NoticeKey = null;
        }
        try
        {
            await action();
            return true;
        }
        catch (ApiException ex)
        {
            if (handle?.Invoke(ex) != true)
            {
                ErrorKey = ErrorKeyFor(ex);
            }
            return false;
        }
        catch (KeepsakeVaultUnavailableException)
        {
            ErrorKey = LocaleKeys.VaultUnavailable;
            return false;
        }
        catch (OperationCanceledException)
        {
            return false;
        }
#pragma warning disable CA1031 // A screen must never crash on an unexpected failure; the user sees the fallback copy.
        catch (Exception)
#pragma warning restore CA1031
        {
            ErrorKey = LocaleKeys.CommonErrorFallback;
            return false;
        }
        finally
        {
            EndBusy();
        }
    }

    protected void BeginBusy()
    {
        if (Interlocked.Increment(ref _busy) == 1)
        {
            IsBusy = true;
        }
    }

    protected void EndBusy()
    {
        if (Interlocked.Decrement(ref _busy) == 0)
        {
            IsBusy = false;
        }
    }
}

/// <summary>A selectable option whose label is a locale key (non-generic part, bindable from XAML).</summary>
public abstract partial class OptionItem : LocalizedObject
{
    protected OptionItem(I18nService i18n, string labelKey)
        : base(i18n)
    {
        LabelKey = labelKey;
    }

    public string LabelKey { get; }

    public string Label => T(LabelKey);

    [ObservableProperty]
    public partial bool IsSelected { get; set; }

    public override string ToString() => Label;
}

/// <summary>A selectable option (age range, reply type, locale, theme…).</summary>
public sealed class OptionItem<TValue> : OptionItem
{
    public OptionItem(I18nService i18n, TValue value, string labelKey)
        : base(i18n, labelKey)
    {
        Value = value;
    }

    public TValue Value { get; }
}