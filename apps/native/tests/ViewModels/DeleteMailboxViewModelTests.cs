using System.Net;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

public sealed class DeleteMailboxViewModelTests : IDisposable
{
    private const string MailboxPath = "/api/v1/session/mailbox";

    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private DeleteMailboxViewModel Create() => new(_vm.Api, _vm.Active, _vm.Vault, _vm.Privacy, _vm.Dialogs, _vm.Navigator,
        _vm.Router, _vm.I18n);

    private void Holds(long letters = 3, long replies = 2, long comments = 0, long retained = 0, DateTimeOffset? until = null,
        string? contact = null) => _vm.OnJson("GET", MailboxPath, new MailboxResponse
        {
            Letters = letters, Replies = replies, Comments = comments, RetainedLetters = retained, RetainedUntil = until, Contact = contact,
        }, HzJsonContext.Default.MailboxResponse);

    private async Task KeepSomethingOnTheDeviceAsync()
    {
        await _vm.Vault.SaveLetterAsync(new Core.Vault.VaultLetter
        {
            Server = VmWorld.Origin.Value, Id = "l1", ProcessedText = "t", Status = LetterStatus.Approved, CreatedAt = M.Now,
        });
        await _vm.Sessions.SaveMigrationCodeAsync(VmWorld.Origin, "46HZ-CODE-KEPT");
    }

    [Fact]
    public async Task Says_what_goes_and_what_stays_before_anything_can_be_deleted()
    {
        Holds();
        var vm = Create();
        Assert.False(vm.HasLoaded);

        await vm.OnAppearingAsync();

        Assert.True(vm.HasLoaded);
        Assert.Equal(string.Join('\n',
            "• " + _vm.I18n.Format(LocaleKeys.MailboxGoesLetters, ("count", 3)),
            "• " + _vm.I18n.Format(LocaleKeys.MailboxGoesReplies, ("count", 2)),
            "• " + _vm.I18n[LocaleKeys.MailboxGoesProfile]), vm.GoesText);
        Assert.StartsWith("• " + _vm.I18n[LocaleKeys.MailboxStaysOrigins], vm.StaysText, StringComparison.Ordinal);
        Assert.Contains(_vm.I18n[LocaleKeys.MailboxStaysLaw], vm.StaysText, StringComparison.Ordinal);
        Assert.False(vm.HasAppeal);
        Assert.Null(vm.AppealText);

        // Only a tick makes the button work, and it can be taken back.
        Assert.False(vm.DeleteCommand.CanExecute(null));
        vm.HasAccepted = true;
        Assert.True(vm.DeleteCommand.CanExecute(null));
        vm.HasAccepted = false;
        Assert.False(vm.DeleteCommand.CanExecute(null));
    }

    [Theory]
    [InlineData("privacy@46hz.kr")]
    [InlineData(null)]
    public async Task Names_the_kept_copies_and_where_to_object(string? contact)
    {
        var until = M.Now.AddMonths(12);
        Holds(retained: 1, until: until, contact: contact);
        var vm = Create();

        await vm.OnAppearingAsync();

        Assert.StartsWith("• " + _vm.I18n.Format(LocaleKeys.MailboxStaysRetained, ("count", 1),
            ("date", DisplayFormat.Date(until, _vm.I18n.Culture))), vm.StaysText, StringComparison.Ordinal);
        Assert.True(vm.HasAppeal);
        Assert.Equal(contact is null
            ? _vm.I18n[LocaleKeys.LetterDeleteRetainedAppealFallback]
            : _vm.I18n.Format(LocaleKeys.LetterDeleteRetainedAppeal, ("contact", contact)), vm.AppealText);
    }

    [Fact]
    public async Task Deletes_after_one_more_question_and_clears_this_device()
    {
        await KeepSomethingOnTheDeviceAsync();
        Holds();
        _vm.OnNoContent("DELETE", MailboxPath);
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;

        _vm.Dialogs.ConfirmAnswer = false;
        await vm.DeleteCommand.ExecuteAsync(null);
        Assert.Equal(_vm.I18n[LocaleKeys.MailboxConfirmTitle], _vm.Dialogs.LastConfirm!.Value.Title);
        Assert.Empty(_vm.Requests("DELETE", MailboxPath));

        _vm.Dialogs.ConfirmAnswer = true;
        await vm.DeleteCommand.ExecuteAsync(null);

        Assert.Equal("Bearer " + VmWorld.Token, Assert.Single(_vm.Requests("DELETE", MailboxPath)).Header("Authorization"));
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Null(await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
        Assert.Empty(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
        Assert.Equal(["signout"], _vm.Router.Calls);
        Assert.Equal(LocaleKeys.MailboxDeleted, _vm.Router.SignedOutNotice);
    }

    [Fact]
    public async Task A_failed_deletion_keeps_everything_on_this_device_to_try_again()
    {
        await KeepSomethingOnTheDeviceAsync();
        Holds();
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;
        _vm.Unreachable = true;

        await vm.DeleteCommand.ExecuteAsync(null);

        Assert.Equal(LocaleKeys.CommonOffline, vm.ErrorKey);
        Assert.False(vm.CanRetryLoad, "the button that deletes is still there");
        Assert.True(vm.DeleteCommand.CanExecute(null));
        Assert.Equal(VmWorld.Token, await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Equal("46HZ-CODE-KEPT", await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
        Assert.Single(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
        Assert.Empty(_vm.Router.Calls);
    }

    [Fact]
    public async Task A_server_from_before_the_route_or_no_answer_offers_to_try_again()
    {
        _vm.On("GET", MailboxPath, _ => Responses.Error(HttpStatusCode.NotFound, "NOT_FOUND"));
        var vm = Create();
        var changed = new List<string?>();
        vm.PropertyChanged += (_, e) => changed.Add(e.PropertyName);

        await vm.OnAppearingAsync();
        Assert.Equal(LocaleKeys.MailboxLoadError, vm.ErrorKey);
        Assert.True(vm.CanRetryLoad);
        Assert.Contains(nameof(DeleteMailboxViewModel.CanRetryLoad), changed);
        vm.HasAccepted = true;
        Assert.False(vm.DeleteCommand.CanExecute(null), "nothing is deleted before the user could read what goes");

        Holds();
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.False(vm.CanRetryLoad);
        Assert.Null(vm.ErrorKey);
        Assert.True(vm.DeleteCommand.CanExecute(null));
    }

    [Fact]
    public async Task Leads_to_the_helplines_and_the_privacy_policy()
    {
        var vm = Create();
        await vm.OpenExitCommand.ExecuteAsync(null);
        Assert.Equal((AppRoutes.Exit, false), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.True(vm.HasPrivacyPolicy);
        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);
        Assert.Equal([new Uri("https://seoul.46hz.kr/privacy")], _vm.Browser.Opened);
    }
}
