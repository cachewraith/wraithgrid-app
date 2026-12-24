#!/usr/bin/env python3
"""Builds the interface fonts in app-rs/crates/app/assets/fonts (#287).

Geist-{400,500,600,700}.ttf: Geist's Latin letters (as before), its Vietnamese ones, and Khmer
from Noto Sans Khmer, in ONE family. Merged rather than set as a fallback because GPUI measures
line breaks and "…" letter by letter in the first font: with Khmer in a fallback font each vowel
sign alone is drawn on a dotted circle, so lines broke at two thirds of their width. For the same
reason the dotted circle (U+25CC) is left out. The line's height stays Geist's.

LanguageNames.ttf: only the letters of the CJK language names, so Settings -> Language can show
them before a CJK font is there (those are downloaded: crates/core/src/ui_fonts.rs).

Needs fonttools (4.69.1 used). Sources are pinned by commit and SHA-256.
Run: python3 scripts/build-ui-fonts.py <cache dir>
"""

import copy
import hashlib
import pathlib
import sys
import urllib.request

from fontTools.merge import Merger
from fontTools.subset import Options, Subsetter
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables._g_l_y_f import Glyph
from fontTools.varLib.instancer import instantiateVariableFont

GF = "https://raw.githubusercontent.com/google/fonts/ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9/ofl/"
CJK = "https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/Sans/SubsetOTF/"
SOURCES = {
    "geist": (GF + "geist/Geist%5Bwght%5D.ttf", "73894e0448cae90a92b6c2f8732b7bb9acb7b94c418bff559dad4a18e1de9659"),
    "khmer": (GF + "notosanskhmer/NotoSansKhmer%5Bwdth,wght%5D.ttf", "f37a8431a0c5d5ed2f81a767417546aca576a81fb7eff9c924d46aecf828f2ca"),
    "JP": (CJK + "JP/NotoSansJP-Regular.otf", "dff723ba59d57d136764a04b9b2d03205544f7cd785a711442d6d2d085ac5073"),
    "KR": (CJK + "KR/NotoSansKR-Regular.otf", "69975a0ac8472717870aefeab0a4d52739308d90856b9955313b2ad5e0148d68"),
    "SC": (CJK + "SC/NotoSansSC-Regular.otf", "faa6c9df652116dde789d351359f3d7e5d2285a2b2a1f04a2d7244df706d5ea9"),
}
OUT = pathlib.Path(__file__).resolve().parent.parent / "app-rs/crates/app/assets/fonts"

VIETNAMESE = (
    [0x102, 0x103, 0x110, 0x111, 0x128, 0x129, 0x168, 0x169, 0x1A0, 0x1A1, 0x1AF, 0x1B0, 0x20AB]
    + list(range(0x1EA0, 0x1EFA))
    + [0x300, 0x301, 0x303, 0x309, 0x323]
)
KHMER = list(range(0x1780, 0x17DE)) + list(range(0x17E0, 0x17EA)) + [0x200B, 0x200C, 0x200D]
NAMES = {"JP": "日本語", "KR": "한국어", "SC": "简体中文"}


def source(key, cache):
    url, sha = SOURCES[key]
    file = cache / (key + pathlib.Path(url).suffix)
    if not file.exists():
        file.write_bytes(urllib.request.urlopen(url, timeout=60).read())
    got = hashlib.sha256(file.read_bytes()).hexdigest()
    if got != sha:
        sys.exit(f"{url}: SHA-256 is {got}, expected {sha}")
    return file


def subset(font, unicodes):
    o = Options()
    o.layout_features = ["*"]
    o.hinting = False
    o.notdef_outline = True
    o.name_IDs = ["*"]
    s = Subsetter(o)
    s.populate(unicodes=unicodes)
    s.subset(font)
    return font


