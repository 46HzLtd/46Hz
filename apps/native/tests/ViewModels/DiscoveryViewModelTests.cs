using System.Net;
using System.Text.Json;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;
using Hz46.Tests.Discovery;
using Hz46.Tests.Support;
using ManualTimeProvider = Hz46.Tests.Support.ManualTimeProvider;

namespace Hz46.Tests.ViewModels;

/// <summary>Signed directory (shared fixture) + per-host health answers, wired into a <see cref="ServerSelectionService"/>.</summary>
internal sealed class DiscoveryWorld
{
    private static SignatureFixture F => SignatureFixture.Instance;

    public DiscoveryWorld(VmWorld vm)
    {
        IndexerHandler = new FakeHttpHandler(request => Indexer(request));
        HealthHandler = new FakeHttpHandler(request =>
        {
            var authority = request.RequestUri!.GetComponents(UriComponents.SchemeAndServer, UriFormat.UriEscaped);
            if (!Health.TryGetValue(authority, out var serverId))
            {
                throw new HttpRequestException("connection refused");
            }
            var id = serverId is null ? "null" : $"\"{serverId}\"";
            return Responses.Json(HttpStatusCode.OK,
                $$"""{"status":"ok","service":"46hz-server","serverId":{{id}},"version":"1.0.0","dbEngine":"embedded","schemaVersion":2,"uptimeSeconds":5}""");
        });
        var options = new DiscoveryOptions
        {
            IndexerUrls = [ServerOrigin.Parse("https://indexer.example.com")],
            PinnedKeys = [F.Pinned],
        };
        var clock = new ManualTimeProvider(SignatureFixture.DirectoryGeneratedAt.AddMinutes(1));
        Selection = new ServerSelectionService(
            new IndexerClient(new HttpClient(IndexerHandler), options, clock),
            new ServerHealthClient(new HttpClient(HealthHandler), options),
            vm.Preferences, vm.Active, clock);
    }

    public Func<HttpRequestMessage, HttpResponseMessage> Indexer { get; set; } =
        _ => Responses.Bytes(HttpStatusCode.OK, F.Servers.Body, ("X-Hz-Signature", F.Servers.Header));

    /// <summary>Healthy hosts → reported serverId (absent = connection refused).</summary>
    public Dictionary<string, string?> Health { get; } = new(StringComparer.Ordinal);

    public FakeHttpHandler IndexerHandler { get; }

    public FakeHttpHandler HealthHandler { get; }

    public ServerSelectionService Selection { get; }

    public static void Tamper(DiscoveryWorld world) =>
        world.Indexer = _ => Responses.Bytes(HttpStatusCode.OK, [.. F.Servers.Body.Select((b, i) => i == 20 ? (byte)(b ^ 1) : b)],
            ("X-Hz-Signature", F.Servers.Header));
}

