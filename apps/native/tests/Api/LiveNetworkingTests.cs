using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;
using Hz46.Tests.E2E;
using Hz46.Tests.ViewModels;

namespace Hz46.Tests.Api;

/// <summary>Runs only with <c>HZ46_E2E=1</c> (live hz-server + hz-indexer; see spec §5).</summary>
public sealed class LiveFactAttribute : FactAttribute
{
    public LiveFactAttribute()
    {
        if (Environment.GetEnvironmentVariable("HZ46_E2E") != "1")
        {
            Skip = "live end-to-end test: set HZ46_E2E=1 (and HZ46_E2E_INDEXER_URL, HZ46_E2E_INDEXER_KEY, HZ46_E2E_SERVER_ID)";
        }
        else if (Environment.GetEnvironmentVariable("HZ46_E2E_PHASE") is { } phase && phase != "online")
        {
            Skip = "needs the live server (HZ46_E2E_PHASE=online)";
        }
    }
}

/// <summary>
/// Networking end to end against a running indexer and server (deliveryDelaySeconds = 0; staff approvals come from the
/// development moderator through <see cref="E2EStaff"/>, with the enrollment words of HZ46_E2E_MODERATOR_PASSPHRASE):
/// signed directory → select → onboard (Bearer, X-Hz-Client: maui) → preview/confirm → staff approval → a second
/// user's stream sees its own lease on claim → reply → approval → the author's stream receives reply.delivered.
/// </summary>
[Trait("Category", "E2E")]
public sealed class LiveNetworkingTests
{
    private static string Env(string name, string? fallback = null) =>
        Environment.GetEnvironmentVariable(name) ?? fallback ?? throw new InvalidOperationException(name + " is not set");

    private sealed class Device
    {
        public Device(ActiveServerContext active)
        {
            Sessions = new SessionStore(new InMemorySecureStore());
            Api = new HzApiClient(new HttpClient(HzResilience.CreateHandler(new HttpClientHandler { AllowAutoRedirect = false })), active, Sessions);
            Events = new HzSseClient(new HttpClient { Timeout = Timeout.InfiniteTimeSpan }, active, Sessions);
        }

        public SessionStore Sessions { get; }

        public HzApiClient Api { get; }

        public HzSseClient Events { get; }
    }

