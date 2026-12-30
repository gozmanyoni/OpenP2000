#!/usr/bin/env python3
"""Rebuild the pre-scaled artwork used by the P2000 framebuffer example.

Pure Python 3 (zlib only), deterministic.  Run from anywhere:

    python3 native/crates/livi-ui/examples/p2000-art/prescale.py [--check]

Each source PNG in ../../ui/assets is resampled with a Lanczos-3 filter, in
premultiplied alpha (no dark/light fringes at transparent edges), to the size
the home/settings pages draw it at on the fixed 1280x480 screen (Ui.nbt-scale
0.8, home page 1280x430):

  id6-globe  tile width*0.79 = 267.97 px square         -> 268x268
  id6-gear   tile width*0.62 = 210.3 px square          -> 210x210

(The settings preview draws the gear smaller, 143 px.)  Each size is written
twice: the viewable PNG, and the `.omart` file the example embeds (premultiplied
RGBA8 behind a 16 byte header, so that the unit does no PNG inflate and no
per-pixel pass at start-up).  `--check` only verifies that the checked-in files
match the output and the recorded source hashes.
"""
import hashlib, math, struct, sys, zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
ASSETS = HERE.parent.parent / "ui" / "assets"
# name: (source, source sha256, width, height)
JOBS = {
    "id6-globe": ("id6-globe.png", "2b8c8613571d4eae017678a120e2fc8c152f856822d8f57086faecb3b2f0bf81", 268, 268),
    "id6-gear": ("id6-gear.png", "fa3dfb581e426122b4143eb623ebf605b81563d510326f590855714493072406", 210, 210),
}


def read_png(data):
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    pos, idat, hdr = 8, [], None
    while pos < len(data):
        n, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        pos += 12 + n
        if kind == b"IHDR":
            hdr = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat.append(body)
    w, h, depth, ctype, _, _, interlace = hdr
    assert (depth, ctype, interlace) == (8, 6, 0), "need 8-bit RGBA, non-interlaced"
    raw = zlib.decompress(b"".join(idat))
    stride, bpp = w * 4, 4
    out = bytearray(h * stride)
    prev = bytearray(stride)
    for y in range(h):
        f = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        if f == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 255
        elif f == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 255
        elif f == 3:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((a + prev[i]) >> 1)) & 255
        elif f == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 255
        out[y * stride:(y + 1) * stride] = line
        prev = line
    return w, h, out


def write_png(path, w, h, rgba):
    def chunk(kind, body):
        c = struct.pack(">I", len(body)) + kind + body
        return c + struct.pack(">I", zlib.crc32(kind + body))
    raw = b"".join(b"\x00" + bytes(rgba[y * w * 4:(y + 1) * w * 4]) for y in range(h))
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))
    return png


def omart(w, h, rgba):
    """The run-time file: the pixels the example used to get by decoding the PNG
    and premultiplying (c * a + 127) // 255, laid out as documented in
    openp2000_simulator.rs (`OMA1`, width, height, format 1 = RGBA8 premultiplied, box width, box
    height, zero padding to 64 bytes, then the pixels)."""
    out = bytearray(struct.pack("<4sIIIII", b"OMA1", w, h, 1, w, h)).ljust(64, b"\0")
    for i in range(w * h):
        r, g, b, a = rgba[i * 4:i * 4 + 4]
        out += bytes(((r * a + 127) // 255, (g * a + 127) // 255, (b * a + 127) // 255, a))
    return bytes(out)


def lanczos(x, a=3):
    if x == 0:
        return 1.0
    if abs(x) >= a:
        return 0.0
    px = math.pi * x
    return a * math.sin(px) * math.sin(px / a) / (px * px)


def taps(src, dst):
    """Per output sample: (first source index, normalised weights)."""
    scale = src / dst
    support = 3 * max(scale, 1.0)
    out = []
    for o in range(dst):
        centre = (o + 0.5) * scale
        lo = max(0, int(math.floor(centre - support + 0.5)))
        hi = min(src, int(math.floor(centre + support + 0.5)))
        ws = [lanczos((i + 0.5 - centre) / max(scale, 1.0)) for i in range(lo, hi)]
        total = sum(ws)
        out.append((lo, [w / total for w in ws]))
    return out


def resize(w, h, rgba, nw, nh):
    # premultiplied float planes, one list per channel
    n = w * h
    planes = [[0.0] * n for _ in range(4)]
    for i in range(n):
        a = rgba[i * 4 + 3]
        planes[3][i] = a / 255.0
        for c in range(3):
            planes[c][i] = rgba[i * 4 + c] / 255.0 * (a / 255.0)
    xt, yt = taps(w, nw), taps(h, nh)
    tmp = [[0.0] * (nw * h) for _ in range(4)]  # horizontal pass
    for c in range(4):
        src, dst = planes[c], tmp[c]
        for y in range(h):
            base = y * w
            for x, (lo, ws) in enumerate(xt):
                dst[y * nw + x] = sum(v * k for v, k in zip(src[base + lo:base + lo + len(ws)], ws))
    out = bytearray(nw * nh * 4)
    for c in range(4):
        col = tmp[c]
        for y, (lo, ws) in enumerate(yt):
            for x in range(nw):
                col_vals = col[lo * nw + x:(lo + len(ws)) * nw + x:nw]
                planes_val = sum(v * k for v, k in zip(col_vals, ws))
                out[(y * nw + x) * 4 + c] = min(255, max(0, round(planes_val * 255)))
    # un-premultiply to straight RGBA for the PNG file
    for i in range(nw * nh):
        a = out[i * 4 + 3]
        if a == 0:
            out[i * 4:i * 4 + 3] = b"\x00\x00\x00"
        elif a < 255:
            for c in range(3):
                out[i * 4 + c] = min(255, (out[i * 4 + c] * 255 + a // 2) // a)
    return out


def main():
    check = "--check" in sys.argv
    ok = True
    for name, (src, sha, nw, nh) in JOBS.items():
        data = (ASSETS / src).read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        if digest != sha:
            print(f"{src}: source changed ({digest}); update the pinned hash and regenerate")
            ok = False
            continue
        target = HERE / f"{name}-{nw}x{nh}.png"
        w, h, rgba = read_png(data)
        assert nw * h == nh * w, f"{src}: aspect ratio would change"
        scaled = resize(w, h, rgba, nw, nh)
        png = write_png(target, nw, nh, scaled)
        raw = omart(nw, nh, scaled)
        raw_target = target.with_suffix(".omart")
        if check:
            for path, expected in ((target, png), (raw_target, raw)):
                same = path.exists() and path.read_bytes() == expected
                print(f"{path.name}: {'ok' if same else 'DIFFERS'}")
                ok &= same
        else:
            target.write_bytes(png)
            raw_target.write_bytes(raw)
            print(f"{src} {w}x{h} ({len(data)} B) -> {target.name} {nw}x{nh} ({len(png)} B), {raw_target.name} ({len(raw)} B)")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
