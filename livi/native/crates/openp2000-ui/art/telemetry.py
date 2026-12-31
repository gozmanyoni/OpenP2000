#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yoni Gozman
# SPDX-License-Identifier: GPL-3.0-or-later
"""Rebuild the pictures of the telemetry panel (../openp2000/telemetry.rs):

    telemetry.py <OpenP2000>/design

telemetry-engine, -flat, -rising, -power and -trip.png: the pages without their
values, as the display blends them (straight alpha: glass, and what is on it).
telemetry-timers.png: the same of the drive recorder's page, from its artwork
(design/drive-recorder), with the words that never change.
telemetry-words.png: those that do, each on glass.
telemetry-note.png: what the heading can say. telemetry-glyphs.png: the digits,
8-bit coverage. The metal icons are only read here, and are in the pages at the
size they have on the screen. Needs Pillow and numpy.

The places here and in telemetry.rs belong together; all are the approved design's.
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
FONTS = HERE.parent.parent / "livi-ui" / "ui" / "fonts"
W, H, S = 384, 480, 8
AMBER, WHITE, GREY, RED = (255, 154, 60), (244, 240, 236), (197, 196, 195), (236, 58, 46)
MARK, UNLIT = (119, 122, 130), (83, 84, 87)
GLASS = (8, 10, 14, 237)
SEGMENTS, PITCH, SEGMENT = 36, 9.4, 7
NOTE = (264, 40)


def font(weight, size):
    return ImageFont.truetype(str(FONTS / f"Roboto-{weight}.ttf"), size)


class Sheet:
    """A picture on glass. The colours are not multiplied by the alpha."""

    def __init__(self, w=W, h=H):
        self.size = (w, h)
        self.rgb = np.empty((h, w, 3))
        self.rgb[:] = GLASS[:3]
        self.a = np.full((h, w, 1), GLASS[3] / 255)

    def over(self, rgb, cover):
        a = cover + self.a * (1 - cover)
        self.rgb = (rgb * cover + self.rgb * self.a * (1 - cover)) / a
        self.a = a

    def shape(self, colour, draw, opacity=1.0):
        """`draw` gets a drawing eight times the size."""
        w, h = self.size
        big = Image.new("L", (w * S, h * S))
        draw(ImageDraw.Draw(big))
        cover = np.asarray(big).reshape(h, S, w, S).mean((1, 3)) / 255
        self.over(np.array(colour, float), cover[..., None] * opacity)

    def text(self, x, base, text, colour, weight, size, space=0.0, right=False):
        f = font(weight, size * S)
        if right:
            x -= f.getlength(text) / S + space * (len(text) - 1)

        def draw(d):
            for i, c in enumerate(text):
                # (each where the whole text has it, kerning and all)
                d.text(((x + space * i) * S + f.getlength(text[: i + 1]) - f.getlength(c), base * S), c, font=f, fill=255, anchor="ls")

        self.shape(colour, draw)

    def box(self, x, y, w, h, colour, opacity=1.0, round_=0):
        area = [x * S, y * S, (x + w) * S - 1, (y + h) * S - 1]
        self.shape(colour, lambda d: d.rounded_rectangle(area, round_ * S, fill=255), opacity)

    def icon(self, name, size, x, y):
        """Its middle at (x, y). Scaled with the colours multiplied: no dark seam."""
        src = np.asarray(Image.open(METAL / f"{name}.png").convert("RGBA")).astype(np.float32) / 255
        src[..., :3] *= src[..., 3:]
        parts = [np.asarray(Image.fromarray(src[..., i]).resize((size, size), Image.LANCZOS)) for i in range(4)]
        a = np.clip(parts[3], 0, 1)[..., None]
        rgb = np.clip(np.stack(parts[:3], -1) / np.maximum(a, 1e-3), 0, 1) * 255
        left, top = x - size // 2, y - size // 2
        cover, colour = np.zeros((*self.size[::-1], 1)), np.zeros((*self.size[::-1], 3))
        cover[top : top + size, left : left + size] = a
        colour[top : top + size, left : left + size] = rgb
        self.over(colour, cover)

    def picture(self):
        """Black is the display layer's key: there is none."""
        rgb = np.maximum(np.rint(self.rgb), 5)
        return Image.fromarray(np.concatenate([rgb, np.rint(self.a * 255)], -1).astype(np.uint8), "RGBA")


def page(name, title, mark, hero, rows, bar=None):
    """hero: (label, unit, icon, base). rows: (label, unit, icon), two or three."""
    s = Sheet()
    s.text(24, 42, title, WHITE, 500, 26, 0.3)
    for i in range(3):
        s.box(297 + 23 * i, 30, 18 if i == mark else 10, 5, AMBER if i == mark else MARK)
    s.box(24, 62, 336, 1, WHITE, 0.2)
    label, unit, icon, base = hero
    s.text(24, base - 91, label, AMBER, 500, 25)
    s.text(202, base - 1, unit, GREY, 500, 27)
    s.icon(icon, 96, 312, base - 45)
    first, step = (247, 78) if len(rows) == 3 else (285, 98)
    for i, (label, unit, icon) in enumerate(rows):
        top = first + step * i
        middle = top + (38 if len(rows) == 3 else 48)
        s.box(24, top - 1, 336, 1, WHITE, 0.2)
        s.icon(icon, 46, 44, middle)
        s.text(81, middle + 8, label, GREY, 500, 23)
        s.text(313, middle + 12, unit, GREY, 500, 22)
    if bar:
        top, height = bar
        for i in range(SEGMENTS):
            s.box(round(24 + PITCH * i), top, SEGMENT, height, UNLIT)
    s.picture().save(HERE / f"telemetry-{name}.png", optimize=True)


