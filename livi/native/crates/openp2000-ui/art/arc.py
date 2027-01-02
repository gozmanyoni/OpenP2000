#!/usr/bin/env python3
"""Write the theme Arc's vector artwork (../../livi-ui/ui/assets/arc/*.svg).

Original drawings, in the manner of BMW's 2008 CIC main menu; no BMW artwork or lettering.
Deterministic, Python 3 only:

    python3 native/crates/openp2000-ui/art/arc.py [--check]

Both lie over the page and are clear right of the arc, so headers, lines and the band under the
knob run on under it and meet its curve. The geometry (px, 1280x480) is shared with livi-ui/ui/openp2000/themes/arc/geometry.slint.
After a change bake the bitmaps again: `openp2000-ui --bake-art DIR`, see BUILDING.md.
"""
import math
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "livi-ui" / "ui" / "assets" / "arc"
H = 480
GROUND = "#0c0a0b"
MAIN_W, EMBLEM = 490, (401, 268)  # the main menu's left side and emblem
RAIL_W, KNOB = 164, (108, 268)  # the rail of every other page
DIAL, DIAL_Y = (400, 360), 184  # a level's scale

# As on the original each part of the menu has its colour: gold for what plays, blue for the phone,
# silver for the car and the settings. The arc from top to bottom, the ring round the button from
# its top, the lines and the glow on the main menu, and the furthest plate of the rail with its edge.
PARTS = {
    "": {"arc": ("#a07c4c", "#e9c68c", "#c9a06a", "#8d6a42"), "ring": ("#7a4228", "#8f5433"),
         "flow": "#dcae84", "glow": ("#33231a", "#1b1411"), "plate": "#2b1e17", "edge": "#4d3a28"},
    "-blue": {"arc": ("#3d6da8", "#b4d4f6", "#76a5da", "#34598c"), "ring": ("#1d3558", "#2f5488"),
              "flow": "#78a8e0", "glow": ("#14253d", "#0d1622"), "plate": "#142030", "edge": "#2c4463"},
    "-silver": {"arc": ("#7d8790", "#eef3f7", "#b9c3cc", "#69737c"), "ring": ("#3a4046", "#5a636c"),
                "flow": "#aab5c0", "glow": ("#20262c", "#14171a"), "plate": "#1b1f23", "edge": "#3d454d"},
}
STOPS = (0, .3, .62, 1)

DEFS = """
<linearGradient id="silver" x1=".4" y1="0" x2=".6" y2="1">
 <stop offset="0" stop-color="#f6f5f3"/><stop offset=".22" stop-color="#a9a8a8"/>
 <stop offset=".5" stop-color="#56555a"/><stop offset="1" stop-color="#2a292c"/></linearGradient>
<linearGradient id="rim" x1="0" y1="0" x2="0" y2="1">
 <stop offset="0" stop-color="#3a393c"/><stop offset="1" stop-color="#b9b7b6"/></linearGradient>
<linearGradient id="glass" x1="0" y1="0" x2="0" y2="1">
 <stop offset="0" stop-color="#3b3a3e"/><stop offset=".42" stop-color="#1d1c1f"/>
 <stop offset=".46" stop-color="#121113"/><stop offset="1" stop-color="#0a090a"/></linearGradient>
<radialGradient id="shade"><stop offset=".8" stop-color="#000" stop-opacity=".75"/>
 <stop offset="1" stop-color="#000" stop-opacity="0"/></radialGradient>
"""


def svg(w, h, defs, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">\n'
            f"<defs>{DEFS}{defs}</defs>\n{body}\n</svg>\n")


def mix(a, b, t):
    return "#" + "".join(f"{round(int(a[i:i + 2], 16) * (1 - t) + int(b[i:i + 2], 16) * t):02x}" for i in (1, 3, 5))


def arc_at(part, y):
    """The arc's colour at `y`."""
    stops = tuple(zip(STOPS, part["arc"]))
    for (t, a), (u, b) in zip(stops, stops[1:]):
        if y / H <= u:
            return mix(a, b, (y / H - t) / (u - t))


