using System.Text.RegularExpressions;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Support;
using Hz46.Tests.I18n;

namespace Hz46.Tests.Support;

public sealed partial class CrisisHotlinesTests
{
    [Fact]
    public void Hotlines_are_exactly_the_mandated_korean_and_mainland_china_numbers()
    {
        Assert.Equal(
            ["109", "1393", "1577-0199", "1388", "1588-9191", "1588-5644", "400-161-9995", "12355", "010-82951332"],
            CrisisHotlines.All.Select(h => h.Number));
        Assert.All(CrisisHotlines.All, h =>
        {
            Assert.True(h.Tel.All(char.IsAsciiDigit), h.Id);
            Assert.Equal(h.Number.Replace("-", string.Empty, StringComparison.Ordinal), h.Tel);
            Assert.Equal(h.Region == CrisisRegion.Kr ? "resources.regionKR" : "resources.regionCN", h.RegionLabelKey);
        });
        Assert.Equal(["kr-109", "cn-400"], CrisisHotlines.All.Where(h => h.Primary).Select(h => h.Id));
        Assert.Equal(CrisisHotlines.All.Count, CrisisHotlines.All.Select(h => h.Id).Distinct().Count());
    }

    [Fact]
    public void Every_hotline_key_exists_in_every_locale()
    {
        foreach (var hotline in CrisisHotlines.All)
        {
            foreach (var key in CrisisHotlines.LocaleKeysOf(hotline))
            {
                Assert.True(LocaleCatalog.Embedded.HasKey(key), $"missing locale key {key}");
            }
        }
    }

    [Fact]
    public void China_lines_are_gated_and_quick_calls_follow_the_web()
    {
        Assert.All(CrisisHotlines.Visible(false), h => Assert.Equal(CrisisRegion.Kr, h.Region));
        Assert.Equal(6, CrisisHotlines.Visible(false).Count);
        Assert.Equal(CrisisHotlines.All, CrisisHotlines.Visible(true));
        Assert.Equal(["109", "1393"], CrisisHotlines.QuickCall(false).Select(h => h.Number));
        Assert.Equal(["109", "400-161-9995"], CrisisHotlines.QuickCall(true).Select(h => h.Number));
        Assert.Throws<KeyNotFoundException>(() => CrisisHotlines.ById("us-988"));
    }

    [Fact]
    public void Tel_uris_dial_digits_only()
    {
        Assert.Equal("tel:15770199", CrisisHotlines.TelUri(CrisisHotlines.ById("kr-1577-0199")).ToString());
        Assert.Equal("tel:01082951332", CrisisHotlines.TelUri(CrisisHotlines.ById("cn-010")).ToString());
        var forged = CrisisHotlines.ById("kr-109") with { Tel = "109;ext" };
        Assert.Throws<ArgumentException>(() => CrisisHotlines.TelUri(forged));
    }

    [GeneratedRegex("""hotline!\(\s*"(?<id>[^"]+)",\s*"(?<number>[^"]+)",\s*"(?<tel>[^"]+)",\s*(?<region>Kr|Cn),\s*"(?<title>[^"]+)",\s*"(?<subtitle>[^"]+)",\s*"(?<hours>[^"]+)",\s*"(?<desc>[^"]+)",\s*(?<primary>true|false)\s*\)""")]
    private static partial Regex RustHotline();

    [Fact]
    public void Bundled_list_mirrors_hz_core_resources()
    {
        var source = File.ReadAllText(Path.Combine(I18nServiceTests.RepoRoot(), "crates", "hz-core", "src", "resources.rs"));
        var rust = RustHotline().Matches(source).ToList();
        Assert.Equal(CrisisHotlines.All.Count, rust.Count);
        for (var i = 0; i < rust.Count; i++)
        {
            var r = rust[i].Groups;
            var h = CrisisHotlines.All[i];
            Assert.Equal(r["id"].Value, h.Id);
            Assert.Equal(r["number"].Value, h.Number);
            Assert.Equal(r["tel"].Value, h.Tel);
            Assert.Equal(r["region"].Value == "Kr" ? CrisisRegion.Kr : CrisisRegion.Cn, h.Region);
            Assert.Equal(r["title"].Value, h.TitleKey);
            Assert.Equal(r["subtitle"].Value, h.SubtitleKey);
            Assert.Equal(r["hours"].Value, h.HoursKey);
            Assert.Equal(r["desc"].Value, h.DescriptionKey);
            Assert.Equal(r["primary"].Value == "true", h.Primary);
        }
    }
}
