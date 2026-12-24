using System.Globalization;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization.Metadata;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Session;
using Polly.CircuitBreaker;
using Polly.Timeout;

namespace Hz46.Core.Api;

/// <summary>
/// Typed client of the chosen hz-server (<c>/api/v1</c>). Every request goes to the active server's origin with
/// <c>X-Hz-Client</c> and <c>User-Agent</c> from the app's <see cref="ClientIdentity"/>; a letter confirm, a reply
/// submit and a passage comment also carry its device model and OS. User routes carry <c>Authorization: Bearer</c> from
/// <see cref="SessionStore"/> for that origin. The apps call no staff route: staff sign in with their three words in the
/// server's web console, which the app opens in the system browser (<see cref="ViewModels.StaffConsoleLink"/>).
/// Non-2xx answers become <see cref="ApiException"/>; <c>UNAUTHENTICATED</c> clears that origin's token (raising
/// <see cref="SessionStore.SessionExpired"/>) and <c>SUSPENDED</c> raises <see cref="SessionStore.AccountSuspended"/>.
/// Tokens returned by onboarding / recovery are stored here and stripped from the returned models.
/// Resilience (GET-only retries, circuit breaker, timeouts) sits in the HttpClient pipeline (<see cref="HzResilience"/>);
/// on top of it every request has a deadline of its own that also covers reading the body (<see cref="RequestDeadline"/>).
/// Nothing is logged.
/// </summary>
public sealed class HzApiClient
{
    public const string ClientHeaderName = ClientIdentity.ClientHeaderName;

    /// <summary>Largest response body the client reads (<see cref="ApiTransportFailure.InvalidResponse"/> above it). It
    /// keeps a broken or hostile server, which the user may have picked, from making the app read an endless body.
    /// Ordinary answers stay far below it (an inbox or a reply pool page is well under a megabyte). The one answer
    /// without a bound is a letter's detail, which carries every passage comment: at the longest comments it passes
    /// 16 MiB after roughly 3,500 of them, so the server should cap or page comments rather than the client read more.</summary>
    public const int MaxResponseBytes = 16 * 1024 * 1024;

    private readonly HttpClient _http;
    private readonly ActiveServerContext _active;
    private readonly SessionStore _sessions;
    private readonly TimeProvider _time;
    private readonly HzResilienceOptions _resilience;

    /// <param name="resilience">The timeouts of the HttpClient's pipeline, which the request deadline follows
    /// (<see cref="RequestDeadline"/>); the defaults when omitted.</param>
    public HzApiClient(HttpClient http, ActiveServerContext active, SessionStore sessions, TimeProvider? timeProvider = null,
        ClientIdentity? identity = null, HzResilienceOptions? resilience = null)
    {
        _http = http ?? throw new ArgumentNullException(nameof(http));
        _active = active ?? throw new ArgumentNullException(nameof(active));
        _sessions = sessions ?? throw new ArgumentNullException(nameof(sessions));
        _time = timeProvider ?? TimeProvider.System;
        Identity = identity ?? ClientIdentity.Unknown();
        _resilience = resilience ?? new HzResilienceOptions();
    }

    /// <summary>What this app tells the server about itself.</summary>
    public ClientIdentity Identity { get; }

    /// <summary>A request to <see cref="SessionEventArgs.Origin"/> got a 2xx answer (raised on the calling thread once the
    /// headers arrived, before the body is read). The session router leaves offline mode on it.</summary>
    public event EventHandler<SessionEventArgs>? RequestSucceeded;

    private enum Auth
    {
        None,
        User,
    }

    // ---- meta ----

