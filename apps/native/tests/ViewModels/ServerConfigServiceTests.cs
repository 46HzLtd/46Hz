using System.Net;
using System.Text.Json;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

public sealed class ServerConfigServiceTests : IDisposable
{
    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    [Fact]
    public async Task Length_rules_are_the_generated_defaults_until_the_server_answers()
    {
        var config = _vm.Config;
        var defaults = ConfigValidation.Defaults;
        Assert.Same(defaults, config.Validation);
        Assert.Equal((int)defaults.LetterMin, config.LetterMin);
        Assert.Equal((int)defaults.LetterMax, config.LetterMax);
        Assert.Equal((int)defaults.ReplyMin, config.ReplyMin);
        Assert.Equal((int)defaults.ReplyMax, config.ReplyMax);
        Assert.Equal((int)defaults.CommentMax, config.CommentMax);

        var live = defaults with
        {
            LetterMin = defaults.LetterMin + 15,
            ReplyMax = defaults.ReplyMax - 500,
            CommentMax = defaults.CommentMax - 100,
        };
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Validation = live }, HzJsonContext.Default.PublicConfig);
        await config.GetAsync();

        Assert.Equal(live, config.Validation);
        Assert.Equal((int)live.LetterMin, config.LetterMin);
        Assert.Equal((int)live.ReplyMax, config.ReplyMax);
        Assert.Equal((int)live.CommentMax, config.CommentMax);
    }

    [Theory]
    [InlineData(true, true)]
    [InlineData(false, false)]
    [InlineData(null, false)]
    public async Task The_counselor_pool_is_on_only_when_the_server_says_so(bool? flag, bool expected)
    {
        var config = _vm.Config;
        Assert.False(config.CounselorPool);

        // Absent (an older server, which has no such pool) reads as off.
        var json = JsonSerializer.Serialize(M.Config() with { CounselorPool = flag }, HzJsonContext.Default.PublicConfig);
        Assert.Equal(flag is not null, json.Contains("\"counselorPool\"", StringComparison.Ordinal));
        _vm.On("GET", "/api/v1/config/public", _ => Responses.Json(HttpStatusCode.OK, json));
        await config.GetAsync();

        Assert.Equal(expected, config.CounselorPool);
    }

    [Fact]
    public void Length_rules_an_older_server_does_not_send_keep_their_generated_defaults()
    {
        // .NET 11's source generator sets an init-only property only when the JSON has it. Up to .NET 10 the missing
        // ones became 0, so a server older than a length rule would have set that limit to 0 (letterMax 0: no letter
        // could be written). The compatibility with older servers relies on the generated defaults surviving.
        var json = JsonSerializer.SerializeToNode(M.Config(), HzJsonContext.Default.PublicConfig)!.AsObject();
        var validation = json["validation"]!.AsObject();
        foreach (var newer in new[] { "letterMax", "replyMax", "selectedTextMax", "staffReasonMax" })
        {
            Assert.True(validation.Remove(newer), newer);
        }

        var parsed = json.Deserialize(HzJsonContext.Default.PublicConfig)!.Validation;

        var defaults = ConfigValidation.Defaults;
        Assert.Equal(defaults.LetterMax, parsed.LetterMax);
        Assert.Equal(defaults.ReplyMax, parsed.ReplyMax);
        Assert.Equal(defaults.SelectedTextMax, parsed.SelectedTextMax);
        Assert.Equal(defaults.StaffReasonMax, parsed.StaffReasonMax);
        Assert.Equal(M.Config().Validation.LetterMin, parsed.LetterMin);
        Assert.True(parsed.LetterMax > 0);
    }

    [Fact]
    public async Task Lease_and_code_prefix_are_the_build_defaults_until_the_server_answers()
    {
        var config = _vm.Config;
        Assert.Equal(BuildDefaults.LeaseDurationMinutes, config.LeaseMinutes);
        Assert.Equal(BuildDefaults.MigrationCodePrefix, config.MigrationCodePrefix);

        var lease = BuildDefaults.LeaseDurationMinutes + 5;
        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config(prefix: "HZTEST-") with { Claiming = new ConfigClaiming { LeaseDurationMinutes = lease } },
            HzJsonContext.Default.PublicConfig);
        await config.GetAsync();

        Assert.Equal(lease, config.LeaseMinutes);
        Assert.Equal("HZTEST-", config.MigrationCodePrefix);
    }

    [Fact]
    public async Task Origin_retention_is_the_servers_live_value_and_the_build_default_without_one()
    {
        var config = _vm.Config;
        Assert.Equal(BuildDefaults.OriginRetentionMonths, config.OriginRetentionMonths);

        var months = BuildDefaults.OriginRetentionMonths + 4;
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = months } },
            HzJsonContext.Default.PublicConfig);
        await config.GetAsync();
        Assert.Equal(months, config.OriginRetentionMonths);

        // A server from before the value was published sends no `privacy` at all; a value that is no month count is
        // not shown either.
        var older = JsonSerializer.SerializeToNode(M.Config(), HzJsonContext.Default.PublicConfig)!.AsObject();
        Assert.False(older.ContainsKey("privacy"));
        _vm.On("GET", "/api/v1/config/public", _ => Responses.Json(HttpStatusCode.OK, older.ToJsonString()));
        await config.GetAsync(refresh: true);
        Assert.Null(config.Current!.Privacy);
        Assert.Equal(BuildDefaults.OriginRetentionMonths, config.OriginRetentionMonths);

        foreach (var privacy in new[] { new ConfigPrivacy(), new ConfigPrivacy { OriginRetentionMonths = 0 }, new ConfigPrivacy { OriginRetentionMonths = -2 } })
        {
            _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Privacy = privacy }, HzJsonContext.Default.PublicConfig);
            await config.GetAsync(refresh: true);
            Assert.Equal(privacy.OriginRetentionMonths, config.Current!.Privacy!.OriginRetentionMonths);
            Assert.Equal(BuildDefaults.OriginRetentionMonths, config.OriginRetentionMonths);
        }
    }

    [Fact]
    public async Task Troubling_retention_and_appeal_contact_trim_values_and_tolerate_omission()
    {
        var config = _vm.Config;
        Assert.Null(config.TroublingRetentionMonths);
        Assert.Null(config.RetentionAppealContact);

        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with
            {
                Privacy = new ConfigPrivacy
                {
                    OriginRetentionMonths = 6,
                    TroublingRetentionMonths = 24,
                    RetentionAppealContact = "  privacy@46hz.kr  ",
                },
            },
            HzJsonContext.Default.PublicConfig);
        await config.GetAsync(refresh: true);

        Assert.Equal(24, config.TroublingRetentionMonths);
        Assert.Equal("privacy@46hz.kr", config.RetentionAppealContact);

        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with
            {
                Privacy = new ConfigPrivacy
                {
                    TroublingRetentionMonths = 0,
                    RetentionAppealContact = "   ",
                },
            },
            HzJsonContext.Default.PublicConfig);
        await config.GetAsync(refresh: true);

        Assert.Null(config.TroublingRetentionMonths);
        Assert.Null(config.RetentionAppealContact);
    }
}
