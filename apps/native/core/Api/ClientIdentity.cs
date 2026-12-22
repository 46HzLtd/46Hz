using System.Text;

namespace Hz46.Core.Api;

/// <summary>Which native app is talking to hz-server.</summary>
public enum ClientKind
{
    /// <summary>The .NET MAUI app (Android).</summary>
    Maui,

    /// <summary>The WinUI 3 app (Windows).</summary>
    Winui,
}

/// <summary>
/// What the app tells hz-server about itself (compliance phase P3). Every request carries
/// <c>X-Hz-Client</c> (<see cref="ClientHeaderValue"/>) and a real <c>User-Agent</c> (<see cref="UserAgent"/>, the app,
/// its version and the OS, no device model). Only the three submissions that write an origin record (a letter
/// confirm, a reply submit and a passage comment) add <c>X-Hz-Device-Model</c> and <c>X-Hz-Device-OS</c>
/// (<see cref="DeviceModel"/>, <see cref="DeviceOs"/>): the server seals both with the submission's origin
/// (<c>reportedDeviceModel</c>, <c>reportedOs</c>), where only the representative can read them, and keeps in clear
/// for staff no more than the OS family. Nothing that identifies the one device is sent: no device name, no device
/// id, no serial number. Values keep only ASCII letters, digits, spaces and <c>.,-_()/+</c>, at most
/// <see cref="MaxValueLength"/> characters (hz-server drops anything else), and placeholders firmware leaves in its
/// fields are treated as unknown.
/// </summary>
public sealed record ClientIdentity
{
    public const string ClientHeaderName = "X-Hz-Client";
    public const string DeviceModelHeaderName = "X-Hz-Device-Model";
    public const string DeviceOsHeaderName = "X-Hz-Device-OS";

    /// <summary>Longest model or OS label sent (hz-server's limit).</summary>
    public const int MaxValueLength = 64;

    /// <summary>Text OEM firmware leaves in its manufacturer and product fields when nobody filled them in.</summary>
    private static readonly string[] Placeholders =
    [
        "To Be Filled By O.E.M.",
        "To be filled by O.E.M.",
        "System manufacturer",
        "System Product Name",
        "System Version",
        "Default string",
        "Not Applicable",
        "Not Specified",
        "O.E.M.",
        "OEM",
        "Unknown",
    ];

    private ClientIdentity(ClientKind kind, string appVersion, string? deviceModel, string? deviceOs)
    {
        Kind = kind;
        AppVersion = appVersion;
        DeviceModel = deviceModel;
        DeviceOs = deviceOs;
    }

    public ClientKind Kind { get; }

    /// <summary><c>major.minor.patch</c> of the app.</summary>
    public string AppVersion { get; }

    /// <summary><c>&lt;manufacturer&gt; &lt;model&gt;</c>, or <c>null</c> when unknown.</summary>
    public string? DeviceModel { get; }

    /// <summary><c>&lt;OS&gt; &lt;version&gt;</c>, or <c>null</c> when unknown.</summary>
    public string? DeviceOs { get; }

    /// <summary><c>maui</c> or <c>winui</c>: the value of <c>X-Hz-Client</c>.</summary>
    public string ClientHeaderValue => Kind == ClientKind.Winui ? "winui" : "maui";

    /// <summary><c>46Hz-WinUI/1.0.0 (Windows 11)</c>: the app and its OS, never the device model.</summary>
    public string UserAgent
    {
        get
        {
            var product = Kind == ClientKind.Winui ? "46Hz-WinUI" : "46Hz-MAUI";
            return DeviceOs is null ? $"{product}/{AppVersion}" : $"{product}/{AppVersion} ({Comment(DeviceOs)})";
        }
    }

    /// <summary>Adds <c>X-Hz-Client</c> and <c>User-Agent</c>, and with <paramref name="device"/> the device model and
    /// OS (only on a letter confirm, a reply submit or a passage comment, never to an indexer).</summary>
    public void Apply(HttpRequestMessage request, bool device = false)
    {
        ArgumentNullException.ThrowIfNull(request);
        request.Headers.TryAddWithoutValidation(ClientHeaderName, ClientHeaderValue);
        request.Headers.TryAddWithoutValidation("User-Agent", UserAgent);
        if (!device)
        {
            return;
        }
        if (DeviceModel is not null)
        {
            request.Headers.TryAddWithoutValidation(DeviceModelHeaderName, DeviceModel);
        }
        if (DeviceOs is not null)
        {
            request.Headers.TryAddWithoutValidation(DeviceOsHeaderName, DeviceOs);
        }
    }

    /// <summary>An identity with no device details (tests, and a host that registers none).</summary>
    public static ClientIdentity Unknown(ClientKind kind = ClientKind.Maui, string? appVersion = null) =>
        new(kind, Version(appVersion), null, null);