def arc_and_ring(part, edge, width, cx, cy, r, cuff):
    """The arc along `edge`, and a dark glass button in a silver ring on it, `r` to its edge. The
    arc's metal goes round the button's right side: as wide as the arc where they meet, so cut along
    the arc's left side, and of the arc's colour at the lower end."""
    mid, low = r + cuff / 2 - 1, cy + r + cuff - 1
    return (f'<defs><clipPath id="right"><path transform="translate({-width / 2})" d="{edge} L2000 486 L2000 -6 Z"/></clipPath>'
            f'<linearGradient id="cuff" gradientUnits="userSpaceOnUse" x1="0" y1="{cy - r - cuff}" x2="0" y2="{low}">'
            f'<stop offset="0" stop-color="{part["ring"][0]}"/><stop offset=".45" stop-color="{part["ring"][1]}"/>'
            f'<stop offset=".93" stop-color="{arc_at(part, low)}"/></linearGradient>'
            '<linearGradient id="arc" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="480">'
            + "".join(f'<stop offset="{t}" stop-color="{c}"/>' for t, c in zip(STOPS, part["arc"])) + '</linearGradient></defs>'
            f'<circle cx="{cx}" cy="{cy}" r="{r * 1.24:.1f}" fill="url(#shade)"/>'
            f'<path d="{edge}" fill="none" stroke="#000" stroke-opacity=".55" stroke-width="{width + 8}"/>'
            f'<path d="{edge}" fill="none" stroke="url(#arc)" stroke-width="{width}"/>'
            f'<circle cx="{cx}" cy="{cy}" r="{mid}" fill="none" stroke="url(#cuff)" stroke-width="{cuff}" clip-path="url(#right)"/>'
            f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="url(#silver)"/>'
            f'<circle cx="{cx}" cy="{cy}" r="{r * .81:.1f}" fill="url(#glass)" stroke="url(#rim)" stroke-width="1.5"/>')


def curves(keys, n):
    """`n` curves between the key curves (four points each), evenly spread and smooth (Catmull-Rom)."""
    def at(t):
        t *= len(keys) - 1
        i = min(int(t), len(keys) - 2)
        u = t - i
        k = [keys[max(0, i - 1)], keys[i], keys[i + 1], keys[min(len(keys) - 1, i + 2)]]
        return [tuple(.5 * (2 * k[1][p][c] + (k[2][p][c] - k[0][p][c]) * u
                            + (2 * k[0][p][c] - 5 * k[1][p][c] + 4 * k[2][p][c] - k[3][p][c]) * u * u
                            + (3 * k[1][p][c] - k[0][p][c] - 3 * k[2][p][c] + k[3][p][c]) * u ** 3) for c in (0, 1))
                for p in range(4)]
    for i in range(n):
        a, b, c, d = at(i / (n - 1))
        yield f"M{a[0]:.1f} {a[1]:.1f} C{b[0]:.1f} {b[1]:.1f} {c[0]:.1f} {c[1]:.1f} {d[0]:.1f} {d[1]:.1f}"


# From the upper left through a waist to the emblem, the arc and, fanned out, the lower edge.
FLOW = [((96, -10), (62, 130), (170, 232), (345, 248)),
        ((62, -10), (30, 165), (190, 268), (402, 352)),
        ((28, -10), (4, 205), (232, 300), (384, 486)),
        ((-6, 40), (20, 235), (196, 320), (212, 486)),
        ((-16, 130), (50, 270), (72, 390), (28, 486))]


def main_menu(part):
    edge = "M358 -6 C396 90 412 196 404 290 C400 360 392 424 380 486"
    defs = (f'<clipPath id="left"><path d="{edge} L0 486 L0 -6 Z"/></clipPath>'
            '<radialGradient id="light" gradientUnits="userSpaceOnUse" cx="345" cy="330" r="360">'
            '<stop offset="0" stop-color="#fff"/><stop offset=".45" stop-color="#b4b4b4"/>'
            '<stop offset=".8" stop-color="#3c3c3c"/><stop offset="1" stop-color="#101010"/></radialGradient>'
            '<mask id="soft"><rect width="420" height="480" fill="url(#light)"/></mask>'
            '<radialGradient id="glow" gradientUnits="userSpaceOnUse" cx="300" cy="400" r="300">'
            ''
            f'<stop offset="0" stop-color="{part["glow"][0]}"/><stop offset=".5" stop-color="{part["glow"][1]}"/>'
            f'<stop offset="1" stop-color="{GROUND}"/></radialGradient>')
    # (the glow is under the curves only: dark above the topmost)
    under = "M96 -10 C62 130 170 232 345 248 L420 260 L420 490 L-10 490 L-10 -10 Z"
    body = [f'<path d="{edge} L0 486 L0 -6 Z" fill="{GROUND}"/>',
            f'<g clip-path="url(#left)"><path d="{under}" fill="url(#glow)"/>'
            f'<g mask="url(#soft)" fill="none" stroke="{part["flow"]}" stroke-width="1.6">',
            *(f'<path d="{d}"/>' for d in curves(FLOW, 38)), '</g></g>',
            arc_and_ring(part, edge, 9, *EMBLEM, 72, 13)]
    return svg(MAIN_W, H, defs, "\n".join(body))