def notes():
    """Below each other, in the title's place: a flat tyre; beside the title: demo, engine off, no data (the last where there are four pages: less room)."""
    texts = ["Flat tyre", "Demo", "Engine off", "No car data", "No data"]
    all_ = Image.new("RGBA", (NOTE[0], len(texts) * NOTE[1]))
    for i, text in enumerate(texts):
        s = Sheet(*NOTE)
        if i == 0:
            # (the icon's amber would be lost on the red)
            s.icon("tyre", 40, 20, 20)
            s.box(50, 2, 128, 36, RED, round_=6)
            s.text(62, 28, text, WHITE, 700, 24)
        else:
            s.text(257, 27, text, GREY, 500, 17, right=True)
        all_.paste(s.picture(), (0, i * NOTE[1]))
    all_.save(HERE / "telemetry-note.png", optimize=True)


def timers(still):
    """The artwork's plate has the title, the marks, the icons, the lines and the unlit bar."""
    s = Sheet()
    plate = np.asarray(Image.open(still).convert("RGBA")).astype(float)
    assert plate.shape == (H, W, 4)
    s.rgb, s.a = plate[..., :3], plate[..., 3:] / 255
    s.text(24, 102, "0-100 km/h", AMBER, 500, 25)
    s.text(81, 293, "100-200", GREY, 500, 23)
    s.text(81, 371, "1/4 mile", GREY, 500, 23)
    s.picture().save(HERE / "telemetry-timers.png", optimize=True)
    # (width, height, base, weight, size, colour, at the right), below each other at the left
    note = lambda text, weight=500, colour=GREY: (text, 156, 28, 24, weight, 20, colour, True)
    words = [
        ("Timing", 238, 60, 46, 700, 60, WHITE, False),
        note("Ready"),
        note("Best", 700, AMBER),
        note("Not counted"),
        note("No car data"),
        ("s", 16, 18, 16, 500, 27, GREY, False),
        ("s", 14, 16, 14, 500, 22, GREY, False),
        ("Best 0-100", 135, 33, 24, 500, 23, GREY, False),
        ("Before", 135, 33, 24, 500, 23, GREY, False),
    ]
    sheet = Image.new("RGBA", (238, sum(w[2] for w in words)))
    top = 0
    for text, w, h, base, weight, size, colour, right in words:
        cell = Sheet(w, h)
        cell.text(w if right else 0, base, text, colour, weight, size, right=right)
        sheet.paste(cell.picture(), (0, top))
        top += h
    sheet.save(HERE / "telemetry-words.png", optimize=True)


def glyphs():
    """A row a size, "0123456789.-", each in a cell of a digit's width; the base is 2 above its end."""
    rows = [(96, 55, 72), (72, 41, 55), (46, 26, 36), (41, 23, 33)]
    sheet = Image.new("L", (12 * rows[0][1], sum(h for *_, h in rows)))
    top = 0
    for size, w, h in rows:
        f = font(700, size * S)
        widths = []
        for i, c in enumerate("0123456789.-"):
            cw = {".": round(w * 0.505), "-": round(w * 0.69)}.get(c, w)
            left, up, right, down = f.getbbox(c, anchor="ls")
            assert up >= -(h - 2) * S and down <= 2 * S, (c, size, up, down)
            big = Image.new("L", (cw * S, h * S))
            ImageDraw.Draw(big).text(((cw * S - f.getlength(c)) / 2, (h - 2) * S), c, font=f, fill=255, anchor="ls")
            sheet.paste(big.resize((cw, h), Image.BOX), (i * w, top))
            widths.append(cw)
        print(size, "top", top, "height", h, "digit", w, "point", widths[10], "minus", widths[11])
        top += h
    sheet.save(HERE / "telemetry-glyphs.png", optimize=True)
    print("sheet", sheet.size)


if __name__ == "__main__":
    DESIGN = Path(sys.argv[1])
    METAL = DESIGN / "telemetry/instruments/metal"
    page("engine", "Engine", 0, ("Coolant", "°C", "coolant", 229), [("Oil", "°C", "oil"), ("Battery", "V", "battery")])
    load = [("Power", "hp", "power"), ("Torque", "Nm", "torque"), ("Pedal", "%", "pedal")]
    page("flat", "Performance", 1, ("Boost (est.)", "psi", "flat", 193), load, (217, 10))
    page("rising", "Performance", 1, ("Boost (est.)", "psi", "rising", 193), load, (217, 10))
    page("power", "Performance", 1, ("Power", "hp", "power", 229), load[1:], (464, 6))
    page("trip", "Trip", 2, ("Range", "km", "range", 229), [("Fuel", "L", "fuel"), ("Outside", "°C", "outside")])
    timers(DESIGN / "drive-recorder/panel/ready-still.png")
    notes()
    glyphs()
