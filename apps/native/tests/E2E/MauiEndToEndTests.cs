using System.Collections.Concurrent;
using System.Text.Json;
using CommunityToolkit.Mvvm.Messaging;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.I18n;
using Hz46.Core.Localization;
using Hz46.Core.Safety;
using Hz46.Core.Session;
using Hz46.Core.Vault;
using Hz46.Core.ViewModels;
using Hz46.Tests.ViewModels;

namespace Hz46.Tests.E2E;

/// <summary>
/// Live end-to-end runs (scripts/verify_maui.ts): <c>HZ46_E2E=1</c> plus <c>HZ46_E2E_PHASE</c> = <c>online</c> (hz-server
/// and hz-indexer running) or <c>offline</c> (the same indexer, hz-server stopped). Device state (preferences,
/// secure store, vault) is carried between the phases in <c>HZ46_E2E_STATE_DIR</c>.
/// </summary>
public sealed class E2EFactAttribute : FactAttribute
{
    public E2EFactAttribute(string phase)
    {
        if (Environment.GetEnvironmentVariable("HZ46_E2E") != "1")
        {
            Skip = "live end-to-end test: run node scripts/verify_maui.ts";
        }
        else if (!string.Equals(Environment.GetEnvironmentVariable("HZ46_E2E_PHASE") ?? "online", phase, StringComparison.Ordinal))
        {
            Skip = "phase " + phase + " only";
        }
    }
}

/// <summary>A JSON-file-backed key/value store standing in for SecureStorage / Preferences across test phases.</summary>
internal sealed class PersistedStore : ISecureStore, IPreferences
{
    private readonly string _path;
    private readonly ConcurrentDictionary<string, string> _values;

    public PersistedStore(string path)
    {
        _path = path;
        _values = File.Exists(path)
            ? new ConcurrentDictionary<string, string>(JsonSerializer.Deserialize<Dictionary<string, string>>(File.ReadAllText(path)) ?? [], StringComparer.Ordinal)
            : new ConcurrentDictionary<string, string>(StringComparer.Ordinal);
    }

    public IReadOnlyCollection<string> Keys => [.. _values.Keys];

    public Task<string?> GetAsync(string key, CancellationToken cancellationToken = default) => Task.FromResult(Get(key));

    public Task SetAsync(string key, string value, CancellationToken cancellationToken = default)
    {
        Set(key, value);
        return Task.CompletedTask;
    }

    public Task<bool> RemoveAsync(string key, CancellationToken cancellationToken = default) => Task.FromResult(_values.TryRemove(key, out _));

    public string? Get(string key) => _values.TryGetValue(key, out var value) ? value : null;

    public void Set(string key, string value) => _values[key] = value;

    public void Remove(string key) => _values.TryRemove(key, out _);

    public void Save() => File.WriteAllText(_path, JsonSerializer.Serialize(new Dictionary<string, string>(_values)));
}

/// <summary>Counts requests (indexer contact) and records method, path and the two headers the contract fixes.</summary>
internal sealed class ObservingHandler(HttpMessageHandler inner) : DelegatingHandler(inner)
{
    public ConcurrentQueue<(string Method, string Path, string? Client, string? AuthScheme)> Seen { get; } = new();

    protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
    {
        Seen.Enqueue((request.Method.Method, request.RequestUri!.AbsolutePath,
            request.Headers.TryGetValues(HzApiClient.ClientHeaderName, out var client) ? string.Join(",", client) : null,
            request.Headers.Authorization?.Scheme));
        return base.SendAsync(request, cancellationToken);
    }
}

