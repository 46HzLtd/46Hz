using System.Net;
using System.Text.Json;
using Hz46.Core.Api;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.Session;
using Hz46.Tests.ViewModels;
using ManualClock = Hz46.Tests.Support.ManualTimeProvider;

namespace Hz46.Tests.Api;

public sealed class HzApiClientTests
{
    private static readonly ServerOrigin A = ServerOrigin.Parse("https://a.example.com");
    private static readonly ServerOrigin B = ServerOrigin.Parse("https://b.example.com");

    private const string MeJson = """{"availableLocales":[],"locale":"ko_KR","staffRole":null,"theme":"system","user":null}""";

    private const string UserJson = """{"ageRange":"ADULT","anonymousHandle":"h","createdAt":"2026-11-03T00:00:00Z","hasMigrationCode":true,"id":"u1","language":"ko_KR","preferredReplyType":"JUST_BEING_HEARD","suspended":false,"suspendedAt":null,"themePreference":"system","trustScore":50}""";

    private sealed class Harness
    {
        public Harness(Func<HttpRequestMessage, HttpResponseMessage> respond, HzResilienceOptions? resilience = null, bool resilient = false,
            TimeProvider? time = null)
            : this((request, _) => Task.FromResult(respond(request)), resilience, resilient, time)
        {
        }

        public Harness(Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> respond, HzResilienceOptions? resilience = null,
            bool resilient = false, TimeProvider? time = null)
        {
            Handler = new FakeHttpHandler(respond);
            HttpMessageHandler pipeline = resilient ? HzResilience.CreateHandler(Handler, resilience) : Handler;
            Active.Connect(new SavedServer { Id = "a-1", Origin = A, Name = "A" });
            Client = new HzApiClient(new HttpClient(pipeline), Active, Sessions, time, resilience: resilience);
        }

        public FakeHttpHandler Handler { get; }

        public ActiveServerContext Active { get; } = new();

        public InMemorySecureStore Secure { get; } = new();

        public SessionStore Sessions => _sessions ??= new SessionStore(Secure);

        private SessionStore? _sessions;

        public HzApiClient Client { get; }
    }

    [Fact]
    public async Task Requests_carry_the_client_header_and_the_origin_bearer_token()
    {
        var h = new Harness(_ => Responses.Json(HttpStatusCode.OK, MeJson));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        await h.Sessions.SetTokenAsync(B, "tok-b");

        await h.Client.GetMeAsync();
        var first = h.Handler.Requests[0];
        Assert.Equal("https://a.example.com/api/v1/session/me", first.Uri.ToString());
        Assert.Equal("maui", first.Header("X-Hz-Client"));
        Assert.Equal("Bearer tok-a", first.Header("Authorization"));
        Assert.Equal("application/json", first.Header("Accept"));

        // Switching servers never sends A's token to B.
        h.Active.Connect(new SavedServer { Id = "b-1", Origin = B, Name = "B" });
        await h.Client.GetMeAsync();
        Assert.Equal("https://b.example.com/api/v1/session/me", h.Handler.Requests[1].Uri.ToString());
        Assert.Equal("Bearer tok-b", h.Handler.Requests[1].Header("Authorization"));

        await h.Sessions.ClearTokenAsync(B);
        await h.Client.GetMeAsync();
        Assert.Null(h.Handler.Requests[2].Header("Authorization"));

        // Public endpoints never carry the token.
        h.Active.Connect(new SavedServer { Id = "a-1", Origin = A, Name = "A" });
        await Assert.ThrowsAnyAsync<Exception>(() => h.Client.GetPublicConfigAsync());
        Assert.Null(h.Handler.Requests[3].Header("Authorization"));
        Assert.Equal("maui", h.Handler.Requests[3].Header("X-Hz-Client"));
    }

    [Fact]
    public async Task Only_a_letter_confirm_a_reply_submit_and_a_comment_carry_the_device()
    {
        var handler = new FakeHttpHandler(_ => Responses.Error(HttpStatusCode.Conflict, "LEASE_REQUIRED"));
        var active = new ActiveServerContext();
        active.Connect(new SavedServer { Id = "a-1", Origin = A, Name = "A" });
        var sessions = new SessionStore(new InMemorySecureStore());
        await sessions.SetTokenAsync(A, "tok-a");
        var identity = ClientIdentity.ForWinui("1.0.0", "LENOVO", "21AH", new Version(10, 0, 26100));
        var client = new HzApiClient(new HttpClient(handler), active, sessions, identity: identity);

        await Assert.ThrowsAsync<ApiException>(() => client.ClaimLetterAsync("letter-1"));
        await Assert.ThrowsAsync<ApiException>(() => client.ConfirmLetterAsync(new ConfirmRequest { LetterId = "letter-1", ProcessedText = "x" }));
        await Assert.ThrowsAsync<ApiException>(() => client.SubmitReplyAsync(new SubmitReplyRequest { LetterId = "letter-1", RawText = "x", CoachedText = "x" }));
        await Assert.ThrowsAsync<ApiException>(() => client.CoachReplyAsync(new CoachRequest { LetterId = "letter-1", ReplyText = "x" }));
        await Assert.ThrowsAsync<ApiException>(() => client.CreateCommentAsync("letter-1", new CreateCommentRequest { Content = "x" }));
        await Assert.ThrowsAsync<ApiException>(() => client.DeleteCommentAsync("comment-1"));

        Assert.Equal(6, handler.Requests.Count);
        Assert.All(handler.Requests, r => Assert.Equal("winui", r.Header("X-Hz-Client")));
        Assert.All(handler.Requests, r => Assert.StartsWith("46Hz-WinUI/1.0.0", r.Header("User-Agent")));
        // The three submissions that write an origin record, and nothing else.
        string[] submissions = ["/api/v1/letters", "/api/v1/replies", "/api/v1/letters/letter-1/comments"];
        var withModel = handler.Requests.Where(r => r.Header("X-Hz-Device-Model") is not null).Select(r => r.Uri.AbsolutePath).ToArray();
        var withOs = handler.Requests.Where(r => r.Header("X-Hz-Device-OS") is not null).Select(r => r.Uri.AbsolutePath).ToArray();
        Assert.Equal(submissions, withModel);
        Assert.Equal(submissions, withOs);
        Assert.Equal("LENOVO 21AH", handler.Requests[1].Header("X-Hz-Device-Model"));
        Assert.Equal("Windows 11", handler.Requests[2].Header("X-Hz-Device-OS"));
        Assert.Equal("LENOVO 21AH", handler.Requests[4].Header("X-Hz-Device-Model"));
        Assert.Equal("Windows 11", handler.Requests[4].Header("X-Hz-Device-OS"));
    }

