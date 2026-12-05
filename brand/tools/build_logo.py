"""Builds huddle's logo masters as plain SVG paths: symbol (regular, small-size, reversed), wordmark and lockups.

Run:  python brand/tools/build_logo.py
Writes to brand/logo/. Edit the geometry here, not in the SVG files.
"""
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "logo"

VIOLET = "#8839EF"  # primary, on light backgrounds
NIGHT = "#1E1E2E"   # ink, and the dark background
LILAC = "#CBA6F7"   # the symbol on dark backgrounds
CLOUD = "#CDD6F4"   # the wordmark on dark backgrounds

# ---------- symbol: an h whose shoulder is a card sliding onto the next column ----------
# 256 grid. Stem 48 wide, arm 32 deep, leg 48 wide, 14-unit gap between arm and leg.
SYMBOL = (
    "M66 28H90A12 12 0 0 1 102 40V92H186A16 16 0 0 1 202 108V118A6 6 0 0 1 196 124H102V216"
    "A12 12 0 0 1 90 228H66A12 12 0 0 1 54 216V40A12 12 0 0 1 66 28Z"
    "M166 138H190A12 12 0 0 1 202 150V216A12 12 0 0 1 190 228H166A12 12 0 0 1 154 216V150A12 12 0 0 1 166 138Z"
)
# Small-size cut (favicon, 16-32 px): heavier stems and a 28-unit gap so the card still separates at 16 px.
SYMBOL_SMALL = (
    "M60 24H92A12 12 0 0 1 104 36V88H192A16 16 0 0 1 208 104V122A6 6 0 0 1 202 128H104V220"
    "A12 12 0 0 1 92 232H60A12 12 0 0 1 48 220V36A12 12 0 0 1 60 24Z"
    "M164 156H196A12 12 0 0 1 208 168V220A12 12 0 0 1 196 232H164A12 12 0 0 1 152 220V168A12 12 0 0 1 164 156Z"
)
# Reversed cut: every edge pulled in by 1 unit, so light-on-dark doesn't look heavier (irradiation).
SYMBOL_REVERSED = (
    "M67 29H89A12 12 0 0 1 101 41V93H185A16 16 0 0 1 201 109V117A6 6 0 0 1 195 123H101V215"
    "A12 12 0 0 1 89 227H67A12 12 0 0 1 55 215V41A12 12 0 0 1 67 29Z"
    "M167 139H189A12 12 0 0 1 201 151V215A12 12 0 0 1 189 227H167A12 12 0 0 1 155 215V151A12 12 0 0 1 167 139Z"
)
GLYPH = (54, 28, 202, 228)  # the symbol's ink box in the 256 grid


# ---------- wordmark: lowercase "huddle" from the same blocks ----------
# Baseline 200, x-height 96, ascender 44. Stems 24, horizontals 20-24, bowls r30 outside / r6 inside.
def h(x):
    # the wordmark's h is a plain one; the symbol carries the sliding-card idea
    return (f"M{x+6} 44H{x+18}A6 6 0 0 1 {x+24} 50V96H{x+50}A30 30 0 0 1 {x+80} 126V194A6 6 0 0 1 {x+74} 200"
            f"H{x+62}A6 6 0 0 1 {x+56} 194V126A6 6 0 0 0 {x+50} 120H{x+24}V194A6 6 0 0 1 {x+18} 200H{x+6}"
            f"A6 6 0 0 1 {x} 194V50A6 6 0 0 1 {x+6} 44Z")


def u(x):
    return (f"M{x+6} 96H{x+18}A6 6 0 0 1 {x+24} 102V170A6 6 0 0 0 {x+30} 176H{x+56}V102A6 6 0 0 1 {x+62} 96"
            f"H{x+74}A6 6 0 0 1 {x+80} 102V194A6 6 0 0 1 {x+74} 200H{x+30}A30 30 0 0 1 {x} 170V102"
            f"A6 6 0 0 1 {x+6} 96Z")


def d(x):
    return (f"M{x+62} 44H{x+74}A6 6 0 0 1 {x+80} 50V194A6 6 0 0 1 {x+74} 200H{x+30}A30 30 0 0 1 {x} 170V126"
            f"A30 30 0 0 1 {x+30} 96H{x+56}V50A6 6 0 0 1 {x+62} 44Z"
            f"M{x+30} 120H{x+56}V176H{x+30}A6 6 0 0 1 {x+24} 170V126A6 6 0 0 1 {x+30} 120Z")