/// <summary>One simulated device: its own stores, server context, API/SSE clients, vault and view-model services.</summary>
internal sealed class E2EDevice : IDisposable
{
    public E2EDevice(string stateDir, string name, DiscoveryOptions discovery)
    {
        Store = new PersistedStore(Path.Combine(stateDir, name + ".store.json"));
        Sessions = new SessionStore(Store);
        Api = new HzApiClient(new HttpClient(ApiObserver), Active, Sessions);
        Indexer = new ObservingHandler(new HttpClientHandler { AllowAutoRedirect = false });
        Selection = new ServerSelectionService(
            new IndexerClient(new HttpClient(Indexer), discovery),
            new ServerHealthClient(new HttpClient(new HttpClientHandler { AllowAutoRedirect = false }), discovery),
            Store, Active);
        I18n = new I18nService(Store);
        I18n.SetLocale("ko_KR");
        Config = new ServerConfigService(Api, Active, Store);
        Live = new LiveEventsService(new HzSseClient(new HttpClient { Timeout = Timeout.InfiniteTimeSpan }, Active, Sessions), Messenger, MainThread);
        Shell = new AppShellViewModel(Selection, Active, Sessions, Api, Config, Live, Navigator, MainThread, Messenger, I18n);
        Vault = new KeepsakeVaultService(Path.Combine(stateDir, name + ".vault.db"), Store, I18n.Catalog);
        Messenger.Register<HzEventMessage>(this, (_, message) => Events.Enqueue(message.Event));
    }

    private ObservingHandler ApiObserver { get; } = new(HzResilience.CreateHandler(new HttpClientHandler { AllowAutoRedirect = false }));

    public PersistedStore Store { get; }

    public ActiveServerContext Active { get; } = new();

    public SessionStore Sessions { get; }

    public HzApiClient Api { get; }

    public IReadOnlyCollection<(string Method, string Path, string? Client, string? AuthScheme)> ApiRequests => ApiObserver.Seen;

    public ObservingHandler Indexer { get; }

    public ServerSelectionService Selection { get; }

    public I18nService I18n { get; }

    public ServerConfigService Config { get; }

    public IMessenger Messenger { get; } = new WeakReferenceMessenger();

    public ImmediateMainThread MainThread { get; } = new();

    public LiveEventsService Live { get; }

    public AppShellViewModel Shell { get; }

    public KeepsakeVaultService Vault { get; }

    public RecordingNavigator Navigator { get; } = new();

    public FakeClipboard Clipboard { get; } = new();

    public FakeAccessibility Accessibility { get; } = new();

    public FakeHaptics Haptics { get; } = new();

    /// <summary>The system browser (records the pages handed to it; nothing is opened).</summary>
    public FakeBrowser Browser { get; } = new();

    /// <summary>The live server's privacy policy page, opened through <see cref="Browser"/>.</summary>
    public PrivacyPolicyLink Privacy => _privacy ??= new PrivacyPolicyLink(Active, Browser);

    private PrivacyPolicyLink? _privacy;

    /// <summary>The live server's staff console, opened through <see cref="Browser"/> (staff sign in there with their three words).</summary>
    public StaffConsoleLink StaffConsole => _staffConsole ??= new StaffConsoleLink(Active, Browser);

    private StaffConsoleLink? _staffConsole;

    public ConcurrentQueue<HzEvent> Events { get; } = new();

    public async Task<T> WaitForEventAsync<T>(Func<T, bool> match, TimeSpan timeout) where T : HzEvent
    {
        var deadline = DateTime.UtcNow + timeout;
        while (DateTime.UtcNow < deadline)
        {
            if (Events.OfType<T>().FirstOrDefault(match) is { } found)
            {
                return found;
            }
            await Task.Delay(100);
        }
        throw new TimeoutException(typeof(T).Name + " not received");
    }

    public ServerPickerViewModel Picker() => new(Selection, Active, Sessions, Shell, I18n);

    public OnboardingViewModel Onboarding() => new(Api, Sessions, Active, Config, Store, Clipboard, new FakeDialer(), Privacy, Navigator, Shell, I18n);

    public WriteLetterViewModel Writer() => new(Api, Config, new OfflineSafetyPreview(I18n.Catalog), Navigator, MainThread, Messenger, I18n, Clipboard);

    public ReviewDiffViewModel Review() => new(Api, Active, Config, Vault, Navigator, new ScriptedDialogs(), Messenger, Haptics, I18n);

    public ReplyPoolViewModel Pool() => new(Api, Config, Navigator, MainThread, Messenger, I18n);

    public ReplyComposerViewModel Composer() => new(Api, Config, Navigator, Accessibility, Haptics, MainThread, Messenger, I18n);

    public InboxViewModel Inbox() => new(Api, Active, Vault, Navigator, new ScriptedDialogs(), Messenger, I18n);

