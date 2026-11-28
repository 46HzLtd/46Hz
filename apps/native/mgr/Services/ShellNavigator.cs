using Hz46.Mgr.Core.Services;

namespace Hz46.Mgr.Services;

/// <summary>
/// <see cref="IMgrNavigator"/> for the shell: the shell page registers itself once it is shown, and a request made
/// before that is kept and carried out then.
/// </summary>
public sealed class ShellNavigator : IMgrNavigator
{
    private Action<string>? _navigate;
    private string? _pending;

    public void Attach(Action<string> navigate)
    {
        _navigate = navigate ?? throw new ArgumentNullException(nameof(navigate));
        if (_pending is { } page)
        {
            _pending = null;
            navigate(page);
        }
    }

    public void Navigate(string page)
    {
        ArgumentException.ThrowIfNullOrEmpty(page);
        if (_navigate is { } navigate)
        {
            navigate(page);
        }
        else
        {
            _pending = page;
        }
    }
}
