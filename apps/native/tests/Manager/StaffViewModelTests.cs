using Hz46.Mgr.Core.Cli;
using Hz46.Mgr.Core.Models;
using Hz46.Mgr.Core.Services;
using Hz46.Mgr.Core.ViewModels;
using Hz46.Tests.Support;

namespace Hz46.Tests.Manager;

/// <summary>Everything a <see cref="StaffViewModel"/> needs, scripted.</summary>
internal sealed class StaffWorld
{
    public const string EnvFile = @"C:\46Hz\hz-server.env";
    public const string Words = "lantern meadow quartz";

    public StaffWorld(string? envFile = EnvFile)
    {
        Server = new HzServerCli(Runner, () => Docs.Server);
        State = new InstallationState(new MemoryPreferences(), new MgrStartupOptions { EnvFile = envFile });
        ViewModel = new StaffViewModel(Server, State, new ReswText(), Dialogs, new ManualTimeProvider());
        Runner.OnJson(["manage", "status"], Docs.ManageStatus());
        Runner.OnJson(["staff", "list"], Docs.StaffList(("lead", "ADMIN", "ACTIVE", 1), ("sol", "MODERATOR", "DISABLED", 1)));
    }

    public FakeProcessRunner Runner { get; } = new();

    public FakeDialogs Dialogs { get; } = new();

    public HzServerCli Server { get; }

    public InstallationState State { get; }

    public StaffViewModel ViewModel { get; }

    public StaffAccountItem Account(string loginId) => ViewModel.Accounts.Single(a => a.LoginId == loginId);

    /// <summary>No notice, title or text of the page holds the words.</summary>
    public void AssertWordsNowhere()
    {
        Assert.All(ViewModel.Notices, n => Assert.DoesNotContain("lantern", n.AccessibleText, StringComparison.Ordinal));
        Assert.All(ViewModel.Accounts, a => Assert.DoesNotContain("lantern", a.AccessibleText, StringComparison.Ordinal));
        Assert.DoesNotContain("lantern", ViewModel.SummaryText, StringComparison.Ordinal);
    }
}

public sealed class StaffViewModelTests
{
    [Fact]
    public async Task The_accounts_are_listed_with_what_matters_about_them()
    {
        var world = new StaffWorld();
        await world.ViewModel.OnAppearingAsync();

        Assert.True(world.ViewModel.IsAvailable);
        Assert.Equal(["lead", "sol"], world.ViewModel.Accounts.Select(a => a.LoginId));
        var lead = world.Account("lead");
        Assert.Equal("Admin · Active", lead.RoleAndStatusText);
        Assert.Equal("Never signed in", lead.LastLoginText);
        Assert.True(lead.CanDisable);
        Assert.False(lead.CanEnable);
        Assert.True(lead.CanAct);
        Assert.Equal("Issue new words to lead", lead.ResetAccessibleName);
        var sol = world.Account("sol");
        Assert.True(sol.CanEnable);
        Assert.Equal("Moderator · Disabled", sol.RoleAndStatusText);
        Assert.Equal("2 accounts; admins who can sign in: 1", world.ViewModel.SummaryText);
        Assert.Empty(world.ViewModel.Notices);
        Assert.Equal(["staff", "list", "--env-file", StaffWorld.EnvFile, "--json"], world.Runner.RunsOf("staff", "list").Single().Arguments);
    }