    /// <summary>The Android app: <c>DeviceInfo.Manufacturer</c>, <c>DeviceInfo.Model</c>, <c>DeviceInfo.Platform</c>
    /// and <c>DeviceInfo.VersionString</c>.</summary>
    public static ClientIdentity ForMaui(string? appVersion, string? manufacturer, string? model, string? platform, string? osVersion) =>
        new(ClientKind.Maui, Version(appVersion), Model(manufacturer, model), Os(platform, osVersion));

    /// <summary>The Windows app: <c>EasClientDeviceInformation.SystemManufacturer</c> and <c>.SystemProductName</c>
    /// only (never <c>FriendlyName</c>, the PC's name, or <c>Id</c>), and the OS version.</summary>
    public static ClientIdentity ForWinui(string? appVersion, string? manufacturer, string? productName, Version? osVersion) =>
        new(ClientKind.Winui, Version(appVersion), WindowsModel(manufacturer, productName), WindowsLabel(osVersion));

    /// <summary>The model as Windows Settings shows it (<c>Surface Pro 13in 12th Ed Snapdragon</c>). A bare part
    /// number (<c>21AH000AKR</c>, <c>MS-7D25</c>: no space, a digit) gets the maker's first word in front
    /// (<c>LENOVO 21AH000AKR</c>), so staff can tell what it is.</summary>
    private static string? WindowsModel(string? manufacturer, string? productName)
    {
        var name = Meaningful(productName);
        var maker = Meaningful(manufacturer);
        if (name is null)
        {
            return maker is null ? null : Clean(maker);
        }
        var bare = !name.Contains(' ', StringComparison.Ordinal) && name.Any(char.IsAsciiDigit);
        if (!bare || maker is null)
        {
            return Clean(name);
        }
        var brand = maker.Split(' ', StringSplitOptions.RemoveEmptyEntries)[0].TrimEnd(',', '.');
        return name.StartsWith(brand, StringComparison.OrdinalIgnoreCase) ? Clean(name) : Clean($"{brand} {name}");
    }

    /// <summary><c>Windows 11</c> from build 22000, else <c>Windows 10</c> (hz-server reads browsers the same way).</summary>
    public static string? WindowsLabel(Version? osVersion) => osVersion switch
    {
        null => null,
        { Major: 10, Build: >= 22000 } => "Windows 11",
        { Major: 10 } => "Windows 10",
        _ => Clean("Windows " + osVersion.ToString(2)),
    };

    private static string Version(string? appVersion)
    {
        var cleaned = Clean(appVersion);
        if (cleaned is null || !System.Version.TryParse(cleaned, out var parsed))
        {
            return cleaned ?? "0.0.0";
        }
        return parsed.ToString(parsed.Revision > 0 ? 4 : parsed.Build < 0 ? 2 : 3);
    }

    private static string? Model(string? manufacturer, string? model)
    {
        var maker = Meaningful(manufacturer);
        var name = Meaningful(model);
        if (name is null)
        {
            return maker is null ? null : Clean(maker);
        }
        if (maker is null || name.StartsWith(maker, StringComparison.OrdinalIgnoreCase))
        {
            return Clean(name);
        }
        return Clean($"{maker} {name}");
    }

    private static string? Os(string? platform, string? version)
    {
        var name = Meaningful(platform);
        if (name is null)
        {
            return null;
        }
        var v = Meaningful(version);
        return Clean(v is null ? name : $"{name} {v}");
    }

    /// <summary>The trimmed value, or <c>null</c> when empty or a firmware placeholder.</summary>
    private static string? Meaningful(string? value)
    {
        var trimmed = value?.Trim();
        if (string.IsNullOrEmpty(trimmed))
        {
            return null;
        }
        return Placeholders.Any(p => string.Equals(p, trimmed, StringComparison.OrdinalIgnoreCase)) ? null : trimmed;
    }

    /// <summary>Characters model and OS names use besides ASCII letters, digits and spaces (hz-server accepts these
    /// only, so a value can never carry an address or a link).</summary>
    private const string ValuePunctuation = ".,-_()/+";

    /// <summary>ASCII letters, digits, single spaces and <see cref="ValuePunctuation"/> (other characters dropped), at
    /// most <see cref="MaxValueLength"/>.</summary>
    internal static string? Clean(string? value)
    {
        if (value is null)
        {
            return null;
        }
        var builder = new StringBuilder(value.Length);
        var space = false;
        foreach (var c in value)
        {
            if (c is ' ' or '\t')
            {
                space = builder.Length > 0;
                continue;
            }
            if (!char.IsAsciiLetterOrDigit(c) && !ValuePunctuation.Contains(c, StringComparison.Ordinal))
            {
                continue;
            }
            if (space)
            {
                builder.Append(' ');
                space = false;
            }
            builder.Append(c);
        }
        var cleaned = builder.ToString();
        if (cleaned.Length > MaxValueLength)
        {
            cleaned = cleaned[..MaxValueLength].TrimEnd();
        }
        return cleaned.Length == 0 ? null : cleaned;
    }

    /// <summary>A User-Agent comment may not contain unbalanced parentheses or backslashes.</summary>
    private static string Comment(string value) =>
        new(value.Where(c => c is not ('(' or ')' or '\\')).ToArray());
}
