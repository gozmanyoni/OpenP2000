#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
"""Host test: simulated MCU -> pty -> real listener -> UI (no hardware).

    python3 -I p2000-mcu-sim-test.py [--ui PATH/openp2000-ui]

Starts p2000-mcu-sim.py, which runs the real listener and ready tool. Checks:
nothing but the start-up messages without 13/59 (takes 12 s), the start-up
messages after it, every kind of event on its way through the listener, and
that a recording replays to the same lines. With --ui also that a tap at
400x240 changes the UI's picture and the Back button brings the old one back.
"""
import argparse
import concurrent.futures
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
SIM = os.path.join(HERE, "p2000-mcu-sim.py")
spec = importlib.util.spec_from_file_location("sim", SIM)
sim = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sim)
failed = 0


def check(cond, what):
    global failed
    print(("ok   " if cond else "FAIL ") + what, flush=True)
    if not cond:
        failed += 1


def until(cond, seconds=8.0):
    end = time.monotonic() + seconds
    while not cond() and time.monotonic() < end:
        time.sleep(0.03)
    return cond()


class Sim:
    """The simulated MCU; its output lines are collected in `lines`."""

    def __init__(self, *args):
        self.p = subprocess.Popen([sys.executable, "-I", SIM, *args], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.lines, self.said = [], []
        self.threads = [threading.Thread(target=self.follow, args=a, daemon=True)
                        for a in ((self.p.stdout, self.lines), (self.p.stderr, self.said))]
        for t in self.threads:
            t.start()

    @staticmethod
    def follow(pipe, into):
        for line in pipe:
            into.append(line.decode().rstrip("\n"))

    def tell(self, *events):
        for e in events:
            self.p.stdin.write((json.dumps(e) + "\n").encode())
        self.p.stdin.flush()

    def gives(self, events, want, what, wait=0.4):
        """The events give exactly these lines."""
        seen = len(self.lines)
        self.tell(*events)
        until(lambda: len(self.lines) >= seen + len(want), 3)
        time.sleep(wait)
        got = [json.loads(line) for line in self.lines[seen:]]
        check(got == want, what + ("" if got == want else ": got %s" % got))

    def close(self):
        self.p.stdin.close()
        code = self.p.wait(timeout=20)
        for t in self.threads:
            t.join()
        return code


def frames(log):
    """group/command and payload of each logged frame"""
    return [(f[2:4].hex("/"), f[5:-2].hex(" ")) for _, f in sim.recorded(log)] if os.path.exists(log) else []


def touch(x=None, y=None):
    return {"signal": "touch", "pressed": False} if x is None else {"signal": "touch", "pressed": True, "x": x, "y": y}


def key(name, pressed):
    return {"key": name, "pressed": pressed}


def signal(name, on):
    return {"signal": name, "on": on}


START = [("16/04", "00 0f"), ("13/13", "0c"), ("16/13", "00"), ("16/14", "00"), ("13/30", "00")]


def test_not_ready(tmp):
    log = os.path.join(tmp, "quiet.log")
    s = Sim("--no-ready", "--record", log)
    until(lambda: os.path.exists(log) and b"listening" in open(log, "rb").read())
    s.tell(touch(100, 100), touch(), key("Next", True), key("Next", False), signal("reverse", True), signal("reverse", False))
    time.sleep(1)
    check(frames(log) == [], "without 13/59: touch, keys and reverse send nothing")
    until(lambda: len(frames(log)) >= 5, 14)
    check(frames(log) == START, "without 13/59: the start-up messages come by themselves")
    check(s.close() == 0, "ends when its input closes")


def test_events(tmp):
    log = os.path.join(tmp, "events.log")
    s = Sim("--record", log)
    until(lambda: len(frames(log)) >= 6)
    check(frames(log) == [("13/32", sim.VERSION.hex(" "))] + START, "after the ready tool's 13/59: version, then the start-up messages")
    until(lambda: len(s.lines) >= 2)
    check([json.loads(l) for l in s.lines] == [signal("headlight", False), signal("reverse", False)], "the start-up status reaches the UI")

    s.gives([touch(32640, 65025)], [touch(32640, 65025)], "touch: press")
    s.gives([touch(32640, 65025)], [], "touch: held still, nothing")
    s.gives([touch(255, 0)], [touch(255, 0)], "touch: move")
    s.gives([touch()], [touch()], "touch: release")
    s.gives([touch()], [], "touch: release without a press, nothing")
    check([p[:2] for c, p in frames(log) if c == "13/20"] == ["01", "02", "02", "03"], "touch: states press, move, move, release")

    for name, ui, late in (("Left", "RotateLeft", 0), ("Right", "RotateRight", 0), ("Next", "Next", 0), ("Previous", "Previous", 0),
                           ("Voice", "Voice", 0), ("Enter", "Enter", 1), ("Back", "Back", 1)):
        both = [key(ui, True), key(ui, False)]
        s.gives([key(name, True)], [] if late else both, "key %s: pushed" % name, 0.1)
        s.gives([key(name, False)], both if late else [], "key %s: let go" % name, 0.1)
    s.gives([key("Home", True), key("Home", False)], [], "key Home: the PCM 3.0 has none")
    check(any("no button for Home" in l for l in s.said), "and it says so")

    s.gives([signal("headlight", True)], [signal("headlight", True)], "headlight on")
    s.gives([{"signal": "steering", "side": 1, "step": 20}, {"signal": "radar", "d": [0] * 8}], [], "steering and sensors: nothing while not reversing")
    s.gives([signal("reverse", True)], [signal("headlight", True), signal("reverse", True), {"signal": "steering", "side": 1, "step": 20},
                                        {"signal": "radar", "d": [0] * 8}], "reverse on, then steering and sensors")
    check(("16/16", "01") in frames(log), "reverse: the camera message is sent")
    s.gives([{"signal": "steering", "side": 0, "step": 6}], [{"signal": "steering", "side": 0, "step": 6}], "steering while reversing")
    s.gives([{"signal": "radar", "d": [0, 0, 0, 0, 6, 6, 0, 255]}], [{"signal": "radar", "d": [0, 0, 0, 0, 6, 6, 0, 255]}], "sensors while reversing")
    s.gives([signal("reverse", False), signal("headlight", False)], [signal("headlight", True), signal("reverse", False), signal("headlight", False)], "reverse and headlight off")
    s.p.stdin.write(b"no json\n[1]\n{\"signal\":\"touch\",\"pressed\":true}\n")
    s.gives([touch()], [], "bad input is ignored")
    s.gives([touch(1, 2), touch()], [touch(1, 2), touch()], "and what follows it is not")
    check(s.close() == 0, "ends when its input closes")
    return log, s.lines


def test_replay(tmp, log, lines):
    """what test_events recorded, and a log as the unit writes it"""
    again = os.path.join(tmp, "again.log")
    s = Sim("--replay", log, "--speed", "4", "--record", again)
    check(s.close() == 0, "replay: runs to its end with closed input")
    check(frames(again) == frames(log) and len(frames(log)) > 30, "replay: the same %d frames" % len(frames(log)))
    check(s.lines == lines, "replay: the same %d lines for the UI" % len(lines))
    unit = os.path.join(tmp, "unit.log")
    with open(unit, "w") as f:
        f.write("warning: GPIO bank 0 not readable; reverse input not watched\n    0.000 gpio5 reverse=off\n"
                "   12.345 rx 13/13 seq 4e: fa 4e 13 13 01 0e bb af  status acc=1 bit2=1 reverse=1 headlight=0\n"
                "   12.400 rx 16/11 seq 8f: fa 8f 16 11 03 00 00 06 77 af  steering\n   60.000 stats bytes=18 frames=2 bad=0 skipped=0\n")
    s = Sim("--replay", unit)
    check(s.close() == 0 and [json.loads(l) for l in s.lines] == [signal("headlight", False), signal("reverse", True),
          {"signal": "steering", "side": 0, "step": 6}], "replay: a log as the unit writes it")


def test_ui(tmp, ui):
    fb, state = os.path.join(tmp, "fb"), os.path.join(tmp, "ui")
    os.mkdir(state)
    s = Sim()
    env = dict(os.environ, LIVI_CORE_SOCKET=state + "/no-core.sock", OPENP2000_PROFILE="p2000", OPENP2000_SETUP="0", OPENP2000_MOTION="0",
               OPENP2000_SETUP_FILE=state + "/setup.conf", OPENP2000_UI_SETTINGS_FILE=state + "/ui.conf",
               OPENP2000_TOUCH_FILE=state + "/touch.conf", OPENP2000_TYRES_FILE=state + "/tyres.conf", OPENP2000_CAR_PICTURE_FILE=state + "/car-picture.conf", OPENP2000_THEME_FILE=state + "/theme.conf",
               OPENP2000_HOME_PICTURE_DIR=state, OPENP2000_TOUCH_CALIBRATE="0")
    u = subprocess.Popen([ui, "--car", "pcm30", "--width", "400", "--height", "240", "--core", "--core-wait", "0", "--no-headlight-night", "--exit-with-input",
                          "--raw-framebuffer", fb, "--output", state + "/out"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, env=env)

    def pump():
        done = 0
        while s.p.poll() is None:
            for line in s.lines[done:]:
                u.stdin.write((line + "\n").encode())
                u.stdin.flush()
                done += 1
            time.sleep(0.01)
        u.stdin.close()

    threading.Thread(target=pump, daemon=True).start()

    def picture():
        """The framebuffer once it has stopped changing."""
        last, since = None, time.monotonic()
        end = since + 10
        while time.monotonic() < end:
            now = open(fb, "rb").read() if os.path.exists(fb) else None
            if now != last:
                last, since = now, time.monotonic()
            elif now and time.monotonic() - since > 0.8:
                break
            time.sleep(0.05)
        return last

    until(lambda: len(s.lines) >= 2)
    home = picture()
    check(home is not None and len(home) == 400 * 240 * 4 and len(set(home)) > 20, "UI: it shows a picture")
    s.tell(touch(223 * 255, 223 * 255))
    time.sleep(0.1)
    s.tell(touch())
    page = picture()
    check(page != home, "UI: a tap on the Settings tile, through the real listener, opens another page")
    s.tell(key("Back", True), key("Back", False))
    check(picture() == home, "UI: the Back button leads to the first picture again")
    s.close()
    check(u.wait(timeout=10) == 0, "UI: ends with the simulated MCU")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--ui", help="LIVI's built openp2000-ui")
    args = p.parse_args()
    check(re.search(r"03:RotateLeft.*17:Voice", sim.unit_key_map()) is not None, "the key map is the one in the unit's init")
    with tempfile.TemporaryDirectory(prefix="mcu-sim-test-") as tmp:
        # Three units of their own, mostly waiting: side by side.
        with concurrent.futures.ThreadPoolExecutor() as pool:
            parts = [pool.submit(test_not_ready, tmp), pool.submit(lambda: test_replay(tmp, *test_events(tmp)))]
            if args.ui:
                parts.append(pool.submit(test_ui, tmp, os.path.abspath(args.ui)))
            else:
                print("skip UI: no --ui given")
            for part in parts:
                part.result()
    print("%d failed" % failed)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
