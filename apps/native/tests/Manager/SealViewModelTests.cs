using System.Reflection;
using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

public sealed class SealViewModelTests
{
    private const string EnvFile = @"C:\46Hz\hz-server.env";
    private const string Home = @"C:\46Hz";

    private static (SealViewModel ViewModel, FakeProcessRunner Runner) Create()
    {
        var runner = new FakeProcessRunner();
        var server = new HzServerCli(runner, () => Docs.Server);
        var state = new InstallationState(new MemoryPreferences(), new MgrStartupOptions { EnvFile = EnvFile });
        runner.OnJson(["manage", "status"], Docs.ManageStatus());
        runner.OnJson(["seal", "status"], PageDocs.SealStatus(Home));
        runner.OnJson(["origin", "stats"], Docs.OriginStats());
        return (new SealViewModel(server, state, new ReswText(), new ManualTimeProvider()), runner);
    }

    [Fact]
    public async Task Keys_show_fingerprints_and_expiry_and_counts_per_seal_state()
    {
        var (vm, runner) = Create();
        await vm.OnAppearingAsync();

        Assert.True(vm.SealOk);
        Assert.Equal("The keys load as a starting server loads them.", vm.SealStateText);
        Assert.Equal(2, vm.Keys.Count);
        var signing = vm.Keys[0];
        Assert.Equal("Server signing key", signing.Role);
        Assert.Equal(string.Join(' ', Enumerable.Repeat("AAAA", 10)), signing.FingerprintText);
        Assert.False(signing.HasProblem);
        var representative = vm.Keys[1];
        Assert.Equal("Representative's key 1", representative.Role);
        Assert.StartsWith("expires on ", representative.ExpiryText, StringComparison.Ordinal);

        Assert.True(vm.HasCounts);
        Assert.Equal(["Sealed", "Not sealed: no key", "No address to seal", "Sealing failed"], vm.Counts.Select(c => c.StateLabel));
        var sealedRow = vm.Counts[0];
        Assert.Equal("12", sealedRow.Last24Text);
        Assert.Equal("340", sealedRow.Last30Text);
        Assert.Equal("1,200", sealedRow.AllTimeText);
        Assert.Equal("Sealed: 12 in the last 24 hours, 340 in the last 30 days, 1,200 in all", sealedRow.AccessibleText);
        Assert.Equal("Origin records are kept for 3 months, then deleted.", vm.RetentionText);
        Assert.Equal("No seal failure is recorded.", vm.NewestFailedText);
        Assert.Empty(vm.Notices);
        Assert.Equal(["seal", "status", "--env-file", EnvFile, "--json"], runner.RunsOf("seal", "status").Single().Arguments);
    }

    [Fact]
    public async Task Failures_missing_addresses_and_key_problems_are_notices()
    {
        var (vm, runner) = Create();
        runner.OnJson(["seal", "status"], PageDocs.SealStatus(Home, ok: false, readable: true, expiresSoon: true,
            error: "the representative's key expired", warnings: ["other users can read the signing key file"]));
        runner.OnJson(["origin", "stats"], Docs.OriginStats(failed30: 2, failed24: 1, noAddress30: 4, noAddress24: 0));
        await vm.OnAppearingAsync();

        Assert.False(vm.SealOk);
        Assert.Equal("The keys do not load: the representative's key expired", vm.SealStateText);
        Assert.True(vm.Keys[0].HasProblem);
        Assert.Equal("Other users can read this file: a production service refuses to start", vm.Keys[0].StateText);
        Assert.True(vm.Keys[1].HasProblem);
        var ids = vm.Notices.Select(n => n.Id).ToList();
        Assert.Contains(NoticeIds.SealKeys, ids);
        Assert.Contains(NoticeIds.SealWarning, ids);
        Assert.Contains(NoticeIds.SealFailures, ids);
        Assert.Contains(NoticeIds.NoAddress, ids);
        Assert.Equal(NoticeSeverity.Error, vm.Notices[0].Severity);
        Assert.True(vm.Counts.Single(c => c.State == "FAILED").IsProblem);
        Assert.False(vm.Counts.Single(c => c.State == "SEALED").IsProblem);
    }

    [Fact]
    public async Task No_keys_configured_is_a_warning_and_counts_still_show()
    {
        var (vm, runner) = Create();
        runner.OnJson(["seal", "status"], PageDocs.SealStatus(Home, configured: false, ok: false));
        runner.OnJson(["origin", "stats"], Docs.OriginStats(sealConfigured: false));
        await vm.OnAppearingAsync();

        Assert.Empty(vm.Keys);
        Assert.Equal(NoticeIds.SealNotConfigured, Assert.Single(vm.Notices).Id);
        Assert.True(vm.HasCounts);
    }

    [Fact]
    public async Task Unavailable_counts_are_said_and_the_keys_still_show()
    {
        var (vm, runner) = Create();
        runner.On(["origin", "stats"], FakeProcessRunner.Error(1, "hz-server: there is no database at C:\\46Hz\\data\\46hz.db\n"));
        await vm.OnAppearingAsync();

        Assert.False(vm.HasCounts);
        Assert.Equal(2, vm.Keys.Count);
        var notice = Assert.Single(vm.Notices);
        Assert.Equal(NoticeIds.OriginUnavailable, notice.Id);
        Assert.Contains("no database", notice.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task The_page_only_reads_and_has_no_way_to_open_a_seal()
    {
        var (vm, runner) = Create();
        await vm.OnAppearingAsync();
        await vm.RefreshCommand.ExecuteAsync(null);

        Assert.All(runner.Runs, r => Assert.Contains(r.Arguments[0], new[] { "manage", "seal", "origin" }));
        Assert.DoesNotContain(runner.Runs, r => r.Arguments.Contains("unseal") || r.Arguments.Contains("open"));
        var members = typeof(SealViewModel).GetMembers(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static)
            .Select(m => m.Name);
        Assert.DoesNotContain(members, name => name.Contains("Unseal", StringComparison.OrdinalIgnoreCase)
            || name.Contains("Decrypt", StringComparison.OrdinalIgnoreCase)
            || name.StartsWith("Open", StringComparison.OrdinalIgnoreCase));
    }
}
