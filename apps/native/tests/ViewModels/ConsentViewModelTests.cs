using System.Net;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

/// <summary>The consent asked again after its wording changed (<c>consentRenewal</c>, <c>CONSENT_REQUIRED</c>).</summary>
public sealed class ConsentViewModelTests : IDisposable
{
    private const string ConsentPath = "/api/v1/session/consent";

    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private ConsentViewModel Create() => new(_vm.Api, _vm.Config, _vm.Privacy, _vm.Navigator, _vm.Messenger, _vm.I18n);

    /// <summary>What the server asks for (<c>null</c>: nothing), and the months it publishes.</summary>
    private void Asks(string? version, bool months = true)
    {
        _vm.OnJson("GET", "/api/v1/session/me", M.Me() with { User = M.User() with { ConsentRenewal = version } }, HzJsonContext.Default.MeResponse);
        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with { Privacy = months ? new ConfigPrivacy { OriginRetentionMonths = 5, TroublingRetentionMonths = 18 } : null },
            HzJsonContext.Default.PublicConfig);
    }

    [Fact]
    public async Task Asks_with_the_servers_months_and_sends_the_version_it_shows()
    {
        Asks(M.ConsentVersion);
        // The app connected before the server's months changed: the wording states the ones of now.
        _vm.OnJson("GET", "/api/v1/config/public", M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = 3, TroublingRetentionMonths = 12 } },
            HzJsonContext.Default.PublicConfig);
        await _vm.Config.GetAsync();
        Asks(M.ConsentVersion);
        var vm = Create();
        var renewed = 0;
        vm.Renewed += (_, _) => renewed++;
        await vm.OnAppearingAsync();

        Assert.True(vm.IsAsking && vm.IsRefusable);
        Assert.Contains("18", vm.ConsentRetentionText, StringComparison.Ordinal);
        Assert.Equal(_vm.I18n[LocaleKeys.ConsentChanges], string.Join('\n', vm.Changes));
        await vm.AgreeCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.OnboardingConsentRequired, vm.ErrorKey);
        Assert.Empty(_vm.Requests("POST", ConsentPath));

        vm.HasConsented = true;
        Assert.False(vm.HasError);
        // Back from the policy or the helplines: the box stays ticked.
        await vm.OnAppearingAsync();
        Assert.True(vm.HasConsented);

        _vm.OnJson("POST", ConsentPath, M.User(), HzJsonContext.Default.UserProfile);
        await vm.AgreeCommand.ExecuteAsync(null);

        var body = Assert.Single(_vm.Requests("POST", ConsentPath)).Body;
        Assert.Contains($"\"consentVersion\":\"{M.ConsentVersion}\"", body, StringComparison.Ordinal);
        Assert.Contains("\"sensitiveConsent\":true", body, StringComparison.Ordinal);
        Assert.True(vm.IsDone && !vm.IsAsking && !vm.IsRefusable);
        Assert.Equal(1, renewed);
        await vm.CloseCommand.ExecuteAsync(null);
        Assert.Equal(1, _vm.Navigator.BackCount);
    }

    [Fact]
    public async Task An_older_build_never_shows_its_wording_as_the_new_one()
    {
        Asks("2999-01-01");
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.IsOutdated && vm.IsRefusable && !vm.IsAsking);

        // The wording changed while the page stood open.
        Asks(M.ConsentVersion);
        var open = Create();
        await open.OnAppearingAsync();
        open.HasConsented = true;
        _vm.On("POST", ConsentPath, _ => Responses.Json(HttpStatusCode.UnprocessableEntity,
            """{"error":{"code":"VALIDATION_FAILED","fields":[{"field":"consentVersion","code":"outdated"}]}}"""));
        await open.AgreeCommand.ExecuteAsync(null);
        Assert.True(open.IsOutdated && !open.HasError);
    }

    [Fact]
    public async Task Without_the_retention_months_no_consent_is_taken()
    {
        Asks(M.ConsentVersion, months: false);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.False(vm.IsAsking);
        Assert.Equal(LocaleKeys.OnboardingConsentUnavailable, vm.ErrorKey);
        Assert.True(vm.CanRetryLoad);
    }

    [Fact]
    public async Task Offline_it_can_be_read_again_and_nothing_asked_says_so()
    {
        _vm.Unreachable = true;
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.CanRetryLoad);

        _vm.Unreachable = false;
        Asks(null);
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.True(vm.IsDone && !vm.CanRetryLoad);
    }

    [Fact]
    public async Task A_letter_opened_before_the_consent_is_claimed_once_it_is_given_and_not_before()
    {
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        _vm.OnError("POST", "/api/v1/letters/l1/claim", HttpStatusCode.Forbidden, "CONSENT_REQUIRED");
        using var composer = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        composer.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = "l1" });
        await composer.OnAppearingAsync();
        Assert.True(composer.IsUnavailable);
        Assert.Equal(LocaleKeys.ErrorConsentRequired, composer.ErrorKey);
        // Back without consenting: it does not ask again by itself.
        await composer.OnAppearingAsync();
        Assert.Single(_vm.Requests("POST", "/api/v1/letters/l1/claim"));

        _vm.Messenger.Send(new ConsentRenewedMessage(M.User()));
        Assert.Equal(2, _vm.Requests("POST", "/api/v1/letters/l1/claim").Count);

        // Under the consent page (Android) it claims when it shows again, and once only; left for good (Windows), never:
        // the letter would be reserved for nobody.
        composer.OnDisappearing();
        _vm.Messenger.Send(new ConsentRenewedMessage(M.User()));
        Assert.Equal(2, _vm.Requests("POST", "/api/v1/letters/l1/claim").Count);
        await composer.OnAppearingAsync();
        Assert.Equal(3, _vm.Requests("POST", "/api/v1/letters/l1/claim").Count);
        composer.Dispose();
        _vm.Messenger.Send(new ConsentRenewedMessage(M.User()));
        Assert.Equal(3, _vm.Requests("POST", "/api/v1/letters/l1/claim").Count);
    }

    [Fact]
    public async Task A_page_left_open_on_another_tab_goes_back_once_the_consent_was_given()
    {
        Asks(M.ConsentVersion);
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.OnDisappearing();
        _vm.Messenger.Send(new ConsentRenewedMessage(M.User()));
        Assert.True(vm.IsDone && !vm.IsAsking);
        await vm.OnAppearingAsync();
        Assert.Equal(1, _vm.Navigator.BackCount);
    }

    [Fact]
    public async Task An_ended_session_is_said_and_never_an_empty_page()
    {
        Asks(null);
        _vm.OnJson("GET", "/api/v1/session/me", M.Me() with { User = null }, HzJsonContext.Default.MeResponse);
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.Equal(LocaleKeys.ErrorUnauthenticated, vm.ErrorKey);
        Assert.True(vm.CanRetryLoad);
    }

    [Fact]
    public async Task Somebody_who_left_leaves_nothing_on_it()
    {
        Asks(M.ConsentVersion);
        var vm = Create();
        await vm.OnAppearingAsync();
        vm.HasConsented = true;
        _vm.Messenger.Send(new LetterboxLeftMessage());
        Assert.False(vm.HasConsented || vm.IsAsking);
        await vm.OnAppearingAsync();
        Assert.Equal(1, _vm.Navigator.BackCount);
    }

    [Fact]
    public async Task A_refused_letter_raises_it_once_and_keeps_the_session()
    {
        var asked = 0;
        _vm.Sessions.ConsentRequired += (_, e) => asked += e.Origin == VmWorld.Origin ? 1 : 0;
        _vm.OnError("POST", "/api/v1/letters/l1/claim", HttpStatusCode.Forbidden, "CONSENT_REQUIRED");
        var refused = await Assert.ThrowsAsync<ApiException>(() => _vm.Api.ClaimLetterAsync("l1"));
        Assert.Equal(ErrorCode.ConsentRequired, refused.Code);
        Assert.Equal(1, asked);
        Assert.Equal(VmWorld.Token, await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
    }
}
