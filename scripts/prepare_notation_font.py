#!/usr/bin/env python3
"""Builds assets/fonts/TheoryBoxNotation.otf from upstream Bravura.

gpui's font loader skips fonts that lack an 'm' glyph, and SMuFL fonts like
Bravura only map musical symbols in the Private Use Area. This script makes a
renamed OFL-compliant derivative that keeps Bravura's engraving glyphs but
adds an 'm' -> space mapping so gpui will load it. The original
assets/fonts/Bravura.otf and Bravura-OFL.txt are kept alongside it.

Requires fonttools (`pip install fonttools`). Run from the repo root or via
scripts/make_notation_font.sh.
"""
from pathlib import Path

from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "assets" / "fonts" / "Bravura.otf"
DST = ROOT / "assets" / "fonts" / "TheoryBoxNotation.otf"

FAMILY = "TheoryBox Notation"
RENAMES = {
    1: FAMILY,
    3: "1.482;SMTG;TheoryBoxNotation",
    4: f"{FAMILY} Regular",
    6: "TheoryBoxNotation",
    16: FAMILY,
    18: f"{FAMILY} Regular",
    21: "TheoryBoxNotation Regular",
}

font = TTFont(SRC)

for rec in font["name"].names:
    if rec.nameID in RENAMES:
        rec.string = RENAMES[rec.nameID].encode(rec.getEncoding())

space_glyph = font.getBestCmap().get(0x20) or "space"
for table in font["cmap"].tables:
    if table.isUnicode():
        # gpui's macOS font loader refuses symbol-only fonts without 'm'.
        table.cmap[0x6D] = space_glyph

font.save(DST)
print(f"Wrote {DST} ({DST.stat().st_size} bytes)")