    [Fact]
    public async Task Without_an_active_server_nothing_is_sent()
    {
        var h = new Harness(_ => Responses.Json(HttpStatusCode.OK, MeJson));
        h.Active.Disconnect();
        await Assert.ThrowsAsync<InvalidOperationException>(() => h.Client.GetMeAsync());
        Assert.Empty(h.Handler.Requests);
    }

    [Theory]
    [InlineData(409, """{"error":{"code":"LOCKED_BY_ANOTHER"}}""", ErrorCode.LockedByAnother)]
    [InlineData(423, """{"error":{"code":"LEASE_REQUIRED"}}""", ErrorCode.LeaseRequired)]
    [InlineData(400, """{"error":{"code":"INVALID_CODE"}}""", ErrorCode.InvalidCode)]
    [InlineData(500, "<html>oops</html>", ErrorCode.Internal)]
    [InlineData(502, "", ErrorCode.Internal)]
    [InlineData(404, "not json", ErrorCode.NotFound)]
    [InlineData(400, """{"error":{"code":"SOMETHING_NEW"}}""", ErrorCode.BadRequest)]
    [InlineData(418, "{}", ErrorCode.BadRequest)]
    public async Task Error_bodies_map_to_the_generated_error_code(int status, string body, ErrorCode expected)
    {
        var h = new Harness(_ => Responses.Json((HttpStatusCode)status, body));
        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.ClaimLetterAsync("letter-1"));
        Assert.Equal(expected, ex.Code);
        Assert.Equal(status, ex.Status);
        Assert.False(ex.IsTransportFailure);
        Assert.Equal("error." + ApiException.WireName(expected), ex.LocaleKey);
        Assert.Equal("https://a.example.com/api/v1/letters/letter-1/claim", h.Handler.Requests[0].Uri.ToString());
        Assert.Equal(HttpMethod.Post, h.Handler.Requests[0].Method);
    }

    [Fact]
    public async Task Validation_fields_and_retry_after_are_exposed()
    {
        var h = new Harness(request => request.RequestUri!.AbsolutePath.EndsWith("/preview", StringComparison.Ordinal)
            ? Responses.Json((HttpStatusCode)422, """{"error":{"code":"VALIDATION_FAILED","fields":[{"field":"rawText","code":"length_40_4000"}]}}""")
            : Responses.Json((HttpStatusCode)429, """{"error":{"code":"RATE_LIMITED"}}""", ("Retry-After", "7")));

        var validation = await Assert.ThrowsAsync<ApiException>(() => h.Client.PreviewLetterAsync(new PreviewRequest { RawText = "short" }));
        Assert.Equal(ErrorCode.ValidationFailed, validation.Code);
        var field = Assert.Single(validation.Fields);
        Assert.Equal(("rawText", "length_40_4000"), (field.Field, field.Code));
        Assert.Equal("""{"rawText":"short"}""", h.Handler.Requests[0].Body);
        Assert.StartsWith("application/json", h.Handler.Requests[0].Header("Content-Type"), StringComparison.Ordinal);

        var limited = await Assert.ThrowsAsync<ApiException>(() => h.Client.CoachReplyAsync(new CoachRequest { LetterId = "l", ReplyText = "r" }));
        Assert.Equal(ErrorCode.RateLimited, limited.Code);
        Assert.Equal(TimeSpan.FromSeconds(7), limited.RetryAfter);
    }

    [Fact]
    public void Every_error_code_has_a_locale_key()
    {
        foreach (var code in Enum.GetValues<ErrorCode>().Where(c => c != ErrorCode.Unrecognized))
        {
            Assert.Contains(ApiException.LocaleKeyFor(code), LocaleKeys.All);
        }
        Assert.Equal("error.UNAUTHENTICATED", ApiException.LocaleKeyFor(ErrorCode.Unauthenticated));
        Assert.Equal("error.INTERNAL", ApiException.ForTransport(ApiTransportFailure.Timeout).LocaleKey);
        // Unrecognized (a code a newer server sent) has no wire name; an exception never carries it.
        Assert.Throws<JsonException>(() => ApiException.WireName(ErrorCode.Unrecognized));
        Assert.Equal(ErrorCode.NotFound, new ApiException(ErrorCode.Unrecognized, 404).Code);
        Assert.Equal(ErrorCode.Internal, new ApiException(ErrorCode.Unrecognized, 503).Code);
    }

    [Fact]
    public async Task An_error_code_from_a_newer_server_follows_the_status_and_keeps_the_field_errors()
    {
        var h = new Harness(_ => Responses.Json((HttpStatusCode)422,
            """{"error":{"code":"SOMETHING_NEW","fields":[{"field":"rawText","code":"length_40_4000"}]}}"""));

        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.PreviewLetterAsync(new PreviewRequest { RawText = "short" }));

        Assert.Equal(ErrorCode.BadRequest, ex.Code);
        Assert.Equal("error.BAD_REQUEST", ex.LocaleKey);
        var field = Assert.Single(ex.Fields);
        Assert.Equal(("rawText", "length_40_4000"), (field.Field, field.Code));
    }

    [Fact]
    public async Task An_update_request_is_shown_from_this_builds_own_copy()
    {
        // The server adds its localized words in "message" for builds that predate the code; this build knows the
        // code and shows its own error.CLIENT_UPDATE_REQUIRED text instead.
        var h = new Harness(_ => Responses.Json((HttpStatusCode)422,
            """{"error":{"code":"CLIENT_UPDATE_REQUIRED","message":"server words"}}"""));

        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.PreviewLetterAsync(new PreviewRequest { RawText = "short" }));

        Assert.Equal(ErrorCode.ClientUpdateRequired, ex.Code);
        Assert.Equal(LocaleKeys.ErrorClientUpdateRequired, ex.LocaleKey);
        Assert.Equal(LocaleKeys.ErrorClientUpdateRequired, Hz46.Core.ViewModels.ViewModelBase.ErrorKeyFor(ex));
        Assert.Empty(ex.Fields);
        foreach (var locale in new[] { "ko_KR", "en_US", "zh_CN" })
        {
            var text = new Hz46.Core.I18n.I18nService { CurrentLocale = locale }.Translate(ex.LocaleKey);
            Assert.NotEqual(ex.LocaleKey, text);
            Assert.NotEqual("server words", text);
        }
    }

    [Fact]
    public async Task Enum_values_from_a_newer_server_read_as_unrecognized()
    {
        var user = UserJson.Replace("\"ADULT\"", "\"TEEN\"", StringComparison.Ordinal)
            .Replace("\"JUST_BEING_HEARD\"", "\"QUIET_COMPANY\"", StringComparison.Ordinal);
        var h = new Harness(_ => Responses.Json(HttpStatusCode.OK,
            $$"""{"availableLocales":[],"locale":"ko_KR","staffRole":"AUDITOR","theme":"system","user":{{user}}}"""));

        var me = await h.Client.GetMeAsync();

        Assert.Equal(StaffRole.Unrecognized, me.StaffRole);
        Assert.Equal(AgeRange.Unrecognized, me.User!.AgeRange);
        Assert.Equal(ReplyType.Unrecognized, me.User.PreferredReplyType);
        Assert.Equal("u1", me.User.Id);
    }

    [Fact]
    public async Task An_unrecognized_value_is_never_sent()
    {
        var h = new Harness(_ => Responses.Json(HttpStatusCode.OK, "{}"));

        await Assert.ThrowsAsync<JsonException>(() =>
            h.Client.SetDesiredReplyTypeAsync("letter-1", new ReplyTypeRequest { DesiredReplyType = ReplyType.Unrecognized }));

        Assert.Empty(h.Handler.Requests);
    }

    [Fact]
    public async Task Unauthenticated_clears_the_token_of_that_origin_and_raises_session_expired()
    {
        var h = new Harness(_ => Responses.Error(HttpStatusCode.Unauthorized, "UNAUTHENTICATED"));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        await h.Sessions.SetTokenAsync(B, "tok-b");
        ServerOrigin? expired = null;
        h.Sessions.SessionExpired += (_, e) => expired = e.Origin;

        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.GetInboxAsync());
        Assert.Equal(ErrorCode.Unauthenticated, ex.Code);
        Assert.Equal(A, expired);
        Assert.Null(await h.Sessions.GetTokenAsync(A));
        Assert.Equal("tok-b", await h.Sessions.GetTokenAsync(B));
    }

    [Fact]
    public async Task Suspended_raises_the_support_route_and_keeps_the_token()
    {
        var h = new Harness(_ => Responses.Error(HttpStatusCode.Forbidden, "SUSPENDED"));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        var suspended = 0;
        h.Sessions.AccountSuspended += (_, _) => suspended++;
        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.GetReplyPoolAsync(8, "ko_KR"));
        Assert.Equal(ErrorCode.Suspended, ex.Code);
        Assert.Equal(1, suspended);
        Assert.Equal("tok-a", await h.Sessions.GetTokenAsync(A));
        Assert.Equal("https://a.example.com/api/v1/reply-pool?limit=8&language=ko_KR", h.Handler.Requests[0].Uri.ToString());
    }

    [Fact]
    public async Task Onboarding_and_recovery_store_the_token_and_strip_it_from_the_result()
    {
        var h = new Harness(request => request.RequestUri!.AbsolutePath switch
        {
            "/api/v1/session/onboard" => Responses.Json(HttpStatusCode.Created,
                $$"""{"migrationCode":"46HZ-ABCD-EFGH","sessionExpiresAt":"2026-12-03T00:00:00Z","sessionToken":"tok-new","user":{{UserJson}}}"""),
            "/api/v1/session/recover" => Responses.Json(HttpStatusCode.OK,
                $$"""{"sessionExpiresAt":"2026-12-03T00:00:00Z","sessionToken":"tok-recovered","user":{{UserJson}}}"""),
            _ => Responses.Json(HttpStatusCode.OK, MeJson),
        });
        var changed = 0;
        h.Sessions.SessionChanged += (_, _) => changed++;

        var onboarded = await h.Client.OnboardAsync(M.Onboard(ReplyType.JustBeingHeard));
        Assert.Null(onboarded.SessionToken);
        Assert.Equal("46HZ-ABCD-EFGH", onboarded.MigrationCode);
        Assert.Equal("tok-new", await h.Sessions.GetTokenAsync(A));
        Assert.Null(h.Handler.Requests[0].Header("Authorization"));
        // The whole body: the age band, the consent and the version of its wording, the language and the reply type.
        Assert.Equal(
            $$"""{"ageRange":"ADULT","consentVersion":"{{M.ConsentVersion}}","language":"ko_KR","preferredReplyType":"JUST_BEING_HEARD","sensitiveConsent":true}""",
            h.Handler.Requests[0].Body);
        // The migration code is never persisted implicitly.
        Assert.Single(h.Secure.Keys);

        var recovered = await h.Client.RecoverAsync(new RecoverRequest { MigrationCode = "46HZ-ABCD-EFGH" });
        Assert.Null(recovered.SessionToken);
        Assert.Equal("tok-recovered", await h.Sessions.GetTokenAsync(A));
        Assert.Equal(2, changed);
    }

    [Fact]
    public async Task Onboarding_without_a_token_in_the_body_is_a_contract_error()
    {
        var h = new Harness(_ => Responses.Json(HttpStatusCode.Created,
            $$"""{"migrationCode":"46HZ-ABCD-EFGH","sessionExpiresAt":"2026-12-03T00:00:00Z","user":{{UserJson}}}"""));
        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.OnboardAsync(M.Onboard(ReplyType.JustBeingHeard, language: null)));
        Assert.Equal(ApiTransportFailure.InvalidResponse, ex.Transport);
        Assert.Null(await h.Sessions.GetTokenAsync(A));
    }

    [Fact]
    public async Task An_onboarding_refused_for_age_stores_no_token_and_has_its_own_words()
    {
        var h = new Harness(_ => Responses.Error(HttpStatusCode.Forbidden, "UNDER_14"));

        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.OnboardAsync(M.Onboard()));

        Assert.Equal(ErrorCode.Under14, ex.Code);
        Assert.Equal(LocaleKeys.ErrorUnder14, ex.LocaleKey);
        Assert.Null(await h.Sessions.GetTokenAsync(A));
        Assert.Empty(h.Secure.Keys);
    }

    [Fact]
    public async Task My_records_are_read_with_the_origin_token_and_tolerate_what_this_build_does_not_know()
    {
        // A newer server: a tier, a target type and an operating system this build has no name for, and a field it has
        // never heard of. An older one: fields left out, or the network (asn/asnName) that servers stopped sending.
        // Neither breaks the parse.
        const string body = """
            {"sensitiveConsentAt":"2026-11-01T09:00:00Z","consentVersion":"2026-11-draft","originRetentionMonths":3,
             "troublingRetentionMonths":12,"originsTruncated":false,"contact":null,"futureField":{"a":1},
             "provisions":[{"providedAt":"2026-11-10T09:00:00.000Z","authority":"서울중앙지방검찰청","basis":"COURT_APPROVED_REQUEST",
                            "items":["ORIGIN","TEXT"]}],
             "origins":[
               {"id":"or-2","targetType":"LETTER","letterId":"l1","collectedAt":"2026-11-03T07:00:00Z","client":"winui",
                "osFamily":"windows","asn":4766,"asnName":"Korea Telecom","tier":"ORDINARY","sealed":true,"keepUntil":"2027-02-03T07:00:00Z"},
               {"id":"or-1","targetType":"VOICE_NOTE","letterId":null,"collectedAt":"2026-11-02T07:00:00Z","client":"glasses",
                "osFamily":"visionos","asn":null,"asnName":null,"tier":"FROZEN","sealed":false,"keepUntil":null}],
             "sealedCopies":[{"id":"sc-1","letterId":"l0","deletedAt":"2026-11-02T08:00:00Z","keepUntil":"2027-11-02T08:00:00Z"}]}
            """;
        var h = new Harness(_ => Responses.Json(HttpStatusCode.OK, body));
        await h.Sessions.SetTokenAsync(A, "tok-a");

        var records = await h.Client.GetMyRecordsAsync();

        var request = Assert.Single(h.Handler.Requests);
        Assert.Equal(HttpMethod.Get, request.Method);
        Assert.Equal("https://a.example.com/api/v1/session/records", request.Uri.ToString());
        Assert.Equal("Bearer tok-a", request.Header("Authorization"));
        Assert.Null(request.Body);
        Assert.Equal("2026-11-draft", records.ConsentVersion);
        Assert.Equal(new DateTimeOffset(2026, 11, 1, 9, 0, 0, TimeSpan.Zero), records.SensitiveConsentAt);
        Assert.Equal(3, records.OriginRetentionMonths);
        Assert.Equal(12, records.TroublingRetentionMonths);
        Assert.Null(records.Contact);
        // A provision the representative marked visible, as `hz-server` writes it: no id of the provision, a record or
        // a letter, and no document number.
        var provision = Assert.Single(records.Provisions!);
        Assert.Equal(new DateTimeOffset(2026, 11, 10, 9, 0, 0, TimeSpan.Zero), provision.ProvidedAt);
        Assert.Equal("서울중앙지방검찰청", provision.Authority);
        Assert.Equal("COURT_APPROVED_REQUEST", provision.Basis);
        Assert.Equal(["ORIGIN", "TEXT"], provision.Items!);
        Assert.Equal(new string?[] { "or-2", "or-1" }, records.Origins!.Select(o => o.Id).ToArray());
        var known = records.Origins![0];
        Assert.Equal(OriginTargetType.Letter, known.TargetType);
        Assert.Equal(OriginTier.Ordinary, known.Tier);
        Assert.Equal(OsFamily.Windows, known.OsFamily);
        Assert.Equal("winui", known.Client);
        Assert.True(known.Sealed);
        var unknown = records.Origins[1];
        Assert.Equal(OriginTargetType.Unrecognized, unknown.TargetType);
        Assert.Equal(OriginTier.Unrecognized, unknown.Tier);
        Assert.Equal(OsFamily.Unrecognized, unknown.OsFamily);
        Assert.Equal("glasses", unknown.Client);
        Assert.False(unknown.Sealed);
        Assert.Null(unknown.LetterId);
        Assert.Null(unknown.KeepUntil);
        Assert.Equal("sc-1", Assert.Single(records.SealedCopies!).Id);

        // An answer from a server that sends none of it still parses: every field is optional.
        var bare = new Harness(_ => Responses.Json(HttpStatusCode.OK, "{}"));
        var empty = await bare.Client.GetMyRecordsAsync();
        Assert.Null(empty.Origins);
        Assert.Null(empty.SensitiveConsentAt);
    }

    [Fact]
    public async Task A_submitted_reply_reads_the_screens_routing_and_tolerates_older_and_newer_servers()
    {
        // A reply the screen blocked: stored as REJECTED and routed to support, every field older builds require there.
        var routed = new Harness(_ => Responses.Json(HttpStatusCode.Created,
            """{"reply":{"id":"r1","letterId":"l1","status":"REJECTED","coachedText":"[이름 비공개] 님","createdAt":"2026-11-03T10:00:00Z","riskLevel":"BLOCKED"},"routedToSupport":true}"""));
        await routed.Sessions.SetTokenAsync(A, "tok-a");
        var blocked = await routed.Client.SubmitReplyAsync(new SubmitReplyRequest { LetterId = "l1", RawText = "r", CoachedText = "c" });
        Assert.True(blocked.RoutedToSupport);
        Assert.Equal(ReplyStatus.Rejected, blocked.Reply.Status);
        Assert.Equal(RiskLevel.Blocked, blocked.Reply.RiskLevel);
        Assert.Equal("[이름 비공개] 님", blocked.Reply.CoachedText);

        // A server from before reply screening: no flag, no risk.
        var older = new Harness(_ => Responses.Json(HttpStatusCode.Created,
            """{"reply":{"id":"r1","letterId":"l1","status":"PENDING","coachedText":"c","createdAt":"2026-11-03T10:00:00Z"}}"""));
        await older.Sessions.SetTokenAsync(A, "tok-a");
        var plain = await older.Client.SubmitReplyAsync(new SubmitReplyRequest { LetterId = "l1", RawText = "r", CoachedText = "c" });
        Assert.Null(plain.RoutedToSupport);
        Assert.Null(plain.Reply.RiskLevel);
        Assert.Equal(ReplyStatus.Pending, plain.Reply.Status);

        // A newer server: a status and a risk this build has no name for read as unrecognized.
        var newer = new Harness(_ => Responses.Json(HttpStatusCode.Created,
            """{"reply":{"id":"r1","letterId":"l1","status":"HELD_FOR_LATER","coachedText":"c","createdAt":"2026-11-03T10:00:00Z","riskLevel":"WHISPER"},"routedToSupport":false}"""));
        await newer.Sessions.SetTokenAsync(A, "tok-a");
        var unknown = await newer.Client.SubmitReplyAsync(new SubmitReplyRequest { LetterId = "l1", RawText = "r", CoachedText = "c" });
        Assert.Equal(ReplyStatus.Unrecognized, unknown.Reply.Status);
        Assert.Equal(RiskLevel.Unrecognized, unknown.Reply.RiskLevel);
        Assert.False(unknown.RoutedToSupport);

        // The baseline fields stay required: an answer without the stored text is a contract error, never a half reply.
        var broken = new Harness(_ => Responses.Json(HttpStatusCode.Created,
            """{"reply":{"id":"r1","letterId":"l1","status":"REJECTED","createdAt":"2026-11-03T10:00:00Z"},"routedToSupport":true}"""));
        await broken.Sessions.SetTokenAsync(A, "tok-a");
        var ex = await Assert.ThrowsAsync<ApiException>(() =>
            broken.Client.SubmitReplyAsync(new SubmitReplyRequest { LetterId = "l1", RawText = "r", CoachedText = "c" }));
        Assert.Equal(ApiTransportFailure.InvalidResponse, ex.Transport);
    }

    [Fact]
    public async Task Rotating_the_code_refreshes_a_code_kept_in_secure_storage()
    {
        var h = new Harness(_ => Responses.Json(HttpStatusCode.OK, """{"migrationCode":"46HZ-NEW1-NEW2","rotatedAt":"2026-11-03T00:00:00Z"}"""));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        var first = await h.Client.RotateMigrationCodeAsync();
        Assert.Equal("46HZ-NEW1-NEW2", first.MigrationCode);
        Assert.Null(await h.Sessions.GetMigrationCodeAsync(A));

        await h.Sessions.SaveMigrationCodeAsync(A, "46HZ-OLD1-OLD2");
        await h.Client.RotateMigrationCodeAsync();
        Assert.Equal("46HZ-NEW1-NEW2", await h.Sessions.GetMigrationCodeAsync(A));
    }

    [Fact]
    public async Task Logging_out_this_device_always_drops_the_local_token()
    {
        var h = new Harness(_ => throw new HttpRequestException("offline"));
        await h.Sessions.SetTokenAsync(A, "tok-a");
        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.LogoutAsync());
        Assert.Equal(ApiTransportFailure.Unreachable, ex.Transport);
        Assert.Null(await h.Sessions.GetTokenAsync(A));
        Assert.Equal("https://a.example.com/api/v1/session/logout", h.Handler.Requests[0].Uri.ToString());
        Assert.Equal("{}", h.Handler.Requests[0].Body);

        var failing = new Harness(_ => Responses.Error(HttpStatusCode.ServiceUnavailable, "INTERNAL"));
        await failing.Sessions.SetTokenAsync(A, "tok-a");
        await Assert.ThrowsAsync<ApiException>(() => failing.Client.LogoutAsync());
        Assert.Null(await failing.Sessions.GetTokenAsync(A));
    }

    [Fact]
    public async Task A_failed_logout_everywhere_keeps_the_token_to_try_again()
    {
        // Without the token the other devices' sessions (a stolen phone's) could not be ended any more.
        var offline = new Harness(_ => throw new HttpRequestException("offline"));
        await offline.Sessions.SetTokenAsync(A, "tok-a");
        var ex = await Assert.ThrowsAsync<ApiException>(() => offline.Client.LogoutAsync(everywhere: true));
        Assert.Equal(ApiTransportFailure.Unreachable, ex.Transport);
        Assert.Equal("tok-a", await offline.Sessions.GetTokenAsync(A));
        Assert.Equal("https://a.example.com/api/v1/session/logout?all=true", offline.Handler.Requests[0].Uri.ToString());
        Assert.Equal("""{"all":true}""", offline.Handler.Requests[0].Body);

        var broken = new Harness(_ => Responses.Error(HttpStatusCode.ServiceUnavailable, "INTERNAL"));
        await broken.Sessions.SetTokenAsync(A, "tok-a");
        Assert.Equal(503, (await Assert.ThrowsAsync<ApiException>(() => broken.Client.LogoutAsync(everywhere: true))).Status);
        Assert.Equal("tok-a", await broken.Sessions.GetTokenAsync(A));
    }

    [Fact]
    public async Task Logout_everywhere_drops_the_token_once_the_sessions_ended_or_this_one_was_gone()
    {
        var ended = new Harness(_ => Responses.NoContent());
        await ended.Sessions.SetTokenAsync(A, "tok-a");
        await ended.Client.LogoutAsync(everywhere: true);
        Assert.Null(await ended.Sessions.GetTokenAsync(A));
        Assert.Equal("Bearer tok-a", ended.Handler.Requests[0].Header("Authorization"));

        var gone = new Harness(_ => Responses.Error(HttpStatusCode.Unauthorized, "UNAUTHENTICATED"));
        await gone.Sessions.SetTokenAsync(A, "tok-a");
        var expired = 0;
        gone.Sessions.SessionExpired += (_, _) => expired++;
        Assert.Equal(ErrorCode.Unauthenticated, (await Assert.ThrowsAsync<ApiException>(() => gone.Client.LogoutAsync(everywhere: true))).Code);
        Assert.Null(await gone.Sessions.GetTokenAsync(A));
        Assert.Equal(1, expired);
    }

    [Fact]
    public async Task Deleting_the_mailbox_drops_the_token_and_the_saved_code_only_once_the_server_did_it()
    {
        var offline = new Harness(_ => throw new HttpRequestException("offline"));
        await offline.Sessions.SetTokenAsync(A, "tok-a");
        await offline.Sessions.SaveMigrationCodeAsync(A, "46HZ-CODE-KEPT");
        await Assert.ThrowsAsync<ApiException>(() => offline.Client.DeleteMailboxAsync("Letter ABCDE"));
        Assert.Equal("tok-a", await offline.Sessions.GetTokenAsync(A));
        Assert.Equal("46HZ-CODE-KEPT", await offline.Sessions.GetMigrationCodeAsync(A));

        var done = new Harness(_ => Responses.NoContent());
        await done.Sessions.SetTokenAsync(A, "tok-a");
        await done.Sessions.SaveMigrationCodeAsync(A, "46HZ-CODE-KEPT");
        await done.Client.DeleteMailboxAsync("Letter ABCDE");
        var request = Assert.Single(done.Handler.Requests);
        Assert.Equal(HttpMethod.Post, request.Method);
        Assert.Equal("https://a.example.com/api/v1/session/mailbox/delete", request.Uri.ToString());
        Assert.Equal("Bearer tok-a", request.Header("Authorization"));
        Assert.Equal("""{"anonymousHandle":"Letter ABCDE"}""", request.Body);
        Assert.Null(await done.Sessions.GetTokenAsync(A));
        Assert.Null(await done.Sessions.GetMigrationCodeAsync(A));
    }

    [Fact]
    public void The_client_has_no_staff_routes()
    {
        // Staff sign in with their three words in the server's web console, which the app opens in the system browser: no
        // admin route, staff header or staff token is left in the app's client.
        var names = typeof(HzApiClient).GetMembers().Select(m => m.Name).ToList();
        Assert.DoesNotContain(names, name => name.Contains("Admin", StringComparison.Ordinal)
            || name.Contains("Staff", StringComparison.Ordinal) || name.Contains("Moderat", StringComparison.Ordinal));
    }

    [Fact]
    public async Task Get_requests_are_retried_on_transient_failures()
    {
        var calls = 0;
        var h = new Harness(_ => ++calls < 3 ? Responses.Error(HttpStatusCode.ServiceUnavailable, "INTERNAL") : Responses.Json(HttpStatusCode.OK, MeJson),
            Fast, resilient: true);
        var me = await h.Client.GetMeAsync();
        Assert.Equal("ko_KR", me.Locale);
        Assert.Equal(3, calls);

        calls = 0;
        var flaky = new Harness(_ => ++calls == 1 ? throw new HttpRequestException("reset") : Responses.Json(HttpStatusCode.OK, MeJson), Fast, resilient: true);
        await flaky.Client.GetMeAsync();
        Assert.Equal(2, calls);
    }

    [Fact]
    public async Task Non_idempotent_requests_and_rate_limits_are_not_retried()
    {
        var calls = 0;
        var h = new Harness(_ =>
        {
            calls++;
            return Responses.Error(HttpStatusCode.ServiceUnavailable, "INTERNAL");
        }, Fast, resilient: true);
        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.SubmitReplyAsync(new SubmitReplyRequest { LetterId = "l", RawText = "r", CoachedText = "c" }));
        Assert.Equal(503, ex.Status);
        Assert.Equal(1, calls);

        calls = 0;
        await Assert.ThrowsAsync<ApiException>(() => h.Client.DeleteLetterAsync("l"));
        Assert.Equal(1, calls);

        calls = 0;
        var limited = new Harness(_ =>
        {
            calls++;
            return Responses.Json((HttpStatusCode)429, """{"error":{"code":"RATE_LIMITED"}}""", ("Retry-After", "1"));
        }, Fast, resilient: true);
        var rate = await Assert.ThrowsAsync<ApiException>(() => limited.Client.GetInboxAsync());
        Assert.Equal(ErrorCode.RateLimited, rate.Code);
        Assert.Equal(1, calls);
    }

    [Fact]
    public async Task Transport_failures_become_internal_api_errors()
    {
        var h = new Harness(_ => throw new HttpRequestException("refused"));
        var ex = await Assert.ThrowsAsync<ApiException>(() => h.Client.GetHealthAsync());
        Assert.True(ex.IsTransportFailure);
        Assert.Equal(ApiTransportFailure.Unreachable, ex.Transport);
        Assert.Equal(0, ex.Status);
        Assert.Equal(ErrorCode.Internal, ex.Code);

        // Android's AndroidMessageHandler throws WebException for some broken connections.
        var broken = new Harness(_ => throw new WebException("unexpected end of stream on com.android.okhttp.Address@1b96478b"));
        Assert.Equal(ApiTransportFailure.Unreachable, (await Assert.ThrowsAsync<ApiException>(() => broken.Client.GetHealthAsync())).Transport);

        var slow = new Harness((request) => throw new TaskCanceledException("timeout"));
        Assert.Equal(ApiTransportFailure.Timeout, (await Assert.ThrowsAsync<ApiException>(() => slow.Client.GetHealthAsync())).Transport);

        var invalid = new Harness(_ => Responses.Json(HttpStatusCode.OK, "[1,2"));
        Assert.Equal(ApiTransportFailure.InvalidResponse, (await Assert.ThrowsAsync<ApiException>(() => invalid.Client.GetHealthAsync())).Transport);

        using var cts = new CancellationTokenSource();
        await cts.CancelAsync();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => new Harness(_ => Responses.Json(HttpStatusCode.OK, MeJson)).Client.GetMeAsync(cts.Token));
    }

    [Fact]
    public async Task Androids_wrapped_failures_are_retried_for_reads_only()
    {
        // Since .NET 11 AndroidMessageHandler throws HttpRequestException (the WebException or the Java exception
        // inside), so on Android, as everywhere, a GET is retried (MaxGetRetries = 2) and a POST is sent once.
        foreach (var failure in TransportErrorTests.AndroidNet11Failures())
        {
            var calls = 0;
            var h = new Harness(_ =>
            {
                calls++;
                throw failure;
            }, Fast, resilient: true);
            await h.Sessions.SetTokenAsync(A, "tok-a");

            var read = await Assert.ThrowsAsync<ApiException>(() => h.Client.GetInboxAsync());
            Assert.Equal(ApiTransportFailure.Unreachable, read.Transport);
            Assert.Equal(3, calls);

            calls = 0;
            var write = await Assert.ThrowsAsync<ApiException>(() => h.Client.SubmitReplyAsync(new SubmitReplyRequest { LetterId = "l", RawText = "r", CoachedText = "c" }));
            Assert.Equal(ApiTransportFailure.Unreachable, write.Transport);
            Assert.Equal(1, calls);
        }
    }

    [Fact]
    public async Task Endless_oversized_and_duplicated_bodies_are_invalid_responses()
    {
        // No Content-Length and no end: reading stops at the limit instead of filling the phone's memory.
        var endless = new Harness(_ => new HttpResponseMessage(HttpStatusCode.OK) { Content = new StreamContent(new EndlessWhitespace()) });
        Assert.Equal(ApiTransportFailure.InvalidResponse, (await Assert.ThrowsAsync<ApiException>(() => endless.Client.GetMeAsync())).Transport);

        // A declared length above the limit fails before anything is read (the body itself would parse).
        var body = new ReadTracking(System.Text.Encoding.UTF8.GetBytes(MeJson));
        var declared = new Harness(_ =>
        {
            var content = new StreamContent(body);
            content.Headers.ContentLength = HzApiClient.MaxResponseBytes + 1L;
            return new HttpResponseMessage(HttpStatusCode.OK) { Content = content };
        });
        Assert.Equal(ApiTransportFailure.InvalidResponse, (await Assert.ThrowsAsync<ApiException>(() => declared.Client.GetMeAsync())).Transport);
        Assert.False(body.WasRead);

        // A property sent twice is rejected (serde on the server would reject it too); unknown ones are still fine.
        var duplicated = new Harness(_ => Responses.Json(HttpStatusCode.OK, MeJson.Replace("\"theme\":\"system\"", "\"theme\":\"system\",\"theme\":\"dark\"", StringComparison.Ordinal)));
        Assert.Equal(ApiTransportFailure.InvalidResponse, (await Assert.ThrowsAsync<ApiException>(() => duplicated.Client.GetMeAsync())).Transport);
        var newer = new Harness(_ => Responses.Json(HttpStatusCode.OK, MeJson.Replace("}", ",\"futureField\":1}", StringComparison.Ordinal)));
        Assert.Equal("ko_KR", (await newer.Client.GetMeAsync()).Locale);
    }

    /// <summary>A body that remembers whether anything read it.</summary>
    private sealed class ReadTracking(byte[] bytes) : MemoryStream(bytes)
    {
        public bool WasRead { get; private set; }

        public override int Read(byte[] buffer, int offset, int count)
        {
            WasRead = true;
            return base.Read(buffer, offset, count);
        }

        public override int Read(Span<byte> buffer)
        {
            WasRead = true;
            return base.Read(buffer);
        }

        public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
        {
            WasRead = true;
            return base.ReadAsync(buffer, cancellationToken);
        }

        public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
        {
            WasRead = true;
            return base.ReadAsync(buffer, offset, count, cancellationToken);
        }
    }

    /// <summary>A body that never ends (whitespace, so JSON keeps reading it).</summary>
    private sealed class EndlessWhitespace : Stream
    {
        public override int Read(byte[] buffer, int offset, int count)
        {
            buffer.AsSpan(offset, count).Fill((byte)' ');
            return count;
        }

        public override bool CanRead => true;
        public override bool CanSeek => false;
        public override bool CanWrite => false;
        public override long Length => throw new NotSupportedException();
        public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
        public override void Flush() { }
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    }

    [Fact]
    public async Task Circuit_breaker_fails_fast_after_repeated_failures()
    {
        var calls = 0;
        var options = new HzResilienceOptions
        {
            MaxGetRetries = 0,
            CircuitMinimumThroughput = 2,
            CircuitFailureRatio = 0.5,
            CircuitBreakDuration = TimeSpan.FromMinutes(1),
        };
        var h = new Harness(_ =>
        {
            calls++;
            return Responses.Error(HttpStatusCode.InternalServerError, "INTERNAL");
        }, options, resilient: true);
        for (var i = 0; i < 2; i++)
        {
            Assert.Equal(500, (await Assert.ThrowsAsync<ApiException>(() => h.Client.GetInboxAsync())).Status);
        }
        var open = await Assert.ThrowsAsync<ApiException>(() => h.Client.GetInboxAsync());
        Assert.Equal(ApiTransportFailure.CircuitOpen, open.Transport);
        Assert.Equal(2, calls);
    }

    [Fact]
    public async Task Typed_endpoints_hit_the_documented_routes()
    {
        var h = new Harness(_ => Responses.NoContent());
        await h.Sessions.SetTokenAsync(A, "tok-a");
        await h.Client.ReleaseLetterAsync("l 1");
        await h.Client.DeleteDraftAsync("l1");
        await h.Client.DeleteCommentAsync("c1");
        Assert.Equal(
            [
                "POST https://a.example.com/api/v1/letters/l%201/release",
                "DELETE https://a.example.com/api/v1/letters/l1/draft",
                "DELETE https://a.example.com/api/v1/comments/c1",
            ],
            h.Handler.Requests.Select(r => $"{r.Method} {r.Uri.AbsoluteUri}"));
    }

    [Fact]
    public async Task A_body_that_stalls_after_the_headers_times_out()
    {
        // A connection that dies silently after the headers (a Wi-Fi handover, no FIN or RST): the pipeline's timeouts
        // ended with the headers, so the client's own deadline gives the body one attempt's time. The stalled read
        // ignores its token, as a dead connection's may; the client gives up on it anyway.
        var attempt = new HzResilienceOptions().AttemptTimeout;
        foreach (var resilient in new[] { false, true })
        {
            var clock = new ManualClock();
            var body = new StalledBody();
            var h = new Harness(_ => new HttpResponseMessage(HttpStatusCode.OK) { Content = new StreamContent(body) },
                Fast, resilient, clock);
            await h.Sessions.SetTokenAsync(A, "tok-a");
            var succeeded = new List<ServerOrigin>();
            h.Client.RequestSucceeded += (_, e) => succeeded.Add(e.Origin);

            var call = h.Client.GetInboxAsync();
            await body.ReadStarted.WaitAsync(TimeSpan.FromSeconds(10));
            clock.Advance(attempt - TimeSpan.FromSeconds(1));
            Assert.False(call.IsCompleted);
            clock.Advance(TimeSpan.FromSeconds(1));

            var ex = await Assert.ThrowsAsync<ApiException>(() => call.WaitAsync(TimeSpan.FromSeconds(10)));
            Assert.Equal(ApiTransportFailure.Timeout, ex.Transport);
            Assert.Equal(200, ex.Status);
            Assert.True(Core.ViewModels.ViewModelBase.IsOfflineError(ex));
            // The headers were a 2xx answer: the server was reached.
            Assert.Equal([A], succeeded);
            Assert.Equal(0, clock.ActiveTimers);
        }
    }

    [Fact]
    public async Task Headers_that_never_come_time_out_without_the_pipeline_too()
    {
        var clock = new ManualClock();
        var h = new Harness(async (_, ct) =>
        {
            await Task.Delay(Timeout.Infinite, ct);
            return Responses.NoContent();
        }, time: clock);
        var succeeded = 0;
        h.Client.RequestSucceeded += (_, _) => succeeded++;

        var call = h.Client.GetHealthAsync();
        Assert.False(call.IsCompleted);
        clock.Advance(new HzResilienceOptions().TotalTimeout);

        var ex = await Assert.ThrowsAsync<ApiException>(() => call.WaitAsync(TimeSpan.FromSeconds(10)));
        Assert.Equal(ApiTransportFailure.Timeout, ex.Transport);
        Assert.Equal(0, ex.Status);
        Assert.Equal(0, succeeded);
    }

    [Fact]
    public async Task An_error_body_that_stalls_reads_like_an_unreadable_one()
    {
        // The status arrived, so the code follows it: a 401 still ends the session.
        var clock = new ManualClock();
        var body = new StalledBody();
        var h = new Harness(_ => new HttpResponseMessage(HttpStatusCode.Unauthorized) { Content = new StreamContent(body) }, time: clock);
        await h.Sessions.SetTokenAsync(A, "tok-a");
        var expired = 0;
        h.Sessions.SessionExpired += (_, _) => expired++;

        var call = h.Client.GetInboxAsync();
        await body.ReadStarted.WaitAsync(TimeSpan.FromSeconds(10));
        clock.Advance(new HzResilienceOptions().AttemptTimeout);

        var ex = await Assert.ThrowsAsync<ApiException>(() => call.WaitAsync(TimeSpan.FromSeconds(10)));
        Assert.Equal(ErrorCode.Unauthenticated, ex.Code);
        Assert.Equal(401, ex.Status);
        Assert.False(ex.IsTransportFailure);
        Assert.Null(await h.Sessions.GetTokenAsync(A));
        Assert.Equal(1, expired);
    }

    [Fact]
    public async Task Cancelling_a_stalled_read_is_a_cancellation_not_a_timeout()
    {
        var clock = new ManualClock();
        var body = new StalledBody();
        var h = new Harness(_ => new HttpResponseMessage(HttpStatusCode.OK) { Content = new StreamContent(body) }, time: clock);
        using var cts = new CancellationTokenSource();

        var call = h.Client.GetMeAsync(cts.Token);
        await body.ReadStarted.WaitAsync(TimeSpan.FromSeconds(10));
        await cts.CancelAsync();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => call.WaitAsync(TimeSpan.FromSeconds(10)));
    }

    [Fact]
    public async Task A_read_given_up_at_the_deadline_is_observed_when_it_fails_later()
    {
        // The connection finally breaks after the client gave up on it: that failure must not surface as an unobserved
        // task exception (an AppTrace line per stalled body on Windows).
        var marker = "connection reset " + Guid.NewGuid().ToString("N");
        var unobserved = 0;
        void OnUnobserved(object? sender, UnobservedTaskExceptionEventArgs e)
        {
            if (e.Exception.Flatten().InnerExceptions.Any(ex => ex.Message.Contains(marker, StringComparison.Ordinal)))
            {
                Interlocked.Increment(ref unobserved);
            }
        }
        TaskScheduler.UnobservedTaskException += OnUnobserved;
        try
        {
            await StallTimeOutThenFailAsync(marker);
            for (var i = 0; i < 3; i++)
            {
                GC.Collect();
                GC.WaitForPendingFinalizers();
            }
            Assert.Equal(0, Volatile.Read(ref unobserved));
        }
        finally
        {
            TaskScheduler.UnobservedTaskException -= OnUnobserved;
        }
    }

    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    private static async Task StallTimeOutThenFailAsync(string marker)
    {
        var clock = new ManualClock();
        var body = new StalledBody();
        var h = new Harness(_ => new HttpResponseMessage(HttpStatusCode.OK) { Content = new StreamContent(body) }, time: clock);
        var call = h.Client.GetMeAsync();
        await body.ReadStarted.WaitAsync(TimeSpan.FromSeconds(10));
        clock.Advance(new HzResilienceOptions().AttemptTimeout);
        Assert.Equal(ApiTransportFailure.Timeout, (await Assert.ThrowsAsync<ApiException>(() => call.WaitAsync(TimeSpan.FromSeconds(10)))).Transport);
        body.Fail(new IOException(marker));
        // Let the abandoned read finish failing.
        await Task.Delay(50);
    }

    /// <summary>A body whose reads never end and ignore their token (as a silently dead connection's may), until
    /// <see cref="Fail"/> breaks them.</summary>
    private sealed class StalledBody : Stream
    {
        private readonly TaskCompletionSource _readStarted = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly TaskCompletionSource<int> _pending = new(TaskCreationOptions.RunContinuationsAsynchronously);

        /// <summary>Someone started reading (the headers were handed over).</summary>
        public Task ReadStarted => _readStarted.Task;

        /// <summary>The connection breaks: every waiting read fails with <paramref name="error"/>.</summary>
        public void Fail(Exception error) => _pending.TrySetException(error);

        public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
        {
            _readStarted.TrySetResult();
            return new ValueTask<int>(_pending.Task);
        }

        public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken) =>
            ReadAsync(buffer.AsMemory(offset, count), cancellationToken).AsTask();

        public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
        public override bool CanRead => true;
        public override bool CanSeek => false;
        public override bool CanWrite => false;
        public override long Length => throw new NotSupportedException();
        public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
        public override void Flush() { }
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    }

    private static readonly HzResilienceOptions Fast = new()
    {
        RetryBaseDelay = TimeSpan.FromMilliseconds(1),
        CircuitMinimumThroughput = 100,
    };
}
