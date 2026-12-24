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
    private const string DeletePath = "/api/v1/session/mailbox/delete";

    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private DeleteMailboxViewModel Create() => new(_vm.Api, _vm.Active, _vm.Sessions, _vm.Vault, _vm.Privacy, _vm.Dialogs,
        _vm.Navigator, _vm.Router, _vm.Messenger, _vm.I18n);

    private void Holds(long letters = 3, long replies = 2, long comments = 0, long retained = 0, DateTimeOffset? until = null,
        string? contact = null, string handle = "Letter ABCDE") => _vm.OnJson("GET", MailboxPath, new MailboxResponse
        {
            AnonymousHandle = handle, Letters = letters, Replies = replies, Comments = comments, RetainedLetters = retained, RetainedUntil = until, Contact = contact,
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
        // Which one: its handle and its server, so nobody deletes another letterbox than they mean.
        Assert.Equal(_vm.I18n.Format(LocaleKeys.MailboxWhich, ("handle", "Letter ABCDE")) + " (서울 1)", vm.WhichText);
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
        _vm.OnNoContent("POST", DeletePath);
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;

        _vm.Dialogs.ConfirmAnswer = false;
        await vm.DeleteCommand.ExecuteAsync(null);
        Assert.Equal(_vm.I18n[LocaleKeys.MailboxConfirmTitle], _vm.Dialogs.LastConfirm!.Value.Title);
        Assert.StartsWith(vm.WhichText, _vm.Dialogs.LastConfirm!.Value.Message, StringComparison.Ordinal);
        Assert.Empty(_vm.Requests("POST", DeletePath));

        _vm.Dialogs.ConfirmAnswer = true;
        // The screens forget first: one that is still loading would write the letters into the cleared vault again.
        var kept = 0;
        _vm.Router.OnForget = () => kept = _vm.Vault.GetLettersAsync(VmWorld.Origin).GetAwaiter().GetResult().Count;
        await vm.DeleteCommand.ExecuteAsync(null);
        Assert.Equal(1, kept);

        var request = Assert.Single(_vm.Requests("POST", DeletePath));
        Assert.Equal("Bearer " + VmWorld.Token, request.Header("Authorization"));
        Assert.Equal("""{"anonymousHandle":"Letter ABCDE"}""", request.Body);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Null(await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
        Assert.Empty(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
        Assert.Equal(["forget", "leave:" + LocaleKeys.MailboxDeleted], _vm.Router.Calls);
        Assert.False(vm.IsDeleting);
    }

    [Fact]
    public async Task Says_so_when_only_the_vault_could_not_be_cleared()
    {
        await KeepSomethingOnTheDeviceAsync();
        Holds();
        _vm.OnNoContent("POST", DeletePath);
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;
        // The vault's connection is gone, so every use of it fails.
        _vm.Vault.Dispose();

        await vm.DeleteCommand.ExecuteAsync(null);

        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Equal(["forget", "leave:" + LocaleKeys.MailboxDeletedVaultKept], _vm.Router.Calls);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task An_ended_session_never_looks_like_a_deletion(bool answered)
    {
        await KeepSomethingOnTheDeviceAsync();
        Holds();
        _vm.OnJson("GET", "/api/v1/session/me", M.Me() with { User = null }, HzJsonContext.Default.MeResponse);
        _vm.On("POST", DeletePath, _ => answered
            ? Responses.Error(HttpStatusCode.Unauthorized, "UNAUTHENTICATED")
            : throw new HttpRequestException("the answer was lost"));
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;

        await vm.DeleteCommand.ExecuteAsync(null);

        Assert.Equal(["leave:" + LocaleKeys.MailboxSessionEndedDevice], _vm.Router.Calls);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        // The code is how the user finds out, and the letterbox may still be there.
        Assert.Equal("46HZ-CODE-KEPT", await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
        Assert.Single(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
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
        Assert.True(vm.HasDeleteError);
        Assert.False(vm.CanRetryLoad, "the button that deletes is still there");
        Assert.True(vm.DeleteCommand.CanExecute(null));
        Assert.Equal(VmWorld.Token, await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
        Assert.Equal("46HZ-CODE-KEPT", await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
        Assert.Single(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
        Assert.Empty(_vm.Router.Calls);
        // Nobody knows whether the server got it: if the session is gone later, that is what will be said.
        Assert.True(await _vm.Sessions.SettleDeletionAsync(VmWorld.Origin));

        // The server answers again and still knows the session: nothing was deleted.
        _vm.Unreachable = false;
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnError("POST", DeletePath, HttpStatusCode.InternalServerError, "INTERNAL");
        await vm.DeleteCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.ErrorInternal, vm.ErrorKey);
        Assert.False(await _vm.Sessions.SettleDeletionAsync(VmWorld.Origin));
    }

    /// <summary>The answer comes when the user is already on another server: it is about the first one only.</summary>
    [Theory]
    [InlineData("deleted")]
    [InlineData("ended")]
    [InlineData("lost")]
    [InlineData("refused")]
    public async Task An_answer_after_a_change_of_server_touches_only_the_server_it_came_from(string answer)
    {
        await KeepSomethingOnTheDeviceAsync();
        Holds();
        var elsewhere = VmWorld.Server with { Id = "kr-busan-1", Origin = Core.Session.ServerOrigin.Parse("https://busan.46hz.kr") };
        await _vm.Sessions.SetTokenAsync(elsewhere.Origin, "tok-busan");
        _vm.OnJson("GET", "/api/v1/session/me", M.Me() with { User = null }, HzJsonContext.Default.MeResponse);
        _vm.On("POST", DeletePath, _ =>
        {
            _vm.Active.Connect(elsewhere);
            return answer switch
            {
                "deleted" => Responses.NoContent(),
                "ended" => Responses.Error(HttpStatusCode.Unauthorized, "UNAUTHENTICATED"),
                "refused" => Responses.Error(HttpStatusCode.TooManyRequests, "RATE_LIMITED"),
                _ => throw new HttpRequestException("the answer was lost"),
            };
        });
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;

        await vm.DeleteCommand.ExecuteAsync(null);

        Assert.Empty(_vm.Router.Calls);
        Assert.Empty(_vm.Requests("GET", "/api/v1/session/me"));
        Assert.Equal("tok-busan", await _vm.Sessions.GetTokenAsync(elsewhere.Origin));
        Assert.False(await _vm.Sessions.SettleDeletionAsync(elsewhere.Origin));
        Assert.Equal(answer is "ended" or "lost", await _vm.Sessions.SettleDeletionAsync(VmWorld.Origin));
        Assert.Equal(answer is "lost" or "refused", await _vm.Sessions.HasTokenAsync(VmWorld.Origin));
        Assert.Equal(answer == "deleted" ? 0 : 1, (await _vm.Vault.GetLettersAsync(VmWorld.Origin)).Count);
        Assert.Equal(answer == "deleted" ? null : "46HZ-CODE-KEPT", await _vm.Sessions.GetMigrationCodeAsync(VmWorld.Origin));
    }

    [Fact]
    public async Task Another_letterbox_than_the_one_on_the_screen_is_never_deleted()
    {
        Holds();
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;

        // Another one was opened meanwhile: the server refuses the handle.
        Holds(letters: 1, handle: "Letter FGHIJ");
        _vm.On("POST", DeletePath, _ => Responses.Json(HttpStatusCode.UnprocessableEntity,
            """{"error":{"code":"VALIDATION_FAILED","message":"x","fields":[{"field":"anonymousHandle","code":"mismatch"}]}}"""));
        await vm.DeleteCommand.ExecuteAsync(null);

        Assert.Equal(LocaleKeys.MailboxAnother, vm.ErrorKey);
        Assert.True(vm.HasDeleteError);
        Assert.Contains("Letter FGHIJ", vm.WhichText, StringComparison.Ordinal);
        Assert.False(vm.HasAccepted);
        Assert.False(vm.DeleteCommand.CanExecute(null));
        Assert.Empty(_vm.Router.Calls);

        // A tick for one letterbox does not count for the next, also when only the page was read again.
        vm.HasAccepted = true;
        await vm.OnAppearingAsync();
        Assert.True(vm.HasAccepted);
        Holds(handle: "Letter KLMNO");
        await vm.OnAppearingAsync();
        Assert.False(vm.HasAccepted);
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

        _vm.Unreachable = true;
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.CommonOffline, vm.ErrorKey);
        Assert.True(vm.CanRetryLoad);
        Assert.False(vm.HasDeleteError);
        _vm.Unreachable = false;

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
