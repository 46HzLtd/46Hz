"""Builds the Chinese faces 46Hz bundles from Resource Han Rounded SC (CyanoHao/Resource-Han-Rounded, SIL OFL 1.1).

The released variable font (ResourceHanRoundedSC-VF.otf) is 131 MB: every weight, every rounding, and Hangul, Latin,
Japanese, Korean and Traditional forms. 46Hz needs only the Simplified Chinese characters (the Korean brand fonts,
NanumSquareRound and MaruBuri, keep Latin and Hangul) at two weights, so this script makes an OFL Modified Version:

  1. Subset: GB2312's 6,763 hanzi, every Han character in shared/locales/zh_CN.json, and the Simplified Chinese
     full-width punctuation 、。，：；！？（） (SC_PUNCTUATION). The web client puts this face ahead of the brand face, so
     it must hold only what Chinese text needs in its own form: the brand fonts also have these marks, but in their
     Korean forms ("，" centred instead of low on the left as GB/T 15834 sets it).
     Everything else, brackets, quotes and full-width tildes included, stays with the brand faces, so a Korean letter
     that uses 「」 or ～ looks the same as before. Layout features kept: ccmp, liga, calt, rlig, rvrn (no locl: its
     regional alternates are not used for Simplified Chinese; no vertical forms). GPOS is dropped (only punctuation
     spacing, and fontTools' instancer cannot merge its pair kerning after subsetting).
  2. Instance two static weights, Regular (wght 400) and Bold (wght 700), fully rounded (ROND 100).
  3. Rebuild each as a TrueType (glyf) font from its outlines (cubic to quadratic, cu2qu). The strokes of this font
     are overlapping contours, normal in a variable font; Windows' CFF rasteriser draws such overlaps in a static CFF
     font as holes (the Bold title showed knock-outs at every stroke crossing), while TrueType rasterisers fill them
     with the nonzero rule (and every glyph carries OVERLAP_SIMPLE for the ones that look at it). Removing the overlaps
     instead needs skia-pathops, which has no Windows ARM64 build. fontTools' own CFF2-to-CFF downgrade also fails on
     this CID-keyed font. The left side bearings come from the new outlines (TrueType places a glyph by them), the
     PANOSE weight from the instance, the code page is 936 (Simplified Chinese), the underline metrics the source's.
  4. Vertical metrics: hhea ascent and descent become the ideographic em box (the typo values, 0.88 and -0.12 em) and
     the rest of the source's line height (1.448 em) its line gap. Android lays out a fallback face's runs by its hhea
     ascent and descent alone, so the source's 1.16 / -0.288 made every line holding Chinese taller than the same
     text in Korean (by a third next to NanumSquareRound, by almost half next to MaruBuri). DirectWrite reads usWinAscent / usWinDescent (kept, with the gap they add up to the same
     1.448 em) and browsers take line boxes from the first available font, so neither changes.
  5. Keep the copyright, licence and designer names (name IDs 0, 7-14): the OFL requires every copy to carry the
     copyright notice and the licence. The family stays "Resource Han Rounded SC": the only Reserved Font Name is
     Adobe's "Source".

Output (apps/web/fonts): ResourceHanRoundedSC-{Regular,Bold}.ttf for the Windows and Android apps, .woff2 for the web.
Rerun it when shared/locales/zh_CN.json gains a Han character outside GB2312 (the contract tests check this).

usage (Python 3 with fonttools and brotli, e.g. in a throwaway venv: pip install fonttools brotli; -B writes no
__pycache__ next to the script):
  python -B scripts/fonts/build_resource_han_rounded.py <ResourceHanRoundedSC-VF.otf> [<out dir>]
"""
import copy
import json
import os
import sys
import tempfile

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.subset import Options, Subsetter
from fontTools.ttLib.tables._g_l_y_f import flagOverlapSimple
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
LOCALE = os.path.join(REPO, "shared", "locales", "zh_CN.json")
FAMILY = "Resource Han Rounded SC"
PS_FAMILY = "ResourceHanRoundedSC"
WEIGHTS = {400: "Regular", 700: "Bold"}
FEATURES = ["ccmp", "liga", "calt", "rlig", "rvrn"]
KEEP_NAME_IDS = {0, 7, 8, 9, 10, 11, 12, 13, 14}
# 、。，：；！？（）: the full-width punctuation Simplified Chinese sets in its own positions (the web client's
# unicode-range for this face lists the same code points, apps/web/app/layout.tsx).
SC_PUNCTUATION = {0x3001, 0x3002, 0xFF0C, 0xFF1A, 0xFF1B, 0xFF01, 0xFF1F, 0xFF08, 0xFF09}


def is_han(cp):
    return 0x4E00 <= cp <= 0x9FFF or 0x3400 <= cp <= 0x4DBF or 0xF900 <= cp <= 0xFAFF


def gb2312_hanzi():
    chars = set()
    for hi in range(0xB0, 0xF8):
        for lo in range(0xA1, 0xFF):
            try:
                ch = bytes([hi, lo]).decode("gb2312")
            except UnicodeDecodeError:
                continue
            if is_han(ord(ch)):
                chars.add(ord(ch))
    return chars


def locale_han():
    with open(LOCALE, encoding="utf-8") as f:
        text = "".join(v for v in json.load(f).values() if isinstance(v, str))
    return {ord(c) for c in text if is_han(ord(c))}


