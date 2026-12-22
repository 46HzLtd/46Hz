using Hz46.Core.Api;

namespace Hz46.Tests.Api;

public sealed class ClientIdentityTests
{
    [Fact]
    public void The_android_app_reports_manufacturer_model_and_os()
    {
        var identity = ClientIdentity.ForMaui("1.0.0.0", "samsung", "SM-S918N", "Android", "14");
        Assert.Equal(ClientKind.Maui, identity.Kind);
        Assert.Equal("maui", identity.ClientHeaderValue);
        Assert.Equal("1.0.0", identity.AppVersion);
        Assert.Equal("samsung SM-S918N", identity.DeviceModel);
        Assert.Equal("Android 14", identity.DeviceOs);
        Assert.Equal("46Hz-MAUI/1.0.0 (Android 14)", identity.UserAgent);
        // A model that already starts with the maker is not doubled.
        Assert.Equal("Xiaomi 14", ClientIdentity.ForMaui("1.0", "Xiaomi", "Xiaomi 14", "Android", "15").DeviceModel);
        Assert.Equal("1.0", ClientIdentity.ForMaui("1.0", null, null, null, null).AppVersion);
        // A non-zero 4th revision component (commits since the release tag) is preserved.
        Assert.Equal("1.2.0.3", ClientIdentity.ForWinui("1.2.0.3", null, null, null).AppVersion);
    }

    [Theory]
    [InlineData("Microsoft Corporation", "Surface Pro 13in 12th Ed Snapdragon", "Surface Pro 13in 12th Ed Snapdragon")]
    [InlineData("Dell Inc.", "XPS 13 9340", "XPS 13 9340")]
    [InlineData("LENOVO", "21AH000AKR", "LENOVO 21AH000AKR")]
    [InlineData("Micro-Star International Co., Ltd.", "MS-7D25", "Micro-Star MS-7D25")]
    [InlineData("HP", "HP 840G9", "HP 840G9")]
    [InlineData("To Be Filled By O.E.M.", "B650M-A", "B650M-A")]
    [InlineData("ASUSTeK COMPUTER INC.", "System Product Name", "ASUSTeK COMPUTER INC.")]
    public void The_windows_model_reads_like_the_settings_page(string maker, string product, string expected)
    {
        Assert.Equal(expected, ClientIdentity.ForWinui("1.0.0", maker, product, new Version(10, 0, 28120)).DeviceModel);
    }

    [Fact]
    public void The_windows_app_reports_maker_product_and_release_only()
    {
        var identity = ClientIdentity.ForWinui("1.0.0", "LENOVO", "21AH000AKR", new Version(10, 0, 26100, 0));
        Assert.Equal("winui", identity.ClientHeaderValue);
        Assert.Equal("LENOVO 21AH000AKR", identity.DeviceModel);
        Assert.Equal("Windows 11", identity.DeviceOs);
        Assert.Equal("46Hz-WinUI/1.0.0 (Windows 11)", identity.UserAgent);
        Assert.Equal("Windows 10", ClientIdentity.WindowsLabel(new Version(10, 0, 19045)));
        Assert.Equal("Windows 11", ClientIdentity.WindowsLabel(new Version(10, 0, 22000)));
        Assert.Equal("Windows 6.3", ClientIdentity.WindowsLabel(new Version(6, 3, 9600)));
        Assert.Null(ClientIdentity.WindowsLabel(null));
    }

    [Theory]
    [InlineData("To Be Filled By O.E.M.", "To Be Filled By O.E.M.")]
    [InlineData("System manufacturer", "System Product Name")]
    [InlineData("Default string", "Default string")]
    [InlineData("  ", "")]
    public void Firmware_placeholders_are_unknown(string maker, string product)
    {
        Assert.Null(ClientIdentity.ForWinui("1.0.0", maker, product, new Version(10, 0, 26100)).DeviceModel);
    }

    [Fact]
    public void Values_are_printable_ascii_within_the_server_limit()
    {
        // Non-ASCII and control characters are dropped, runs of spaces become one.
        Assert.Equal("Galaxy S25", ClientIdentity.ForMaui("1", "Galaxyé", "S25", "Android", "15").DeviceModel);
        Assert.Equal("ACME X 1", ClientIdentity.ForMaui("1", "ACME", "X\t\t 1\u0007", "Android", "15").DeviceModel);
        Assert.Null(ClientIdentity.ForMaui("1", "中文", null, "Android", "15").DeviceModel);
        var long_ = ClientIdentity.ForMaui("1", null, new string('x', 100), "Android", "15").DeviceModel;
        Assert.Equal(ClientIdentity.MaxValueLength, long_!.Length);
        // Only what model names use: no '@' or ':', so no address or link reaches the server's clear fields.
        Assert.Equal("ACME mesomeone.example x", ClientIdentity.ForMaui("1", "ACME", "me@someone.example x:", "Android", "15").DeviceModel);
        Assert.Equal("Micro-Star MS-7D25",
            ClientIdentity.ForWinui("1", "Micro-Star International Co., Ltd.", "MS-7D25", new Version(10, 0, 26100)).DeviceModel);
        // A User-Agent comment keeps its parentheses balanced.
        Assert.Equal("46Hz-MAUI/1.0.0 (Android Go 14)", ClientIdentity.ForMaui("1.0.0", null, null, "Android (Go)", "14").UserAgent);
    }

    [Fact]
    public void Requests_get_the_device_only_when_asked()
    {
        var identity = ClientIdentity.ForWinui("1.0.0", "LENOVO", "21AH", new Version(10, 0, 26100));
        using var plain = new HttpRequestMessage(HttpMethod.Get, "https://a.example.com/api/v1/letters/inbox");
        identity.Apply(plain);
        Assert.Equal("winui", Single(plain, "X-Hz-Client"));
        Assert.Equal("46Hz-WinUI/1.0.0 (Windows 11)", plain.Headers.UserAgent.ToString());
        Assert.False(plain.Headers.Contains("X-Hz-Device-Model"));
        Assert.False(plain.Headers.Contains("X-Hz-Device-OS"));

        using var submit = new HttpRequestMessage(HttpMethod.Post, "https://a.example.com/api/v1/letters");
        identity.Apply(submit, device: true);
        Assert.Equal("LENOVO 21AH", Single(submit, "X-Hz-Device-Model"));
        Assert.Equal("Windows 11", Single(submit, "X-Hz-Device-OS"));

        // Unknown values are left out rather than sent empty.
        using var unknown = new HttpRequestMessage(HttpMethod.Post, "https://a.example.com/api/v1/replies");
        ClientIdentity.Unknown().Apply(unknown, device: true);
        Assert.Equal("maui", Single(unknown, "X-Hz-Client"));
        Assert.False(unknown.Headers.Contains("X-Hz-Device-Model"));
        Assert.False(unknown.Headers.Contains("X-Hz-Device-OS"));
    }

    private static string Single(HttpRequestMessage request, string name) =>
        Assert.Single(request.Headers.GetValues(name));
}