    public LetterDetailViewModel Detail() => new(Api, Active, Config, Vault, Navigator, new ScriptedDialogs(), Clipboard, Messenger, I18n);


    public MyRecordsViewModel Records() => new(Api, Config, Privacy, Navigator, Messenger, I18n);

    public DeleteMailboxViewModel DeleteMailbox() => new(Api, Active, Sessions, Vault, Privacy, new ScriptedDialogs(), Navigator, Shell, Messenger, I18n);

    public void Save() => Store.Save();

    public void Dispose()
    {
        Live.Dispose();
        Vault.Dispose();
    }
}

[Trait("Category", "E2E")]
public sealed class MauiEndToEndTests
{
    private static string Env(string name, string? fallback = null) =>
        Environment.GetEnvironmentVariable(name) ?? fallback ?? throw new InvalidOperationException(name + " is not set");

    private static DiscoveryOptions Discovery() => new()
    {
        IndexerUrls = [ServerOrigin.Parse(Env("HZ46_E2E_INDEXER"))],
        PinnedKeys = DiscoveryOptions.ParsePinnedKeys(Env("HZ46_E2E_INDEXER_KEY")),
    };

    private static string StateDir()
    {
        var dir = Env("HZ46_E2E_STATE_DIR");
        Directory.CreateDirectory(dir);
        return dir;
    }

    private static string ServerId => Env("HZ46_E2E_SERVER_ID");

    private static string DownServerId => Env("HZ46_E2E_DOWN_SERVER_ID");

    private static Dictionary<string, object> Params(string key, object value) => new() { [key] = value };

    private static void ChooseAdult(OnboardingViewModel vm) =>
        vm.SelectAgeCommand.Execute(vm.AgeOptions.Single(o => o.Value == OnboardAgeRange.Adult));

