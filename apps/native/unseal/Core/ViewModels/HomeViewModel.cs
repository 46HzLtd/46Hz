using CommunityToolkit.Mvvm.ComponentModel;
using Hz46.Unseal.Core.Cli;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Services;
using Hz46.Unseal.Core.Session;

namespace Hz46.Unseal.Core.ViewModels;

/// <summary>Whether a tool the app needs is ready.</summary>
public enum ToolState
{
    Checking,
    Ready,
    Missing,
    Failed,
}

/// <summary>A display language: its locale and its name in its own script.</summary>
public sealed record LanguageOption(string Locale, string Name);

/// <summary>
/// The start screen: whether hz-unseal is ready (its self-test), whether the PC is online, the display language, and the
/// three ways in. On load it also wipes the temporary folders an older version of the app left behind.
/// </summary>
public sealed partial class HomeViewModel : ObservableObject
{
    private readonly UnsealText _text;
    private readonly UnsealCli _cli;
    private readonly INetworkProbe _network;
    private readonly string? _temporaryRoot;

    public HomeViewModel(UnsealText text, UnsealCli cli, INetworkProbe network, string? temporaryRoot = null)
    {
        _text = text ?? throw new ArgumentNullException(nameof(text));
        _cli = cli ?? throw new ArgumentNullException(nameof(cli));
        _network = network ?? throw new ArgumentNullException(nameof(network));
        _temporaryRoot = temporaryRoot;
        Languages = UnsealText.SupportedLocales.Select(locale => new LanguageOption(locale, text.LanguageName(locale))).ToList();
        _selectedLanguageIndex = Math.Max(0, UnsealText.SupportedLocales.ToList().IndexOf(text.Locale));
        _text.LocaleChanged += (_, _) => OnPropertyChanged(string.Empty);
    }

    public IReadOnlyList<LanguageOption> Languages { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanStart), nameof(UnsealStatusText))]
    public partial bool IsChecking { get; private set; } = true;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanStart), nameof(UnsealStatusText), nameof(UnsealReady))]
    public partial ToolState UnsealState { get; private set; } = ToolState.Checking;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(UnsealStatusText))]
    public partial string? UnsealVersion { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(NetworkText))]
    public partial bool IsOnline { get; private set; }

    /// <summary>Folders of an older run were wiped at this start (said once, until a session starts).</summary>
    [ObservableProperty]
    public partial bool LeftoversCleaned { get; private set; }

    public void ClearNotices() => LeftoversCleaned = false;

    public bool UnsealReady => UnsealState == ToolState.Ready;

    /// <summary>Every way in needs hz-unseal, and only hz-unseal (it passed its self-test).</summary>
    public bool CanStart => !IsChecking && UnsealReady;

    public string UnsealStatusText => UnsealState switch
    {
        ToolState.Checking => _text.HomeChecking,
        ToolState.Ready => _text.Format(UnsealKeys.HomeUnsealOk, ("version", UnsealVersion ?? Display.None)),
        ToolState.Missing => _text.HomeUnsealMissing,
        _ => _text.HomeUnsealFailed,
    };

    /// <summary>The readiness row (the banner above carries the advice when online).</summary>
    public string NetworkText => IsOnline ? _text.HomeOnlineShort : _text.HomeOffline;

    /// <summary>The display language's index in <see cref="Languages"/>; setting it switches the whole window.</summary>
    public int SelectedLanguageIndex
    {
        get => _selectedLanguageIndex;
        set
        {
            if (value < 0 || value >= Languages.Count || value == _selectedLanguageIndex)
            {
                return;
            }
            _selectedLanguageIndex = value;
            OnPropertyChanged();
            _text.SetLocale(Languages[value].Locale);
        }
    }

    private int _selectedLanguageIndex;

    /// <summary>Checks hz-unseal, wipes leftovers and reads the network state.</summary>
    public async Task LoadAsync()
    {
        IsChecking = true;
        RefreshNetwork();
        try
        {
            var selfTest = await _cli.SelfTestAsync();
            UnsealVersion = selfTest.Version;
            UnsealState = selfTest.Outcome switch
            {
                UnsealOutcome.Success => ToolState.Ready,
                UnsealOutcome.ToolMissing => ToolState.Missing,
                _ => ToolState.Failed,
            };
            LeftoversCleaned = await Leftovers.CleanAsync(_temporaryRoot) > 0;
        }
        finally
        {
            IsChecking = false;
        }
    }

    public void RefreshNetwork() => IsOnline = _network.IsConnected();
}
