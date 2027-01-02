#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yoni Gozman
# SPDX-License-Identifier: GPL-3.0-or-later
"""What each theme costs: the pixels drawn anew, and the time, for each step of the knob.

    python3 theme-cost.py BINARY [--width 1280 --height 480] [--rounds 20] [THEME ...]

BINARY is openp2000-ui for this machine, built with --release. The pixels are exact and the same on
the unit. The time is this machine's: good to compare themes, not to say how long the unit takes.
"""
import argparse
import json
import os
import statistics
import subprocess
import tempfile

# What is done: name, the keys to get there from Home, the keys of one round.
WALKS = [
    ("Home, a step", [], ["Right", "Left"]),
    ("Settings, a row", ["Right", "Right", "Right", "Right", "Right", "Right", "Enter", "Down", "Down"], ["Down", "Up"]),
    ("Media, a step", ["Right", "Enter", "Right"], ["Right", "Left"]),
    ("a page opened", ["Right", "Right", "Right", "Right", "Right", "Right"], ["Enter", "Home"]),
]


class Ui:
    def __init__(self, binary, theme, width, height, out):
        self.p = subprocess.Popen(
            [binary, "--car", "cic", "--width", str(width), "--height", str(height), "--output", out,
             "--interactive", "--partial-repaint"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
            env=dict(os.environ, OPENP2000_THEME=theme))
        self.answer()

    def answer(self):
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise SystemExit("the interface ended")
            if line.startswith("{"):
                return json.loads(line)

    def send(self, **message):
        self.p.stdin.write(json.dumps(message) + "\n")
        self.p.stdin.flush()
        return self.answer()

    def key(self, name):
        """One push or click, until nothing moves any more: pixels, microseconds, the largest frame."""
        frames = [self.send(key=name, pressed=True), self.send(key=name, pressed=False)]
        for _ in range(12):
            frames.append(self.send(advance_ms=33))
        times = [f.get("state", f)["frame_timing"] for f in frames]
        drawn = [t for t in times if t["rendered"]]
        return (sum(t["changed_pixels"] for t in drawn), sum(t["render_us"] for t in drawn),
                max((t["changed_pixels"] for t in drawn), default=0), len(drawn))

    def close(self):
        self.p.stdin.close()
        self.p.wait()


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("binary")
    a.add_argument("themes", nargs="*", default=["amber", "flat", "arc"])
    a.add_argument("--width", type=int, default=1280)
    a.add_argument("--height", type=int, default=480)
    a.add_argument("--rounds", type=int, default=20)
    a = a.parse_args()
    print(f"{'':18}{'theme':8}{'pixels':>9}{'of screen':>11}{'largest frame':>15}{'frames':>8}{'us':>8}")
    with tempfile.TemporaryDirectory() as out:
        for name, way, keys in WALKS:
            for theme in a.themes:
                ui = Ui(a.binary, theme, a.width, a.height, out)
                for key in way:
                    ui.key(key)
                seen = [ui.key(k) for _ in range(a.rounds) for k in keys][len(keys):]
                ui.close()
                pixels, us, most, frames = (statistics.median(s[i] for s in seen) for i in range(4))
                print(f"{name:18}{theme:8}{pixels:9.0f}{pixels / a.width / a.height:11.1%}{most:15.0f}{frames:8.0f}{us:8.0f}")


if __name__ == "__main__":
    main()
