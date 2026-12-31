#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
"""Your own pictures, icons and font in an image you build for yourself (ASSETS=DIR of build-release.sh).

  custom-assets.py DIR CAR OPENP2000 LIVI

checks every file in DIR, then puts them where the build of these two source trees reads them, in
directories Git ignores. What DIR does not have stays OpenP2000's. Prints what it took, for BUILDINFO.
The names and sizes are in docs/BUILDING.md, "Your own pictures".
"""
import os
import re
import shutil
import struct
import subprocess
import sys

K612 = "kernel-boot/k612"
SPLASH = K612 + "/branding/local/splash.oms"
UI = "native/crates/livi-ui/ui/assets/local"
PICTURES = {"home-sedan.png": (650, 302), "home-summer.png": (800, 372), "home-winter.png": (800, 372),
            "carplay.png": (60, 60), "android-auto.png": (60, 60),
            "carplay-icon-120.png": (120, 120), "carplay-icon-180.png": (180, 180), "carplay-icon-256.png": (256, 256)}
# The size these had first; a picture that fills the 400x240 screen.
SMALL = {"home-summer.png": (400, 186), "home-winter.png": (400, 186)}
# What openp2000-ui/build.rs puts in place of LIVI's icons (LOCAL_ICONS, BAR_ICONS)
ICONS = """adjust airplay android arrow-head-down arrow-head-left arrow-head-right arrow-head-up bluetooth camera check
configurate coupe delete external folder globe home information lock logo-android-auto logo-apple-carplay microphone mobile
mobile-status music-note north-arrow pause phone play radar radio refresh reset return road skip-backward skip-forward
steering-wheel stopwatch switch theme tire trigger-finger usb usb-status video view volume-up wifi""".split()
# Each of these is used only if all of its files are there.
TOGETHER = (("home-summer.png", "home-winter.png"), ("carplay.png", "android-auto.png"),
            ("carplay-icon-120.png", "carplay-icon-180.png", "carplay-icon-256.png"),
            ("icons/logo-android-auto.svg", "icons/logo-apple-carplay.svg"))


def panel(openp2000, car):
    conf = open(os.path.join(openp2000, K612, "cars", car, "car.conf")).read()
    return tuple(int(re.search(r"(?m)^CAR_PANEL_%s=(\d+)$" % k, conf)[1]) for k in "WH")


def files_in(src):
    names = []
    for base, dirs, files in os.walk(src):
        dirs[:] = [d for d in dirs if not d.startswith(".")]
        names += [os.path.relpath(os.path.join(base, f), src).replace(os.sep, "/") for f in files if not f.startswith(".")]
    return sorted(n for n in names if "/" in n or not n.endswith((".md", ".txt")))


def problem(src, name, splash):
    """What is wrong with this file, or None."""
    data = open(os.path.join(src, name), "rb").read()
    if name == "theme.conf":
        return None if b"font-weight-" in data else "has no font-weight- line"
    if name.endswith(".ttf") and "/" not in name:
        return None if data[:4] == b"\0\1\0\0" else "is not a TrueType font"
    if name.startswith("icons/") and name.endswith(".svg") and name[6:-4] in ICONS:
        return None if b"<svg" in data[:1024] else "is not an SVG"
    size = splash if name == "splash.png" else PICTURES.get(name)
    if not size:
        return "is not one of the names"
    if data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        return "is not a PNG"
    got = struct.unpack(">II", data[16:24])
    return None if got in (size, SMALL.get(name)) else "is %dx%d, not %dx%d" % (got + size)


def main(argv):
    if len(argv) != 5:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    src, car, openp2000, livi = argv[1:]
    names = files_in(src) if os.path.isdir(src) else []
    if not names:
        sys.exit("custom-assets: no files in %s" % src)
    splash = panel(openp2000, car)
    bad = ["%s %s" % (n, p) for n in names if (p := problem(src, n, splash))]
    for group in TOGETHER:
        have = [n for n in group if n in names]
        if have and len(have) < len(group):
            bad.append("%s missing, needed with %s" % (" and ".join(n for n in group if n not in names), " and ".join(have)))
    if bad:
        sys.exit("custom-assets: %s\n  %s\n(docs/BUILDING.md, \"Your own pictures\")" % (src, "\n  ".join(bad)))
    for name in names:
        path = os.path.join(src, name)
        out = os.path.join(openp2000, SPLASH) if name == "splash.png" else os.path.join(livi, UI, name)
        os.makedirs(os.path.dirname(out), exist_ok=True)
        if name == "splash.png":
            tool = os.path.join(openp2000, K612, "branding/make-brand.py")
            if subprocess.run([sys.executable, "-I", tool, "png-to-oms", path, out], stdout=subprocess.DEVNULL).returncode:
                sys.exit("custom-assets: splash.png cannot be the start picture")
        else:
            shutil.copyfile(path, out)
        print(name)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
