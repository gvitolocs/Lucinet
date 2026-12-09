#!/usr/bin/env python3
"""Make tests/fonts/glyphs.html and tests/fonts/glyphs-notdef.html with one grid cell per sample code point."""
import html
import pathlib

CELL_W = 48
CELL_H = 56
COLS = 24
LAB_W = 252
FONT_SIZE = 34
REF = 0xFFFF  # a noncharacter: unassigned in every font, so it draws the font's .notdef

BLOCKS = [
    ("Basic Latin", 0x0021, 0x007E, 24),
    ("Latin-1 Supplement", 0x00A1, 0x00FF, 24),
    ("Latin Extended-A", 0x0100, 0x017F, 24),
    ("Latin Extended-B / IPA", 0x0180, 0x024F, 24),
    ("Greek and Coptic", 0x0370, 0x03FF, 24),
    ("Greek Extended", 0x1F00, 0x1FFF, 16),
    ("Cyrillic", 0x0400, 0x04FF, 24),
    ("Cyrillic Supplement", 0x0500, 0x052F, 12),
    ("Armenian", 0x0530, 0x058F, 16),
    ("Hebrew", 0x05D0, 0x05EA, 22),
    ("Arabic", 0x0600, 0x06FF, 24),
    ("Syriac", 0x0700, 0x074F, 16),
    ("Thaana", 0x0780, 0x07BF, 12),
    ("Devanagari", 0x0900, 0x0950, 24),
    ("Bengali", 0x0980, 0x09FF, 20),
    ("Gurmukhi", 0x0A00, 0x0A7F, 16),
    ("Gujarati", 0x0A80, 0x0AFF, 16),
    ("Tamil", 0x0B80, 0x0BFA, 16),
    ("Telugu", 0x0C00, 0x0C7F, 16),
    ("Kannada", 0x0C80, 0x0CFF, 12),
    ("Malayalam", 0x0D00, 0x0D7F, 12),
    ("Sinhala", 0x0D80, 0x0DFF, 12),
    ("Thai", 0x0E01, 0x0E5B, 24),
    ("Lao", 0x0E81, 0x0EFF, 16),
    ("Tibetan", 0x0F00, 0x0FD5, 16),
    ("Myanmar", 0x1000, 0x109F, 16),
    ("Georgian", 0x10A0, 0x10FF, 16),
    ("Hangul Jamo", 0x1100, 0x11FF, 16),
    ("Ethiopic", 0x1200, 0x137F, 16),
    ("Cherokee", 0x13A0, 0x13FF, 16),
    ("Runic", 0x16A0, 0x16FE, 16),
    ("Khmer", 0x1780, 0x17FF, 16),
    ("Mongolian", 0x1800, 0x18AA, 12),
    ("General Punctuation", 0x2010, 0x2027, 16),
    ("Superscripts and Subscripts", 0x2070, 0x209F, 16),
    ("Currency Symbols", 0x20A0, 0x20C0, 20),
    ("Letterlike Symbols", 0x2100, 0x214F, 20),
    ("Number Forms", 0x2150, 0x218F, 16),
    ("Arrows", 0x2190, 0x21FF, 24),
    ("Mathematical Operators", 0x2200, 0x22FF, 24),
    ("Miscellaneous Technical", 0x2300, 0x23FF, 24),
    ("Enclosed Alphanumerics", 0x2460, 0x24FF, 20),
    ("Box Drawing", 0x2500, 0x257F, 24),
    ("Block Elements", 0x2580, 0x259F, 16),
    ("Geometric Shapes", 0x25A0, 0x25FF, 24),
    ("Miscellaneous Symbols", 0x2600, 0x267F, 24),
    ("Dingbats", 0x2700, 0x27BF, 24),
    ("Miscellaneous Symbols and Pictographs", 0x1F300, 0x1F5FF, 24),
    ("Emoticons", 0x1F600, 0x1F64F, 24),
    ("Ornamental Dingbats", 0x1F650, 0x1F67F, 12),
    ("Transport and Map Symbols", 0x1F680, 0x1F6FF, 20),
    ("Geometric Shapes Extended", 0x1F780, 0x1F7FF, 16),
    ("Supplemental Symbols and Pictographs", 0x1F900, 0x1F9FF, 24),
    ("Symbols and Pictographs Extended-A", 0x1FA70, 0x1FAFF, 20),
    ("CJK Symbols and Punctuation", 0x3000, 0x303F, 20),
    ("Hiragana", 0x3041, 0x309F, 24),
    ("Katakana", 0x30A1, 0x30FF, 24),
    ("Bopomofo", 0x3105, 0x312F, 20),
    ("Kanbun", 0x3190, 0x319F, 10),
    ("CJK Strokes", 0x31C0, 0x31EF, 16),
    ("Enclosed CJK Letters and Months", 0x3200, 0x32FF, 16),
    ("CJK Compatibility", 0x3300, 0x33FF, 16),
    ("CJK Unified Ideographs Extension A", 0x3400, 0x4DBF, 16),
    ("CJK Unified Ideographs", 0x4E00, 0x9FFF, 24),
    ("Yijing Hexagram Symbols", 0x4DC0, 0x4DFF, 12),
    ("Hangul Syllables", 0xAC00, 0xD7A3, 20),
    ("Halfwidth and Fullwidth Forms", 0xFF01, 0xFFE6, 24),
    ("Unassigned (all-box control row)", [0x0378, 0x0379, 0x05EB, 0x05EC, 0x05ED, 0x05EE, 0x08FF, 0x0FFF, 0x10C6, 0x1754, 0x1755, 0x2FE0, 0x2FE1, 0xA4C7, 0xA4C8, 0x11266, 0x11577, 0x2EF2E, 0x2F23F, 0x324CC, 0x327DD], 0, 0),
    ("Braille Patterns", 0x2800, 0x28FF, 16),
    ("Cuneiform sample", 0x12000, 0x123FF, 8),
    ("Egyptian Hieroglyphs sample", 0x13000, 0x1342E, 8),
    ("Greek Musical / Ancient Symbols", 0x1D000, 0x1D24F, 12),
    ("Mathematical Alphanumeric Symbols", 0x1D400, 0x1D7FF, 16),
    ("Miscellaneous Symbols and Arrows", 0x1F800, 0x1F8FF, 12),
    ("Ancient Greek Numbers", 0x10140, 0x1018E, 8),
    ("Domino / Mahjong Tiles", 0x1F030, 0x1F0B5, 12),
    ("Linear B syllabary", 0x10000, 0x1005D, 12),
]