    public Task<HealthResponse> GetHealthAsync(CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/health", Auth.None, HzJsonContext.Default.HealthResponse, ct);

    public Task<PublicConfig> GetPublicConfigAsync(CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/config/public", Auth.None, HzJsonContext.Default.PublicConfig, ct);

    /// <summary><c>GET /support-resources?region=KR|CN</c> (public).</summary>
    public Task<SupportResourcesResponse> GetSupportResourcesAsync(CrisisRegion? region = null, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/support-resources" + Query(("region", region switch
        {
            CrisisRegion.Kr => "KR",
            CrisisRegion.Cn => "CN",
            _ => null,
        })), Auth.None, HzJsonContext.Default.SupportResourcesResponse, ct);

    // ---- session ----

    /// <summary><c>POST /session/onboard</c>: stores the returned session token for the active origin. The migration
    /// code in the result is shown once and never persisted by this client.</summary>
    public async Task<OnboardResponse> OnboardAsync(OnboardRequest request, CancellationToken ct = default)
    {
        var origin = _active.RequireOrigin();
        var response = await SendAsync(HttpMethod.Post, "/api/v1/session/onboard", request, HzJsonContext.Default.OnboardRequest,
            Auth.None, HzJsonContext.Default.OnboardResponse, ct).ConfigureAwait(false);
        await StoreSessionTokenAsync(origin, response.SessionToken, ct).ConfigureAwait(false);
        return response with { SessionToken = null };
    }

    /// <summary><c>POST /session/recover</c> with a migration code: stores the new session token.</summary>
    public async Task<RecoverResponse> RecoverAsync(RecoverRequest request, CancellationToken ct = default)
    {
        var origin = _active.RequireOrigin();
        var response = await SendAsync(HttpMethod.Post, "/api/v1/session/recover", request, HzJsonContext.Default.RecoverRequest,
            Auth.None, HzJsonContext.Default.RecoverResponse, ct).ConfigureAwait(false);
        await StoreSessionTokenAsync(origin, response.SessionToken, ct).ConfigureAwait(false);
        return response with { SessionToken = null };
    }

    /// <summary><c>POST /session/rotate-code</c>: the new code is shown once; a code the user chose to keep in secure
    /// storage for this server is replaced by the new one.</summary>
    public async Task<RotateCodeResponse> RotateMigrationCodeAsync(CancellationToken ct = default)
    {
        var origin = _active.RequireOrigin();
        var response = await SendAsync(HttpMethod.Post, "/api/v1/session/rotate-code", Auth.User,
            HzJsonContext.Default.RotateCodeResponse, ct).ConfigureAwait(false);
        if (await _sessions.GetMigrationCodeAsync(origin, ct).ConfigureAwait(false) is not null)
        {
            await _sessions.SaveMigrationCodeAsync(origin, response.MigrationCode, ct).ConfigureAwait(false);
        }
        return response;
    }

