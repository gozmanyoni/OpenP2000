#!/usr/bin/env python3
"""Write the theme Arc Modern's vector artwork (../../livi-ui/ui/assets/arc-modern/*.svg).

Original drawings, calculated here; nothing is read, traced or taken from a car maker's or anyone
else's pictures. The look follows BMW's iDrive 4 on purpose: screenshots of a skin in that style were
looked at while drawing, none of them is in here. The places are Arc's (arc.py, livi-ui/ui/openp2000/themes/arc/geometry.slint).
Deterministic, Python 3 only:

    python3 native/crates/openp2000-ui/art/arc_modern.py [--check]

After a change bake the bitmaps again: `openp2000-ui --bake-art DIR`, see BUILDING.md.
"""
import math
import sys
from pathlib import Path

from arc import DIAL, DIAL_Y, EMBLEM, H, KNOB, RAIL_W

OUT = Path(__file__).resolve().parents[2] / "livi-ui" / "ui" / "assets" / "arc-modern"
# Wider than Arc's: the light right of the arc fades out on it. Without holes, so it is copied
# and not blended.
MAIN_W = 560
GLOW = (240, 46)  # the band of the row under the knob; its middle is stretched
EDGE = "M358 -6 C396 90 412 196 404 290 C400 360 392 424 380 486"

DEFS = """
<linearGradient id="edge" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="480">
 <stop offset="0" stop-color="#4b4e54"/><stop offset=".3" stop-color="#c9ccd1"/><stop offset=".62" stop-color="#e9ebee"/>
 <stop offset="1" stop-color="#3a3d42"/></linearGradient>
<linearGradient id="bezel" x1=".2" y1="0" x2=".8" y2="1">
 <stop offset="0" stop-color="#8b8e94"/><stop offset=".25" stop-color="#3a3c41"/><stop offset=".6" stop-color="#17181b"/>
 <stop offset="1" stop-color="#5b5e64"/></linearGradient>
<linearGradient id="rim" x1="0" y1="0" x2="0" y2="1">
 <stop offset="0" stop-color="#f2f3f5"/><stop offset=".5" stop-color="#6c6f75"/><stop offset="1" stop-color="#d5d7db"/></linearGradient>
<radialGradient id="glass" cx=".5" cy=".78" r=".8">
 <stop offset="0" stop-color="#4a2013"/><stop offset=".45" stop-color="#231210"/><stop offset="1" stop-color="#0b0809"/></radialGradient>
<linearGradient id="shine" x1="0" y1="0" x2="0" y2="1">
 <stop offset="0" stop-color="#fff" stop-opacity=".20"/><stop offset="1" stop-color="#fff" stop-opacity=".03"/></linearGradient>
<radialGradient id="shade"><stop offset=".78" stop-color="#000" stop-opacity=".8"/>
 <stop offset="1" stop-color="#000" stop-opacity="0"/></radialGradient>
"""


def svg(w, h, defs, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">\n'
            f"<defs>{DEFS}{defs}</defs>\n" + "\n".join(body) + "\n</svg>\n")


def knob(cx, cy, r):
    """A button of dark glass in a dark bezel between two thin bright lines; `r` to its edge."""
    g = r * .8
    return [f'<circle cx="{cx}" cy="{cy}" r="{r * 1.22:.1f}" fill="url(#shade)"/>',
            f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="url(#bezel)" stroke="url(#rim)" stroke-width="2"/>',
            f'<circle cx="{cx}" cy="{cy}" r="{g + 3:.1f}" fill="#050505"/>',
            f'<circle cx="{cx}" cy="{cy}" r="{g:.1f}" fill="url(#glass)" stroke="url(#rim)" stroke-width="1.2" stroke-opacity=".8"/>',
            # the sky in the glass
            f'<path d="M{cx - g * .88:.1f} {cy - g * .1:.1f} A{g * .9:.1f} {g * .9:.1f} 0 0 1 {cx + g * .88:.1f} {cy - g * .1:.1f} '
            f'Q{cx} {cy - g * .42:.1f} {cx - g * .88:.1f} {cy - g * .1:.1f} Z" fill="url(#shine)"/>']


