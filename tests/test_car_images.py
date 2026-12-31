# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
"""release/car-images.py and release/CARS: which car's image is published where, and under which name."""
import hashlib
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NAMES = ("zImage", "rootfs.img", "update", "BUILDINFO", "packages.txt", "packages-source.txt")


class ReleaseCars(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        (self.dir / "release").mkdir()
        shutil.copy(ROOT / "release/car-images.py", self.dir / "release")
        self.cars("cic\tall\tBMW CIC\npcm30\tlatest\tPorsche PCM 3.0\n")
        self.packages, self.out = self.dir / "packages", self.dir / "cic-out"
        self.packages.mkdir()
        self.finished(self.out, "cic")

    def cars(self, text):
        (self.dir / "release/CARS").write_text("# car\treleases\tunit\n" + text)

    def finished(self, out, car):
        out.mkdir(parents=True, exist_ok=True)
        for f in NAMES:
            (out / f).write_text(f"{f} of {car}\n")
        (out / "BUILDINFO").write_text(f"OpenP2000 1.2.3-alpha\n\n[build]\ncar                 {car} (x)\n")
        (out / "SHA256SUMS").write_text("".join(
            f"{hashlib.sha256((out / f).read_bytes()).hexdigest()}  {f}\n" for f in NAMES))
        return out

    def run_tool(self, *args):
        return subprocess.run([sys.executable, "-I", str(self.dir / "release/car-images.py"), *map(str, args)],
                              capture_output=True, text=True)

    def test_an_image_with_own_pictures_is_not_packed(self):
        out = self.finished(self.dir / "own", "pcm30")
        info = (out / "BUILDINFO").read_text()
        (out / "BUILDINFO").write_text(info.replace("\n\n", "\nOWN PICTURES, NOT A RELEASE\n\n", 1))
        r = self.run_tool("pack", "pcm30", out, self.packages)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("own pictures", r.stderr)
        self.assertEqual(list(self.packages.iterdir()), [])

    def test_the_list_is_the_cars_there_are(self):
        lines = [l.split("\t") for l in (ROOT / "release/CARS").read_text().splitlines() if not l.startswith("#")]
        self.assertEqual(lines[0], ["cic", "all", "BMW CIC"])
        self.assertEqual(sorted(l[0] for l in lines),
                         sorted(p.parent.name for p in (ROOT / "kernel-boot/k612/cars").glob("*/car.conf")))
        self.assertTrue(all(len(l) == 3 and l[1] in ("all", "latest") for l in lines))

    def test_a_package_names_its_car(self):
        r = self.run_tool("pack", "pcm30", self.finished(self.dir / "o", "pcm30"), self.packages)
        self.assertEqual(r.returncode, 0, r.stderr)
        with zipfile.ZipFile(self.packages / "openp2000-1.2.3-alpha-pcm30.zip") as z:
            top = "openp2000-1.2.3-alpha-pcm30/"
            self.assertEqual(sorted(z.namelist()), sorted(top + f for f in NAMES + ("README.txt", "SHA256SUMS")))
            self.assertEqual(z.read(top + "zImage"), b"zImage of pcm30\n")
            self.assertIn(b"for the Porsche PCM 3.0 ONLY", z.read(top + "README.txt"))
            self.assertIn(b"Untested", z.read(top + "README.txt"))

    def test_another_cars_or_a_damaged_build_is_refused(self):
        r = self.run_tool("pack", "pcm30", self.out, self.packages)
        self.assertIn("was built for cic, not pcm30", r.stderr)
        o = self.finished(self.dir / "o", "pcm30")
        (o / "rootfs.img").write_text("damaged")
        self.assertIn("rootfs.img does not match", self.run_tool("pack", "pcm30", o, self.packages).stderr)
        self.assertEqual(list(self.packages.iterdir()), [])

    def test_publish(self):
        self.run_tool("pack", "pcm30", self.finished(self.dir / "o", "pcm30"), self.packages)
        before = (self.out / "SHA256SUMS").read_text()
        self.assertEqual(self.run_tool("publish", "versioned", self.packages, self.out).returncode, 0)
        self.assertEqual((self.out / "SHA256SUMS").read_text(), before)
        self.assertEqual(self.run_tool("publish", "rolling", self.packages, self.out).returncode, 0)
        name = "openp2000-1.2.3-alpha-pcm30.zip"
        digest = hashlib.sha256((self.out / name).read_bytes()).hexdigest()
        self.assertEqual((self.out / "SHA256SUMS").read_text(), before + f"{digest}  {name}\n")
        self.assertEqual((self.out / "zImage").read_text(), "zImage of cic\n")

    def test_a_missing_package(self):
        r = self.run_tool("publish", "rolling", self.packages, self.out)
        self.assertEqual((r.returncode, "::warning::" in r.stdout), (0, True))
        self.cars("cic\tall\tBMW CIC\npcm30\tall\tPorsche PCM 3.0\n")
        self.assertNotEqual(self.run_tool("publish", "versioned", self.packages, self.out).returncode, 0)

    def test_a_failed_build_holds_up_only_a_released_car(self):
        (self.dir / "release/build-release.sh").write_text('[ "$CAR" = pcm30 ] && exit 3\n')
        r = self.run_tool("build", self.packages)
        self.assertEqual((r.returncode, "::warning::" in r.stdout), (0, True), r.stderr)
        self.cars("cic\tall\tBMW CIC\npcm30\tall\tPorsche PCM 3.0\n")
        r = self.run_tool("build", self.packages)
        self.assertEqual((r.returncode, "::error::" in r.stdout), (1, True))


if __name__ == "__main__":
    unittest.main()