def rail(part):
    def arc(dx):
        return f"M{80 + dx} -6 C{100 + dx} 90 {110 + dx} 190 {108 + dx} 290 C{106 + dx} 360 {100 + dx} 424 {92 + dx} 486"
    defs = ('<linearGradient id="plate" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#0b090a"/>'
            '<stop offset="1" stop-color="#1e1a1a"/></linearGradient>')
    x, y = KNOB
    body = []
    # Plates behind each other, the furthest in the part's colour.
    for dx, fill, line in ((0, "url(#plate)", ""), (-32, "url(#plate)", part["edge"]), (-62, part["plate"], part["edge"])):
        body.append(f'<path d="{arc(dx)} L-90 486 L-90 -6 Z" fill="{fill}"/>')
        if line:
            body.append(f'<path d="{arc(dx + 4)}" fill="none" stroke="#000" stroke-opacity=".5" stroke-width="8"/>'
                        f'<path d="{arc(dx)}" fill="none" stroke="{line}" stroke-width="2.5"/>')
    for dx, r in ((-58, 33), (-32, 40)):
        body.append(f'<circle cx="{x + dx}" cy="{y}" r="{r}" fill="#131011" stroke="{part["edge"]}" stroke-width="2"/>')
    body.append(arc_and_ring(part, arc(0), 7, x, y, 44, 9))
    for s in (-1, 1):
        body.append(f'<path d="M{x + s * 25} {y} l{-s * 10} -6 v12 Z" fill="#8f8c8a"/>')
    return svg(RAIL_W, H, defs, "\n".join(body))


def dial():
    """A level's page, after the original's manual tuning: a scale round the button. The value, the
    pointer and the arrows beside it are drawn by livi-ui/ui/openp2000/themes/arc/dial.slint."""
    c, body = 200, []
    def at(r, deg):
        return f"{c + r * math.sin(math.radians(deg)):.1f} {DIAL_Y + r * -math.cos(math.radians(deg)):.1f}"
    for i in range(101):
        body.append(f'<path d="M{at(157, i * 2.8 - 140)} L{at(171 if i % 10 == 0 else 163, i * 2.8 - 140)}" '
                    f'stroke="{"#f0ece6" if i % 10 == 0 else "#8d8984"}" stroke-width="{2.5 if i % 10 == 0 else 1.5}"/>')
    body += [f'<path d="M{at(148, -140)} A148 148 0 1 1 {at(148, 140)}" fill="none" stroke="#d8cdbb" stroke-width="5"/>',
             f'<circle cx="{c}" cy="{DIAL_Y}" r="124" fill="url(#shade)"/>',
             f'<circle cx="{c}" cy="{DIAL_Y}" r="104" fill="url(#silver)"/>',
             f'<circle cx="{c}" cy="{DIAL_Y}" r="91" fill="url(#glass)" stroke="url(#rim)" stroke-width="1.5"/>',
             f'<path d="M{c - 132} {DIAL_Y + 142} h18 M{c + 114} {DIAL_Y + 142} h18 m-9 -9 v18" stroke="#f0ece6" stroke-width="3"/>']
    return svg(*DIAL, "", "\n".join(body))


if __name__ == "__main__":
    bad = False
    OUT.mkdir(parents=True, exist_ok=True)
    for name, text in ({f"main{n}": main_menu(p) for n, p in PARTS.items()} | {f"rail{n}": rail(p) for n, p in PARTS.items()}
                       | {"dial": dial()}).items():
        path = OUT / f"{name}.svg"
        if "--check" in sys.argv:
            same = path.exists() and path.read_text() == text
            bad |= not same
            print(f"{path.name}: {'ok' if same else 'DIFFERS'}")
        else:
            path.write_text(text)
    sys.exit(bad)