public sealed class AppShellViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new(connected: false);

    /// <summary>The event stream behind the shell: reconnect delays run on the world's manual clock (they pass only
    /// when a test advances it), with no jitter.</summary>
    private readonly LiveEventsService _live;

    public AppShellViewModelTests() =>
        _live = new LiveEventsService(
            new HzSseClient(new HttpClient(_vm.Handler) { Timeout = Timeout.InfiniteTimeSpan }, _vm.Active, _vm.Sessions,
                timeProvider: _vm.Clock, random: () => 1.0),
            _vm.Messenger, _vm.MainThread);

    public void Dispose()
    {
        _live.Dispose();
        _vm.Dispose();
    }

    private AppShellViewModel Shell(DiscoveryWorld discovery) => new(
        discovery.Selection, _vm.Active, _vm.Sessions, _vm.Api, _vm.Config, _live, _vm.Navigator, _vm.MainThread, _vm.Messenger, _vm.I18n);

    /// <summary>The user leaves on purpose: the screens both apps keep alive forget the person. A session that merely
    /// expires leaves the unsent letter for its writer.</summary>
    [Fact]
    public async Task Leaving_clears_what_the_kept_screens_hold_and_an_expiry_does_not()
    {
        var shell = Shell(new DiscoveryWorld(_vm));
        _vm.Active.Connect(VmWorld.Server);
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(M.InboxLetter("l1", "편지")), HzJsonContext.Default.InboxResponse);
        var write = new WriteLetterViewModel(_vm.Api, _vm.Config, _vm.Safety, _vm.Navigator, _vm.MainThread, _vm.Messenger, _vm.I18n, _vm.Clipboard);
        var inbox = new InboxViewModel(_vm.Api, _vm.Active, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Messenger, _vm.I18n);
        await inbox.OnAppearingAsync();
        Assert.True(inbox.HasLetters);
        write.Text = "아직 보내지 않은 이야기";

        await shell.SignedOutAsync(LocaleKeys.ErrorUnauthenticated);
        Assert.Equal("아직 보내지 않은 이야기", write.Text);

        await shell.LeaveAsync(LocaleKeys.MailboxDeleted);
        Assert.Empty(write.Text);
        Assert.Empty(inbox.Letters);
        Assert.Empty(inbox.SentReplies);
        Assert.False(inbox.HasLetters);
        Assert.Equal((AppRoutes.Onboarding, true), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.Equal(LocaleKeys.MailboxDeleted, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    /// <summary>The consent is asked for on top of the page that was refused, which keeps what was typed; never for a server
    /// the user has left.</summary>
    [Fact]
    public async Task A_missing_consent_is_asked_for_on_top_of_the_page()
    {
        var shell = Shell(new DiscoveryWorld(_vm));
        _vm.Active.Connect(VmWorld.Server);
        _vm.Sessions.NotifyConsentRequired(VmWorld.Origin);
        Assert.Empty(_vm.Navigator.Calls);

        await shell.CompleteSignInAsync(AppRoutes.Write);
        _vm.Sessions.NotifyConsentRequired(ServerOrigin.Parse("https://other.example.com"));
        Assert.Equal(AppRoutes.Write, _vm.Navigator.Last.Route);
        _vm.Sessions.NotifyConsentRequired(VmWorld.Origin);
        Assert.Equal((AppRoutes.Consent, false), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.True(shell.IsSignedIn);
    }

    /// <summary>The refused deletion raises the shell's own "session ended" first; what the deletion has to say about
    /// the letterbox is the notice that stays.</summary>
    [Fact]
    public async Task The_notice_of_an_unconfirmed_deletion_wins_over_the_expired_session()
    {
        var shell = Shell(new DiscoveryWorld(_vm));
        _vm.Active.Connect(VmWorld.Server);
        await shell.CompleteSignInAsync(AppRoutes.Settings);
        _vm.OnJson("GET", "/api/v1/session/mailbox", new MailboxResponse { AnonymousHandle = "Letter ABCDE", Letters = 1 },
            HzJsonContext.Default.MailboxResponse);
        _vm.OnError("POST", "/api/v1/session/mailbox/delete", HttpStatusCode.Unauthorized, "UNAUTHENTICATED");
        var vm = new DeleteMailboxViewModel(_vm.Api, _vm.Active, _vm.Sessions, _vm.Vault, _vm.Privacy, _vm.Dialogs, _vm.Navigator,
            shell, _vm.Messenger, _vm.I18n);
        await vm.OnAppearingAsync();
        vm.HasAccepted = true;

        await vm.DeleteCommand.ExecuteAsync(null);

        Assert.False(shell.IsSignedIn);
        Assert.Equal((AppRoutes.Onboarding, true), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.Equal(LocaleKeys.MailboxSessionEndedDevice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    /// <summary>The answer to the deletion was lost while offline: when the session turns out to be gone later, the
    /// letterbox may be deleted, which is more than "your session has ended".</summary>
    [Fact]
    public async Task A_session_gone_after_an_unanswered_deletion_says_what_may_have_happened()
    {
        var shell = Shell(new DiscoveryWorld(_vm));
        _vm.Active.Connect(VmWorld.Server);
        var write = new WriteLetterViewModel(_vm.Api, _vm.Config, _vm.Safety, _vm.Navigator, _vm.MainThread, _vm.Messenger, _vm.I18n, _vm.Clipboard);
        write.Text = "아직 보내지 않은 이야기";
        await _vm.Sessions.MarkDeletionUnconfirmedAsync(VmWorld.Origin);

        await shell.SignedOutAsync(LocaleKeys.ErrorUnauthenticated);
        Assert.Equal(LocaleKeys.MailboxSessionEndedDevice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Empty(write.Text);

        // Said once, and never about the next letterbox.
        await shell.SignedOutAsync(LocaleKeys.ErrorUnauthenticated);
        Assert.Equal(LocaleKeys.ErrorUnauthenticated, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        await _vm.Sessions.MarkDeletionUnconfirmedAsync(VmWorld.Origin);
        await _vm.Sessions.SetTokenAsync(VmWorld.Origin, "tok-of-another-letterbox");
        Assert.False(await _vm.Sessions.SettleDeletionAsync(VmWorld.Origin));

        // Signing out on purpose is not a session that ended.
        await _vm.Sessions.MarkDeletionUnconfirmedAsync(VmWorld.Origin);
        await shell.LeaveAsync();
        Assert.Equal(AppRoutes.Onboarding, _vm.Navigator.Last.Route);
        Assert.Null(_vm.Navigator.Last.Parameters);
        Assert.False(await _vm.Sessions.SettleDeletionAsync(VmWorld.Origin));
    }

    /// <summary>The app was closed, or the user went to another server, before anything said what became of the deletion:
    /// the next time this server is asked, the notice still comes, whatever tells that the session is gone.</summary>
    [Theory]
    [InlineData("no user")]
    [InlineData("expired")]
    [InlineData("no token")]
    [InlineData("offline first")]
    public async Task An_unanswered_deletion_is_remembered_until_the_session_is_asked_for(string how)
    {
        await _vm.Sessions.MarkDeletionUnconfirmedAsync(VmWorld.Origin);
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        _vm.OnJson("GET", "/api/v1/session/me", M.Me() with { User = null }, HzJsonContext.Default.MeResponse);
        if (how == "expired")
        {
            _vm.OnError("GET", "/api/v1/session/me", HttpStatusCode.Unauthorized, "UNAUTHENTICATED");
        }
        else if (how == "no token")
        {
            await _vm.Sessions.ClearTokenAsync(VmWorld.Origin);
        }
        // A new shell, as after a restart.
        var discovery = new DiscoveryWorld(_vm);
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        var shell = Shell(discovery);
        _vm.Active.Connect(VmWorld.Server);

        if (how == "offline first")
        {
            _vm.Unreachable = true;
            await shell.OpenOfflineAsync(HealthFailure.Unreachable);
            await StreamWaitsOutItsBackoffAsync();
            Assert.Equal(LocaleKeys.VaultOfflineNotice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
            _vm.Unreachable = false;
            await _vm.Config.GetAsync(refresh: true);
        }
        else
        {
            await shell.RouteAfterConnectAsync();
        }

        Assert.Equal(AppRoutes.Onboarding, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.MailboxSessionEndedDevice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.False(await _vm.Sessions.SettleDeletionAsync(VmWorld.Origin), "said once");
    }

    /// <summary>The event stream needs a session: once it connects the letterbox is known to be there, and a session that
    /// ends much later is an ordinary one.</summary>
    [Fact]
    public async Task A_stream_that_connects_settles_an_unanswered_deletion()
    {
        _vm.Active.Connect(VmWorld.Server);
        var shell = Shell(new DiscoveryWorld(_vm));
        _vm.Unreachable = true;
        await shell.CompleteSignInAsync(AppRoutes.Inbox);
        await StreamWaitsOutItsBackoffAsync();
        await _vm.Sessions.MarkDeletionUnconfirmedAsync(VmWorld.Origin);

        _vm.Unreachable = false;
        var stream = new ChannelStream();
        _vm.On("GET", HzSseClient.StreamPath, _ => EventStream(stream));
        _vm.Clock.Advance(TimeSpan.FromSeconds(1));
        await WaitUntilAsync(() => _vm.Secure.GetAsync("hz46.deletion." + VmWorld.Origin.StorageId).GetAwaiter().GetResult() is null);

        Assert.False(shell.IsOffline);
        await shell.SignedOutAsync(LocaleKeys.ErrorUnauthenticated);
        Assert.Equal(LocaleKeys.ErrorUnauthenticated, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    /// <summary>Android keeps the pages opened on every tab: after leaving they hold nothing of the person, and one that
    /// shows again only goes back.</summary>
    [Fact]
    public async Task Leaving_clears_the_opened_pages_too()
    {
        var shell = Shell(new DiscoveryWorld(_vm));
        _vm.Active.Connect(VmWorld.Server);
        _vm.OnJson("GET", "/api/v1/letters/l1", M.Detail("l1", replies: [M.Reply("r1")]), HzJsonContext.Default.LetterDetailResponse);
        _vm.OnJson("POST", "/api/v1/letters/l2/claim", M.Claim("l2"), HzJsonContext.Default.ClaimResponse);
        var letter = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        letter.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = "l1" });
        await letter.OnAppearingAsync();
        var review = new ReviewDiffViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Messenger,
            _vm.Haptics, _vm.I18n);
        review.ApplyParameters(new Dictionary<string, object> { [NavParams.Draft] = M.Draft() });
        var reply = new ReplyComposerViewModel(_vm.Api, _vm.Config, _vm.Navigator, _vm.Accessibility, _vm.Haptics, _vm.MainThread,
            _vm.Messenger, _vm.I18n, _vm.Clock);
        reply.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = "l2" });
        await reply.OnAppearingAsync();
        reply.ReplyText = "아직 보내지 않은 답장";
        _vm.OnJson("GET", "/api/v1/session/records", M.Records(origins: [M.OriginRecord("o1")]), HzJsonContext.Default.MyRecordsResponse);
        _vm.OnJson("GET", "/api/v1/session/mailbox", new MailboxResponse { AnonymousHandle = "Letter ABCDE", Letters = 1 },
            HzJsonContext.Default.MailboxResponse);
        var records = new MyRecordsViewModel(_vm.Api, _vm.Config, _vm.Privacy, _vm.Navigator, _vm.Messenger, _vm.I18n);
        await records.OnAppearingAsync();
        var mailbox = new DeleteMailboxViewModel(_vm.Api, _vm.Active, _vm.Sessions, _vm.Vault, _vm.Privacy, _vm.Dialogs, _vm.Navigator,
            shell, _vm.Messenger, _vm.I18n);
        await mailbox.OnAppearingAsync();
        mailbox.HasAccepted = true;
        Assert.True(records.HasOrigins && mailbox.HasLoaded);
        Assert.True(letter.IsLoaded && letter.HasReplies && review.HasDraft && reply.IsWriting);

        await shell.LeaveAsync(LocaleKeys.MailboxDeleted);

        Assert.Null(letter.LetterId);
        Assert.False(letter.IsLoaded);
        Assert.Empty(letter.ProcessedText);
        Assert.Null(letter.RawText);
        Assert.Empty(letter.RawSegments);
        Assert.Empty(letter.Replies);
        Assert.False(review.HasDraft);
        Assert.Empty(review.RawText);
        Assert.Empty(review.ProcessedText);
        Assert.Empty(review.RawSegments);
        Assert.Empty(reply.LetterText);
        Assert.Empty(reply.ReplyText);
        Assert.False(reply.IsWriting);
        Assert.Equal(0, _vm.Clock.ActiveTimers);
        Assert.False(records.HasLoaded);
        Assert.Empty(records.Origins);
        Assert.False(mailbox.HasLoaded);
        Assert.False(mailbox.HasAccepted);
        Assert.DoesNotContain("ABCDE", mailbox.WhichText, StringComparison.Ordinal);

        var before = _vm.Navigator.BackCount;
        foreach (var page in new ViewModelBase[] { letter, review, reply, records, mailbox })
        {
            await page.OnAppearingAsync();
        }
        Assert.Equal(before + 5, _vm.Navigator.BackCount);
        Assert.False(mailbox.HasLoaded);
    }

    /// <summary>Whatever was asked for before leaving and answered after it is nobody's: it opens no page, fills no list
    /// and writes nothing into the vault that was just cleared.</summary>
    [Fact]
    public async Task An_answer_that_comes_after_leaving_is_dropped()
    {
        _vm.Active.Connect(VmWorld.Server);
        HttpResponseMessage AfterLeaving<T>(T body, System.Text.Json.Serialization.Metadata.JsonTypeInfo<T> info)
        {
            _vm.Messenger.Send(new LetterboxLeftMessage());
            return Responses.Json(HttpStatusCode.OK, System.Text.Json.JsonSerializer.Serialize(body, info));
        }
        _vm.On("GET", "/api/v1/letters/inbox", _ => AfterLeaving(M.Inbox(M.InboxLetter("l1", "편지")), HzJsonContext.Default.InboxResponse));
        _vm.On("GET", "/api/v1/letters/l1", _ => AfterLeaving(M.Detail("l1"), HzJsonContext.Default.LetterDetailResponse));
        _vm.On("POST", "/api/v1/letters/preview", _ => AfterLeaving(M.Draft(), HzJsonContext.Default.LetterDraft));

        var inbox = new InboxViewModel(_vm.Api, _vm.Active, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Messenger, _vm.I18n);
        await inbox.OnAppearingAsync();
        Assert.False(inbox.HasLetters);
        Assert.Empty(inbox.Letters);

        var letter = new LetterDetailViewModel(_vm.Api, _vm.Active, _vm.Config, _vm.Vault, _vm.Navigator, _vm.Dialogs, _vm.Clipboard,
            _vm.Messenger, _vm.I18n);
        letter.ApplyParameters(new Dictionary<string, object> { [NavParams.LetterId] = "l1" });
        await letter.OnAppearingAsync();
        Assert.False(letter.IsLoaded);
        Assert.Empty(letter.ProcessedText);

        var write = new WriteLetterViewModel(_vm.Api, _vm.Config, _vm.Safety, _vm.Navigator, _vm.MainThread, _vm.Messenger, _vm.I18n, _vm.Clipboard);
        write.Text = new string('가', 60);
        await write.ReviewCommand.ExecuteAsync(null);
        Assert.Single(_vm.Requests("POST", "/api/v1/letters/preview"));
        Assert.DoesNotContain(_vm.Navigator.Calls, call => call.Route == AppRoutes.Review);

        Assert.Empty(await _vm.Vault.GetLettersAsync(VmWorld.Origin));
    }

    /// <summary>Waits (real time, at most 10 s) until <paramref name="condition"/> holds.</summary>
    private static async Task WaitUntilAsync(Func<bool> condition)
    {
        var deadline = Environment.TickCount64 + 10_000;
        while (!condition())
        {
            Assert.True(Environment.TickCount64 < deadline, "condition not met within 10 s");
            await Task.Delay(5);
        }
    }

    /// <summary>The stream's first attempt failed (the server is unreachable) and it waits out its backoff, the only
    /// timer on the clock: until the test advances the clock it sends nothing, so routes can be changed safely.</summary>
    private async Task StreamWaitsOutItsBackoffAsync() =>
        await WaitUntilAsync(() => _vm.Requests("GET", HzSseClient.StreamPath).Count == 1 && _vm.Clock.ActiveTimers == 1);

    /// <summary>An open event stream that stays silent until the test writes to it.</summary>
    private static HttpResponseMessage EventStream(ChannelStream stream)
    {
        var content = new StreamContent(stream);
        content.Headers.ContentType = new System.Net.Http.Headers.MediaTypeHeaderValue("text/event-stream");
        return new HttpResponseMessage(HttpStatusCode.OK) { Content = content };
    }

    /// <summary>Counts the events the screens receive.</summary>
    private sealed class EventLog
    {
        private readonly List<HzEvent> _events = [];
        private readonly Lock _gate = new();

        public EventLog(IMessenger messenger) =>
            messenger.Register<EventLog, HzEventMessage>(this, static (log, message) =>
            {
                lock (log._gate)
                {
                    log._events.Add(message.Event);
                }
            });

        public int Count<T>()
            where T : HzEvent
        {
            lock (_gate)
            {
                return _events.OfType<T>().Count();
            }
        }
    }

    private void SaveServer() => _vm.Preferences.Set(ServerSelectionService.SavedServerPreferenceKey,
        """{"id":"kr-seoul-1","url":"https://seoul.46hz.kr","name":"서울 1","names":{"ko_KR":"서울 1"},"region":"KR","manual":false,"savedAt":"2026-11-03T09:00:00Z"}""");

    [Fact]
    public async Task Saved_healthy_server_with_a_session_opens_the_inbox_without_the_indexer()
    {
        var discovery = new DiscoveryWorld(_vm);
        SaveServer();
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        var shell = Shell(discovery);

        await shell.StartAsync();

        Assert.Empty(discovery.IndexerHandler.Requests);
        Assert.Equal((AppRoutes.Inbox, true), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));
        Assert.True(shell.IsSignedIn);
        Assert.Equal("서울 1", shell.ServerName);
        Assert.Equal("Bearer " + VmWorld.Token, _vm.Requests("GET", "/api/v1/session/me").Single().Header("Authorization"));
    }

    [Fact]
    public async Task Without_a_saved_server_the_verified_directory_goes_to_the_picker()
    {
        var discovery = new DiscoveryWorld(_vm);
        var shell = Shell(discovery);

        await shell.StartAsync();

        var (route, parameters, root) = _vm.Navigator.Last;
        Assert.Equal(AppRoutes.ServerPicker, route);
        Assert.True(root);
        var state = Assert.IsType<ServerPickerState>(parameters![NavParams.Picker]);
        Assert.Equal(3, state.Directory!.Servers.Count);
        Assert.False(shell.IsSignedIn);
    }

    [Fact]
    public async Task Saved_server_down_falls_back_to_the_picker_with_its_error()
    {
        var discovery = new DiscoveryWorld(_vm);
        SaveServer();
        var shell = Shell(discovery);

        await shell.StartAsync();

        var state = Assert.IsType<ServerPickerState>(_vm.Navigator.Last.Parameters![NavParams.Picker]);
        Assert.Equal("kr-seoul-1", state.SavedServer!.Id);
        Assert.Equal(HealthFailure.Unreachable, state.SavedServerFailure);
        Assert.Single(discovery.IndexerHandler.Requests);
    }

    [Fact]
    public async Task Connected_without_a_token_routes_to_onboarding()
    {
        _vm.Active.Connect(VmWorld.Server);
        await _vm.Sessions.ClearTokenAsync(VmWorld.Origin);
        var shell = Shell(new DiscoveryWorld(_vm));

        await shell.RouteAfterConnectAsync();

        Assert.Equal(AppRoutes.Onboarding, _vm.Navigator.Last.Route);
        Assert.False(shell.IsSignedIn);
    }

    [Fact]
    public async Task Expired_session_on_me_routes_to_onboarding_with_the_notice()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.OnError("GET", "/api/v1/session/me", HttpStatusCode.Unauthorized, "UNAUTHENTICATED");
        var shell = Shell(new DiscoveryWorld(_vm));

        await shell.RouteAfterConnectAsync();

        Assert.Equal(AppRoutes.Onboarding, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.ErrorUnauthenticated, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
    }

    [Fact]
    public async Task Offline_with_a_session_opens_the_inbox_in_offline_mode()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.Unreachable = true;
        var shell = Shell(new DiscoveryWorld(_vm));

        await shell.RouteAfterConnectAsync();

        Assert.Equal(AppRoutes.Inbox, _vm.Navigator.Last.Route);
        Assert.True(shell.IsOffline);
        Assert.True(shell.IsSignedIn);
        // The stream keeps trying (with its backoff), so the session can come back by itself.
        Assert.True(_live.IsRunning);
    }

    [Fact]
    public async Task An_offline_start_comes_back_online_when_the_event_stream_connects()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.Unreachable = true;
        var discovery = new DiscoveryWorld(_vm);
        var events = new EventLog(_vm.Messenger);
        var shell = Shell(discovery);
        await shell.RouteAfterConnectAsync();
        Assert.True(shell.IsOffline);
        var routes = _vm.Navigator.Calls.Count;

        await StreamWaitsOutItsBackoffAsync();
        Assert.True(shell.IsOffline);

        // The server is back, and passes its health check (with the saved server id).
        _vm.Unreachable = false;
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        var stream = new ChannelStream();
        _vm.On("GET", HzSseClient.StreamPath, _ => EventStream(stream));
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        _vm.OnJson("PATCH", "/api/v1/session/preferences",
            new PreferencesResponse { Locale = "en_US", Theme = "system", User = M.User() }, HzJsonContext.Default.PreferencesResponse);
        _vm.Clock.Advance(TimeSpan.FromSeconds(1));

        await WaitUntilAsync(() => !shell.IsOffline);
        Assert.True(shell.IsSignedIn);
        Assert.True(_live.IsRunning);
        // Checked once more, where the user is: no navigation, and the screens refetch what they showed from the vault.
        Assert.Single(discovery.HealthHandler.Requests);
        Assert.Equal(2, _vm.Requests("GET", "/api/v1/session/me").Count);
        Assert.Equal(routes, _vm.Navigator.Calls.Count);
        await WaitUntilAsync(() => events.Count<HzResync>() == 1);
        Assert.NotNull(_vm.Config.Current);
        // The language, which may have changed offline, reaches the server.
        await WaitUntilAsync(() => _vm.Requests("PATCH", "/api/v1/session/preferences").Count == 1);
        Assert.Contains("\"locale\":\"ko_KR\"", _vm.Requests("PATCH", "/api/v1/session/preferences")[0].Body, StringComparison.Ordinal);

        // Live events arrive again, and a language switch is synced again.
        stream.Write("event: reply.delivered\ndata: {\"letterId\":\"l1\",\"replyId\":\"r1\",\"deliveredAt\":\"2026-11-03T01:00:00Z\"}\n\n");
        await WaitUntilAsync(() => events.Count<HzReplyDelivered>() == 1);
        _vm.I18n.SetLocale("en_US");
        await WaitUntilAsync(() => _vm.Requests("PATCH", "/api/v1/session/preferences").Count == 2);
        Assert.Contains("\"locale\":\"en_US\"", _vm.Requests("PATCH", "/api/v1/session/preferences")[1].Body, StringComparison.Ordinal);
        // One stream connection, no reconnect loop.
        Assert.Equal(2, _vm.Requests("GET", HzSseClient.StreamPath).Count);
    }

    [Fact]
    public async Task Reading_offline_comes_back_online_when_a_request_succeeds()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.Unreachable = true;
        var discovery = new DiscoveryWorld(_vm);
        var events = new EventLog(_vm.Messenger);
        var shell = Shell(discovery);
        await shell.OpenOfflineAsync(HealthFailure.Unreachable);
        Assert.True(shell.IsOffline);
        Assert.Equal(LocaleKeys.VaultOfflineNotice, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        await StreamWaitsOutItsBackoffAsync();

        // A screen's own refresh reaches the server again while the stream still waits.
        _vm.Unreachable = false;
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(), HzJsonContext.Default.InboxResponse);
        await _vm.Api.GetInboxAsync();

        Assert.False(shell.IsOffline);
        Assert.True(shell.IsSignedIn);
        Assert.Single(discovery.HealthHandler.Requests);
        Assert.Single(_vm.Requests("GET", "/api/v1/session/me"));
        Assert.Equal(1, events.Count<HzResync>());

        // Online, a request that succeeds checks nothing more.
        await _vm.Api.GetInboxAsync();
        Assert.Single(discovery.HealthHandler.Requests);
        Assert.Single(_vm.Requests("GET", "/api/v1/session/me"));
    }

    [Theory]
    [InlineData(HealthFailure.ServerIdMismatch)]
    [InlineData(HealthFailure.WrongService)]
    [InlineData(HealthFailure.HttpError)]
    [InlineData(null)]
    public async Task Reading_offline_after_an_answer_that_was_not_the_server_stays_offline(HealthFailure? failure)
    {
        // The server answered, but not as the saved server: nothing is sent to it (no stream), and the session does not
        // go back online by itself.
        _vm.Active.Connect(VmWorld.Server);
        var discovery = new DiscoveryWorld(_vm);
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        var shell = Shell(discovery);

        await shell.OpenOfflineAsync(failure);
        Assert.True(shell.IsOffline);
        Assert.False(_live.IsRunning);

        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        await _vm.Config.GetAsync(refresh: true);

        Assert.True(shell.IsOffline);
        Assert.Empty(discovery.HealthHandler.Requests);
        Assert.Empty(_vm.Requests("GET", "/api/v1/session/me"));
        Assert.Empty(_vm.Requests("GET", HzSseClient.StreamPath));
    }

    [Fact]
    public async Task Recovery_needs_the_saved_server_and_another_server_at_the_address_stops_it()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.Unreachable = true;
        var discovery = new DiscoveryWorld(_vm);
        var shell = Shell(discovery);
        await shell.RouteAfterConnectAsync();
        await StreamWaitsOutItsBackoffAsync();
        _vm.Unreachable = false;
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);

        // Its health check does not answer yet: still offline, the session is not checked.
        await _vm.Config.GetAsync(refresh: true);
        Assert.True(shell.IsOffline);
        Assert.Single(discovery.HealthHandler.Requests);
        Assert.Single(_vm.Requests("GET", "/api/v1/session/me"));
        Assert.True(_live.IsRunning);

        // Another server answers at the address: offline for good, and the stream stops.
        discovery.Health["https://seoul.46hz.kr"] = "another-id";
        await _vm.Config.GetAsync(refresh: true);
        Assert.True(shell.IsOffline);
        Assert.Single(_vm.Requests("GET", "/api/v1/session/me"));
        Assert.False(_live.IsRunning);
        Assert.Equal(2, discovery.HealthHandler.Requests.Count);

        // Nothing is checked any more, even once the right server is back.
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        await _vm.Config.GetAsync(refresh: true);
        Assert.True(shell.IsOffline);
        Assert.Equal(2, discovery.HealthHandler.Requests.Count);
    }

    [Fact]
    public async Task Still_unreachable_stays_offline_and_a_session_that_ended_meanwhile_signs_out()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.Unreachable = true;
        var discovery = new DiscoveryWorld(_vm);
        var shell = Shell(discovery);
        await shell.RouteAfterConnectAsync();
        await StreamWaitsOutItsBackoffAsync();
        _vm.Unreachable = false;
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";

        // The server answers, but not the session check: still offline, nothing routed.
        _vm.OnError("GET", "/api/v1/session/me", HttpStatusCode.ServiceUnavailable, "INTERNAL");
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        await _vm.Config.GetAsync(refresh: true);
        Assert.True(shell.IsOffline);
        Assert.Equal(AppRoutes.Inbox, _vm.Navigator.Last.Route);

        // The session ended while the device was offline: the same route as a request answered UNAUTHENTICATED.
        _vm.OnError("GET", "/api/v1/session/me", HttpStatusCode.Unauthorized, "UNAUTHENTICATED");
        await _vm.Config.GetAsync(refresh: true);
        Assert.False(shell.IsSignedIn);
        Assert.False(shell.IsOffline);
        Assert.False(_live.IsRunning);
        Assert.Equal(AppRoutes.Onboarding, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.ErrorUnauthenticated, _vm.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Null(await _vm.Sessions.GetTokenAsync(VmWorld.Origin));
    }

    [Fact]
    public async Task A_trigger_during_a_check_that_fails_checks_once_more()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.Unreachable = true;
        var discovery = new DiscoveryWorld(_vm);
        var shell = Shell(discovery);
        await shell.RouteAfterConnectAsync();
        await StreamWaitsOutItsBackoffAsync();
        _vm.Unreachable = false;
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        _vm.OnJson("GET", "/api/v1/config/public", M.Config(), HzJsonContext.Default.PublicConfig);
        var checks = 0;
        _vm.On("GET", "/api/v1/session/me", _ =>
        {
            if (++checks == 1)
            {
                // While the first check waits, another request succeeds (the stream connecting would do the same);
                // then the server is still warming up.
                _vm.Api.GetPublicConfigAsync().GetAwaiter().GetResult();
                return Responses.Error(HttpStatusCode.ServiceUnavailable, "INTERNAL");
            }
            return Responses.Json(HttpStatusCode.OK, JsonSerializer.Serialize(M.Me(), HzJsonContext.Default.MeResponse));
        });

        await _vm.Config.GetAsync(refresh: true);

        Assert.False(shell.IsOffline);
        Assert.Equal(2, checks);
    }

    [Fact]
    public async Task A_sign_out_while_the_config_loads_does_not_restart_the_stream()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.Unreachable = true;
        var discovery = new DiscoveryWorld(_vm);
        var events = new EventLog(_vm.Messenger);
        var shell = Shell(discovery);
        await shell.RouteAfterConnectAsync();
        await StreamWaitsOutItsBackoffAsync();
        _vm.Unreachable = false;
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnJson("GET", "/api/v1/letters/inbox", M.Inbox(), HzJsonContext.Default.InboxResponse);
        _vm.On("GET", "/api/v1/config/public", _ =>
        {
            // The session ends while the config loads (a request elsewhere answered UNAUTHENTICATED).
            _vm.Sessions.HandleUnauthenticatedAsync(VmWorld.Origin, VmWorld.Token).GetAwaiter().GetResult();
            return Responses.Json(HttpStatusCode.OK, JsonSerializer.Serialize(M.Config(), HzJsonContext.Default.PublicConfig));
        });

        await _vm.Api.GetInboxAsync();

        Assert.False(shell.IsSignedIn);
        Assert.Equal(AppRoutes.Onboarding, _vm.Navigator.Last.Route);
        Assert.False(_live.IsRunning);
        Assert.Equal(0, events.Count<HzResync>());
        Assert.Empty(_vm.Requests("PATCH", "/api/v1/session/preferences"));
    }
    [Fact]
    public async Task Suspended_account_opens_exit_support()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.OnError("GET", "/api/v1/session/me", HttpStatusCode.Forbidden, "SUSPENDED");
        var shell = Shell(new DiscoveryWorld(_vm));

        await shell.RouteAfterConnectAsync();

        Assert.Equal(AppRoutes.Exit, _vm.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.ErrorSuspended, _vm.Navigator.Last.Parameters![NavParams.Notice]);
    }

    [Fact]
    public async Task Session_expiry_while_signed_in_signs_out_and_locale_switch_syncs_preferences()
    {
        _vm.Active.Connect(VmWorld.Server);
        _vm.OnJson("GET", "/api/v1/session/me", M.Me(), HzJsonContext.Default.MeResponse);
        _vm.OnJson("PATCH", "/api/v1/session/preferences",
            new PreferencesResponse { Locale = "en_US", Theme = "system", User = M.User() }, HzJsonContext.Default.PreferencesResponse);
        var shell = Shell(new DiscoveryWorld(_vm));
        await shell.CompleteSignInAsync(AppRoutes.Write);

        _vm.I18n.SetLocale("en_US");
        await Task.Delay(50);
        var patch = Assert.Single(_vm.Requests("PATCH", "/api/v1/session/preferences"));
        Assert.Contains("\"locale\":\"en_US\"", patch.Body, StringComparison.Ordinal);

        await _vm.Sessions.HandleUnauthenticatedAsync(VmWorld.Origin, VmWorld.Token);
        await Task.Delay(20);
        Assert.False(shell.IsSignedIn);
        Assert.Equal(AppRoutes.Onboarding, _vm.Navigator.Last.Route);
    }
}