    [Fact]
    public async Task Each_card_says_how_the_account_signs_in()
    {
        // The clock reads 2026-11-03 10:00 UTC.
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "list"], Docs.StaffListWith(
            ("lead", "ADMIN", "ACTIVE", 2, null),
            ("one", "MODERATOR", "ACTIVE", 1, null),
            ("mira", "MODERATOR", "ACTIVE", 0, "2026-11-10T10:00:00.000Z"),
            ("kim", "ADMIN", "ACTIVE", 0, "2026-11-01T00:00:00.000Z"),
            ("sol", "MODERATOR", "ACTIVE", 0, null)));
        await world.ViewModel.OnAppearingAsync();

        Assert.Equal("2 passkeys", world.Account("lead").DetailsText);
        Assert.Equal("1 passkey", world.Account("one").DetailsText);
        Assert.StartsWith("Waiting for the first passkey (enrollment words valid until 2026-11-", world.Account("mira").DetailsText, StringComparison.Ordinal);
        Assert.StartsWith("No passkey, and the enrollment words expired 2026-1", world.Account("kim").DetailsText, StringComparison.Ordinal);
        Assert.EndsWith(": issue new words", world.Account("kim").DetailsText, StringComparison.Ordinal);
        Assert.Equal("No passkey and no enrollment words: issue new words to use it", world.Account("sol").DetailsText);
        // kim's words expired: only lead can sign in as an admin.
        Assert.Equal("5 accounts; admins who can sign in: 1", world.ViewModel.SummaryText);
        Assert.Empty(world.ViewModel.Notices);
    }

    [Fact]
    public async Task An_admin_waiting_to_enroll_with_words_that_still_work_counts_but_expired_words_do_not()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "list"], Docs.StaffListWith(("lead", "ADMIN", "ACTIVE", 0, "2026-11-10T10:00:00.000Z")));
        await world.ViewModel.OnAppearingAsync();
        Assert.Empty(world.ViewModel.Notices);
        Assert.Equal("1 accounts; admins who can sign in: 1", world.ViewModel.SummaryText);

        world.Runner.OnJson(["staff", "list"], Docs.StaffListWith(("lead", "ADMIN", "ACTIVE", 0, "2026-11-03T09:59:59.000Z")));
        await world.ViewModel.RefreshCommand.ExecuteAsync(null);
        var notice = Assert.Single(world.ViewModel.Notices);
        Assert.Equal(NoticeIds.NoAdmin, notice.Id);
        Assert.Contains("passkey or enrollment words", notice.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task No_admin_who_can_sign_in_is_a_warning()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "list"], Docs.StaffList(("lead", "ADMIN", "DISABLED", 1)));
        await world.ViewModel.OnAppearingAsync();

        var notice = Assert.Single(world.ViewModel.Notices);
        Assert.Equal(NoticeIds.NoAdmin, notice.Id);
        Assert.Equal(NoticeSeverity.Warning, notice.Severity);
    }

    [Fact]
    public async Task A_new_account_s_words_are_shown_once_and_kept_nowhere()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "add"], PageDocs.Words("mira", "MODERATOR", StaffWorld.Words));
        await world.ViewModel.OnAppearingAsync();
        Assert.False(world.ViewModel.CanAdd);

        world.ViewModel.NewLoginId = " mira ";
        world.ViewModel.NewDisplayName = "Mira";
        Assert.True(world.ViewModel.CanAdd);
        Assert.Equal(StaffRole.Moderator, world.ViewModel.SelectedRole?.Role);
        await world.ViewModel.AddCommand.ExecuteAsync(null);

        Assert.Equal(["staff", "add", "mira", "--role", "moderator", "--name", "Mira", "--env-file", StaffWorld.EnvFile, "--json"],
            world.Runner.RunsOf("staff", "add").Single().Arguments);
        var shown = Assert.Single(world.Dialogs.ShownOnce);
        Assert.Equal(StaffWorld.Words, shown.Value);
        Assert.Equal("Enrollment words for mira", shown.Title);
        Assert.Equal("Account mira added", world.ViewModel.Notices[0].Title);
        Assert.Equal(string.Empty, world.ViewModel.NewLoginId);
        world.AssertWordsNowhere();
        // The list is read again.
        Assert.Equal(2, world.Runner.RunsOf("staff", "list").Count());
    }

    [Fact]
    public async Task An_admin_role_is_passed_through()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "add"], PageDocs.Words("kim", "ADMIN", StaffWorld.Words));
        await world.ViewModel.OnAppearingAsync();
        world.ViewModel.NewLoginId = "kim";
        world.ViewModel.SelectedRole = world.ViewModel.Roles.Single(r => r.Role == StaffRole.Admin);

        await world.ViewModel.AddCommand.ExecuteAsync(null);

        Assert.Equal(["staff", "add", "kim", "--role", "admin", "--env-file", StaffWorld.EnvFile, "--json"],
            world.Runner.RunsOf("staff", "add").Single().Arguments);
    }

    [Fact]
    public async Task A_counselor_account_is_named_and_can_be_added()
    {
        // A counselor answers the letters of people aged 14 to 17: its card names the role, it is offered between the
        // moderator (still the default) and the admin, and it is created as a counselor, never as a moderator.
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "list"], Docs.StaffList(("lead", "ADMIN", "ACTIVE", 1), ("ana", "COUNSELOR", "ACTIVE", 1)));
        world.Runner.OnJson(["staff", "add"], PageDocs.Words("yun", "COUNSELOR", StaffWorld.Words));
        await world.ViewModel.OnAppearingAsync();

        Assert.Equal("Counselor", world.Account("ana").RoleText);
        Assert.Equal("Counselor · Active", world.Account("ana").RoleAndStatusText);
        // Only admins count as admins who can sign in.
        Assert.Equal("2 accounts; admins who can sign in: 1", world.ViewModel.SummaryText);
        Assert.Equal([StaffRole.Moderator, StaffRole.Counselor, StaffRole.Admin], world.ViewModel.Roles.Select(r => r.Role));
        Assert.Equal(["Moderator", "Counselor", "Admin"], world.ViewModel.Roles.Select(r => r.Label));
        Assert.Equal(StaffRole.Moderator, world.ViewModel.SelectedRole?.Role);

        world.ViewModel.NewLoginId = "yun";
        world.ViewModel.SelectedRole = world.ViewModel.Roles.Single(r => r.Role == StaffRole.Counselor);
        await world.ViewModel.AddCommand.ExecuteAsync(null);

        Assert.Equal(["staff", "add", "yun", "--role", "counselor", "--env-file", StaffWorld.EnvFile, "--json"],
            world.Runner.RunsOf("staff", "add").Single().Arguments);
        Assert.Equal(StaffWorld.Words, Assert.Single(world.Dialogs.ShownOnce).Value);
        world.AssertWordsNowhere();
    }

    [Fact]
    public async Task A_role_from_a_newer_hz_server_is_shown_as_it_is()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "list"], Docs.StaffList(("lead", "ADMIN", "ACTIVE", 1), ("rae", "AUDITOR", "ACTIVE", 1)));
        await world.ViewModel.OnAppearingAsync();

        Assert.Equal("AUDITOR", world.Account("rae").RoleText);
    }

    [Fact]
    public async Task New_words_need_a_confirmation_and_say_when_the_account_is_still_disabled()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "reset"], PageDocs.Words("sol", "MODERATOR", StaffWorld.Words, status: "DISABLED"));
        await world.ViewModel.OnAppearingAsync();

        world.Dialogs.Answer = false;
        await world.Account("sol").ResetCommand.ExecuteAsync(null);
        Assert.Empty(world.Runner.RunsOf("staff", "reset"));
        Assert.StartsWith("Issue new words to sol?|", Assert.Single(world.Dialogs.Confirmations), StringComparison.Ordinal);

        world.Dialogs.Answer = true;
        await world.Account("sol").ResetCommand.ExecuteAsync(null);

        Assert.Equal(["staff", "reset", "sol", "--env-file", StaffWorld.EnvFile, "--json"], world.Runner.RunsOf("staff", "reset").Single().Arguments);
        Assert.Equal(StaffWorld.Words, Assert.Single(world.Dialogs.ShownOnce).Value);
        var result = world.ViewModel.Notices[0];
        Assert.Equal("New words issued to sol", result.Title);
        Assert.Contains("still disabled", result.Message, StringComparison.Ordinal);
        world.AssertWordsNowhere();
    }

    [Fact]
    public async Task Disable_asks_first_and_shows_hz_server_s_refusal()
    {
        var world = new StaffWorld();
        world.Runner.On(["staff", "disable"], FakeProcessRunner.Error(1, "hz-server: refused: `lead` is the last ACTIVE ADMIN (add another admin first)\n"));
        await world.ViewModel.OnAppearingAsync();

        world.Dialogs.Answer = false;
        await world.Account("lead").DisableCommand.ExecuteAsync(null);
        Assert.Empty(world.Runner.RunsOf("staff", "disable"));

        world.Dialogs.Answer = true;
        await world.Account("lead").DisableCommand.ExecuteAsync(null);

        var result = world.ViewModel.Notices[0];
        Assert.Equal(NoticeSeverity.Error, result.Severity);
        Assert.Equal("lead was not changed", result.Title);
        Assert.Equal("refused: `lead` is the last ACTIVE ADMIN (add another admin first)", result.Message);
    }

    [Fact]
    public async Task Enable_needs_no_confirmation()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["staff", "enable"], PageDocs.Change("sol", "MODERATOR", "ACTIVE", changed: true));
        await world.ViewModel.OnAppearingAsync();

        await world.Account("sol").EnableCommand.ExecuteAsync(null);

        Assert.Empty(world.Dialogs.Confirmations);
        Assert.Equal(["staff", "enable", "sol", "--env-file", StaffWorld.EnvFile, "--json"], world.Runner.RunsOf("staff", "enable").Single().Arguments);
        Assert.Equal("sol is enabled", world.ViewModel.Notices[0].Title);
    }

    [Fact]
    public async Task A_running_server_of_another_version_is_left_alone()
    {
        var world = new StaffWorld();
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(runningVersion: "0.9.0"));
        await world.ViewModel.OnAppearingAsync();

        Assert.False(world.ViewModel.IsAvailable);
        Assert.Empty(world.Runner.RunsOf("staff"));
        Assert.Equal(NoticeIds.VersionDiffers, Assert.Single(world.ViewModel.Notices).Id);
    }

    [Fact]
    public async Task Without_an_environment_file_nothing_is_read()
    {
        var world = new StaffWorld(envFile: null);
        world.Runner.OnJson(["manage", "status"], Docs.ManageStatus(installed: false, envFile: null, healthOk: false));
        await world.ViewModel.OnAppearingAsync();

        Assert.Empty(world.Runner.RunsOf("staff"));
        Assert.Equal(NoticeIds.NoEnvFile, Assert.Single(world.ViewModel.Notices).Id);
        Assert.False(world.ViewModel.CanAdd);
    }
}
