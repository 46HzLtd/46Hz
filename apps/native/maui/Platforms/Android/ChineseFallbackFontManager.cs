using System.Collections.Concurrent;
using Android.Graphics;
using Hz46.Maui.Services;
using Microsoft.Maui;
using AndroidFont = Android.Graphics.Fonts.Font;
using AndroidFontFamily = Android.Graphics.Fonts.FontFamily;
using Font = Microsoft.Maui.Font;

namespace Hz46.Maui;

/// <summary>
/// Simplified Chinese in the brand typefaces' place. The brand fonts (NanumSquareRound, MaruBuri) have no Han
/// characters, so Android used to draw Chinese in its system CJK font. On Android 10+ (API 29) each brand alias gets a
/// typeface whose first fallback is Resource Han Rounded SC at the matching weight (SIL OFL 1.1, a 46Hz subset of
/// Simplified Chinese, packaged from apps/web/fonts), then the system fonts: Latin and Hangul keep the brand face,
/// Chinese renders in the rounded Chinese face, anything else (emoji) in the system's. Android 9 keeps the system
/// fallback. Any failure falls back to MAUI's own font manager.
/// <para>
/// The web client puts the Chinese face first, so Chinese punctuation (、。，：；！？（）) takes its Chinese form; here,
/// as in the Windows app, the brand face stays first and that punctuation keeps the brand face's Korean form. Android
/// takes a typeface's line metrics (single-line labels, font padding) from its first family, and the Chinese face
/// first would change the height of every Korean and English label.
/// </para>
/// </summary>
internal sealed class ChineseFallbackFontManager(IFontManager inner) : IFontManager
{
    /// <summary>Brand alias (MauiProgram.ConfigureFonts) to its font asset and the Chinese face of the same weight.</summary>
    private static readonly Dictionary<string, (string Brand, string Chinese)> Pairs = new(StringComparer.Ordinal)
    {
        ["UiRegular"] = ("NanumSquareRoundOTFR.otf", "ResourceHanRoundedSC-Regular.ttf"),
        ["UiBold"] = ("NanumSquareRoundOTFB.otf", "ResourceHanRoundedSC-Bold.ttf"),
        ["UiExtraBold"] = ("NanumSquareRoundOTFEB.otf", "ResourceHanRoundedSC-Bold.ttf"),
        ["LetterRegular"] = ("MaruBuri-Regular.otf", "ResourceHanRoundedSC-Regular.ttf"),
        ["LetterSemiBold"] = ("MaruBuri-SemiBold.otf", "ResourceHanRoundedSC-Bold.ttf"),
    };

    private readonly ConcurrentDictionary<string, Typeface?> _bases = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<Font, Typeface?> _typefaces = new();

    public double DefaultFontSize => inner.DefaultFontSize;

    public Typeface DefaultTypeface => inner.DefaultTypeface;

    public FontSize GetFontSize(Font font, float defaultFontSize = 0) => inner.GetFontSize(font, defaultFontSize);

    public Typeface? GetTypeface(Font font)
    {
        if (!OperatingSystem.IsAndroidVersionAtLeast(29) || font.Family is not { } family || !Pairs.ContainsKey(family))
        {
            return inner.GetTypeface(font);
        }
        return _typefaces.GetOrAdd(font, f => Styled(f) ?? inner.GetTypeface(f));
    }

    /// <summary>The alias's typeface with the Chinese fallback, at the font's weight and slant (as MAUI applies them).</summary>
    private Typeface? Styled(Font font)
    {
        if (_bases.GetOrAdd(font.Family!, Build) is not { } typeface)
        {
            return null;
        }
        var italic = font.Slant is FontSlant.Italic or FontSlant.Oblique;
        return font.Weight == FontWeight.Regular && !italic ? typeface : Typeface.Create(typeface, (int)font.Weight, italic);
    }

    private static Typeface? Build(string alias)
    {
        if (!OperatingSystem.IsAndroidVersionAtLeast(29) || global::Android.App.Application.Context.Assets is not { } assets)
        {
            return null;
        }
        var (brand, chinese) = Pairs[alias];
        try
        {
            var brandFamily = new AndroidFontFamily.Builder(new AndroidFont.Builder(assets, brand).Build()).Build();
            var chineseFamily = new AndroidFontFamily.Builder(new AndroidFont.Builder(assets, chinese).Build()).Build();
            return new Typeface.CustomFallbackBuilder(brandFamily)
                .AddCustomFallback(chineseFamily)
                .SetSystemFallback("sans-serif")
                .Build();
        }
        catch (Exception ex) when (ex is Java.IO.IOException or Java.Lang.IllegalArgumentException or Java.Lang.IllegalStateException)
        {
            // A missing or unreadable asset: MAUI's own typeface (no Chinese fallback) rather than no text.
            AppTrace.Write($"font-fallback-failed {alias} {ex.GetType().Name}");
            return null;
        }
    }
}
