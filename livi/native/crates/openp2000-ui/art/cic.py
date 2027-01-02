#!/usr/bin/env python3
"""Write the CIC look's vector artwork (../../livi-ui/ui/assets/cic/*.svg).

Original drawings, in the manner of BMW's 2008 CIC main menu; no BMW artwork or lettering.
Deterministic, Python 3 only:

    python3 native/crates/openp2000-ui/art/cic.py [--check]

The geometry (px, 1280x480) is shared with livi-ui/ui/openp2000/cic/geometry.slint.
After a change bake the bitmaps again: `openp2000-ui --bake-art DIR`, see BUILDING.md.
"""
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "livi-ui" / "ui" / "assets" / "cic"
W, H = 1280, 480
GROUND = "#0c0a0b"
EMBLEM = (401, 268)          # the main menu's emblem
RAIL_W, KNOB = 136, (86, 268)  # the rail of every other page
ROW_Y, ROW_H, ROWS = 76, 48, 8

DEFS = """
<linearGradient id="gold" x1="0" y1="0" x2="0" y2="1">
 <stop offset="0" stop-color="#8d6a3f"/><stop offset=".3" stop-color="#f0d09a"/>
 <stop offset=".62" stop-color="#c69a62"/><stop offset="1" stop-color="#7d5833"/></linearGradient>
<linearGradient id="silver" x1=".15" y1="0" x2=".8" y2="1">
 <stop offset="0" stop-color="#f4f2ee"/><stop offset=".35" stop-color="#8f8c89"/>
 <stop offset=".6" stop-color="#4a4746"/><stop offset="1" stop-color="#b9b5b0"/></linearGradient>
<radialGradient id="glass" cx=".5" cy=".12" r=".95">
 <stop offset="0" stop-color="#4b4848"/><stop offset=".45" stop-color="#1b191a"/>
 <stop offset="1" stop-color="#050405"/></radialGradient>
<linearGradient id="fade" gradientUnits="userSpaceOnUse" x1="0" y1="40" x2="330" y2="330">
 <stop offset="0" stop-color="#000"/><stop offset=".45" stop-color="#8a8a8a"/><stop offset="1" stop-color="#fff"/></linearGradient>
"""


def mix(a, b, t):
    return "#" + "".join(f"{round(x + (y - x) * t):02x}" for x, y in zip(a, b))


def svg(w, h, defs, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">\n'
            f"<defs>{DEFS}{defs}</defs>\n{body}\n</svg>\n")


def ring(cx, cy, r):
    return (f'<circle cx="{cx}" cy="{cy}" r="{r * 1.1:.1f}" fill="#070506"/>'
            f'<circle cx="{cx + r * .05:.1f}" cy="{cy}" r="{r * 1.05:.1f}" fill="none" stroke="url(#gold)" stroke-width="{r * .07:.1f}"/>'
            f'<circle cx="{cx}" cy="{cy}" r="{r * .88:.1f}" fill="none" stroke="url(#silver)" stroke-width="{r * .2:.1f}"/>'
            f'<circle cx="{cx}" cy="{cy}" r="{r * .78:.1f}" fill="url(#glass)" stroke="#000" stroke-width="1.5"/>')


def main_menu():
    lines = []
    n = 40
    for i in range(n):
        t = i / (n - 1) * 1.45
        p = [(66 - 110 * t, 62 - 30 * t), (74 - 60 * t, 190 + 130 * t),
             (200 + 30 * t, 236 + 200 * t), (412 + 20 * t, 244 + 275 * t)]
        colour = mix((176, 142, 104), (138, 62, 46), min(1, t / 1.1))
        lines.append(f'<path d="M{p[0][0]:.1f} {p[0][1]:.1f} C' + " ".join(f"{x:.1f} {y:.1f}" for x, y in p[1:])
                     + f'" stroke="{colour}"/>')
    edge = "M358 -6 C396 90 412 196 404 290 C400 360 392 424 380 486"
    defs = (f'<clipPath id="left"><path d="{edge} L0 486 L0 -6 Z"/></clipPath>'
            '<mask id="soft"><rect width="420" height="480" fill="url(#fade)"/></mask>'
            '<radialGradient id="glow" gradientUnits="userSpaceOnUse" cx="330" cy="400" r="330">'
            '<stop offset="0" stop-color="#2c1410"/><stop offset=".55" stop-color="#150c0a"/><stop offset="1" stop-color="#050405"/></radialGradient>'
            '<linearGradient id="bar" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#4a3f38"/>'
            f'<stop offset=".7" stop-color="#2a2527"/><stop offset="1" stop-color="{GROUND}"/></linearGradient>')
    body = [f'<rect width="{W}" height="{H}" fill="{GROUND}"/>',
            '<g clip-path="url(#left)"><rect width="420" height="480" fill="url(#glow)"/>'
            '<g mask="url(#soft)" fill="none" stroke-width="1.7">', *lines, '</g></g>']
    for i in range(ROWS + 1):
        body.append(f'<rect x="404" y="{ROW_Y + i * ROW_H - 1}" width="{W - 404 - 24}" height="1" fill="url(#bar)"/>')
    body += [f'<path d="{edge}" fill="none" stroke="#000" stroke-width="15"/>',
             f'<path d="{edge}" fill="none" stroke="url(#gold)" stroke-width="7"/>', ring(*EMBLEM, 76)]
    return svg(W, H, defs, "\n".join(body))


def rail():
    def arc(dx):
        return f"M{58 + dx} -6 C{80 + dx} 90 {90 + dx} 190 {86 + dx} 290 C{83 + dx} 360 {78 + dx} 424 {70 + dx} 486"
    body = [f'<rect width="{RAIL_W}" height="{H}" fill="{GROUND}"/>',
            f'<path d="{arc(0)} L0 486 L0 -6 Z" fill="#100b09"/>']
    for dx, colour, width in ((-62, "#3a2a1d", 2), (-48, "#1d1512", 12), (-36, "#5b432c", 2), (-20, "#241a15", 16), (-8, "#7c5d3c", 2)):
        body.append(f'<path d="{arc(dx)}" fill="none" stroke="{colour}" stroke-width="{width}"/>')
    body += [f'<path d="{arc(0)}" fill="none" stroke="url(#gold)" stroke-width="5"/>', ring(*KNOB, 36)]
    x, y = KNOB
    for s in (-1, 1):
        body.append(f'<path d="M{x + s * 18} {y} l{-s * 8} -6 v12 Z" fill="#c9c4bd"/>')
    return svg(RAIL_W, H, "", "\n".join(body))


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
