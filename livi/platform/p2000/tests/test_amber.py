"""Headless checks. Set AMBER_SIM to a native simulator or a QEMU command."""
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import struct
import subprocess
import tempfile
import unittest

UI = Path(__file__).resolve().parents[3] / "native/crates/livi-ui"
SIM = os.environ.get("AMBER_SIM")


class Resources(unittest.TestCase):
    def test_sources(self):
        for path in (UI / "ui").rglob("*.slint"):
            for name in re.findall(r'@image-url\("([^"]+)"\)', path.read_text()):
                self.assertTrue((path.parent / name).is_file(), (path, name))

    def test_artwork_inventory(self):
        folder = UI / "ui/assets/amber"
        artwork = set(folder.glob("*.png"))
        used = set()
        for path in (UI / "ui").rglob("*.slint"):
            for asset in re.findall(r'@image-url\("([^"]+)"\)', path.read_text()):
                target = (path.parent / asset).resolve()
                if target.parent == folder:
                    used.add(target)
        self.assertEqual(used, artwork)
        self.assertEqual(len(artwork), 21)
        for img in artwork:
            header = img.read_bytes()[:24]
            self.assertEqual(header[:8], b"\x89PNG\r\n\x1a\n")
            width, height = struct.unpack_from(">II", header, 16)
            self.assertTrue(0 < width <= 768 and 0 < height <= 480, img)

    def test_camera_choices_have_art(self):
        settings = UI.parent / "livi-ui-model/src/settings/openp2000"
        car = (settings / "car_setting.rs").read_text()
        choices = re.findall(r'label: "([^"]+)",\s+choices: &\[', car)
        self.assertEqual(len(choices), 6)
        routing = (UI / "ui/openp2000/amber.slint").read_text()
        for label in choices + ["Phone Appearance", "Driving side", "Music volume",
                                "Call volume", "Navigation volume", "Voice assistant volume"]:
            self.assertIn(f'page == "{label}" ? @image-url', routing)

    def test_baked_assets(self):
        baked = UI.parent / "openp2000-ui/art"
        for line in (baked / "svg-sources.sha256").read_text().splitlines():
            digest, name = line.split()
            self.assertEqual(hashlib.sha256((UI / name).read_bytes()).hexdigest(), digest)
        for name, size in [("emblem", 36)]:
            data = (baked / f"svg-{name}.omart").read_bytes()
            self.assertEqual(struct.unpack_from("<4sII", data), (b"OMA1", size, size))

    def test_native_ridge(self):
        png = (UI / "ui/assets/ridge.png").read_bytes()
        self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")
        self.assertEqual(struct.unpack_from(">II", png, 16), (768, 320))


@unittest.skipUnless(SIM, "requires AMBER_SIM")
class Frames(unittest.TestCase):
    def render(self, motion, full, accent="amber"):
        with tempfile.TemporaryDirectory() as out:
            raw = Path(out) / "display.bgra"
            args = shlex.split(SIM) + ["--interactive", "--width", "1280", "--height", "480",
                                       "--output", out, "--raw-framebuffer", str(raw)]
            if full:
                args.append("--full-repaint")
            events = [{"advance_ms": 200}, {"key": "Right"}, {"key": "Right", "pressed": False},
                      {"advance_ms": 160}, {"advance_ms": 160}, {"key": "Left"},
                      {"key": "Left", "pressed": False}, {"advance_ms": 160}]
            frames = []
            env = dict(os.environ, OPENP2000_SETUP="0", OPENP2000_MOTION=str(int(motion)), OPENP2000_ACCENT=accent)
            with subprocess.Popen(args, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  text=True) as proc:
                try:
                    self.assertTrue(json.loads(proc.stdout.readline())["ready"])
                    for event in events:
                        print(json.dumps(event), file=proc.stdin, flush=True)
                        reply = json.loads(proc.stdout.readline())
                        self.assertTrue(reply["ok"], reply)
                        frames.append((reply["state"]["focus_index"], raw.read_bytes()))
                    print('{"action":"quit"}', file=proc.stdin, flush=True)
                    self.assertEqual(proc.wait(timeout=10), 0)
                finally:
                    if proc.poll() is None:
                        proc.kill()
            self.assertEqual([f[0] for f in frames], [0, 1, 1, 1, 1, 0, 0, 0])
            return [hashlib.sha256(f[1]).digest() for f in frames]

    def test_animation_and_dirty_regions(self):
        moving = self.render(True, False)
        self.assertEqual(moving, self.render(True, True))
        self.assertNotEqual(moving[2], moving[3])
        self.assertEqual(moving[3], moving[4])
        self.assertEqual(moving[0], moving[-1])
        still = self.render(False, False)
        self.assertEqual(still[1], still[3])
        self.assertEqual(still[3], moving[3])
        self.assertNotEqual(still[0], self.render(False, False, "ice")[0])