public sealed class ServerPickerViewModelTests : IDisposable
{
    private readonly VmWorld _vm = new(connected: false);

    public void Dispose() => _vm.Dispose();

    private (ServerPickerViewModel Picker, DiscoveryWorld Discovery) Create()
    {
        var discovery = new DiscoveryWorld(_vm);
        return (new ServerPickerViewModel(discovery.Selection, _vm.Active, _vm.Sessions, _vm.Router, _vm.I18n, _vm.Clock), discovery);
    }

    [Fact]
    public async Task Lists_the_verified_directory_with_status_chips_and_disabled_offline_entries()
    {
        var (picker, _) = Create();

        await picker.OnAppearingAsync();

        Assert.True(picker.IsDirectoryVerified);
        Assert.Equal(["kr-seoul-1", "cn-shanghai-1", "kr-daegu-1"], picker.Servers.Select(s => s.Id));
        Assert.Equal(_vm.I18n[LocaleKeys.ServerStatusOnline], picker.Servers[0].StatusText);
        Assert.Equal(_vm.I18n[LocaleKeys.ServerStatusDegraded], picker.Servers[1].StatusText);
        Assert.False(picker.Servers[2].IsSelectable);
        Assert.Equal(_vm.I18n[LocaleKeys.ResourcesRegionCN], picker.Servers[1].RegionText);
        Assert.Contains("42", picker.Servers[0].LatencyText, StringComparison.Ordinal);
        Assert.Equal("서울 1", picker.Servers[0].Name);

        _vm.I18n.SetLocale("zh_CN");
        Assert.Equal("首尔 1", picker.Servers[0].Name);
    }