    [LiveFact]
    public async Task Directory_selection_session_and_live_events()
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(2));
        var ct = timeout.Token;
        var options = new DiscoveryOptions
        {
            IndexerUrls = [ServerOrigin.Parse(Env("HZ46_E2E_INDEXER_URL"))],
            PinnedKeys = DiscoveryOptions.ParsePinnedKeys(Env("HZ46_E2E_INDEXER_KEY")),
        };
        var active = new ActiveServerContext();
        var preferences = new InMemoryPreferences();
        var selection = new ServerSelectionService(
            new IndexerClient(new HttpClient(), options),
            new ServerHealthClient(new HttpClient(new HttpClientHandler { AllowAutoRedirect = false }), options),
            preferences, active);

        // Signed directory, verified with the pinned key.
        var startup = await selection.StartAsync("ko_KR", ct);
        Assert.False(startup.IsConnected);
        var directory = startup.Picker!.Directory ?? throw startup.Picker.DirectoryFailure!;
        Assert.NotNull(directory.KeyId);
        var entry = directory.Find(Env("HZ46_E2E_SERVER_ID"))!;
        Assert.True(entry.IsSelectable, entry.Status.ToString());
        var picked = await selection.SelectAsync(entry, ct);
        Assert.True(picked.Succeeded, picked.HealthFailure?.ToString());

        // The next launch connects straight to the saved server.
        var relaunch = await new ServerSelectionService(
            new IndexerClient(new HttpClient(), new DiscoveryOptions { IndexerUrls = [ServerOrigin.Parse("https://unreachable.invalid")], PinnedKeys = options.PinnedKeys }),
            new ServerHealthClient(new HttpClient(), options), preferences, active).StartAsync("ko_KR", ct);
        Assert.True(relaunch.IsConnected);

        var author = new Device(active);
        var responder = new Device(active);
        var config = await author.Api.GetPublicConfigAsync(ct);
        Assert.False(string.IsNullOrEmpty(config.Session.MigrationCodePrefix));

        var onboarded = await author.Api.OnboardAsync(M.Onboard(), ct);
        Assert.Null(onboarded.SessionToken);
        Assert.NotNull(await author.Sessions.GetTokenAsync(active.RequireOrigin(), ct));
        Assert.NotNull((await author.Api.GetMeAsync(ct)).User);
        await responder.Api.OnboardAsync(M.Onboard(), ct);

        var draft = await author.Api.PreviewLetterAsync(new PreviewRequest
        {
            RawText = "요즘 새로 시작한 일이 손에 잘 익지 않아서 조금 막막한 마음이 들어요. 천천히 해도 괜찮다는 말을 듣고 싶어요.",
            Language = "ko_KR",
        }, ct);
        var confirmed = await author.Api.ConfirmLetterAsync(new ConfirmRequest { LetterId = draft.Id, ProcessedText = draft.ProcessedText }, ct);
        var letterId = confirmed.Letter.Id;

        var staff = await E2EStaff.SignInAsync(active.RequireOrigin(), ct);
        await staff.ApproveLetterAsync(letterId, ct);

        // The responder's stream sees its own lease when it claims the letter.
        var responderEvents = new List<HzEvent>();
        using var responderStream = CancellationTokenSource.CreateLinkedTokenSource(ct);
        var connected = new TaskCompletionSource();
        var leaseSeen = new TaskCompletionSource<HzLeaseUpdated>();
        var responderTask = Task.Run(async () =>
        {
            await foreach (var hzEvent in responder.Events.ReadEventsAsync(cancellationToken: responderStream.Token))
            {
                responderEvents.Add(hzEvent);
                if (hzEvent is HzStreamStatus { State: HzStreamState.Connected })
                {
                    connected.TrySetResult();
                }
                if (hzEvent is HzLeaseUpdated lease && lease.Data.LetterId == letterId)
                {
                    leaseSeen.TrySetResult(lease);
                }
            }
        }, ct);
        await connected.Task.WaitAsync(ct);
        var claim = await responder.Api.ClaimLetterAsync(letterId, ct);
        Assert.Equal(letterId, claim.Letter.Id);
        var leaseEvent = await leaseSeen.Task.WaitAsync(TimeSpan.FromSeconds(30), ct);
        Assert.True(leaseEvent.Data.Mine);
        Assert.Equal(MatchStatus.Offered, leaseEvent.Data.Status);
        await responderStream.CancelAsync();
        await responderTask;

        // The author's stream receives the approved reply.
        using var authorStream = CancellationTokenSource.CreateLinkedTokenSource(ct);
        var authorConnected = new TaskCompletionSource();
        var delivered = new TaskCompletionSource<HzReplyDelivered>();
        var authorTask = Task.Run(async () =>
        {
            await foreach (var hzEvent in author.Events.ReadEventsAsync(cancellationToken: authorStream.Token))
            {
                if (hzEvent is HzStreamStatus { State: HzStreamState.Connected })
                {
                    authorConnected.TrySetResult();
                }
                if (hzEvent is HzReplyDelivered reply && reply.Data.LetterId == letterId)
                {
                    delivered.TrySetResult(reply);
                }
            }
        }, ct);
        await authorConnected.Task.WaitAsync(ct);

        const string replyText = "천천히 익숙해져도 정말 괜찮아요. 지금처럼 하루씩 해 나가면 충분해요.";
        try
        {
            await responder.Api.CoachReplyAsync(new CoachRequest { LetterId = letterId, ReplyText = replyText, Language = "ko_KR" }, ct);
        }
        catch (ApiException ex) when (ex.Code == ErrorCode.AiUnavailable)
        {
            // No AI provider configured on the test server: coaching is optional.
        }
        var submitted = await responder.Api.SubmitReplyAsync(new SubmitReplyRequest { LetterId = letterId, RawText = replyText, CoachedText = replyText }, ct);
        await staff.ApproveReplyAsync(submitted.Reply.Id, ct);

        var deliveredEvent = await delivered.Task.WaitAsync(TimeSpan.FromSeconds(60), ct);
        Assert.Equal(submitted.Reply.Id, deliveredEvent.Data.ReplyId);
        await authorStream.CancelAsync();
        await authorTask;

        var detail = await author.Api.GetLetterAsync(letterId, ct);
        Assert.Contains(detail.Replies, r => r.Id == submitted.Reply.Id);

        await author.Api.LogoutAsync(everywhere: false, ct);
        Assert.Null(await author.Sessions.GetTokenAsync(active.RequireOrigin(), ct));
    }
}