def ground(edge, width, reach, x):
    """Black, the light that falls off the arc to the right up to `reach`, and the black left of it."""
    defs = (f'<clipPath id="left"><path d="{edge} L-90 486 L-90 -6 Z"/></clipPath>'
            f'<radialGradient id="fall" gradientUnits="userSpaceOnUse" cx="{x}" cy="268" r="1" '
            f'gradientTransform="translate({x} 268) scale({reach} 330) translate({-x} -268)">'
            '<stop offset="0" stop-color="#3b3f48"/><stop offset=".35" stop-color="#22252b"/>'
            '<stop offset=".7" stop-color="#0c0d10"/><stop offset="1" stop-color="#000"/></radialGradient>')
    return defs, [f'<rect width="{width}" height="480" fill="#000"/>',
                  f'<rect width="{width}" height="480" fill="url(#fall)"/>',
                  f'<path d="{edge} L-90 486 L-90 -6 Z" fill="#000"/>']


def line(points):
    return "M" + " L".join(f"{x:.1f} {y:.1f}" for x, y in points)


def ridges():
    """What plays: a sound, drawn as ridges one behind the other."""
    out, n = [], 27
    for i in range(n):
        near = i / (n - 1)
        base, pts = 150 + 330 * near ** 1.25, []
        for k in range(83):
            x = -8 + k * 5.2
            hill = math.exp(-((x - 200 - 34 * math.sin(i * .55)) / 95) ** 2)
            wave = (math.sin(x * .045 + i * .62) + .55 * math.sin(x * .081 - i * .9)) / 1.55
            pts.append((x, base - hill * (26 + 44 * near) * (.75 + .6 * wave)))
        out.append(f'<path d="{line(pts)} L430 500 L-20 500 Z" fill="#000" stroke="#f0d2bb" stroke-opacity="{.28 + .6 * near:.2f}" '
                   f'stroke-width="{1 + .6 * near:.2f}"/>')
    return out


def ribbon():
    """The phone: a turning ribbon of fine lines."""
    out, n = [], 34
    for i in range(n):
        u = i / (n - 1) * 2 - 1
        pts = []
        for k in range(83):
            x = -8 + k * 5.2
            twist = math.cos(x * .0125 - .5 + u * .35)
            pts.append((x, 300 - 70 * math.sin(x * .0105 - .2) + u * 128 * twist
                        + 16 * math.sin(x * .02 + u * 2)))
        out.append(f'<path d="{line(pts)}" fill="none" stroke="#c4d6ee" stroke-opacity="{.25 + .55 * abs(u) ** 1.5:.2f}" stroke-width="1.2"/>')
    return out


def road():
    """The car and the settings: lanes that come round a bend from the horizon."""
    out = ['<ellipse cx="250" cy="196" rx="210" ry="30" fill="url(#dawn)"/>']
    for k in range(-15, 12):
        pts = []
        for j in range(61):
            t = j / 60
            pts.append((262 - 190 * t * (1 - t) ** 1.5 * 1.6 + k * 58 * t ** 2.1 + 30 * t, 196 + 300 * t ** 1.7))
        edge = k in (-3, 2)
        out.append(f'<path d="{line(pts)}" fill="none" stroke="{"#ffffff" if edge else "#c3c8d0"}" '
                   f'stroke-opacity="{.95 if edge else .42}" stroke-width="{2.4 if edge else 1.2}"/>')
    return out


def main_menu(motif):
    defs, body = ground(EDGE, MAIN_W, 175, 392)
    defs += ('<radialGradient id="light" gradientUnits="userSpaceOnUse" cx="265" cy="330" r="285">'
             '<stop offset="0" stop-color="#fff"/><stop offset=".4" stop-color="#b0b0b0"/>'
             '<stop offset=".8" stop-color="#303030"/><stop offset="1" stop-color="#000"/></radialGradient>'
             '<mask id="soft"><rect width="420" height="480" fill="url(#light)"/></mask>'
             '<radialGradient id="dawn"><stop offset="0" stop-color="#7d8794" stop-opacity=".6"/>'
             '<stop offset="1" stop-color="#7d8794" stop-opacity="0"/></radialGradient>')
    body += ['<g clip-path="url(#left)"><g mask="url(#soft)">', *motif(), '</g></g>',
             f'<path d="{EDGE}" fill="none" stroke="#000" stroke-opacity=".6" stroke-width="8" transform="translate(-4)"/>',
             f'<path d="{EDGE}" fill="none" stroke="url(#edge)" stroke-width="2.4"/>', *knob(*EMBLEM, 74)]
    return svg(MAIN_W, H, defs, body)