    [Fact]
    public async Task Picking_a_healthy_server_saves_it_and_continues_with_the_session_check()
    {
        var (picker, discovery) = Create();
        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        await picker.OnAppearingAsync();

        await picker.SelectCommand.ExecuteAsync(picker.Servers[0]);

        Assert.Equal(["connect"], _vm.Router.Calls);
        Assert.Equal(VmWorld.Origin, _vm.Active.Origin);
        Assert.NotNull(_vm.Preferences.Get(ServerSelectionService.SavedServerPreferenceKey));
    }

    [Fact]
    public async Task Failed_health_check_shows_the_error_on_the_row_and_offline_rows_do_nothing()
    {
        var (picker, discovery) = Create();
        discovery.Health["https://seoul.46hz.kr"] = "another-id";
        await picker.OnAppearingAsync();

        await picker.SelectCommand.ExecuteAsync(picker.Servers[0]);
        await picker.SelectCommand.ExecuteAsync(picker.Servers[2]);

        Assert.Equal(LocaleKeys.ServerHealthMismatch, picker.Servers[0].ErrorKey);
        Assert.Empty(_vm.Router.Calls);
        Assert.DoesNotContain(discovery.HealthHandler.Requests, r => r.Uri.Host == "daegu.example.com");
    }

    [Fact]
    public async Task Tampered_directory_is_not_shown()
    {
        var (picker, discovery) = Create();
        DiscoveryWorld.Tamper(discovery);

        await picker.OnAppearingAsync();

        Assert.Empty(picker.Servers);
        Assert.Equal(LocaleKeys.ServerDirectoryUntrusted, picker.DirectoryErrorKey);
        Assert.True(picker.IsDirectoryEmpty);
    }

