"""Generate Apartee logo masters (symbol, small cut, wordmark, lockups) as clean filled SVG."""
import os, sys
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen

FONT = sys.argv[1]
OUT = sys.argv[2]
os.makedirs(OUT, exist_ok=True)

BLUE, RED, INK, CREAM, WHITE = "#2B2BD9", "#FF4D2E", "#14142B", "#F2EFE6", "#FFFFFF"

def f(v):
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return s if s != "-0" else "0"

def symbol_paths(t=36, g=16, s=72, R=56, dx=4, dy=-6):
    L, T, RG, B = 16, 40, 216, 212
    x0, y1 = 232 - s, 24 + s
    ri = R - t
    d = (f"M{x0-g} {T}H{L+R}A{R} {R} 0 0 0 {L} {T+R}V240L64.5 {B}H{RG-R}"
         f"A{R} {R} 0 0 0 {RG} {B-R}V{y1+g}H{RG-t}V{B-R}"
         f"A{ri} {ri} 0 0 1 {RG-R} {B-t}H{L+t}V{T+R}A{ri} {ri} 0 0 1 {L+R} {T+t}H{x0-g}Z")
    sq = f'<rect x="{x0}" y="24" width="{s}" height="{s}" rx="20"/>'
    return d, sq, (dx, dy)

def symbol_group(frame, aside, small=False):
    thin = frame.upper() == WHITE  # reversed: thin 2 units against irradiation
    kw = dict(t=44, g=24, s=80) if small else dict(t=36)
    if thin:
        kw["t"] -= 2
    d, sq, (dx, dy) = symbol_paths(**kw)
    sq = sq.replace("<rect", f'<rect fill="{aside}"')
    return f'<g transform="translate({dx} {dy})"><path fill="{frame}" d="{d}"/>{sq}</g>'

def svg(w, h, body, title="Apartee logo", bg=None):
    bgr = f'<rect width="{w}" height="{h}" fill="{bg}"/>' if bg else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {f(w)} {f(h)}">'
            f"<title>{title}</title>{bgr}{body}</svg>\n")

# ---- wordmark outlines (Manrope, OFL) ----
font = TTFont(FONT)
font = instantiateVariableFont(font, {"wght": 720})
gs, cmap, hmtx = font.getGlyphSet(), font.getBestCmap(), font["hmtx"]
upm = font["head"].unitsPerEm
xh = font["OS/2"].sxHeight
TEXT = "apartee"
TRACK = -0.012 * upm  # slight tightening
# optical kerning tweaks (font units), applied after the named letter
KERN = {1: -6, 2: -10, 3: -18, 4: -4, 5: 0}

def wordmark(target_xh, x0, baseline, fill):
    sc = target_xh / xh
    parts, x = [], 0.0
    for i, ch in enumerate(TEXT):
        gn = cmap[ord(ch)]
        pen = SVGPathPen(gs)
        gs[gn].draw(TransformPen(pen, (sc, 0, 0, -sc, x0 + x * sc, baseline)))
        parts.append(pen.getCommands())
        x += hmtx[gn][0] + TRACK + KERN.get(i, 0)
    width = (x - TRACK) * sc
    return f'<path fill="{fill}" d="{" ".join(parts)}"/>', width

# frame top 34 → bottom-edge 206 after dy; x-height ≈ 0.56 × frame height
XH = 88
def horizontal(frame, aside, word, bg=None, name="horizontal"):
    sym = symbol_group(frame, aside)
    gap = 44
    wm, ww = wordmark(XH, 236 + gap, 206, word)
    W = 236 + gap + ww + 20
    return svg(W, 256, sym + wm, bg=bg), W

def stacked(frame, aside, word, bg=None):
    wm_probe, ww = wordmark(XH, 0, 0, word)
    W = max(ww, 256) + 40
    sx = (W - 256) / 2
    sym = f'<g transform="translate({f(sx)} 0)">{symbol_group(frame, aside)}</g>'
    wm, _ = wordmark(XH, (W - ww) / 2, 256 + 40 + XH, word)
    H = 256 + 40 + XH + 50
    return svg(W, H, sym + wm, bg=bg)

def write(name, content):
    with open(os.path.join(OUT, name), "w") as fh:
        fh.write(content)
    print("wrote", name)

V = {  # name: (frame, aside, word, background)
    "colour": (BLUE, RED, INK, None),
    "reversed": (WHITE, RED, WHITE, None),
    "black": ("#000000", "#000000", "#000000", None),
    "white": (WHITE, WHITE, WHITE, None),
    "blue": (BLUE, BLUE, BLUE, None),
}
for k, (fr, a, w, bg) in V.items():
    write(f"apartee-symbol-{k}.svg", svg(256, 256, symbol_group(fr, a), bg=bg))
    write(f"apartee-symbol-small-{k}.svg", svg(256, 256, symbol_group(fr, a, small=True), bg=bg))
    write(f"apartee-horizontal-{k}.svg", horizontal(fr, a, w, bg=bg)[0])
    write(f"apartee-stacked-{k}.svg", stacked(fr, a, w, bg=bg))
    wm, ww = wordmark(XH, 20, 20 + XH * 1.45, w)
    write(f"apartee-wordmark-{k}.svg", svg(ww + 40, XH * 1.45 + 20 + XH * 0.55, wm, bg=bg))

# app icon: macOS-style tile, white frame + red aside on blue, small-ish inset
tile = (f'<rect x="100" y="100" width="824" height="824" rx="185" fill="{BLUE}"/>'
        f'<g transform="translate(276 260) scale(1.84)">{symbol_group(WHITE, RED)}</g>')
write("apartee-app-icon.svg", svg(1024, 1024, tile, title="Apartee app icon"))
# master symbol without background, for export_variants
write("apartee-symbol.svg", svg(256, 256, symbol_group(BLUE, RED)))
write("apartee-symbol-small.svg", svg(256, 256, symbol_group(BLUE, RED, small=True)))
write("apartee-horizontal.svg", horizontal(BLUE, RED, INK)[0])
