using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;
using Hz46.Core.ViewModels;

namespace Hz46.Tests.ViewModels;

public sealed class PrivacyPolicyLinkTests
{
    private static SavedServer Server(string origin) => new()
    {
        Id = origin,
        Origin = ServerOrigin.Parse(origin),
        Name = origin,
        Region = CrisisRegion.Kr,
    };

    [Theory]
    [InlineData("https://seoul.46hz.kr", "https://seoul.46hz.kr/privacy")]
    [InlineData("https://Seoul.46hz.kr:8443/", "https://seoul.46hz.kr:8443/privacy")]
    [InlineData("http://127.0.0.1:8080", "http://127.0.0.1:8080/privacy")]
    public void The_page_is_the_web_apps_privacy_route_on_the_servers_own_origin(string origin, string expected)
    {
        Assert.Equal(new Uri(expected), PrivacyPolicyLink.For(ServerOrigin.Parse(origin)));
    }

    [Fact]
    public void Without_a_server_there_is_no_page()
    {
        Assert.Null(PrivacyPolicyLink.For(null));
    }

    [Fact]
    public async Task The_link_follows_the_active_server_and_opens_nothing_without_one()
    {
        var active = new ActiveServerContext();
        var browser = new FakeBrowser();
        var link = new PrivacyPolicyLink(active, browser);

        Assert.False(link.IsAvailable);
        Assert.Null(link.PageUri);
        Assert.False(await link.OpenAsync());
        Assert.Empty(browser.Opened);

        active.Connect(Server("https://seoul.46hz.kr"));
        Assert.True(link.IsAvailable);
        Assert.True(await link.OpenAsync());

        // Another server publishes its own policy (its own operator, contact and months): the link moves with it.
        active.Connect(Server("https://busan.46hz.kr"));
        Assert.Equal(new Uri("https://busan.46hz.kr/privacy"), link.PageUri);
        Assert.True(await link.OpenAsync());

        Assert.Equal([new Uri("https://seoul.46hz.kr/privacy"), new Uri("https://busan.46hz.kr/privacy")], browser.Opened);

        active.Disconnect();
        Assert.False(link.IsAvailable);
        Assert.False(await link.OpenAsync());
        Assert.Equal(2, browser.Opened.Count);
    }

    [Fact]
    public async Task A_browser_that_does_not_take_the_page_is_reported_as_false()
    {
        var active = new ActiveServerContext();
        active.Connect(Server("https://seoul.46hz.kr"));
        var browser = new FakeBrowser { Accepts = false };

        Assert.False(await new PrivacyPolicyLink(active, browser).OpenAsync());
        Assert.Single(browser.Opened);
    }
}
