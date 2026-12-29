"""Rebuild every logo file from the symbol below and one project name.

    npm pack @fontsource/geist-sans@6.0.1 && tar xf fontsource-geist-sans-6.0.1.tgz
    uvx --with 'fonttools[woff]' python docs/assets/build.py \
        package/files/geist-sans-latin-700-normal.woff2 cz-rs
    npx @resvg/resvg-js-cli docs/assets/social-preview.svg docs/assets/social-preview.png

Letters become paths, so no viewer needs the font. Geist is under the SIL Open
Font License 1.1, which allows this use.
"""

import sys
from pathlib import Path

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

# 64 unit grid. Every straight edge is a multiple of 4, so it is sharp at 16 px.
ROWS = "M16 4h12v16H16zM4 24h24v16H4zM8 44h20v16H8z"
HALF = "M32 4a28 28 0 0 1 0 56z"

INK, GREEN = "#111318", "#0a8f5b"  # on light
PAPER, MINT = "#f4f5f7", "#2bd48a"  # on dark
NIGHT, GREY = "#0d1117", "#9aa4b2"

TAGLINE = ("Clean git commits, enforced", "for people and coding agents.")

out = Path(__file__).parent
font = TTFont(sys.argv[1])
name = sys.argv[2]


def letters(text, size, x, y, tracking=0.0):
    """Path data with the first letter's ink at x and the baseline at y, and the right edge."""
    glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
    k = size / font["head"].unitsPerEm
    pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
    right = x
    for i, char in enumerate(text):
        glyph = glyphs[cmap[ord(char)]]
        box = BoundsPen(glyphs)
        glyph.draw(box)
        if box.bounds:
            if i == 0:
                x -= box.bounds[0] * k
            right = x + box.bounds[2] * k
        glyph.draw(TransformPen(pen, (k, 0, 0, -k, x, y)))
        x += glyph.width * k + tracking
    return pen.getCommands(), right


def symbol(ink, accent):
    return f'  <path fill="{ink}" d="{ROWS}"/>\n  <path fill="{accent}" d="{HALF}"/>\n'


def save(file, box, body, title=name):
    (out / file).write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box}" role="img">\n'
        f"  <title>{title}</title>\n{body}</svg>\n"
    )


# The symbol alone follows the viewer's colour scheme.
save(
    "logo.svg",
    "64 64",
    f"  <style>.i{{fill:{INK}}}.a{{fill:{GREEN}}}"
    f"@media (prefers-color-scheme:dark){{.i{{fill:{PAPER}}}.a{{fill:{MINT}}}}}</style>\n"
    f'  <path class="i" d="{ROWS}"/>\n  <path class="a" d="{HALF}"/>\n',
)
save("logo-mono.svg", "64 64", f'  <path fill="currentColor" d="{ROWS}{HALF}"/>\n')

word, right = letters(name, 50, 78, 46, -0.6)
for file, ink, accent in (("logo-light.svg", INK, GREEN), ("logo-dark.svg", PAPER, MINT)):
    save(file, f"{round(right + 4)} 64", symbol(ink, accent) + f'  <path fill="{ink}" d="{word}"/>\n')

# Shrink a long name to the space left of the big symbol.
_, wide = letters(name, 132, 0, 0, -3)
word, _ = letters(name, 132 * min(1, 640 / wide), 88, 316, -3)
tagline = "".join(letters(line, 34, 88, 398 + i * 48)[0] for i, line in enumerate(TAGLINE))
save(
    "social-preview.svg",
    "1280 640",
    f'  <path fill="{NIGHT}" d="M0 0h1280v640H0z"/>\n'
    f'  <g transform="translate(780 120) scale(6.25)">\n{symbol(PAPER, MINT)}  </g>\n'
    f'  <path fill="{PAPER}" d="{word}"/>\n  <path fill="{GREY}" d="{tagline}"/>\n',
)
