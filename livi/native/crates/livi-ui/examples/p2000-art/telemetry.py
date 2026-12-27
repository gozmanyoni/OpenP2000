#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yoni Gozman
# SPDX-License-Identifier: GPL-3.0-or-later
"""Rebuild telemetry-back.png (the panel without its values), telemetry-boost.png
(the tile that takes the outside temperature's place), telemetry-note.png (the
headings: demo, live, flat tyre, engine off, no data) and telemetry-glyphs.png
(its digits, 8-bit coverage). Needs Pillow.

The places here and in ../openp2000/telemetry.rs belong together.
"""
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
FONTS = HERE.parent.parent / "ui" / "fonts"
W, H, S = 384, 480, 4
AMBER, WHITE, GREY = (255, 154, 60), (244, 240, 236), (150, 142, 134)
TILES = [
    (0, 0, "Oil temp", "°C"), (1, 0, "Coolant", "°C"),
    (0, 1, "Power", "hp"), (1, 1, "Torque", "Nm"),
    (0, 2, "Fuel", "l"), (1, 2, "Range", "km"),
    (0, 3, "Outside", "°C"), (1, 3, "Battery", "V"),
]
RED = (200, 38, 30)
TRACK = (52, 46, 42)


def font(weight, size):
    return ImageFont.truetype(str(FONTS / f"Roboto-{weight}.ttf"), size)


def not_black(img):
    """Black is the display layer's key: scaling must not leave any."""
    return ImageChops.lighter(img, Image.new("RGB", img.size, (6, 6, 6)))


def card(d, x, y, w, h):
    d.rounded_rectangle([x * S, y * S, (x + w) * S - 1, (y + h) * S - 1], 12 * S, fill=(34, 29, 26), outline=(58, 48, 41), width=S)


def ground():
    big = Image.new("RGB", (W * S, H * S))
    d = ImageDraw.Draw(big)
    for y in range(H * S):
        t = y / (H * S)
        d.line([(0, y), (W * S, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip((26, 21, 18), (9, 8, 8))))
    return big, d


def back(tiles=TILES):
    big, d = ground()
    card(d, 12, 40, 360, 112)
    for cx, cy, *_ in tiles:
        card(d, 12 + cx * 184, 160 + cy * 64, 176, 58)
    card(d, 12, 416, 360, 54)
    img = big.resize((W, H), Image.LANCZOS)
    d = ImageDraw.Draw(img)
    d.text((14, 20), "TELEMETRY", font=font(700, 17), fill=AMBER, anchor="lm")
    d.text((26, 60), "Engine speed", font=font(400, 17), fill=GREY, anchor="lm")
    d.text((358, 102), "rpm", font=font(400, 18), fill=GREY, anchor="rs")
    for cx, cy, label, unit in tiles:
        x, y = 12 + cx * 184, 160 + cy * 64
        d.text((x + 14, y + 15), label, font=font(400, 16), fill=GREY, anchor="lm")
        d.text((x + 162, y + 52), unit, font=font(400, 17), fill=GREY, anchor="rs")
    d.text((26, 431), "Throttle", font=font(400, 17), fill=GREY, anchor="lm")
    d.text((358, 440), "%", font=font(400, 18), fill=GREY, anchor="rs")
    d.rectangle([26, 120, 357, 137], fill=TRACK)
    d.rectangle([26, 448, 357, 457], fill=TRACK)
    if tiles is not TILES:
        return img
    img.save(HERE / "telemetry-back.png", optimize=True)
    notes = Image.new("RGB", (232, 120))
    for i, (text, fill) in enumerate([("DEMO DATA, NOT YOUR CAR", GREY), ("LIVE CAR DATA", AMBER)]):
        note = img.crop((140, 8, 372, 32))
        ImageDraw.Draw(note).text((230, 12), text, font=font(500, 13), fill=fill, anchor="rm")
        notes.paste(note, (0, 24 * i))
    note = img.crop((140, 8, 372, 32))
    d = ImageDraw.Draw(note)
    d.rounded_rectangle([128, 0, 231, 23], 6, fill=RED)
    d.text((180, 12), "FLAT TYRE", font=font(700, 15), fill=WHITE, anchor="mm")
    notes.paste(note, (0, 48))
    for i, text in ((3, "ENGINE OFF"), (4, "NO CAR DATA")):
        note = img.crop((140, 8, 372, 32))
        ImageDraw.Draw(note).text((230, 12), text, font=font(500, 13), fill=GREY, anchor="rm")
        notes.paste(note, (0, 24 * i))
    not_black(notes).save(HERE / "telemetry-note.png", optimize=True)


def boost():
    tiles = [(0, 3, "Boost (est.)", "psi") if t[:2] == (0, 3) else t for t in TILES]
    not_black(back(tiles).crop((12, 352, 188, 410))).save(HERE / "telemetry-boost.png", optimize=True)


def glyphs():
    """Three rows, one a size: "0123456789.-", each in a cell of the widest digit."""
    rows = [(500, 52, 30, 44), (500, 34, 20, 30), (500, 26, 16, 24)]
    sheet = Image.new("L", (12 * 30, sum(r[3] for r in rows)))
    d = ImageDraw.Draw(sheet)
    top = 0
    for weight, size, w, h in rows:
        f = font(weight, size)
        for i, c in enumerate("0123456789.-"):
            left, up, right, down = d.textbbox((0, 0), c, font=f, anchor="ls")
            cw = round(f.getlength(c))
            assert cw <= w and -up <= h - 2 and down <= 2, (c, size, cw, up, down)
            d.text((i * w, top + h - 2), c, font=f, fill=255, anchor="ls")
        print(size, "digit", round(f.getlength("0")), "point", round(f.getlength(".")))
        top += h
    sheet.save(HERE / "telemetry-glyphs.png", optimize=True)


back()
boost()
glyphs()
