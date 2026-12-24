using System.Globalization;
using Hz46.Unseal.Core.Localization;
using Hz46.Unseal.Core.Session;

namespace Hz46.Tests.Unseal;

public class UnsealTextTests
{
    /// <summary>Every error code hz-unseal --json can print (crates/hz-unseal/src: seal_code and Failure::new).</summary>
    public static readonly string[] RustErrorCodes =
    [
        "USAGE", "LOCALE", "IO", "EXISTS", "NOT_OPENED", "KEY_SECRET", "KEY_NOT_PUBLIC", "KEY_MULTIPLE", "KEY_INVALID",
        "KEY_REVOKED", "KEY_EXPIRED", "KEY_NO_ENCRYPTION", "KEY_COUNT", "KEY_DUPLICATE", "KEY_CLASSICAL", "KEY_PRIMARY_ALGORITHM",
        "KEY_NOT_SECRET", "KEY_UNPROTECTED", "KEY_DAMAGED", "PASSPHRASE_MISSING", "PASSPHRASE_WEAK",
        "PASSPHRASE_MISMATCH", "BAD_PASSPHRASE", "TRANSFER_COPY", "NOT_RECIPIENT", "SEALED_CLASSICAL", "SIGNER", "SIGNATURE",
        "MISMATCH", "FORMAT", "ENCRYPT", "SELFTEST",
    ];

    [Fact]
    public void Every_hz_unseal_error_code_ground_item_kind_target_and_status_has_text_in_every_locale()
    {
        var keys = RustErrorCodes.Select(code => "unseal.error." + code)
            .Concat(new[] { "WARRANT", "COURT_APPROVED_REQUEST", "COURT_ORDER", "EMERGENCY", "PRESERVATION", "SUBJECT_REQUEST" }.Select(g => "disclosureDoc.ground." + g))
            .Concat(new[] { "ORIGIN", "TEXT", "SEALED_COPY" }.Select(k => "unseal.item.kind." + k))
            .Concat(new[] { "LETTER", "REPLY", "COMMENT" }.Select(t => "unseal.item.target." + t))
            .Concat(new[] { "MATCH", "FAILED", "NOT_OPENED" }.Select(s => "unseal.item.status." + s))
            .Concat(new[] { "common.langKo", "common.langEn", "common.langZh" });
        foreach (var locale in UnsealText.SupportedLocales)
        {
            var text = new UnsealText(locale);
            foreach (var key in keys)
            {
                Assert.True(text.Has(key), key);
                Assert.NotEqual(key, text.Get(key));
            }
        }
    }

    [Fact]
    public void Every_generated_key_resolves_and_the_languages_differ()
    {
        var korean = new UnsealText("ko_KR");
        var english = new UnsealText("en_US");
        Assert.True(UnsealKeys.Count > 100);
        foreach (var key in UnsealKeys.All)
        {
            Assert.True(korean.Has(key), key);
        }
        Assert.Equal("46Hz 봉인 열기", korean.AppTitle);
        Assert.Equal("46Hz Unseal", english.AppTitle);
        Assert.Equal("46Hz 解封工具", new UnsealText("zh_CN").AppTitle);
    }

    [Fact]
    public void Placeholders_codes_and_language_names()
    {
        var text = new UnsealText("ko_KR");
        Assert.Equal("항목 3건", text.Format(UnsealKeys.BundleItemCount, ("count", 3)));
        Assert.Equal("서명된 목록과 다른 기록이에요. 제공하지 마세요.", text.ForCode("unseal.error.", "MISMATCH", UnsealKeys.ErrorUnknown));
        Assert.Equal(text.ErrorUnknown, text.ForCode("unseal.error.", "SOMETHING_NEW", UnsealKeys.ErrorUnknown));
        Assert.Equal("NEW_KIND", text.ForCode("unseal.item.kind.", "NEW_KIND"));
        Assert.Equal("한국어", text.LanguageName("ko_KR"));
        Assert.Equal("English", text.LanguageName("en_US"));
        Assert.Equal("unseal.no.such.key", text.Get("unseal.no.such.key"));
    }

