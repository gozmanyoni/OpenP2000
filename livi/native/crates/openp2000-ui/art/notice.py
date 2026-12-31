#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yoni Gozman
# SPDX-License-Identifier: GPL-3.0-or-later
"""Rebuild notice-glyphs.png and notice-icon.png, 8-bit coverage, for the
banner in ../openp2000/notice.rs. Needs Pillow.

The glyphs: the printable ASCII characters from the space on, 32 to a row, in
cells of 28x36. The first pixel of a cell is no coverage but its advance.
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
FONT = HERE.parent.parent / "livi-ui" / "ui" / "fonts" / "Roboto-500.ttf"
CW, CH, BASE, S = 28, 36, 27, 8

f = ImageFont.truetype(str(FONT), 26)
sheet = Image.new("L", (32 * CW, 3 * CH))
for i in range(95):
    c = chr(32 + i)
    cell = Image.new("L", (CW, CH))
    d = ImageDraw.Draw(cell)
    left, up, right, down = d.textbbox((1, BASE), c, font=f, anchor="ls")
    advance = round(f.getlength(c))
    assert up > 0 and down <= CH and right <= CW and advance <= CW, (c, left, up, right, down)
    d.text((1, BASE), c, font=f, fill=255, anchor="ls")
    cell.putpixel((0, 0), advance)
    sheet.paste(cell, (i % 32 * CW, i // 32 * CH))
sheet.save(HERE / "notice-glyphs.png", optimize=True)

icon = Image.new("L", (40 * S, 40 * S))
d = ImageDraw.Draw(icon)
d.line([(20 * S, 6 * S), (35 * S, 33 * S), (5 * S, 33 * S), (20 * S, 6 * S), (35 * S, 33 * S)], fill=255, width=6 * S, joint="curve")
d.polygon([(20 * S, 6 * S), (35 * S, 33 * S), (5 * S, 33 * S)], fill=255)
d.rounded_rectangle([18.2 * S, 14 * S, 21.8 * S, 25 * S], 1.8 * S, fill=0)
d.ellipse([17.9 * S, 27.4 * S, 22.1 * S, 31.6 * S], fill=0)
icon.resize((40, 40), Image.LANCZOS).save(HERE / "notice-icon.png", optimize=True)