def rail():
    def arc(dx):
        return f"M{80 + dx} -6 C{100 + dx} 90 {110 + dx} 190 {108 + dx} 290 C{106 + dx} 360 {100 + dx} 424 {92 + dx} 486"
    x, y = KNOB
    defs, body = ground(arc(0), RAIL_W, 56, 106)
    defs += ('<linearGradient id="plate" x1="0" y1="0" x2="1" y2="0"><stop offset=".3" stop-color="#050506"/>'
             '<stop offset="1" stop-color="#22252a"/></linearGradient>')
    body.append(f'<path d="{arc(0)} L-90 486 L-90 -6 Z" fill="url(#plate)"/>')
    body.append(f'<path d="{arc(-46)} L-90 486 L-90 -6 Z" fill="#000"/>')
    body.append(f'<path d="{arc(-46)}" fill="none" stroke="url(#edge)" stroke-opacity=".4" stroke-width="1.5"/>')
    body.append(f'<circle cx="{x - 46}" cy="{y}" r="32" fill="#0d0e10" stroke="url(#rim)" stroke-opacity=".45" stroke-width="1.5"/>')
    body.append(f'<path d="{arc(0)}" fill="none" stroke="url(#edge)" stroke-width="2"/>')
    body += knob(x, y, 46)
    for s in (-1, 1):
        body.append(f'<path d="M{x + s * 27} {y} l{-s * 11} -6.5 v13 Z" fill="#e4e5e8"/>')
    return svg(RAIL_W, H, defs, body)


def dial():
    """A level's page: the scale round the button. The value, the pointer and the arrows beside it are
    drawn by livi-ui/ui/openp2000/themes/arc/dial.slint."""
    c, body = 200, []
    def at(r, deg):
        return f"{c + r * math.sin(math.radians(deg)):.1f} {DIAL_Y + r * -math.cos(math.radians(deg)):.1f}"
    for i in range(51):
        long = i % 5 == 0
        body.append(f'<path d="M{at(154, i * 5.6 - 140)} L{at(170 if long else 161, i * 5.6 - 140)}" '
                    f'stroke="{"#f2f3f5" if long else "#7b7e85"}" stroke-width="{2.2 if long else 1.3}"/>')
    body += [f'<path d="M{at(147, -140)} A147 147 0 1 1 {at(147, 140)}" fill="none" stroke="#5f636a" stroke-width="1.5"/>',
             *knob(c, DIAL_Y, 104)]
    return svg(*DIAL, "", body)


def glow():
    """The row under the knob: light between two lines. The lower one begins at full strength, where
    the knob's line meets it."""
    w, h = GLOW
    def fade(name, colour, stops):
        return (f'<linearGradient id="{name}" x1="0" y1="0" x2="1" y2="0" >'
                + "".join(f'<stop offset="{t}" stop-color="{colour}" stop-opacity="{a}"/>' for t, a in stops) + '</linearGradient>')
    defs = ('<linearGradient id="body" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#8f2708"/>'
            '<stop offset=".5" stop-color="#4d1404"/><stop offset=".72" stop-color="#6b1d05"/><stop offset="1" stop-color="#e5500f"/></linearGradient>'
            + fade("ends", "#fff", ((0, .25), (.3, 1), (.62, 1), (1, 0)))
            + fade("top", "#ffb896", ((0, 0), (.3, .9), (.62, .9), (1, 0)))
            + fade("low", "#ff7a3c", ((0, 1), (.62, 1), (1, 0)))
            + f'<mask id="m"><rect width="{w}" height="{h}" fill="url(#ends)"/></mask>')
    return svg(w, h, defs, [f'<rect y="1" width="{w}" height="{h - 2}" fill="url(#body)" mask="url(#m)"/>',
                            f'<rect width="{w}" height="2" fill="url(#top)"/>',
                            f'<rect y="{h - 3}" width="{w}" height="3" fill="url(#low)"/>'])


if __name__ == "__main__":
    bad = False
    OUT.mkdir(parents=True, exist_ok=True)
    for name, text in {"main-media": main_menu(ridges), "main-phone": main_menu(ribbon), "main-car": main_menu(road),
                       "rail": rail(), "dial": dial(), "glow": glow()}.items():
        path = OUT / f"{name}.svg"
        if "--check" in sys.argv:
            same = path.exists() and path.read_text() == text
            bad |= not same
            print(f"{path.name}: {'ok' if same else 'DIFFERS'}")
        else:
            path.write_text(text)
    sys.exit(bad)