    [Fact]
    public void Switching_the_language_notifies_every_binding_once()
    {
        var text = new UnsealText("ko_KR");
        var changes = new List<string?>();
        var locales = 0;
        text.PropertyChanged += (_, e) => changes.Add(e.PropertyName);
        text.LocaleChanged += (_, _) => locales++;
        Assert.True(text.SetLocale("en_US"));
        Assert.False(text.SetLocale("en_US"));
        Assert.Equal([string.Empty], changes);
        Assert.Equal(1, locales);
        Assert.Equal("en_US", text.Locale);
        Assert.Equal("Next", text.NavNext);
        // An unknown locale falls back to Korean, the reference.
        Assert.True(text.SetLocale("ja_JP"));
        Assert.Equal("ko_KR", text.Locale);
    }

    [Theory]
    [InlineData("ko-KR", "ko_KR")]
    [InlineData("en-GB", "en_US")]
    [InlineData("zh-TW", "zh_CN")]
    [InlineData("ja-JP", "ko_KR")]
    [InlineData("", "ko_KR")]
    public void The_display_language_picks_the_locale_Korean_first(string culture, string locale) =>
        Assert.Equal(locale, UnsealText.LocaleFor(CultureInfo.GetCultureInfo(culture)));
}


public class LeftoversTests
{
    /// <summary>A folder as an older app made it: a GnuPG home and a work folder with an opened file (read-only too).</summary>
    private static string MakeOldSession(string parent, string hex)
    {
        var root = Path.Combine(parent, Leftovers.Prefix + hex);
        Directory.CreateDirectory(Path.Combine(root, "gnupg"));
        Directory.CreateDirectory(Path.Combine(root, "work"));
        File.WriteAllText(Path.Combine(root, "gnupg", "pubring.kbx"), "key");
        var opened = Path.Combine(root, "work", "001-a.inner.pgp");
        File.WriteAllText(opened, "opened record");
        File.SetAttributes(opened, FileAttributes.ReadOnly);
        return root;
    }

    [Fact]
    public async Task Folders_an_older_app_left_are_wiped_once_and_nothing_else()
    {
        using var temp = new TempFolder();
        var old = MakeOldSession(temp.Path, "0123456789ab");
        Directory.CreateDirectory(temp.Combine("hz46-unseal-tests-0123abcd"));
        Directory.CreateDirectory(temp.Combine("hz46-unseal-ABCDEF012345"));
        Directory.CreateDirectory(temp.Combine("hz46-unseal-0123456789abc"));

        Assert.Equal([old], Leftovers.Find(temp.Path));
        Assert.Equal(1, await Leftovers.CleanAsync(temp.Path));
        Assert.False(Directory.Exists(old));
        Assert.Empty(Leftovers.Find(temp.Path));
        Assert.Equal(0, await Leftovers.CleanAsync(temp.Path));
        Assert.True(Directory.Exists(temp.Combine("hz46-unseal-tests-0123abcd")), "only exact names are leftovers");
        Assert.True(await Leftovers.WipeAsync(old), "wiping twice is fine");
        Assert.True(Leftovers.IsLeftoverName("hz46-unseal-0123456789ab"));
        Assert.False(Leftovers.IsLeftoverName("hz46-unseal-smoke-2b42cf"));
    }

    [Fact]
    public void A_folder_a_running_older_copy_holds_is_left_alone()
    {
        using var temp = new TempFolder();
        var live = MakeOldSession(temp.Path, "aaaaaaaaaaaa");
        using (new FileStream(Path.Combine(live, Leftovers.LockFile), FileMode.CreateNew, FileAccess.ReadWrite, FileShare.None))
        {
            Assert.Empty(Leftovers.Find(temp.Path));
        }
        Assert.Equal([live], Leftovers.Find(temp.Path));
    }

    [Fact]
    public void A_missing_temporary_folder_has_no_leftovers()
    {
        using var temp = new TempFolder();
        Assert.Empty(Leftovers.Find(temp.Combine("missing")));
    }
}