    /// <summary>
    /// Signed directory → pick → onboard (Bearer, X-Hz-Client: maui) → write / preview / confirm → staff approval (the
    /// app opens the staff console in the browser; the run approves through the staff API with the development
    /// moderator's three words) → a
    /// second device claims, coaches and submits → approval → the author's live stream receives reply.delivered → keep
    /// the reply in the vault → the responder deletes their letterbox → the next launch reconnects straight to the saved server without contacting the indexer.
    /// </summary>
    [E2EFact("online")]
    public async Task Online_discovery_onboarding_letter_reply_delivery_and_reconnect()
    {
        var stateDir = StateDir();
        var discovery = Discovery();
        using var author = new E2EDevice(stateDir, "author", discovery);

        // 1. Startup without a saved server: the verified directory goes to the picker.
        await author.Shell.StartAsync();
        var (route, parameters, _) = author.Navigator.Last;
        Assert.Equal(AppRoutes.ServerPicker, route);
        var state = Assert.IsType<ServerPickerState>(parameters![NavParams.Picker]);
        Assert.NotNull(state.Directory);
        Assert.NotNull(state.Directory!.KeyId);
        Assert.Contains(state.Directory.Servers, s => s.Id == DownServerId && s.Status == ServerStatus.Offline);
        Assert.NotEmpty(author.Indexer.Seen);

        var picker = author.Picker();
        picker.ApplyParameters(Params(NavParams.Picker, state));
        await picker.OnAppearingAsync();
        Assert.True(picker.IsDirectoryVerified);
        var down = picker.Servers.Single(s => s.Id == DownServerId);
        Assert.False(down.IsSelectable);
        var entry = picker.Servers.Single(s => s.Id == ServerId);
        Assert.True(entry.IsSelectable);

        // 2. Pick → health check → saved → no session yet → onboarding.
        await picker.SelectCommand.ExecuteAsync(entry);
        Assert.Null(entry.ErrorKey);
        Assert.Equal(AppRoutes.Onboarding, author.Navigator.Last.Route);
        Assert.Equal(ServerId, author.Selection.SavedServer!.Id);

        // 3. Onboard: nothing is sent without an age range and the consent to the processing of sensitive information;
        //    with them, the token lands in secure storage for this origin and the code is shown once.
        var onboarding = author.Onboarding();
        await onboarding.OnAppearingAsync();
        Assert.True(onboarding.HasConsentRetention);
        await onboarding.StartCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.OnboardingAgeRequired, onboarding.ErrorKey);
        ChooseAdult(onboarding);
        await onboarding.StartCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.OnboardingConsentRequired, onboarding.ErrorKey);
        Assert.DoesNotContain(author.ApiRequests, r => r.Path == "/api/v1/session/onboard");
        onboarding.HasConsented = true;
        await onboarding.StartCommand.ExecuteAsync(null);
        Assert.Null(onboarding.ErrorKey);
        Assert.True(onboarding.IsCodeRevealed);
        Assert.StartsWith("46HZ-", onboarding.MigrationCode, StringComparison.Ordinal);
        var origin = author.Active.RequireOrigin();
        Assert.NotNull(await author.Sessions.GetTokenAsync(origin));
        Assert.Contains(SessionStore.TokenKey(origin), author.Store.Keys);
        await onboarding.ContinueCommand.ExecuteAsync(null);
        Assert.Null(onboarding.MigrationCode);
        Assert.Equal(AppRoutes.Write, author.Navigator.Last.Route);
        Assert.True(author.Live.IsRunning);

        // 4. Write → preview → review → confirm. Held for review (no AI on the test server), its text is hidden, so the
        //    vault does not keep it yet.
        var writer = author.Writer();
        await writer.OnAppearingAsync();
        writer.Text = "요즘 새로 시작한 일이 손에 잘 익지 않아서 조금 막막한 마음이 들어요. 천천히 해도 괜찮다는 말을 듣고 싶어요.";
        await writer.ReviewCommand.ExecuteAsync(null);
        Assert.Null(writer.ErrorKey);
        Assert.Equal(AppRoutes.Review, author.Navigator.Last.Route);

        var review = author.Review();
        review.ApplyParameters(author.Navigator.Last.Parameters!);
        await review.OnAppearingAsync();
        Assert.True(review.HasDraft);
        await review.ConfirmCommand.ExecuteAsync(null);
        Assert.Null(review.ErrorKey);
        Assert.Equal(AppRoutes.Inbox, author.Navigator.Last.Route);
        // The UDP origin probe is gone: the app never asks for one.
        Assert.DoesNotContain(author.ApiRequests, r => r.Path == "/api/v1/origin-probes");
        Assert.Equal(string.Empty, writer.Text);
        var letterId = review.Draft!.Id;
        Assert.Null(await author.Vault.GetLetterAsync(origin, letterId));

        // "My records": the consent given at onboarding is on record, and the letter just sent left one origin record,
        // read with this device's own token.
        var records = author.Records();
        await records.OnAppearingAsync();
        Assert.Null(records.ErrorKey);
        Assert.True(records.HasConsent);
        Assert.Equal(M.ConsentVersion, records.Records!.ConsentVersion);
        var record = Assert.Single(records.Origins);
        Assert.Equal(letterId, record.LetterId);
        Assert.Equal(OriginTargetType.Letter, record.Record.TargetType);
        Assert.NotNull(record.Record.KeepUntil);
        Assert.Contains(author.ApiRequests, r => r.Path == "/api/v1/session/records" && r.AuthScheme == "Bearer");

        // Every API call carried X-Hz-Client: maui; user calls after onboarding carried a Bearer token.
        Assert.All(author.ApiRequests, r => Assert.Equal("maui", r.Client));
        Assert.Contains(author.ApiRequests, r => r.Path == "/api/v1/letters/preview" && r.AuthScheme == "Bearer");

        // 5. Staff review: the letter waits as SENSITIVE/HIGH (no AI on the test server) → approve. The app has no staff
        //    sign-in: its Settings entry hands this server's console to the browser, where staff sign in with their
        //    three words. The run stands in for the browser with the development moderator's words.
        Assert.Equal(origin.Combine("/admin"), author.StaffConsole.PageUri);
        Assert.True(await author.StaffConsole.OpenAsync());
        Assert.Equal(origin.Combine("/admin"), author.Browser.Opened[^1]);
        var staff = await E2EStaff.SignInAsync(origin);
        Assert.Contains(letterId, await staff.PendingLetterIdsAsync());
        await staff.ApproveLetterAsync(letterId);
        Assert.DoesNotContain(letterId, await staff.PendingLetterIdsAsync());

        // 6. A second device onboards, finds the letter in the pool, claims (15-minute lease), coaches, submits.
        using var responder = new E2EDevice(stateDir, "responder", discovery);
        responder.Active.Connect(author.Selection.SavedServer!);
        var responderOnboarding = responder.Onboarding();
        ChooseAdult(responderOnboarding);
        responderOnboarding.HasConsented = true;
        await responderOnboarding.StartCommand.ExecuteAsync(null);
        Assert.Null(responderOnboarding.ErrorKey);
        var responderCode = responderOnboarding.MigrationCode!;
        await responderOnboarding.ContinueCommand.ExecuteAsync(null);
        var pool = responder.Pool();
        await pool.OnAppearingAsync();
        var offered = pool.Letters.Single(l => l.Id == letterId);
        await pool.OpenCommand.ExecuteAsync(offered);
        Assert.Equal(AppRoutes.Composer, responder.Navigator.Last.Route);
        using var composer = responder.Composer();
        composer.ApplyParameters(responder.Navigator.Last.Parameters!);
        await composer.OnAppearingAsync();
        Assert.True(composer.IsWriting, composer.State.ToString());
        Assert.InRange(composer.RemainingSeconds, 14 * 60, 15 * 60);
        var lease = await responder.WaitForEventAsync<HzLeaseUpdated>(e => e.Data.LetterId == letterId && e.Data.Mine, TimeSpan.FromSeconds(30));
        Assert.Equal(MatchStatus.Offered, lease.Data.Status);
        composer.ReplyText = "천천히 익숙해져도 정말 괜찮아요. 지금처럼 하루씩 해 나가면 충분해요.";
        await composer.CoachCommand.ExecuteAsync(null);
        Assert.True(composer.ErrorKey is null || composer.ErrorKey == LocaleKeys.ErrorAiUnavailable, composer.ErrorKey);
        await author.WaitForEventAsync<HzStreamStatus>(e => e.State == HzStreamState.Connected, TimeSpan.FromSeconds(30));
        await composer.SubmitCommand.ExecuteAsync(null);
        Assert.Null(composer.ErrorKey);
        Assert.Equal(ComposerState.Submitted, composer.State);
        Assert.Equal(LocaleKeys.InboxReplySubmittedSuccess, responder.Navigator.Last.Parameters![NavParams.Notice]);

        // 7. The responder's inbox lists the sent reply; staff approves it.
        var responderInbox = responder.Inbox();
        await responderInbox.OnAppearingAsync();
        var sent = responderInbox.SentReplies.Single(r => r.LetterId == letterId);
        await staff.ApproveReplyAsync(sent.Reply.Id);

        // 8. The author's live stream delivers reply.delivered (delivery delay 0); the inbox and detail refresh.
        var authorInbox = author.Inbox();
        await authorInbox.OnAppearingAsync();
        // Approved at NORMAL risk, the inbox shows it unmasked: kept in the vault automatically now.
        Assert.NotNull(await author.Vault.GetLetterAsync(origin, letterId));
        var delivered = await author.WaitForEventAsync<HzReplyDelivered>(e => e.Data.LetterId == letterId, TimeSpan.FromSeconds(60));
        Assert.Equal(sent.Reply.Id, delivered.Data.ReplyId);
        await Task.Delay(300);
        // The inbox shows the notice; the screen (HzPage) announces it.
        Assert.Equal(LocaleKeys.LetterNewReplyArrived, authorInbox.NoticeKey);
        var detail = author.Detail();
        detail.ApplyParameters(Params(NavParams.LetterId, letterId));
        await detail.OnAppearingAsync();
        var reply = detail.Replies.Single(r => r.Id == sent.Reply.Id);
        await detail.ToggleKeepReplyCommand.ExecuteAsync(reply);
        Assert.True(reply.IsKept);
        var kept = await author.Vault.GetLetterAsync(origin, letterId);
        Assert.Single(kept!.Replies);

        // 9. The responder deletes their letterbox while its live stream is open: signed out with the words for it, the
        //    device forgets the session, the code opens nothing, and the reply is gone from the author's letterbox. The
        //    copy the author kept in their vault stays theirs.
        var leaving = responder.DeleteMailbox();
        await leaving.OnAppearingAsync();
        Assert.Null(leaving.ErrorKey);
        Assert.Equal((0, 1), (leaving.Contents!.Letters, leaving.Contents.Replies));
        leaving.HasAccepted = true;
        await leaving.DeleteCommand.ExecuteAsync(null);
        Assert.Null(leaving.ErrorKey);
        Assert.False(responder.Shell.IsSignedIn);
        Assert.False(responder.Live.IsRunning);
        Assert.Equal(AppRoutes.Onboarding, responder.Navigator.Last.Route);
        Assert.Equal(LocaleKeys.MailboxDeleted, responder.Navigator.Last.Parameters![NavParams.Notice]);
        Assert.Null(await responder.Sessions.GetTokenAsync(origin));
        var refused = await Assert.ThrowsAsync<ApiException>(() => responder.Api.RecoverAsync(new RecoverRequest { MigrationCode = responderCode }));
        Assert.Equal(ErrorCode.InvalidCode, refused.Code);
        Assert.Empty((await author.Api.GetLetterAsync(letterId)).Replies);
        Assert.Single((await author.Vault.GetLetterAsync(origin, letterId))!.Replies);

        // The device itself never held a staff credential.
        Assert.DoesNotContain(author.ApiRequests, r => r.Path.StartsWith("/api/v1/admin/", StringComparison.Ordinal));

        // 10. Next launch: straight to the saved server; the indexer is not contacted.
        author.Save();
        using (var relaunch = new E2EDevice(stateDir, "author", discovery))
        {
            await relaunch.Shell.StartAsync();
            Assert.Empty(relaunch.Indexer.Seen);
            Assert.Equal(AppRoutes.Inbox, relaunch.Navigator.Last.Route);
            Assert.True(relaunch.Shell.IsSignedIn);
            Assert.False(relaunch.Shell.IsOffline);
            Assert.Equal(origin, relaunch.Active.Origin);
        }
    }

    /// <summary>
    /// The saved server is down (hz-server stopped): startup falls back to the verified directory with the saved
    /// server shown first (its failure, retry, and the offline read), and the vault reads the letter back offline.
    /// </summary>
    [E2EFact("offline")]
    public async Task Offline_saved_server_down_falls_back_to_the_directory_and_reads_the_vault()
    {
        using var author = new E2EDevice(StateDir(), "author", Discovery());
        var saved = author.Selection.SavedServer;
        Assert.NotNull(saved);
        Assert.Equal(ServerId, saved!.Id);

        await author.Shell.StartAsync();
        var (route, parameters, _) = author.Navigator.Last;
        Assert.Equal(AppRoutes.ServerPicker, route);
        var state = Assert.IsType<ServerPickerState>(parameters![NavParams.Picker]);
        Assert.Equal(ServerId, state.SavedServer!.Id);
        Assert.Equal(HealthFailure.Unreachable, state.SavedServerFailure);
        Assert.NotNull(state.Directory?.KeyId);
        Assert.NotEmpty(author.Indexer.Seen);
        Assert.Equal(saved, author.Selection.SavedServer);

        var picker = author.Picker();
        picker.ApplyParameters(Params(NavParams.Picker, state));
        await picker.OnAppearingAsync();
        Assert.Equal(LocaleKeys.ServerHealthUnreachable, picker.SavedServer!.ErrorKey);
        Assert.Contains(picker.Servers, s => s.Id == DownServerId);
        Assert.True(picker.CanOpenOffline);
        await picker.RetrySavedCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.ServerHealthUnreachable, picker.SavedServer.ErrorKey);

        await picker.ReadOfflineCommand.ExecuteAsync(null);
        Assert.Equal(AppRoutes.Inbox, author.Navigator.Last.Route);
        Assert.True(author.Shell.IsOffline);

        var inbox = author.Inbox();
        await inbox.OnAppearingAsync();
        Assert.True(inbox.IsOffline);
        var letter = Assert.Single(inbox.Letters);
        Assert.True(letter.IsFromVault);

        var detail = author.Detail();
        detail.ApplyParameters(Params(NavParams.LetterId, letter.Id));
        await detail.OnAppearingAsync();
        Assert.True(detail.IsOffline);
        Assert.False(string.IsNullOrWhiteSpace(detail.ProcessedText));
        Assert.Single(detail.Replies);
        Assert.Null(detail.ErrorKey);
    }
}