    [Fact]
    public async Task Startup_state_shows_the_saved_server_first_and_retry_connects()
    {
        var (picker, discovery) = Create();
        var saved = VmWorld.Server;
        _vm.Preferences.Set(ServerSelectionService.SavedServerPreferenceKey,
            """{"id":"kr-seoul-1","url":"https://seoul.46hz.kr","name":"서울 1","names":{"ko_KR":"서울 1"},"region":"KR","manual":false,"savedAt":"2026-11-03T09:00:00Z"}""");
        var directory = await discovery.Selection.LoadDirectoryAsync("ko_KR");
        picker.ApplyParameters(new Dictionary<string, object>
        {
            [NavParams.Picker] = new ServerPickerState { SavedServer = saved, SavedServerFailure = HealthFailure.Timeout, Directory = directory },
        });

        Assert.Equal(LocaleKeys.ServerHealthTimeout, picker.SavedServer!.ErrorKey);
        Assert.DoesNotContain(picker.Servers, s => s.Id == "kr-seoul-1");

        discovery.Health["https://seoul.46hz.kr"] = "kr-seoul-1";
        await picker.RetrySavedCommand.ExecuteAsync(null);
        Assert.Equal(["connect"], _vm.Router.Calls);
    }

    [Fact]
    public async Task Unreachable_saved_server_with_a_session_can_be_read_offline()
    {
        var (picker, discovery) = Create();
        await _vm.Secure.SetAsync(SessionStore.TokenKey(VmWorld.Origin), VmWorld.Token);
        var directory = await discovery.Selection.LoadDirectoryAsync("ko_KR");
        picker.ApplyParameters(new Dictionary<string, object>
        {
            [NavParams.Picker] = new ServerPickerState { SavedServer = VmWorld.Server, SavedServerFailure = HealthFailure.Unreachable, Directory = directory },
        });
        await picker.OnAppearingAsync();
        Assert.True(picker.CanOpenOffline);

        await picker.ReadOfflineCommand.ExecuteAsync(null);

        Assert.Equal(["offline"], _vm.Router.Calls);
        Assert.Equal(VmWorld.Origin, _vm.Active.Origin);
        // Why the server failed goes along: only a server that gave no answer may bring the session back by itself.
        Assert.Equal(HealthFailure.Unreachable, _vm.Router.OfflineFailure);

        // A retry that gets a wrong answer replaces it.
        _vm.Preferences.Set(ServerSelectionService.SavedServerPreferenceKey,
            """{"id":"kr-seoul-1","url":"https://seoul.46hz.kr","name":"서울 1","names":{"ko_KR":"서울 1"},"region":"KR","manual":false,"savedAt":"2026-11-03T09:00:00Z"}""");
        discovery.Health["https://seoul.46hz.kr"] = "another-id";
        await picker.RetrySavedCommand.ExecuteAsync(null);
        await picker.ReadOfflineCommand.ExecuteAsync(null);
        Assert.Equal(HealthFailure.ServerIdMismatch, _vm.Router.OfflineFailure);
    }