    public Task<MeResponse> GetMeAsync(CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/session/me", Auth.User, HzJsonContext.Default.MeResponse, ct);

    /// <summary><c>POST /session/consent</c>: the person consented to the wording this build shows. The answer is their profile.
    /// Servers from before the route never ask for it.</summary>
    public Task<UserProfile> RenewConsentAsync(RenewConsentRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, "/api/v1/session/consent", request, HzJsonContext.Default.RenewConsentRequest,
            Auth.User, HzJsonContext.Default.UserProfile, ct);

    public Task<PreferencesResponse> UpdatePreferencesAsync(PreferencesRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Patch, "/api/v1/session/preferences", request, HzJsonContext.Default.PreferencesRequest,
            Auth.User, HzJsonContext.Default.PreferencesResponse, ct);

    /// <summary><c>GET /session/records</c>: what the server keeps about the caller (consent date, origin records,
    /// sealed copies, provisions that may be shown). A suspended account is served too. Servers from before the route
    /// answer <c>404</c>.</summary>
    public Task<MyRecordsResponse> GetMyRecordsAsync(CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/session/records", Auth.User, HzJsonContext.Default.MyRecordsResponse, ct);

    /// <summary><c>GET /session/mailbox</c>: how much the letterbox holds and what of it stays as a sealed copy when it is
    /// deleted. A suspended account is served too. Servers from before the route answer <c>404</c>.</summary>
    public Task<MailboxResponse> GetMailboxAsync(CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/session/mailbox", Auth.User, HzJsonContext.Default.MailboxResponse, ct);

    /// <summary>
    /// <c>POST /session/mailbox/delete</c>: the letterbox and everything written in it are gone for good, on every device.
    /// <paramref name="anonymousHandle"/> is the one the user was shown; the server refuses another one. Only once the
    /// server has said so are the local token and the saved migration code for this server removed: after a
    /// failure (no answer, 5xx, …) both stay, so the user can try again.
    /// </summary>
    public async Task DeleteMailboxAsync(string anonymousHandle, CancellationToken ct = default)
    {
        var origin = _active.RequireOrigin();
        var body = Content(new DeleteMailboxRequest { AnonymousHandle = anonymousHandle }, HzJsonContext.Default.DeleteMailboxRequest);
        await SendNoContentAsync(HttpMethod.Post, "/api/v1/session/mailbox/delete", body, Auth.User, ct).ConfigureAwait(false);
        await _sessions.ClearTokenAsync(origin, CancellationToken.None).ConfigureAwait(false);
        await _sessions.RemoveMigrationCodeAsync(origin, CancellationToken.None).ConfigureAwait(false);
    }

    /// <summary>
    /// <c>POST /session/logout</c> (<paramref name="everywhere"/>: every device). Logging out this device removes the
    /// local token for the active origin whatever the outcome, so the device stops holding the credential. Logging out
    /// everywhere removes it only once the server has ended the sessions (2xx) or the session is already gone
    /// (<c>UNAUTHENTICATED</c>, which clears it like any request's); when the request fails otherwise (no answer, a
    /// timeout, 5xx, …) the token stays and the error is thrown, so the user can try again: without the token the
    /// sessions of the other devices (a lost or stolen one) could not be ended any more.
    /// </summary>
    public async Task LogoutAsync(bool everywhere = false, CancellationToken ct = default)
    {
        var origin = _active.RequireOrigin();
        var path = "/api/v1/session/logout" + Query(("all", everywhere ? "true" : null));
        var body = Content(new LogoutRequest { All = everywhere ? true : null }, HzJsonContext.Default.LogoutRequest);
        if (everywhere)
        {
            await SendNoContentAsync(HttpMethod.Post, path, body, Auth.User, ct).ConfigureAwait(false);
            await _sessions.ClearTokenAsync(origin, CancellationToken.None).ConfigureAwait(false);
            return;
        }
        try
        {
            await SendNoContentAsync(HttpMethod.Post, path, body, Auth.User, ct).ConfigureAwait(false);
        }
        finally
        {
            await _sessions.ClearTokenAsync(origin, CancellationToken.None).ConfigureAwait(false);
        }
    }

    // ---- letters ----

    public Task<LetterDraft> PreviewLetterAsync(PreviewRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, "/api/v1/letters/preview", request, HzJsonContext.Default.PreviewRequest,
            Auth.User, HzJsonContext.Default.LetterDraft, ct);

    public Task<LetterDraft> GetDraftAsync(string letterId, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, $"/api/v1/letters/{Id(letterId)}/draft", Auth.User, HzJsonContext.Default.LetterDraft, ct);

    public Task DeleteDraftAsync(string letterId, CancellationToken ct = default) =>
        SendNoContentAsync(HttpMethod.Delete, $"/api/v1/letters/{Id(letterId)}/draft", null, Auth.User, ct);

    /// <summary><c>POST /letters</c>, with the device model and OS for the letter's origin record.</summary>
    public Task<ConfirmResponse> ConfirmLetterAsync(ConfirmRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, "/api/v1/letters", request, HzJsonContext.Default.ConfirmRequest,
            Auth.User, HzJsonContext.Default.ConfirmResponse, ct, device: true);

    public Task<InboxResponse> GetInboxAsync(int? sentLimit = null, int? receivedLimit = null, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/letters/inbox" + Query(("sentLimit", Num(sentLimit)), ("receivedLimit", Num(receivedLimit))),
            Auth.User, HzJsonContext.Default.InboxResponse, ct);

    public Task<LetterDetailResponse> GetLetterAsync(string letterId, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, $"/api/v1/letters/{Id(letterId)}", Auth.User, HzJsonContext.Default.LetterDetailResponse, ct);

    public Task<ExpandResponse> ExpandResonanceAsync(string letterId, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, $"/api/v1/letters/{Id(letterId)}/expand", Auth.User, HzJsonContext.Default.ExpandResponse, ct);

    public Task<ReplyTypeResponse> SetDesiredReplyTypeAsync(string letterId, ReplyTypeRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Patch, $"/api/v1/letters/{Id(letterId)}/reply-type", request, HzJsonContext.Default.ReplyTypeRequest,
            Auth.User, HzJsonContext.Default.ReplyTypeResponse, ct);

    public Task DeleteLetterAsync(string letterId, CancellationToken ct = default) =>
        SendNoContentAsync(HttpMethod.Delete, $"/api/v1/letters/{Id(letterId)}", null, Auth.User, ct);

    // ---- reply pool ----

    public Task<PoolResponse> GetReplyPoolAsync(int? limit = null, string? language = null, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, "/api/v1/reply-pool" + Query(("limit", Num(limit)), ("language", language)),
            Auth.User, HzJsonContext.Default.PoolResponse, ct);

    public Task<ClaimResponse> ClaimLetterAsync(string letterId, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, $"/api/v1/letters/{Id(letterId)}/claim", Auth.User, HzJsonContext.Default.ClaimResponse, ct);

    /// <summary>Voluntary release of a held lease.</summary>
    public Task ReleaseLetterAsync(string letterId, CancellationToken ct = default) =>
        SendNoContentAsync(HttpMethod.Post, $"/api/v1/letters/{Id(letterId)}/release", null, Auth.User, ct);

    public Task<ReplyContextResponse> GetReplyContextAsync(string letterId, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Get, $"/api/v1/letters/{Id(letterId)}/reply-context", Auth.User, HzJsonContext.Default.ReplyContextResponse, ct);

    // ---- replies ----

    public Task<CoachResponse> CoachReplyAsync(CoachRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, "/api/v1/replies/coach", request, HzJsonContext.Default.CoachRequest,
            Auth.User, HzJsonContext.Default.CoachResponse, ct);

    /// <summary><c>POST /replies</c>, with the device model and OS for the reply's origin record.</summary>
    public Task<SubmitReplyResponse> SubmitReplyAsync(SubmitReplyRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, "/api/v1/replies", request, HzJsonContext.Default.SubmitReplyRequest,
            Auth.User, HzJsonContext.Default.SubmitReplyResponse, ct, device: true);

    /// <summary><c>DELETE /replies/{id}</c>: a reply the user wrote. A server from before this route answers
    /// <c>NOT_FOUND</c>, exactly as for a reply that is already gone.</summary>
    public Task DeleteReplyAsync(string replyId, CancellationToken ct = default) =>
        SendNoContentAsync(HttpMethod.Delete, $"/api/v1/replies/{Id(replyId)}", null, Auth.User, ct);

    public Task<FeedbackResponse> SendFeedbackAsync(string replyId, FeedbackRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, $"/api/v1/replies/{Id(replyId)}/feedback", request, HzJsonContext.Default.FeedbackRequest,
            Auth.User, HzJsonContext.Default.FeedbackResponse, ct);

    // ---- passage comments ----

    /// <summary><c>POST /letters/{id}/comments</c>, with the device model and OS for the comment's origin record.</summary>
    public Task<CommentView> CreateCommentAsync(string letterId, CreateCommentRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, $"/api/v1/letters/{Id(letterId)}/comments", request, HzJsonContext.Default.CreateCommentRequest,
            Auth.User, HzJsonContext.Default.CommentView, ct, device: true);

    public Task DeleteCommentAsync(string commentId, CancellationToken ct = default) =>
        SendNoContentAsync(HttpMethod.Delete, $"/api/v1/comments/{Id(commentId)}", null, Auth.User, ct);

    // ---- ai ----

    public Task<TranslateContentResponse> TranslateAsync(TranslateContentRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, "/api/v1/translations", request, HzJsonContext.Default.TranslateContentRequest,
            Auth.User, HzJsonContext.Default.TranslateContentResponse, ct);

    public Task<WritingSparksResponse> GetWritingSparksAsync(WritingSparksRequest request, CancellationToken ct = default) =>
        SendAsync(HttpMethod.Post, "/api/v1/ai/writing-sparks", request, HzJsonContext.Default.WritingSparksRequest,
            Auth.User, HzJsonContext.Default.WritingSparksResponse, ct);

    // ---- plumbing ----

    private Task<TResponse> SendAsync<TRequest, TResponse>(HttpMethod method, string path, TRequest body, JsonTypeInfo<TRequest> requestInfo,
        Auth auth, JsonTypeInfo<TResponse> responseInfo, CancellationToken ct, bool device = false) =>
        SendAsync(method, path, Content(body, requestInfo), auth, responseInfo, ct, device);

    private Task<TResponse> SendAsync<TResponse>(HttpMethod method, string path, Auth auth, JsonTypeInfo<TResponse> responseInfo, CancellationToken ct) =>
        SendAsync(method, path, null, auth, responseInfo, ct);

    private async Task<TResponse> SendAsync<TResponse>(HttpMethod method, string path, HttpContent? content, Auth auth,
        JsonTypeInfo<TResponse> responseInfo, CancellationToken ct, bool device = false)
    {
        using var deadline = NewDeadline(ct);
        using var response = await SendCoreAsync(method, path, content, auth, deadline, device).ConfigureAwait(false);
        return await ReadJsonAsync(response, responseInfo, deadline).ConfigureAwait(false)
            ?? throw ApiException.ForTransport(ApiTransportFailure.InvalidResponse, status: (int)response.StatusCode);
    }

    private async Task SendNoContentAsync(HttpMethod method, string path, HttpContent? content, Auth auth, CancellationToken ct)
    {
        using var deadline = NewDeadline(ct);
        using var response = await SendCoreAsync(method, path, content, auth, deadline).ConfigureAwait(false);
    }

    private RequestDeadline NewDeadline(CancellationToken ct) => new(ct, _resilience.TotalTimeout, _time);

    /// <summary>Reads a 2xx JSON body (at most <see cref="MaxResponseBytes"/>) before the request's deadline.</summary>
    private static async Task<T?> ReadJsonAsync<T>(HttpResponseMessage response, JsonTypeInfo<T> info, RequestDeadline deadline)
    {
        try
        {
            return await WithinAsync(ReadAsync(response.Content, info, deadline.Token), deadline.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException ex) when (deadline.Expired)
        {
            throw ApiException.ForTransport(ApiTransportFailure.Timeout, ex, (int)response.StatusCode);
        }
        catch (Exception ex) when (ex is JsonException or InvalidDataException)
        {
            throw ApiException.ForTransport(ApiTransportFailure.InvalidResponse, ex, (int)response.StatusCode);
        }
        catch (Exception ex) when (TransportErrors.IsTransport(ex))
        {
            throw ApiException.ForTransport(ApiTransportFailure.Unreachable, ex, (int)response.StatusCode);
        }

        static async Task<T?> ReadAsync(HttpContent content, JsonTypeInfo<T> info, CancellationToken token)
        {
            await using var stream = await LimitedReadStream.OpenAsync(content, MaxResponseBytes, token).ConfigureAwait(false);
            return await JsonSerializer.DeserializeAsync(stream, info, token).ConfigureAwait(false);
        }
    }

    /// <summary>Sends and returns a 2xx response, or throws <see cref="ApiException"/>. <paramref name="device"/> adds
    /// the device model and OS (letter confirm, reply submit and passage comment only).</summary>
    private async Task<HttpResponseMessage> SendCoreAsync(HttpMethod method, string path, HttpContent? content, Auth auth,
        RequestDeadline deadline, bool device = false)
    {
        var origin = _active.RequireOrigin();
        using var request = new HttpRequestMessage(method, origin.Combine(path)) { Content = content };
        request.Headers.Accept.Add(new MediaTypeWithQualityHeaderValue("application/json"));
        Identity.Apply(request, device);

        string? tokenUsed = null;
        if (auth == Auth.User)
        {
            tokenUsed = await _sessions.GetTokenAsync(origin, deadline.Caller).ConfigureAwait(false);
            if (tokenUsed is not null)
            {
                request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", tokenUsed);
            }
        }

        HttpResponseMessage response;
        try
        {
            response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, deadline.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (deadline.Caller.IsCancellationRequested)
        {
            throw;
        }
        catch (BrokenCircuitException ex)
        {
            throw ApiException.ForTransport(ApiTransportFailure.CircuitOpen, ex);
        }
        catch (TimeoutRejectedException ex)
        {
            throw ApiException.ForTransport(ApiTransportFailure.Timeout, ex);
        }
        catch (OperationCanceledException ex)
        {
            // The request's deadline, or HttpClient.Timeout.
            throw ApiException.ForTransport(ApiTransportFailure.Timeout, ex);
        }
        catch (Exception ex) when (TransportErrors.IsTransport(ex))
        {
            throw ApiException.ForTransport(ApiTransportFailure.Unreachable, ex);
        }

        // The headers are in: the body, an answer's or an error's, gets one attempt's time from now.
        deadline.ReadBodyWithin(_resilience.AttemptTimeout);
        if (response.IsSuccessStatusCode)
        {
            RequestSucceeded?.Invoke(this, new SessionEventArgs(origin));
            return response;
        }

        ApiException error;
        using (response)
        {
            error = await ToApiExceptionAsync(response, deadline).ConfigureAwait(false);
        }
        if (error.Code == ErrorCode.Unauthenticated && auth == Auth.User)
        {
            await _sessions.HandleUnauthenticatedAsync(origin, tokenUsed, CancellationToken.None).ConfigureAwait(false);
        }
        else if (error.Code == ErrorCode.Suspended)
        {
            _sessions.NotifySuspended(origin);
        }
        else if (error.Code == ErrorCode.ConsentRequired)
        {
            _sessions.NotifyConsentRequired(origin);
        }
        throw error;
    }

    /// <summary>The error a non-2xx answer carries. A body that does not arrive before the deadline reads like an
    /// unreadable one (the code follows the status), as one broken off by the network does in
    /// <see cref="ApiException.FromResponseAsync"/>, so a 401 still ends the session.</summary>
    private async Task<ApiException> ToApiExceptionAsync(HttpResponseMessage response, RequestDeadline deadline)
    {
        try
        {
            return await WithinAsync(ApiException.FromResponseAsync(response, _time, deadline.Token), deadline.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (deadline.Expired)
        {
            // Unrecognized is not a code the constructor keeps: it follows the status, like a missing one.
            return new ApiException(ErrorCode.Unrecognized, (int)response.StatusCode,
                retryAfter: IndexerClient.RetryAfterOf(response, _time));
        }
    }

    /// <summary>
    /// Waits for <paramref name="read"/> until <paramref name="token"/> is cancelled, even where a stalled read ignores
    /// its token. A read given up on ends when the caller disposes the response; its failure then is observed here, so
    /// it never surfaces as an unobserved task exception.
    /// </summary>
    private static async Task<T> WithinAsync<T>(Task<T> read, CancellationToken token)
    {
        try
        {
            return await read.WaitAsync(token).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            _ = read.ContinueWith(static abandoned => _ = abandoned.Exception, CancellationToken.None,
                TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
            throw;
        }
    }

    /// <summary>
    /// How long one request may take. Until the headers arrive it is the pipeline's budget for all attempts
    /// (<see cref="HzResilienceOptions.TotalTimeout"/>), which also holds without the pipeline; then reading the body,
    /// an answer's or an error's, gets one attempt's time (<see cref="HzResilienceOptions.AttemptTimeout"/>). The
    /// pipeline's timeouts end with the headers (<see cref="HttpCompletionOption.ResponseHeadersRead"/>) and the
    /// HttpClient has none, so without this a connection that dies silently after them (a Wi-Fi handover, no FIN or
    /// RST) would keep the app waiting for ever: on the splash at start-up, or on a screen whose busy flag never clears.
    /// Runs on the client's <see cref="TimeProvider"/>. The event stream (<see cref="HzSseClient"/>) has no such limit.
    /// </summary>
    private sealed class RequestDeadline : IDisposable
    {
        private readonly CancellationTokenSource _timer;
        private readonly CancellationTokenSource _linked;

        public RequestDeadline(CancellationToken caller, TimeSpan sendTimeout, TimeProvider time)
        {
            Caller = caller;
            _timer = new CancellationTokenSource(sendTimeout, time);
            _linked = CancellationTokenSource.CreateLinkedTokenSource(caller, _timer.Token);
        }

        /// <summary>The caller's own token (its cancellation is passed on as it is, never as a timeout).</summary>
        public CancellationToken Caller { get; }

        /// <summary>Cancelled by the caller or at the deadline.</summary>
        public CancellationToken Token => _linked.Token;

        /// <summary>The deadline passed (and the caller did not cancel).</summary>
        public bool Expired => _timer.IsCancellationRequested && !Caller.IsCancellationRequested;

        /// <summary>Moves the deadline to <paramref name="timeout"/> from now (once the headers arrived).</summary>
        public void ReadBodyWithin(TimeSpan timeout) => _timer.CancelAfter(timeout);

        public void Dispose()
        {
            _linked.Dispose();
            _timer.Dispose();
        }
    }

    private async Task StoreSessionTokenAsync(ServerOrigin origin, string? token, CancellationToken ct)
    {
        if (!SessionStore.IsWellFormedToken(token))
        {
            // The server returns tokens to non-web clients (X-Hz-Client: maui); a missing one is a contract break.
            throw ApiException.ForTransport(ApiTransportFailure.InvalidResponse, status: 200);
        }
        await _sessions.SetTokenAsync(origin, token!, ct).ConfigureAwait(false);
    }

    private static ByteArrayContent Content<T>(T body, JsonTypeInfo<T> info)
    {
        var content = new ByteArrayContent(JsonSerializer.SerializeToUtf8Bytes(body, info));
        content.Headers.ContentType = new MediaTypeHeaderValue("application/json") { CharSet = "utf-8" };
        return content;
    }

    private static string Id(string id)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(id);
        return Uri.EscapeDataString(id);
    }

    private static string? Num(int? value) => value?.ToString(CultureInfo.InvariantCulture);

    private static string Query(params (string Name, string? Value)[] parameters)
    {
        var builder = new StringBuilder();
        foreach (var (name, value) in parameters)
        {
            if (value is null)
            {
                continue;
            }
            builder.Append(builder.Length == 0 ? '?' : '&')
                .Append(Uri.EscapeDataString(name))
                .Append('=')
                .Append(Uri.EscapeDataString(value));
        }
        return builder.ToString();
    }
}
