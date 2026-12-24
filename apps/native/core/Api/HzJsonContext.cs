using System.Text.Json;
using System.Text.Json.Serialization;
using Hz46.Core.Discovery;
using Hz46.Core.Generated;

namespace Hz46.Core.Api;

/// <summary>
/// Source-generated System.Text.Json metadata for the API models used by <see cref="HzApiClient"/> and
/// <see cref="HzSseClient"/> (reflection-free, trimming-safe). Web defaults; the generated models carry explicit
/// property names and enum converters. System.Text.Json enforces their <c>required</c> members, so the generator keeps
/// a response property <c>required</c> only when <c>shared/openapi/compat-baseline.json</c> lists it: a newer one is
/// nullable, and a response from an older server that lacks it still parses. An enum that responses carry reads a value
/// this build does not know as its <c>Unrecognized</c> member, so a newer server's response parses too.
/// A property that appears twice in one object fails the parse (<c>AllowDuplicateProperties = false</c>), as it does
/// in the Rust server's serde: the two sides never disagree about which copy counts. Unknown properties are still
/// ignored, which the compatibility with newer servers needs.
/// </summary>
[JsonSourceGenerationOptions(JsonSerializerDefaults.Web, AllowDuplicateProperties = false)]
[JsonSerializable(typeof(ErrorBody))]
[JsonSerializable(typeof(ErrorCode))]
[JsonSerializable(typeof(HealthResponse))]
[JsonSerializable(typeof(PublicConfig))]
[JsonSerializable(typeof(SupportResourcesResponse))]
[JsonSerializable(typeof(OnboardRequest))]
[JsonSerializable(typeof(OnboardResponse))]
[JsonSerializable(typeof(RecoverRequest))]
[JsonSerializable(typeof(RecoverResponse))]
[JsonSerializable(typeof(RotateCodeResponse))]
[JsonSerializable(typeof(MeResponse))]
[JsonSerializable(typeof(PreferencesRequest))]
[JsonSerializable(typeof(PreferencesResponse))]
[JsonSerializable(typeof(MyRecordsResponse))]
[JsonSerializable(typeof(MailboxResponse))]
[JsonSerializable(typeof(DeleteMailboxRequest))]
[JsonSerializable(typeof(RenewConsentRequest))]
[JsonSerializable(typeof(UserProfile))]
[JsonSerializable(typeof(LogoutRequest))]
[JsonSerializable(typeof(PreviewRequest))]
[JsonSerializable(typeof(LetterDraft))]
[JsonSerializable(typeof(ConfirmRequest))]
[JsonSerializable(typeof(ConfirmResponse))]
[JsonSerializable(typeof(InboxResponse))]
[JsonSerializable(typeof(LetterDetailResponse))]
[JsonSerializable(typeof(ExpandResponse))]
[JsonSerializable(typeof(ReplyTypeRequest))]
[JsonSerializable(typeof(ReplyTypeResponse))]
[JsonSerializable(typeof(PoolResponse))]
[JsonSerializable(typeof(ClaimResponse))]
[JsonSerializable(typeof(ReplyContextResponse))]
[JsonSerializable(typeof(CoachRequest))]
[JsonSerializable(typeof(CoachResponse))]
[JsonSerializable(typeof(SubmitReplyRequest))]
[JsonSerializable(typeof(SubmitReplyResponse))]
[JsonSerializable(typeof(FeedbackRequest))]
[JsonSerializable(typeof(FeedbackResponse))]
[JsonSerializable(typeof(CreateCommentRequest))]
[JsonSerializable(typeof(CommentView))]
[JsonSerializable(typeof(TranslateContentRequest))]
[JsonSerializable(typeof(TranslateContentResponse))]
[JsonSerializable(typeof(WritingSparksRequest))]
[JsonSerializable(typeof(WritingSparksResponse))]
[JsonSerializable(typeof(LeaseUpdated))]
[JsonSerializable(typeof(LetterAvailable))]
[JsonSerializable(typeof(ReplyDelivered))]
[JsonSerializable(typeof(HeartbeatEvent))]
public sealed partial class HzJsonContext : JsonSerializerContext;

/// <summary>Indexer, health and saved-server shapes (internal wire types). Duplicate properties fail the parse: the
/// signed server directory is read by exactly the fields the indexer signed, never by a second copy of one.</summary>
[JsonSourceGenerationOptions(JsonSerializerDefaults.Web, AllowDuplicateProperties = false)]
[JsonSerializable(typeof(IndexerServersWire))]
[JsonSerializable(typeof(IndexerErrorWire))]
[JsonSerializable(typeof(ServerHealthWire))]
[JsonSerializable(typeof(SavedServerWire))]
internal sealed partial class DiscoveryJsonContext : JsonSerializerContext;
