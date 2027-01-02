#!/usr/bin/env python3
"""Write the CIC look's vector artwork (../../livi-ui/ui/assets/cic/*.svg).

Original drawings, in the manner of BMW's 2008 CIC main menu; no BMW artwork or lettering.
Deterministic, Python 3 only:

    python3 native/crates/openp2000-ui/art/cic.py [--check]

Both lie over the page and are clear right of the arc, so headers, lines and the band under the
knob run on under it and meet its curve. The geometry (px, 1280x480) is shared with livi-ui/ui/openp2000/cic/geometry.slint.
After a change bake the bitmaps again: `openp2000-ui --bake-art DIR`, see BUILDING.md.
"""
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "livi-ui" / "ui" / "assets" / "cic"
H = 480
GROUND = "#0c0a0b"
MAIN_W, EMBLEM = 490, (401, 268)  # the main menu's left side and emblem
RAIL_W, KNOB = 164, (108, 268)  # the rail of every other page

DEFS = """
<linearGradient id="gold" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="480">
 <stop offset="0" stop-color="#a07c4c"/><stop offset=".3" stop-color="#e9c68c"/>
 <stop offset=".62" stop-color="#c9a06a"/><stop offset="1" stop-color="#8d6a42"/></linearGradient>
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


def gold(y):
    """The arc's colour at `y` (the gradient `gold`)."""
    stops = ((0, "#a07c4c"), (.3, "#e9c68c"), (.62, "#c9a06a"), (1, "#8d6a42"))
    for (t, a), (u, b) in zip(stops, stops[1:]):
        if y / H <= u:
            return mix(a, b, (y / H - t) / (u - t))


def arc_and_ring(edge, width, cx, cy, r, cuff):
    """The gold arc along `edge`, and a dark glass button in a silver ring on it, `r` to its edge. The
    arc's gold goes round the button's right side: as wide as the arc where they meet, so cut along
    the arc's left side, and of the arc's colour at the lower end."""
    mid, low = r + cuff / 2 - 1, cy + r + cuff - 1
    return (f'<defs><clipPath id="right"><path transform="translate({-width / 2})" d="{edge} L2000 486 L2000 -6 Z"/></clipPath>'
            f'<linearGradient id="cuff" gradientUnits="userSpaceOnUse" x1="0" y1="{cy - r - cuff}" x2="0" y2="{low}">'
            f'<stop offset="0" stop-color="#7a4228"/><stop offset=".45" stop-color="#8f5433"/>'
            f'<stop offset=".93" stop-color="{gold(low)}"/></linearGradient></defs>'
            f'<circle cx="{cx}" cy="{cy}" r="{r * 1.24:.1f}" fill="url(#shade)"/>'
            f'<path d="{edge}" fill="none" stroke="#000" stroke-opacity=".55" stroke-width="{width + 8}"/>'
            f'<path d="{edge}" fill="none" stroke="url(#gold)" stroke-width="{width}"/>'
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


def main_menu():
    edge = "M358 -6 C396 90 412 196 404 290 C400 360 392 424 380 486"
    defs = (f'<clipPath id="left"><path d="{edge} L0 486 L0 -6 Z"/></clipPath>'
            '<radialGradient id="light" gradientUnits="userSpaceOnUse" cx="345" cy="330" r="360">'
            '<stop offset="0" stop-color="#fff"/><stop offset=".45" stop-color="#b4b4b4"/>'
            '<stop offset=".8" stop-color="#3c3c3c"/><stop offset="1" stop-color="#101010"/></radialGradient>'
            '<mask id="soft"><rect width="420" height="480" fill="url(#light)"/></mask>'
            '<radialGradient id="glow" gradientUnits="userSpaceOnUse" cx="300" cy="400" r="300">'
            '<stop offset="0" stop-color="#33231a"/><stop offset=".5" stop-color="#1b1411"/>'
            f'<stop offset="1" stop-color="{GROUND}"/></radialGradient>')
    # (the glow is under the curves only: dark above the topmost)
    under = "M96 -10 C62 130 170 232 345 248 L420 260 L420 490 L-10 490 L-10 -10 Z"
    body = [f'<path d="{edge} L0 486 L0 -6 Z" fill="{GROUND}"/>',
            f'<g clip-path="url(#left)"><path d="{under}" fill="url(#glow)"/>'
            '<g mask="url(#soft)" fill="none" stroke="#dcae84" stroke-width="1.6">',
            *(f'<path d="{d}"/>' for d in curves(FLOW, 38)), '</g></g>',
            arc_and_ring(edge, 9, *EMBLEM, 72, 13)]
    return svg(MAIN_W, H, defs, "\n".join(body))


def rail():
    def arc(dx):
        return f"M{80 + dx} -6 C{100 + dx} 90 {110 + dx} 190 {108 + dx} 290 C{106 + dx} 360 {100 + dx} 424 {92 + dx} 486"
    defs = ('<linearGradient id="plate" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#0b090a"/>'
            '<stop offset="1" stop-color="#1e1a1a"/></linearGradient>')
    x, y = KNOB
    body = []
    # Plates behind each other, the furthest with the main menu's bronze.
    for dx, fill, line in ((0, "url(#plate)", ""), (-32, "url(#plate)", "#4d3a28"), (-62, "#2b1e17", "#4d3a28")):
        body.append(f'<path d="{arc(dx)} L-90 486 L-90 -6 Z" fill="{fill}"/>')
        if line:
            body.append(f'<path d="{arc(dx + 4)}" fill="none" stroke="#000" stroke-opacity=".5" stroke-width="8"/>'
                        f'<path d="{arc(dx)}" fill="none" stroke="{line}" stroke-width="2.5"/>')
    for dx, r in ((-58, 33), (-32, 40)):
        body.append(f'<circle cx="{x + dx}" cy="{y}" r="{r}" fill="#131011" stroke="#4d3a28" stroke-width="2"/>')
    body.append(arc_and_ring(arc(0), 7, x, y, 44, 9))
    for s in (-1, 1):
        body.append(f'<path d="M{x + s * 25} {y} l{-s * 10} -6 v12 Z" fill="#8f8c8a"/>')
    return svg(RAIL_W, H, defs, "\n".join(body))


if __name__ == "__main__":
    bad = False
    OUT.mkdir(parents=True, exist_ok=True)
    for name, text in {"main": main_menu(), "rail": rail()}.items():
        path = OUT / f"{name}.svg"
        if "--check" in sys.argv:
            same = path.exists() and path.read_text() == text
            bad |= not same
            print(f"{path.name}: {'ok' if same else 'DIFFERS'}")
        else:
            path.write_text(text)
    sys.exit(bad)