def geist(weight, cache, tmp):
    old = TTFont(OUT / f"Geist-{weight}.ttf")
    latin = [c for c in old.getBestCmap() if c < 0x1780 or c > 0x17FF]
    g = instantiateVariableFont(TTFont(source("geist", cache)), {"wght": weight})
    g = subset(g, latin + VIETNAMESE)
    k = instantiateVariableFont(TTFont(source("khmer", cache)), {"wght": weight, "wdth": 100})
    k = subset(k, KHMER)
    assert 0x25CC not in k.getBestCmap() and 0x25CC not in g.getBestCmap()
    for t in ("STAT", "MVAR", "avar", "meta"):
        for f in (g, k):
            if t in f:
                del f[t]
    parts = []
    for name, f in (("g", g), ("k", k)):
        p = tmp / f"{name}-{weight}.ttf"
        f.save(p)
        parts.append(str(p))
    out = Merger().merge(parts)
    # French numbers and punctuation use the narrow no-break space, which neither font has.
    space = out["hmtx"][out.getBestCmap()[0x20]][0]
    out.setGlyphOrder(out.getGlyphOrder() + ["uni202F"])
    out["glyf"]["uni202F"] = Glyph()
    out["hmtx"]["uni202F"] = (round(space * 0.7), 0)
    for t in out["cmap"].tables:
        if t.isUnicode():
            t.cmap[0x202F] = "uni202F"
    # The line box, names and weight of the font this replaces.
    for t in ("name", "OS/2"):
        out[t] = copy.deepcopy(old[t])
    for f in ("ascent", "descent", "lineGap"):
        setattr(out["hhea"], f, getattr(old["hhea"], f))
    out["head"].macStyle = old["head"].macStyle if weight != 700 else 1
    out.save(OUT / f"Geist-{weight}.ttf")


def names(cache, tmp):
    from fontTools.pens.cu2quPen import Cu2QuPen
    from fontTools.pens.ttGlyphPen import TTGlyphPen
    from fontTools.fontBuilder import FontBuilder

    glyphs, cmap, widths = {}, {}, {}
    base = TTFont(OUT / "Geist-400.ttf")
    pen = TTGlyphPen(None)
    glyphs[".notdef"], widths[".notdef"] = pen.glyph(), (500, 0)
    glyphs["space"], widths["space"], cmap[0x20] = TTGlyphPen(None).glyph(), (250, 0), "space"
    # GPUI takes only fonts with an "m" as a fallback family.
    m = base.getBestCmap()[ord("m")]
    pen = TTGlyphPen(None)
    base.getGlyphSet()[m].draw(pen)
    glyphs["m"], widths["m"], cmap[ord("m")] = pen.glyph(), base["hmtx"][m], "m"
    for key, text in NAMES.items():
        f = TTFont(source(key, cache))
        assert f["head"].unitsPerEm == 1000
        gs, cm = f.getGlyphSet(), f.getBestCmap()
        for ch in text:
            if ord(ch) in cmap:
                continue
            n = f"u{ord(ch):04X}"
            pen = TTGlyphPen(None)
            gs[cm[ord(ch)]].draw(Cu2QuPen(pen, 1.0, reverse_direction=True))
            glyphs[n], widths[n], cmap[ord(ch)] = pen.glyph(), f["hmtx"][cm[ord(ch)]], n
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(list(glyphs))
    fb.setupCharacterMap(cmap)
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics(widths)
    fb.setupHorizontalHeader(ascent=1005, descent=-295)
    fb.setupNameTable({
        "familyName": "Wraithgrid Language Names",
        "styleName": "Regular",
        # GPUI's font list on Linux drops a font without a PostScript name.
        "psName": "WraithgridLanguageNames-Regular",
        "copyright": "Noto Sans CJK: (c) 2014-2021 Adobe (http://www.adobe.com/). SIL Open Font License 1.1.",
    })
    fb.setupOS2(sTypoAscender=1005, sTypoDescender=-295, usWinAscent=1005, usWinDescent=295)
    fb.setupPost()
    fb.save(OUT / "LanguageNames.ttf")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    cache = pathlib.Path(sys.argv[1])
    cache.mkdir(parents=True, exist_ok=True)
    for w in (400, 500, 600, 700):
        geist(w, cache, cache)
    names(cache, cache)
    for f in sorted(OUT.glob("*.ttf")):
        print(f.name, f.stat().st_size)


main()