    [Fact]
    public async Task Without_a_session_the_offline_read_is_not_offered()
    {
        var (picker, discovery) = Create();
        await _vm.Sessions.ClearTokenAsync(VmWorld.Origin);
        picker.ApplyParameters(new Dictionary<string, object>
        {
            [NavParams.Picker] = new ServerPickerState { SavedServer = VmWorld.Server, SavedServerFailure = HealthFailure.Unreachable },
        });
        await picker.OnAppearingAsync();

        Assert.False(picker.CanOpenOffline);
    }

    [Theory]
    [InlineData("", LocaleKeys.ServerUrlEmpty)]
    [InlineData("http://letters.example.com", LocaleKeys.ServerUrlInsecure)]
    [InlineData("https://user:pw@letters.example.com", LocaleKeys.ServerUrlInvalid)]
    [InlineData("https://letters.example.com/path", LocaleKeys.ServerUrlInvalid)]
    public async Task Manual_server_rejects_bad_urls(string url, string expected)
    {
        var (picker, discovery) = Create();
        picker.ManualUrl = url;

        await picker.AddManualCommand.ExecuteAsync(null);

        Assert.Equal(expected, picker.ManualErrorKey);
        Assert.Empty(discovery.HealthHandler.Requests);
        Assert.Empty(_vm.Router.Calls);
    }

    [Fact]
    public async Task Manual_server_is_health_checked_and_saved()
    {
        var (picker, discovery) = Create();
        discovery.Health["https://letters.example.com"] = null;
        picker.ManualUrl = "letters.example.com";

        await picker.AddManualCommand.ExecuteAsync(null);

        Assert.Null(picker.ManualErrorKey);
        Assert.Equal(["connect"], _vm.Router.Calls);
        Assert.True(discovery.Selection.SavedServer!.IsManual);
        Assert.Equal(string.Empty, picker.ManualUrl);
    }
}
