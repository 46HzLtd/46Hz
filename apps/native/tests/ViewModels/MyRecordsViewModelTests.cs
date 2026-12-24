using System.Net;
using System.Text.Json;
using Hz46.Core.Api;
using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;
using Hz46.Tests.Api;

namespace Hz46.Tests.ViewModels;

public sealed class MyRecordsViewModelTests : IDisposable
{
    private const string RecordsPath = "/api/v1/session/records";

    private readonly VmWorld _vm = new();

    public void Dispose() => _vm.Dispose();

    private MyRecordsViewModel Create() => new(_vm.Api, _vm.Config, _vm.Privacy, _vm.Navigator, _vm.Messenger, _vm.I18n);

    private void RecordsReturn(MyRecordsResponse records) =>
        _vm.OnJson("GET", RecordsPath, records, HzJsonContext.Default.MyRecordsResponse);

    private string Date(DateTimeOffset value) => DisplayFormat.Date(value, _vm.I18n.Culture);

    [Fact]
    public async Task Shows_the_consent_and_each_record_with_its_clear_fields_and_the_sealed_items_only_as_sealed_until()
    {
        var letter = M.OriginRecord("or-2");
        var reply = M.OriginRecord("or-1", OriginTargetType.Reply, letterId: "l9", tier: OriginTier.Troubling, isSealed: false);
        var response = M.Records([letter, reply]);
        RecordsReturn(response);
        var vm = Create();
        Assert.False(vm.HasLoaded);
        Assert.False(vm.ShowsOriginsEmpty);

        await vm.OnAppearingAsync();

        var request = Assert.Single(_vm.Requests("GET", RecordsPath));
        Assert.Equal("Bearer " + VmWorld.Token, request.Header("Authorization"));
        Assert.Null(vm.ErrorKey);
        Assert.True(vm.HasLoaded);
        Assert.True(vm.HasConsent);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsConsentAt, ("date", Date(response.SensitiveConsentAt!.Value))), vm.ConsentText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsConsentVersion, ("version", M.ConsentVersion)), vm.ConsentVersionText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsRetentionNote, ("originMonths", 3), ("troublingMonths", 12)), vm.RetentionNoteText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsContact, ("contact", "privacy@46hz.kr")), vm.ContactText);
        Assert.True(vm.HasOrigins);
        Assert.False(vm.ShowsOriginsEmpty);
        Assert.False(vm.IsOriginsTruncated);
        Assert.Null(vm.OriginsTruncatedText);

        // Newest first, as the server lists them.
        Assert.Equal(["or-2", "or-1"], vm.Origins.Select(o => o.Id));
        var first = vm.Origins[0];
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsTargetTypeLetter], first.TypeText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsCollectedAt, ("date", Date(letter.CollectedAt!.Value))), first.CollectedAtText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsClientLabel, ("client", _vm.I18n[LocaleKeys.RecordsClientWinui])), first.ClientText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsOsFamilyLabel, ("os", _vm.I18n[LocaleKeys.RecordsOsFamilyWindows])), first.OsText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsTierLabel, ("tier", _vm.I18n[LocaleKeys.RecordsTierOrdinary])), first.TierText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsKeepUntil, ("date", Date(letter.KeepUntil!.Value))), first.KeepUntilText);
        // The network is not recorded: the details are the time, app kind, OS family, tier and keep-until date.
        Assert.Equal(string.Join('\n', first.CollectedAtText, first.ClientText, first.OsText, first.TierText, first.KeepUntilText),
            first.DetailsText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsRecordId, ("id", "or-2")), first.RecordIdText);
        // Sealed: the names of the sealed items and "sealed, kept until …", never a value.
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsSealedItems], first.SealedItemsText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsSealed, ("date", Date(letter.KeepUntil!.Value))), first.SealedUntilText);
        Assert.True(first.CanOpenLetter);
        Assert.False(first.IsTargetDeleted);

        var second = vm.Origins[1];
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsTargetTypeReply], second.TypeText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsTierLabel, ("tier", _vm.I18n[LocaleKeys.RecordsTierTroubling])), second.TierText);
        // Nothing was sealed with it (a server without seal keys): it says so and shows no "sealed until".
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsSealedNone], second.SealedItemsText);
        Assert.Null(second.SealedUntilText);
        Assert.False(second.HasSealedUntil);

        // No sealed copies and no provisions: one sentence each.
        Assert.True(vm.ShowsSealedCopiesEmpty);
        Assert.True(vm.ShowsProvisionsEmpty);
        Assert.Empty(vm.SealedCopies);
        Assert.Empty(vm.Provisions);
    }

    [Fact]
    public async Task A_record_whose_letter_was_deleted_stays_listed_and_cannot_be_opened()
    {
        RecordsReturn(M.Records([M.OriginRecord("or-3", OriginTargetType.Comment, letterId: null), M.OriginRecord("or-2")]));
        var vm = Create();
        await vm.OnAppearingAsync();

        var deleted = vm.Origins[0];
        Assert.True(deleted.IsTargetDeleted);
        Assert.False(deleted.CanOpenLetter);
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsTargetTypeComment], deleted.TypeText);
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsTargetDeleted], deleted.TargetDeletedText);
        await vm.OpenLetterCommand.ExecuteAsync(deleted);
        Assert.Empty(_vm.Navigator.Calls);

        await vm.OpenLetterCommand.ExecuteAsync(vm.Origins[1]);
        var (route, parameters, root) = _vm.Navigator.Last;
        Assert.Equal(AppRoutes.Letter, route);
        Assert.False(root);
        Assert.Equal("l1", parameters![NavParams.LetterId]);
        Assert.Contains(_vm.I18n[LocaleKeys.RecordsOpenLetter], vm.Origins[1].OpenLetterDescription, StringComparison.Ordinal);
        Assert.Contains(vm.Origins[1].TypeText, vm.Origins[1].OpenLetterDescription, StringComparison.Ordinal);
    }

    [Fact]
    public async Task What_a_newer_or_older_server_leaves_unknown_reads_as_neutral_labels()
    {
        // As the wire has it (a value this build does not know cannot be written by the model, only read): a newer
        // server's record with a target type, a tier, an operating system and a client kind without a name here, and an
        // older server's record with next to nothing. Both carry the network (asn/asnName) that servers from before
        // phase 1 still sent: it is ignored and never shown.
        const string body = """
            {"sensitiveConsentAt":null,"consentVersion":null,"contact":"   ","originsTruncated":false,"provisions":[],"sealedCopies":[],
             "origins":[
               {"id":"or-9","targetType":"VOICE_NOTE","tier":"FROZEN","osFamily":"visionos","client":"glasses","asn":64512,
                "letterId":"l1","collectedAt":"2026-11-03T10:00:00Z","sealed":true},
               {"id":"or-8","asnName":"  Example Net  "}]}
            """;
        _vm.On("GET", RecordsPath, _ => Responses.Json(HttpStatusCode.OK, body));
        var vm = Create();
        await vm.OnAppearingAsync();

        var newer = vm.Origins[0];
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsTargetTypeUnknown], newer.TypeText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsTierLabel, ("tier", _vm.I18n[LocaleKeys.RecordsTierUnknown])), newer.TierText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsOsFamilyLabel, ("os", _vm.I18n[LocaleKeys.RecordsOsFamilyUnknown])), newer.OsText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsClientLabel, ("client", _vm.I18n[LocaleKeys.RecordsClientUnknown])), newer.ClientText);
        Assert.DoesNotContain("64512", newer.DetailsText, StringComparison.Ordinal);
        // Sealed, but the date could not be worked out: no "sealed until" is made up.
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsKeepUntilUnknown], newer.KeepUntilText);
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsSealedItems], newer.SealedItemsText);
        Assert.Null(newer.SealedUntilText);

        var older = vm.Origins[1];
        Assert.Null(older.CollectedAtText);
        Assert.False(older.HasCollectedAt);
        Assert.DoesNotContain("Example Net", older.DetailsText, StringComparison.Ordinal);
        Assert.Null(older.SealedItemsText);
        Assert.False(older.HasSealedItemsText);
        Assert.True(older.IsTargetDeleted);
        Assert.DoesNotContain("{", older.DetailsText, StringComparison.Ordinal);

        // No troubling months anywhere (the answer has none, the config was never published): no note with a made-up
        // number. No contact: the pointer to the privacy policy.
        Assert.Null(vm.RetentionNoteText);
        Assert.False(vm.HasRetentionNote);
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsContactFallback], vm.ContactText);

        // Nothing on the screen carries the network the older server sent.
        foreach (var item in vm.Origins)
        {
            var shown = string.Join('\n', item.DetailsText, item.TypeText, item.OpenLetterDescription, item.SealedItemsText,
                item.SealedUntilText, item.RecordIdText);
            Assert.DoesNotContain("64512", shown, StringComparison.Ordinal);
            Assert.DoesNotContain("Example Net", shown, StringComparison.Ordinal);
        }
    }

    [Fact]
    public async Task The_retention_note_falls_back_to_the_published_months_when_the_answer_has_none()
    {
        _vm.OnJson("GET", "/api/v1/config/public",
            M.Config() with { Privacy = new ConfigPrivacy { OriginRetentionMonths = 5, TroublingRetentionMonths = 18 } },
            HzJsonContext.Default.PublicConfig);
        RecordsReturn(M.Records() with { OriginRetentionMonths = null, TroublingRetentionMonths = null });
        var vm = Create();
        await vm.OnAppearingAsync();

        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsRetentionNote, ("originMonths", 5), ("troublingMonths", 18)), vm.RetentionNoteText);
    }

    [Fact]
    public async Task An_account_from_before_the_consent_says_so_and_an_empty_letterbox_lists_nothing()
    {
        RecordsReturn(M.Records(origins: [], consented: false));
        var vm = Create();
        await vm.OnAppearingAsync();

        Assert.False(vm.HasConsent);
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsConsentNone], vm.ConsentText);
        Assert.Null(vm.ConsentVersionText);
        Assert.False(vm.HasConsentVersion);
        Assert.False(vm.HasOrigins);
        Assert.True(vm.ShowsOriginsEmpty);
        Assert.Empty(vm.Origins);
    }

    [Fact]
    public async Task Sealed_copies_show_that_they_exist_and_until_when_and_more_records_than_listed_are_announced()
    {
        var copy = new MySealedCopy { Id = "sc-1", LetterId = "l0", DeletedAt = M.Now.AddDays(-1), KeepUntil = M.Now.AddMonths(12) };
        RecordsReturn(M.Records([M.OriginRecord("or-2"), M.OriginRecord("or-1")], sealedCopies: [copy, new MySealedCopy { Id = "sc-0" }], truncated: true));
        var vm = Create();
        await vm.OnAppearingAsync();

        Assert.True(vm.HasSealedCopies);
        Assert.False(vm.ShowsSealedCopiesEmpty);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsSealedCopyItem, ("deletedAt", Date(copy.DeletedAt!.Value)), ("date", Date(copy.KeepUntil!.Value))),
            vm.SealedCopies[0].Text);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsRecordId, ("id", "sc-1")), vm.SealedCopies[0].RecordIdText);
        // Dates missing: no sentence with holes in it.
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsKeepUntilUnknown], vm.SealedCopies[1].Text);

        Assert.True(vm.IsOriginsTruncated);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsOriginsTruncated, ("count", 2)), vm.OriginsTruncatedText);
    }

    [Fact]
    public async Task Provisions_are_listed_only_when_the_server_sends_them_and_the_empty_sentence_is_one_and_the_same()
    {
        // Until provisions can be shown the list is empty, whether or not one exists: the screen has one sentence.
        RecordsReturn(M.Records());
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.True(vm.ShowsProvisionsEmpty);
        Assert.False(vm.HasProvisions);

        var provision = new MyProvision { ProvidedAt = M.Now.AddDays(-40), Authority = "서울중앙지방법원 {date}", Basis = "WARRANT", Items = ["ORIGIN", "TEXT"] };
        RecordsReturn(M.Records(provisions: [provision]));
        await vm.RefreshCommand.ExecuteAsync(null);

        Assert.True(vm.HasProvisions);
        Assert.False(vm.ShowsProvisionsEmpty);
        var item = Assert.Single(vm.Provisions);
        // The basis and the item kinds are codes the app labels; the authority's name is free text: it is shown as it
        // is, braces and all.
        var warrant = _vm.I18n[LocaleKeys.RecordsProvisionBasisWarrant];
        Assert.Equal(warrant, item.BasisText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsProvisionItem, ("date", Date(provision.ProvidedAt!.Value)), ("basis", warrant),
            ("authority", "서울중앙지방법원 {date}")), item.Text);
        Assert.Contains("서울중앙지방법원 {date}", item.Text, StringComparison.Ordinal);
        Assert.DoesNotContain("WARRANT", item.Text, StringComparison.Ordinal);
        var kinds = string.Join(", ", _vm.I18n[LocaleKeys.RecordsProvisionItemKindOrigin], _vm.I18n[LocaleKeys.RecordsProvisionItemKindText]);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsProvisionItems, ("items", kinds)), item.ItemsText);
        Assert.True(item.HasItems);

        // The labels follow the language.
        _vm.I18n.SetLocale("en_US");
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsProvisionBasisWarrant], item.BasisText);
        Assert.NotEqual(warrant, item.BasisText);

        // The person's own request: "You" in the app's language, whatever language the server answered in.
        var own = new MyProvisionItemViewModel(_vm.I18n, provision with { Authority = "본인", Basis = "SUBJECT_REQUEST" });
        Assert.Contains(_vm.I18n[LocaleKeys.RecordsProvisionSelf], own.Text, StringComparison.Ordinal);
        Assert.DoesNotContain("본인", own.Text, StringComparison.Ordinal);
    }

    [Fact]
    public void Every_provision_code_the_server_sends_has_a_label_and_a_newer_one_is_shown_as_it_is()
    {
        // The codes `hz_core::DisclosureGround` (without PRESERVATION, which never provides anything) and
        // `DisclosureItemKind` write into "my records".
        foreach (var (basis, key) in new[]
                 {
                     ("WARRANT", LocaleKeys.RecordsProvisionBasisWarrant),
                     ("COURT_APPROVED_REQUEST", LocaleKeys.RecordsProvisionBasisCourtApprovedRequest),
                     ("COURT_ORDER", LocaleKeys.RecordsProvisionBasisCourtOrder),
                     ("EMERGENCY", LocaleKeys.RecordsProvisionBasisEmergency),
                 })
        {
            Assert.Equal(key, LabelKeys.OfProvisionBasis(basis));
            Assert.Equal(_vm.I18n[key], new MyProvisionItemViewModel(_vm.I18n, new MyProvision { Basis = basis }).BasisText);
        }
        foreach (var (kind, key) in new[]
                 {
                     ("ORIGIN", LocaleKeys.RecordsProvisionItemKindOrigin),
                     ("TEXT", LocaleKeys.RecordsProvisionItemKindText),
                     ("SEALED_COPY", LocaleKeys.RecordsProvisionItemKindSealedCopy),
                 })
        {
            Assert.Equal(key, LabelKeys.OfProvisionItemKind(kind));
        }

        // A newer server's codes: no label here, so the code itself (trimmed), never an empty hole or a key.
        Assert.Null(LabelKeys.OfProvisionBasis("TREATY_REQUEST"));
        Assert.Null(LabelKeys.OfProvisionItemKind("VOICE_NOTE"));
        var newer = new MyProvisionItemViewModel(_vm.I18n,
            new MyProvision { ProvidedAt = M.Now, Authority = "Agency", Basis = " TREATY_REQUEST ", Items = ["SEALED_COPY", "VOICE_NOTE", "  "] });
        Assert.Equal("TREATY_REQUEST", newer.BasisText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsProvisionItems,
            ("items", string.Join(", ", _vm.I18n[LocaleKeys.RecordsProvisionItemKindSealedCopy], "VOICE_NOTE"))), newer.ItemsText);

        // An older or sparse answer: no basis, no items.
        var sparse = new MyProvisionItemViewModel(_vm.I18n, new MyProvision { Items = ["   "] });
        Assert.Equal(string.Empty, sparse.BasisText);
        Assert.Null(sparse.ItemsText);
        Assert.False(sparse.HasItems);
    }

    [Fact]
    public async Task A_reload_keeps_unchanged_rows_and_replaces_changed_ones()
    {
        RecordsReturn(M.Records([M.OriginRecord("or-2"), M.OriginRecord("or-1")]));
        var vm = Create();
        await vm.OnAppearingAsync();
        var kept = vm.Origins[1];
        var changing = vm.Origins[0];

        // The newest record's letter was deleted meanwhile, and a newer record was made.
        RecordsReturn(M.Records([M.OriginRecord("or-3"), M.OriginRecord("or-2", letterId: null), M.OriginRecord("or-1")]));
        await vm.OnAppearingAsync();

        Assert.Equal(["or-3", "or-2", "or-1"], vm.Origins.Select(o => o.Id));
        Assert.Same(kept, vm.Origins[2]);
        Assert.NotSame(changing, vm.Origins[1]);
        Assert.True(vm.Origins[1].IsTargetDeleted);
    }

    [Fact]
    public async Task Failures_have_their_own_words_and_retry_loads()
    {
        // A server from before the route.
        var vm = Create();
        await vm.OnAppearingAsync();
        Assert.Equal(LocaleKeys.RecordsLoadError, vm.ErrorKey);
        Assert.False(vm.HasLoaded);
        Assert.False(vm.ShowsOriginsEmpty);
        Assert.False(vm.IsBusy);

        _vm.OnError("GET", RecordsPath, HttpStatusCode.TooManyRequests, "RATE_LIMITED");
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.ErrorRateLimited, vm.ErrorKey);

        _vm.Unreachable = true;
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.CommonOffline, vm.ErrorKey);

        _vm.Unreachable = false;
        RecordsReturn(M.Records());
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Null(vm.ErrorKey);
        Assert.True(vm.HasLoaded);
        Assert.Single(vm.Origins);

        // A later failure keeps what is shown and says why it is not fresh.
        _vm.OnError("GET", RecordsPath, HttpStatusCode.InternalServerError, "INTERNAL");
        await vm.RefreshCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.RecordsLoadError, vm.ErrorKey);
        Assert.True(vm.HasLoaded);
        Assert.Single(vm.Origins);
    }

    [Fact]
    public async Task The_way_to_the_letterbox_goes_to_the_inbox_root_and_texts_follow_the_language()
    {
        RecordsReturn(M.Records());
        var vm = Create();
        await vm.OnAppearingAsync();

        await vm.OpenLetterboxCommand.ExecuteAsync(null);
        Assert.Equal((AppRoutes.Inbox, true), (_vm.Navigator.Last.Route, _vm.Navigator.Last.Root));

        var korean = vm.Origins[0].TypeText;
        _vm.I18n.SetLocale("en_US");
        Assert.NotEqual(korean, vm.Origins[0].TypeText);
        Assert.Equal(_vm.I18n[LocaleKeys.RecordsTargetTypeLetter], vm.Origins[0].TypeText);
        Assert.Equal(_vm.I18n.Format(LocaleKeys.RecordsContact, ("contact", "privacy@46hz.kr")), vm.ContactText);
    }

    [Fact]
    public async Task The_privacy_policy_the_contact_points_to_opens_the_servers_own_page_in_the_browser()
    {
        RecordsReturn(M.Records());
        var vm = Create();
        await vm.OnAppearingAsync();
        var asked = _vm.Handler.Requests.Count;
        Assert.True(vm.HasPrivacyPolicy);

        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);

        Assert.Equal([new Uri("https://seoul.46hz.kr/privacy")], _vm.Browser.Opened);
        Assert.Equal(asked, _vm.Handler.Requests.Count);
        Assert.Null(vm.ErrorKey);
        Assert.Empty(_vm.Navigator.Calls);

        _vm.Browser.Accepts = false;
        await vm.OpenPrivacyPolicyCommand.ExecuteAsync(null);
        Assert.Equal(LocaleKeys.CommonErrorFallback, vm.ErrorKey);
        // The records stay on the screen.
        Assert.True(vm.HasLoaded);
    }

    [Fact]
    public async Task Nothing_sealed_is_ever_in_the_model_the_screen_reads()
    {
        // The app can only show what the response type carries: no address, port, User-Agent, device model, exact OS,
        // arrival address, network (ASN), seal state, signer, digest or troubling reason has a place in it.
        string[] forbidden =
        [
            "sealedOrigin", "sealed_origin", "userAgent", "ipAddress", "address", "port", "deviceModel", "sealState", "signer",
            "recipients", "digest", "troublingReason", "troublingSince", "targetId", "userId", "asn", "asnName",
        ];
        RecordsReturn(M.Records(sealedCopies: [new MySealedCopy { Id = "sc-1", LetterId = "l0", DeletedAt = M.Now, KeepUntil = M.Now.AddMonths(12) }]));
        var vm = Create();
        await vm.OnAppearingAsync();

        using var document = JsonDocument.Parse(JsonSerializer.Serialize(vm.Records!, HzJsonContext.Default.MyRecordsResponse));
        var names = new List<string>();
        Collect(document.RootElement, names);
        Assert.NotEmpty(names);
        Assert.All(forbidden, name => Assert.DoesNotContain(name, names));
        // The one word about sealing is the flag.
        Assert.Contains("sealed", names);
    }

    private static void Collect(JsonElement element, List<string> names)
    {
        switch (element.ValueKind)
        {
            case JsonValueKind.Object:
                foreach (var property in element.EnumerateObject())
                {
                    names.Add(property.Name);
                    Collect(property.Value, names);
                }
                break;
            case JsonValueKind.Array:
                foreach (var item in element.EnumerateArray())
                {
                    Collect(item, names);
                }
                break;
        }
    }
}