def subset(source, path):
    font = TTFont(source)
    cmap = font.getBestCmap()
    missing = sorted(cp for cp in locale_han() | SC_PUNCTUATION if cp not in cmap)
    if missing:
        raise SystemExit(f"the font lacks {len(missing)} character(s) the Chinese UI uses: {''.join(map(chr, missing))}")
    keep = {cp for cp in gb2312_hanzi() | locale_han() | SC_PUNCTUATION if cp in cmap}
    options = Options()
    options.layout_features = FEATURES
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.notdef_outline = True
    options.hinting = True
    subsetter = Subsetter(options)
    subsetter.populate(unicodes=keep)
    subsetter.subset(font)
    if "GPOS" in font:
        del font["GPOS"]
    font.save(path)
    print(f"subset: {len(keep)} characters, {font['maxp'].numGlyphs} glyphs", flush=True)


def build(variable_path, weight, style, out_dir):
    inst = instantiateVariableFont(TTFont(variable_path), {"wght": weight, "ROND": 100}, static=True)
    order = inst.getGlyphOrder()
    glyphs = inst.getGlyphSet()
    hmtx = inst["hmtx"].metrics
    quadratic = {}
    for name in order:
        pen = TTGlyphPen(None)
        # max_err in font units (1000 per em): well under a pixel at any UI size. reverse_direction gives TrueType's
        # clockwise outer contours.
        glyphs[name].draw(Cu2QuPen(pen, max_err=1.0, reverse_direction=True))
        glyph = pen.glyph()
        if glyph.numberOfContours > 0:
            glyph.flags[0] |= flagOverlapSimple
        quadratic[name] = glyph

    bold = style == "Bold"
    ps_name = f"{PS_FAMILY}-{style}"
    fb = FontBuilder(inst["head"].unitsPerEm, isTTF=True)
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap(inst.getBestCmap())
    fb.setupGlyf(quadratic)
    # A TrueType rasteriser places each outline by its left side bearing, which must equal the glyph's xMin. The
    # instance's hmtx keeps the CFF2 default master's bearings (wght 200), which CFF ignores: kept, they drew "，"
    # 60 units left of its outline in Bold. The advance widths are the instance's.
    glyf = fb.font["glyf"]
    fb.setupHorizontalMetrics({name: (hmtx[name][0], getattr(glyf[name], "xMin", 0)) for name in order})
    hhea, os2 = inst["hhea"], inst["OS/2"]
    # Step 4 of the module docstring: the em box as ascent and descent, the same line height overall.
    line = hhea.ascent - hhea.descent + hhea.lineGap
    em_box = os2.sTypoAscender - os2.sTypoDescender
    if not 0 < em_box <= line:
        raise SystemExit(f"unexpected vertical metrics: typo {os2.sTypoAscender}/{os2.sTypoDescender}, hhea line {line}")
    fb.setupHorizontalHeader(ascent=os2.sTypoAscender, descent=os2.sTypoDescender, lineGap=line - em_box)
    # The default master's PANOSE says Very Light (2); this instance is Book (5) or Bold (8).
    panose = copy.copy(os2.panose)
    panose.bWeight = 8 if bold else 5
    fb.setupOS2(
        version=4, usWeightClass=weight, usWidthClass=os2.usWidthClass, fsType=os2.fsType,
        sTypoAscender=os2.sTypoAscender, sTypoDescender=os2.sTypoDescender, sTypoLineGap=os2.sTypoLineGap,
        usWinAscent=os2.usWinAscent, usWinDescent=os2.usWinDescent, sxHeight=getattr(os2, "sxHeight", 0),
        sCapHeight=getattr(os2, "sCapHeight", 0), achVendID=os2.achVendID,
        # Code page 936 (Simplified Chinese) only: the subsetter recomputed the source's ranges from a cmap with no
        # ASCII and fell back to Latin 1, which this font cannot draw.
        ulCodePageRange1=1 << 18, ulCodePageRange2=0,
        fsSelection=0x20 if bold else 0x40, panose=panose,
    )
    post = inst["post"]
    fb.setupPost(keepGlyphNames=False, underlinePosition=post.underlinePosition,
                 underlineThickness=post.underlineThickness)
    fb.font["head"].macStyle = 1 if bold else 0
    names = {r.nameID: r.toUnicode() for r in inst["name"].names
             if r.platformID == 3 and r.langID == 0x409 and r.nameID in KEEP_NAME_IDS}
    if 0 not in names or 13 not in names:
        raise SystemExit("the source font lacks its copyright (name ID 0) or licence (13), which every copy must carry")
    names.update({
        1: FAMILY, 2: style, 3: f"{ps_name};46Hz subset", 4: f"{FAMILY} {style}",
        5: inst["name"].getDebugName(5) or "Version 1.0", 6: ps_name,
    })
    fb.setupNameTable(names, mac=False)
    for tag in ("GSUB", "GDEF"):
        if tag in inst:
            fb.font[tag] = inst[tag]
    fb.font["OS/2"].recalcUnicodeRanges(fb.font)
    fb.font["OS/2"].recalcAvgCharWidth(fb.font)
    ttf = os.path.join(out_dir, f"{ps_name}.ttf")
    fb.font.save(ttf)
    woff2 = TTFont(ttf)
    woff2.flavor = "woff2"
    woff2.save(ttf[:-4] + ".woff2")
    print(f"{ps_name}: {os.path.getsize(ttf) / 1048576:.2f} MB ttf, "
          f"{os.path.getsize(ttf[:-4] + '.woff2') / 1048576:.2f} MB woff2", flush=True)


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    source = sys.argv[1]
    out_dir = sys.argv[2] if len(sys.argv) > 2 else os.path.join(REPO, "apps", "web", "fonts")
    os.makedirs(out_dir, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        variable = os.path.join(tmp, "subset-vf.otf")
        subset(source, variable)
        for weight, style in WEIGHTS.items():
            build(variable, weight, style, out_dir)


if __name__ == "__main__":
    main()
