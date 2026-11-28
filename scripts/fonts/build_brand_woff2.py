"""Converts the NAVER brand faces the web client uses (NanumSquareRound, MaruBuri) from OTF to WOFF2.

The web client serves WOFF2 (Brotli-compressed sfnt): the same font in fewer bytes. This is a format conversion only,
with no subsetting (letters hold arbitrary user-typed Korean, so every Hangul syllable must stay). The script reads each
WOFF2 back and checks that every table equals the OTF's, outlines (CFF), metrics, cmap, layout and names included,
except what the WOFF2 format itself changes:
  - head: checkSumAdjustment is recomputed for the new file, and flags bit 11 ("font data converted losslessly", WOFF2
    section 5.1) is set;
  - DSIG: the digital signature no longer matches converted data, so the encoder leaves it out (browsers ignore it).

The OTFs stay in apps/web/fonts: they are the source of these files, and the MAUI and WinUI apps link some of them
(Hz46.Maui.csproj, Hz46.WinUI.csproj). The NAVER font licence (apps/web/fonts/LICENSE.txt) allows conversion and
redistribution with the notice; it names the WOFF2 files too.

usage (fontTools with Brotli, nothing else; -B writes no __pycache__ next to the script):
  uvx --python 3.12 --from "fonttools[woff]==4.68.0" python -B scripts/fonts/build_brand_woff2.py [--check]

--check converts in memory and fails when a committed WOFF2 is missing or its tables differ from its OTF.
"""
import io
import sys
from pathlib import Path

from fontTools.ttLib import TTFont

FONTS = Path(__file__).resolve().parents[2] / "apps" / "web" / "fonts"

# The faces apps/web/app/layout.tsx loads (typography.fontFamily.{ui,letter}.faces in shared/tokens/design-tokens.json).
FACES = [
    "NanumSquareRoundOTFR",
    "NanumSquareRoundOTFB",
    "NanumSquareRoundOTFEB",
    "MaruBuri-Regular",
    "MaruBuri-SemiBold",
    "MaruBuri-Bold",
]


def load(source) -> TTFont:
    # Keep the head timestamps and bounding boxes as they are: the WOFF2 must carry the OTF's tables byte for byte.
    return TTFont(source, recalcBBoxes=False, recalcTimestamp=False)


def to_woff2(otf: Path) -> bytes:
    font = load(otf)
    font.flavor = "woff2"
    buffer = io.BytesIO()
    font.save(buffer, reorderTables=False)
    return buffer.getvalue()


# head.flags bit 11: "font data is 'lossless' modified" (set by every WOFF2 encoder).
LOSSLESS_FLAG = 1 << 11
HEAD_FIELDS = [
    "tableVersion", "fontRevision", "magicNumber", "unitsPerEm", "created", "modified", "xMin", "yMin", "xMax", "yMax",
    "macStyle", "lowestRecPPEM", "fontDirectionHint", "indexToLocFormat", "glyphDataFormat",
]


def same_tables(otf: Path, woff2: bytes) -> list[str]:
    """Tables that differ between the OTF and the WOFF2 read back, beyond what the format changes (empty = lossless)."""
    original = load(otf)
    converted = load(io.BytesIO(woff2))
    tags = sorted((set(original.keys()) | set(converted.keys())) - {"GlyphOrder", "DSIG", "head"})
    differing = [tag for tag in tags if tag not in original or tag not in converted or original.getTableData(tag) != converted.getTableData(tag)]
    a, b = original["head"], converted["head"]
    if any(getattr(a, field) != getattr(b, field) for field in HEAD_FIELDS) or (a.flags | LOSSLESS_FLAG) != b.flags:
        differing.append("head")
    return differing


def main() -> int:
    check = "--check" in sys.argv[1:]
    failures = 0
    for face in FACES:
        otf = FONTS / f"{face}.otf"
        target = FONTS / f"{face}.woff2"
        data = to_woff2(otf)
        differing = same_tables(otf, data)
        if differing:
            print(f"{face}: tables differ after conversion: {', '.join(differing)}")
            failures += 1
            continue
        if check:
            if not target.exists():
                print(f"{face}: {target.name} is missing")
                failures += 1
                continue
            committed = same_tables(otf, target.read_bytes())
            if committed:
                print(f"{face}: {target.name} differs from {otf.name} in {', '.join(committed)}")
                failures += 1
            else:
                print(f"{face}: {target.name} matches {otf.name}")
            continue
        target.write_bytes(data)
        print(f"{face}: {otf.stat().st_size:,} B OTF -> {len(data):,} B WOFF2 ({len(data) / otf.stat().st_size:.0%}), tables identical")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
