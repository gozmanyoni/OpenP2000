# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
"""kernel-boot/k612/cars: every car is complete, and its values reach the device trees."""
import re
import shutil
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path

K612 = Path(__file__).resolve().parents[1] / "kernel-boot" / "k612"
CARS = sorted(p.parent.name for p in K612.glob("cars/*/car.conf"))
CC = shutil.which("clang") or shutil.which("gcc") or shutil.which("cc")


def conf(car):
    lines = (K612 / "cars" / car / "car.conf").read_text().splitlines()
    return dict(l.split("=", 1) for l in lines if l.startswith("CAR_"))


def header(car):
    return subprocess.run(["sh", str(K612 / "cars/make-car-header.sh"), car], capture_output=True, text=True)


class Cars(unittest.TestCase):
    def test_every_car_is_complete(self):
        self.assertIn("cic", CARS)
        for car in CARS:
            with self.subTest(car):
                d = K612 / "cars" / car
                self.assertRegex((d / "BASE").read_text(), r"\A[0-9a-f]{64}\n\Z")
                self.assertRegex((d / "p2000-openmmi.conf").read_text(), r"(?m)^CP_INPUT=(knob|touch)$")
                self.assertEqual(re.findall(r"(?m)^(0x\w\w)=\d$", (d / "car-settings.conf").read_text()),
                                 ["0x83", "0x8A", "0x84", "0x87", "0x93", "0x94"])
                for line in (d / "car-settings.conf").read_text().splitlines():
                    self.assertLessEqual(len(line.encode()), 94, "p2000-mcu-ready would refuse the file: " + line)
                r = header(car)
                self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_splash_and_camera_fit_the_panel(self):
        for car in CARS:
            with self.subTest(car):
                c = conf(car)
                w, h = int(c["CAR_PANEL_W"]), int(c["CAR_PANEL_H"])
                splash = (K612 / c["CAR_SPLASH"]).read_bytes()
                self.assertEqual(splash[:8], b"OMS1" + struct.pack("<HH", w, h))
                self.assertLessEqual(len(splash), 32768)
                cw, ch, x, y = map(int, c["CAR_CAMERA"].split(","))
                self.assertTrue(16 <= cw <= w - x and 16 <= ch <= h - y)

    def test_a_bad_file_stops_the_header(self):
        good = (K612 / "cars/cic/car.conf").read_text()
        with tempfile.TemporaryDirectory() as t:
            shutil.copy(K612 / "cars/make-car-header.sh", t)
            (Path(t) / "x").mkdir()
            for bad in (good.replace("CAR_PANEL_W=1280\n", ""), good.replace("=1280", "=12 80"),
                        good.replace("=1280", "=wide"), good.replace("848,480,0,0", "848,480")):
                (Path(t) / "x/car.conf").write_text(bad)
                r = subprocess.run(["sh", t + "/make-car-header.sh", "x"], capture_output=True, text=True)
                self.assertNotEqual(r.returncode, 0)
                self.assertTrue(r.stderr)

    @unittest.skipUnless(CC, "no C preprocessor")
    def test_values_reach_the_device_tree(self):
        for car in CARS:
            with self.subTest(car), tempfile.TemporaryDirectory() as t:
                (Path(t) / "car.h").write_text(header(car).stdout)
                out = subprocess.run(
                    [CC, "-E", "-P", "-nostdinc", "-undef", "-x", "assembler-with-cpp", "-I", t, "-I", str(K612),
                     "-I", str(K612 / "install"), "-I", str(K612 / "nand"),
                     str(K612 / "install/ark1668-p2000-install-nand-mcutx.dts")],
                    check=True, capture_output=True, text=True).stdout
                out, c = re.sub(r"\s+", " ", out), conf(car)
                self.assertNotIn("CAR_", out)
                for prop, key in (("hactive", "PANEL_W"), ("vactive", "PANEL_H"), ("hfront-porch", "LCD_HFP"),
                                  ("hback-porch", "LCD_HBP"), ("hsync-len", "LCD_HSYNC"), ("vfront-porch", "LCD_VFP"),
                                  ("vback-porch", "LCD_VBP"), ("vsync-len", "LCD_VSYNC"), ("hsync-active", "LCD_HSYNC_HIGH")):
                    self.assertIn("%s = <%s>;" % (prop, c["CAR_" + key]), out)
                self.assertEqual("<0x054 " in out, int(c["CAR_LCD_CLKREG"], 0) != 0)


if __name__ == "__main__":
    unittest.main()
