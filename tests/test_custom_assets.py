# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
"""release/custom-assets.py: an owner's files go where the build reads them, or it says what is wrong."""
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
K612 = "kernel-boot/k612"
UI = "native/crates/livi-ui/ui/assets/local"


def png(width, height):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\0" + bytes((x % 256, y % 256, 90)[k] for x in range(width) for k in range(3)) if y < 20
                    else b"\0" * (3 * width + 1) for y in range(height))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


class OwnPictures(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.src, self.system, self.livi = self.dir / "own", self.dir / "system", self.dir / "livi"
        self.splash = self.system / K612 / "branding/local/splash.oms"
        (self.system / K612 / "branding").mkdir(parents=True)
        shutil.copytree(ROOT / K612 / "cars", self.system / K612 / "cars")
        for name in ("make-brand.py", "make-bootlogo.py"):
            shutil.copy(ROOT / K612 / "branding" / name, self.system / K612 / "branding")

    def install(self, car="pcm30", **files):
        shutil.rmtree(self.src, ignore_errors=True)
        for name, data in files.items():
            (self.src / name).parent.mkdir(parents=True, exist_ok=True)
            (self.src / name).write_bytes(data)
        return subprocess.run([sys.executable, "-I", str(ROOT / "release/custom-assets.py"), str(self.src), car,
                               str(self.system), str(self.livi)], capture_output=True, text=True)

    def installed(self):
        return sorted(p.relative_to(self.livi / UI).as_posix() for p in (self.livi / UI).rglob("*") if p.is_file())

    def test_a_few_files_are_enough(self):
        r = self.install(**{"My Font.ttf": b"\0\1\0\0", "icons/home.svg": b"<svg/>", "README.md": b"x", ".DS_Store": b"x"})
        self.assertEqual((r.returncode, r.stdout), (0, "My Font.ttf\nicons/home.svg\n"), r.stderr)
        self.assertEqual(self.installed(), ["My Font.ttf", "icons/home.svg"])
        self.assertFalse(self.splash.exists())

    def test_the_sports_car_has_two_sizes(self):
        for w, h in ((800, 372), (400, 186)):
            r = self.install(**{"home-summer.png": png(w, h), "home-winter.png": png(w, h)})
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_the_start_picture_has_the_size_of_the_car_s_panel(self):
        for car, w, h in (("cic", 1280, 480), ("pcm30", 400, 240)):
            with self.subTest(car):
                r = self.install(car, **{"splash.png": png(w, h)})
                self.assertEqual(r.returncode, 0, r.stderr)
                data = self.splash.read_bytes()
                self.assertEqual(data[:8], b"OMS1" + struct.pack("<HH", w, h))
                self.assertLessEqual(len(data), 32768)
                self.splash.unlink()
                r = self.install(car, **{"splash.png": png(w, h - 1)})
                self.assertIn("is %dx%d, not %dx%d" % (w, h - 1, w, h), r.stderr)

    def test_anything_wrong_stops_and_installs_nothing(self):
        good = {"icons/home.svg": b"<svg/>"}
        for files, says in (({}, "no files"), ({"splahs.png": png(400, 240)}, "not one of the names"),
                            ({"icons/house.svg": b"<svg/>"}, "not one of the names"),
                            ({"icons/usb.svg": b"\x89PNG"}, "not an SVG"), ({"a.ttf": b"OTTO"}, "not a TrueType font"),
                            ({"home-summer.png": png(400, 186)}, "home-winter.png missing"),
                            ({"home-summer.png": png(400, 180), "home-winter.png": png(400, 186)}, "is 400x180, not 800x372")):
            with self.subTest(says):
                r = self.install(**(dict(good, **files) if files else {}))
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(says, r.stderr)
                self.assertFalse(self.livi.exists() or self.splash.exists())

    def test_git_ignores_the_start_picture(self):
        r = subprocess.run(["git", "-C", str(ROOT), "check-ignore", "--no-index", "-v", K612 + "/branding/local/splash.oms"],
                           capture_output=True, text=True)
        self.assertTrue(r.stdout.startswith(".gitignore:"), r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()