def l(x):
    return f"M{x+6} 44H{x+18}A6 6 0 0 1 {x+24} 50V194A6 6 0 0 1 {x+18} 200H{x+6}A6 6 0 0 1 {x} 194V50A6 6 0 0 1 {x+6} 44Z"


def e(x):
    return (f"M{x+30} 96H{x+50}A30 30 0 0 1 {x+80} 126V160H{x+24}V174A6 6 0 0 0 {x+30} 180H{x+74}"
            f"A6 6 0 0 1 {x+80} 186V194A6 6 0 0 1 {x+74} 200H{x+30}A30 30 0 0 1 {x} 170V126A30 30 0 0 1 {x+30} 96Z"
            f"M{x+30} 120H{x+50}A6 6 0 0 1 {x+56} 126V140H{x+24}V126A6 6 0 0 1 {x+30} 120Z")


# spacing: 22 between straight sides, 18 where a round side faces a straight one
WORD = h(0) + u(102) + d(200) + d(298) + l(400) + e(442)
WORD_BOX = (0, 44, 522, 200)  # ink box


def svg(w, h_, body, title):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h_}" width="{w}" height="{h_}" role="img" '
            f'aria-labelledby="title">\n  <title id="title">{title}</title>\n{body}</svg>\n')


def path(d_, fill, ident):
    return f'  <path id="{ident}" fill="{fill}" fill-rule="evenodd" d="{d_}"/>\n'


def placed(d_, fill, ident, tx, ty, s=1.0):
    return f'  <g id="{ident}" transform="translate({tx:g} {ty:g}) scale({s:g})">\n  ' + path(d_, fill, ident + "-path") + "  </g>\n"


def lockups(symbol, sym_fill, word_fill, suffix, title_suffix):
    s = 0.86                                   # symbol glyph = 172 units, 1.1 x the wordmark's ascender height
    gx0, gy0, gx1, gy1 = GLYPH
    gw, gh = (gx1 - gx0) * s, (gy1 - gy0) * s
    # horizontal: symbol centred on the wordmark's ascender-to-baseline band (y 44-200, centre 122)
    pad = 24
    top = 122 - gh / 2
    sym = placed(symbol, sym_fill, "symbol", pad - gx0 * s, top - gy0 * s, s)
    gap = round(gw * 0.45)
    wx = pad + gw + gap
    word = placed(WORD, word_fill, "wordmark", wx, 0)
    width = round(wx + WORD_BOX[2] + pad)
    (OUT / f"huddle-horizontal{suffix}.svg").write_text(svg(width, 256, sym + word, f"huddle logo{title_suffix}"), "utf-8")
    # stacked: symbol above, wordmark below, both centred
    width = WORD_BOX[2] + 2 * pad
    sym = placed(symbol, sym_fill, "symbol", (width - gw) / 2 - gx0 * s, pad - gy0 * s, s)
    wy = pad + gh + 40 - WORD_BOX[1]
    word = placed(WORD, word_fill, "wordmark", pad, wy)
    height = round(wy + WORD_BOX[3] + pad)
    (OUT / f"huddle-stacked{suffix}.svg").write_text(svg(width, height, sym + word, f"huddle logo, stacked{title_suffix}"), "utf-8")
    # wordmark alone
    word = placed(WORD, word_fill, "wordmark", pad, -WORD_BOX[1] + pad)
    (OUT / f"huddle-wordmark{suffix}.svg").write_text(
        svg(WORD_BOX[2] + 2 * pad, WORD_BOX[3] - WORD_BOX[1] + 2 * pad, word, f"huddle wordmark{title_suffix}"), "utf-8")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "huddle-symbol.svg").write_text(svg(256, 256, path(SYMBOL, VIOLET, "symbol"), "huddle symbol"), "utf-8")
    (OUT / "huddle-symbol-small.svg").write_text(
        svg(256, 256, path(SYMBOL_SMALL, VIOLET, "symbol"), "huddle symbol, small sizes"), "utf-8")
    (OUT / "huddle-symbol-on-dark.svg").write_text(
        svg(256, 256, path(SYMBOL_REVERSED, LILAC, "symbol"), "huddle symbol, on dark"), "utf-8")
    lockups(SYMBOL, VIOLET, NIGHT, "", "")
    lockups(SYMBOL_REVERSED, LILAC, CLOUD, "-on-dark", ", on dark")
    for f in sorted(OUT.glob("huddle-*.svg")):
        print("wrote", f.relative_to(OUT.parent.parent))


if __name__ == "__main__":
    main()
