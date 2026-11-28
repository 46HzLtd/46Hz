using Hz46.Core.Generated;
using Hz46.Core.Localization;
using Hz46.Core.ViewModels;

namespace Hz46.Tests.ViewModels;

public sealed class LabelKeysTests
{
    [Fact]
    public void Every_value_has_a_locale_key()
    {
        foreach (var status in Enum.GetValues<LetterStatus>())
        {
            Assert.Contains(LabelKeys.Of(status), LocaleKeys.All);
        }
        foreach (var risk in Enum.GetValues<RiskLevel>())
        {
            Assert.Contains(LabelKeys.Of(risk), LocaleKeys.All);
        }
        foreach (var status in Enum.GetValues<ReplyStatus>())
        {
            Assert.Contains(LabelKeys.Of(status), LocaleKeys.All);
        }
        foreach (var type in Enum.GetValues<ReplyType>())
        {
            Assert.Contains(LabelKeys.Of(type), LocaleKeys.All);
        }
        Assert.Equal(LocaleKeys.StatusRoutedToSupport, LabelKeys.Of(LetterStatus.RoutedToSupport));
        Assert.Equal(LocaleKeys.ReplyTypeJustBeingHeard, LabelKeys.Of(ReplyType.JustBeingHeard));
    }

    [Fact]
    public void A_value_from_a_newer_server_has_a_neutral_label()
    {
        Assert.Equal(LocaleKeys.StatusUnrecognized, LabelKeys.Of(LetterStatus.Unrecognized));
        Assert.Equal(LocaleKeys.StatusUnrecognized, LabelKeys.Of(RiskLevel.Unrecognized));
        Assert.Equal(LocaleKeys.StatusUnrecognized, LabelKeys.Of(ReplyStatus.Unrecognized));
        Assert.Equal(LocaleKeys.ReplyTypeUnrecognized, LabelKeys.Of(ReplyType.Unrecognized));
    }

    [Fact]
    public void An_age_this_build_does_not_know_reads_as_unknown_never_as_adult()
    {
        Assert.Equal(LocaleKeys.AgeUnder18, LabelKeys.Of(AgeRange.Under18));
        Assert.Equal(LocaleKeys.AgeAdult, LabelKeys.Of(AgeRange.Adult));
        Assert.Equal(LocaleKeys.AgeUnknown, LabelKeys.Of(AgeRange.Unrecognized));
        Assert.Equal(LocaleKeys.AgeUnknown, LabelKeys.Of((AgeRange)99));
        Assert.Contains(LocaleKeys.AgeUnknown, LocaleKeys.All);

        // The onboarding choices: three bands with three different labels, "under 14" among them.
        var labels = Enum.GetValues<OnboardAgeRange>().Select(age => LabelKeys.Of(age)).ToList();
        Assert.All(labels, key => Assert.Contains(key, LocaleKeys.All));
        Assert.Equal(labels.Count, labels.Distinct(StringComparer.Ordinal).Count());
        Assert.Equal(LocaleKeys.AgeUnder14, LabelKeys.Of(OnboardAgeRange.Under14));
        Assert.Equal(LocaleKeys.AgeUnder18, LabelKeys.Of(OnboardAgeRange.Under18));
        Assert.Equal(LocaleKeys.AgeAdult, LabelKeys.Of(OnboardAgeRange.Adult));
    }

    [Fact]
    public void Record_labels_cover_every_value_and_fall_back_to_neutral_ones()
    {
        foreach (var type in Enum.GetValues<OriginTargetType>())
        {
            Assert.Contains(LabelKeys.Of((OriginTargetType?)type), LocaleKeys.All);
        }
        foreach (var tier in Enum.GetValues<OriginTier>())
        {
            Assert.Contains(LabelKeys.Of((OriginTier?)tier), LocaleKeys.All);
        }
        foreach (var os in Enum.GetValues<OsFamily>())
        {
            Assert.Contains(LabelKeys.Of((OsFamily?)os), LocaleKeys.All);
        }
        foreach (var client in new[] { "web", "maui", "winui", "other" })
        {
            var key = LabelKeys.OfRecordClient(client);
            Assert.Contains(key, LocaleKeys.All);
            Assert.Equal("records.client." + client, key);
        }
        Assert.Equal(LocaleKeys.RecordsTargetTypeComment, LabelKeys.Of((OriginTargetType?)OriginTargetType.Comment));
        Assert.Equal(LocaleKeys.RecordsTierTroubling, LabelKeys.Of((OriginTier?)OriginTier.Troubling));
        Assert.Equal(LocaleKeys.RecordsOsFamilyChromeos, LabelKeys.Of((OsFamily?)OsFamily.Chromeos));

        // Absent, or a value a newer server sent.
        Assert.Equal(LocaleKeys.RecordsTargetTypeUnknown, LabelKeys.Of((OriginTargetType?)null));
        Assert.Equal(LocaleKeys.RecordsTargetTypeUnknown, LabelKeys.Of((OriginTargetType?)OriginTargetType.Unrecognized));
        Assert.Equal(LocaleKeys.RecordsTierUnknown, LabelKeys.Of((OriginTier?)null));
        Assert.Equal(LocaleKeys.RecordsTierUnknown, LabelKeys.Of((OriginTier?)OriginTier.Unrecognized));
        Assert.Equal(LocaleKeys.RecordsOsFamilyUnknown, LabelKeys.Of((OsFamily?)null));
        Assert.Equal(LocaleKeys.RecordsOsFamilyUnknown, LabelKeys.Of((OsFamily?)OsFamily.Unrecognized));
        Assert.Equal(LocaleKeys.RecordsClientUnknown, LabelKeys.OfRecordClient(null));
        Assert.Equal(LocaleKeys.RecordsClientUnknown, LabelKeys.OfRecordClient("glasses"));
        Assert.Equal(LocaleKeys.RecordsClientUnknown, LabelKeys.OfRecordClient("WEB"));
    }

    [Fact]
    public void Every_troubling_reason_has_a_locale_key_and_unknown_ones_fall_back()
    {
        string[] codes =
        [
            "AUTHOR_SUSPENDED",
            "LETTER_CONFIRMED_BLOCKED",
            "LETTER_CONFIRMED_HIGH_RISK",
            "LETTER_HIGH_RISK",
            "LETTER_REJECTED",
            "LETTER_RISK_OVERRIDDEN",
            "REPLY_REJECTED",
            "REPLY_REPORTED",
            "REPLY_SUBMITTED_BLOCKED",
            "REPLY_SUBMITTED_HIGH_RISK",
        ];

        var keys = new HashSet<string>(StringComparer.Ordinal);
        foreach (var code in codes)
        {
            var key = LabelKeys.TroublingReason(code);
            Assert.Contains(key, LocaleKeys.All);
            Assert.NotEqual(LocaleKeys.AdminOriginTroublingReasonUnknown, key);
            Assert.True(keys.Add(key), code);
        }

        Assert.Equal(LocaleKeys.AdminOriginTroublingReasonUnknown, LabelKeys.TroublingReason(null));
        Assert.Equal(LocaleKeys.AdminOriginTroublingReasonUnknown, LabelKeys.TroublingReason(""));
        Assert.Equal(LocaleKeys.AdminOriginTroublingReasonUnknown, LabelKeys.TroublingReason("FUTURE_REASON"));
        Assert.Contains(LocaleKeys.AdminOriginTroublingReasonUnknown, LocaleKeys.All);
    }
}