def samples(start, end, count):
    """Evenly spaced code points across the block, skipping nothing (the reference row shows gaps honestly)."""
    if count <= 1 or start == end:
        return [start]
    step = (end - start) / (count - 1)
    out = []
    for i in range(count):
        cp = start + round(i * step)
        if 0xD800 <= cp <= 0xDFFF:
            cp = 0x00B7  # never emit a lone surrogate
        if cp not in out:
            out.append(cp)
    return out


def page(mode):
    rows = []
    index = []
    y = 0
    for name, start, end, count in BLOCKS:
        cps = start if isinstance(start, list) else samples(start, end, count)
        label = "%s U+%04X-%04X" % (name, min(cps), max(cps))
        entries = []
        for part in range((len(cps) + COLS - 1) // COLS):
            chunk = cps[part * COLS : (part + 1) * COLS]
            spans = []
            for j, cp in enumerate(chunk):
                ch = "\uFFFF" if mode == "notdef" else chr(cp)
                spans.append('<span class="g">%s</span>' % html.escape(ch))
                entries.append({"cp": cp, "rect": [LAB_W + j * CELL_W, y, CELL_W, CELL_H]})
            lead = ('<span class="lab">%s</span>' % html.escape(label)) if part == 0 else '<span class="lab"></span>'
            rows.append('<div class="row">%s%s</div>' % (lead, "".join(spans)))
            y += CELL_H
        index.append({"block": name, "cps": cps, "entries": entries})
    height = y + 8
    width = LAB_W + CELL_W * COLS + 8
    return f"""<!doctype html>
<!-- LucinaNet's glyph test page: one row per Unicode block, one grid cell per sample code point.
     Generated for scripts/glyph-check.sh; glyphs-notdef.html is this page with every sample replaced by
     U+FFFF, the noncharacter no font assigns, so each of its cells holds that cell's .notdef box. -->
<meta charset="utf-8">
<title>LucinaNet glyph test</title>
<style>
html, body {{ margin: 0; padding: 0; background: #ffffff; color: #000000; }}
body {{ font-family: "DejaVu Sans"; }}
.row {{ height: {CELL_H}px; line-height: {CELL_H}px; white-space: nowrap; }}
.lab {{ display: inline-block; width: {LAB_W}px; height: {CELL_H}px; font-size: 13px; vertical-align: top;
       overflow: hidden; }}
.g {{ display: inline-block; width: {CELL_W}px; height: {CELL_H}px; font-size: {FONT_SIZE}px;
     line-height: {CELL_H}px; text-align: center; vertical-align: top; overflow: hidden; }}
</style>
<div id="grid">{"".join(rows)}</div>
""", index, (width, height)


out = pathlib.Path(__file__).resolve().parent
body, index, size = page("samples")
(out / "glyphs.html").write_text(body, encoding="utf-8")
ref, _, _ = page("notdef")
(out / "glyphs-notdef.html").write_text(ref, encoding="utf-8")
import json
(out / "glyphs.json").write_text(
    json.dumps(
        {
            "cell": [CELL_W, CELL_H],
            "label": LAB_W,
            "cols": COLS,
            "size": list(size),
            "reference": "U+%04X" % REF,
            "rows": index,
        },
        indent=1,
    )
    + "\n",
    encoding="utf-8",
)
print("cells:", sum(len(r["cps"]) for r in index), "rows:", len(index), "size:", size)
