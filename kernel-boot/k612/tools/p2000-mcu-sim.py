#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
"""Play the vehicle MCU of a PCM 3.0 unit on a simulated serial port (no hardware).

    python3 -I p2000-mcu-sim.py [--record FILE] [--no-ready]
    python3 -I p2000-mcu-sim.py --replay FILE [--speed N] [--record FILE]

It builds p2000-mculisten and p2000-mcu-ready with the host's cc, starts the
listener on a pty as the unit's init does (same key map) and sends 13/59 with
the ready tool. What the listener forwards to its FIFO comes out on stdout, so
stdout can be the input of the OpenP2000 UI:

    p2000-mcu-sim.py | openp2000_simulator --core ...

Stdin takes what happens in the car, one JSON object per line, in the form the
UI knows. Each becomes MCU frames and has to come back through the listener:

    {"signal":"touch","pressed":true,"x":0..65025,"y":0..65025}   finger down or moved
    {"signal":"touch","pressed":false}
    {"key":"Left","pressed":true}   Left/Right (the knob, one step), Enter, Back,
                                    Next, Previous, Voice; the PCM has no others
    {"signal":"headlight","on":true}
    {"signal":"reverse","on":true}
    {"signal":"steering","side":0,"step":0..20}
    {"signal":"radar","d":[8 raw bytes]}

It ends when stdin closes. --record keeps the listener's log, the format of the
unit's /var/log/mcu.log; --replay sends the frames of such a log at their
recorded times (--speed N: N times as fast), so recordings from a unit work
too. A replay sends nothing of its own: no start-up messages, no repeats.

NOT PROVEN on a unit. The frames and their timing are those of the vendor's PCM
3.x MCU firmware v3.3 run in an emulator, variant PCM 3.0 PDK, with the car
settings "aftermarket camera", guide lines and parking sensors on:
  - No touch and no key is sent before 13/59; without it the start-up messages
    come by themselves after 11 s.
  - The MCU sends a key's press and release together: Enter and Back when the
    button is let go, the others when it is pushed.
  - Not simulated: buttons that switch to the PCM's own picture, phone calls,
    and every other command to the MCU (it is read and ignored).
"""
import argparse
import heapq
import json
import os
import pty
import re
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tty

HERE = os.path.dirname(os.path.abspath(__file__))
READY = bytes.fromhex("fa00135902 0200b0af")
VERSION = b"\x11PCM3.0PDK241024B "
# UI name: 13/21 code, and whether the MCU reports it when the button is let go
KEYS = {"Left": (0x03, False), "Right": (0x04, False), "Enter": (0x05, True), "Back": (0x06, True),
        "Previous": (0x08, False), "Next": (0x09, False), "Voice": (0x17, False)}
LOG_LINE = re.compile(r"^\s*(\d+\.\d+) rx [0-9a-f]{2}/[0-9a-f]{2} seq [0-9a-f]{2}:((?: [0-9a-f]{2})+)(?:  |$)")


def say(text):
    print("mcu-sim: " + text, file=sys.stderr, flush=True)


def frame(grp, cmd, payload, seq=0):
    f = bytes([0xFA, seq, grp, cmd, len(payload)]) + bytes(payload)
    x = 0
    for b in f:
        x ^= b
    return f + bytes([x, 0xAF])


def recorded(path):
    """The frames of a listener log as (seconds, bytes)."""
    with open(path, errors="replace") as f:
        found = [LOG_LINE.match(line) for line in f]
    return [(float(m[1]), bytes.fromhex(m[2])) for m in found if m]


def unit_key_map():
    """The default map= of the unit's init, so the two cannot differ."""
    with open(os.path.join(HERE, "..", "initramfs", "init")) as f:
        return re.search(r"^\s*(map=[0-9a-f]{2}:\S+)$", f.read(), re.M)[1]


class Mcu:
    """What the MCU sends, and when. `send` takes a whole frame."""

    def __init__(self, send, talk=True):
        self.send_bytes = send
        self.seq = 0
        self.later = []  # heap of (time, order, action)
        self.order = 0
        self.ready = False
        self.finger = False
        self.headlight = self.reverse = False
        self.steering = [0, 0, 0]
        self.radar = [0] * 8
        self.heard = b""
        if talk:
            self.at(11.0, lambda: self.ready or self.announce(False))
            self.at(20.0, self.repeat)

    def at(self, seconds, action):
        self.order += 1
        heapq.heappush(self.later, (time.monotonic() + seconds, self.order, action))

    def due(self):
        """Do what is due; seconds until the next action, or None."""
        while self.later and self.later[0][0] <= time.monotonic():
            heapq.heappop(self.later)[2]()
        return max(0.0, self.later[0][0] - time.monotonic()) if self.later else None

    def send(self, grp, cmd, payload):
        self.send_bytes(frame(grp, cmd, payload, self.seq))
        self.seq = (self.seq + 1) & 0xFF

    def status(self):
        self.send(0x13, 0x13, [0x0C | self.reverse << 1 | self.headlight])

    def repeat(self):
        if self.ready:
            self.status()
        self.at(8.1, self.repeat)

    def announce(self, version):
        if version:
            self.send(0x13, 0x32, VERSION)
        self.send(0x16, 0x04, [0, 15])
        self.status()
        self.send(0x16, 0x13, [0])
        self.at(0.1, lambda: (self.send(0x16, 0x14, [0]), self.send(0x13, 0x30, [0])))

    def hear(self, data):
        """Bytes from our side: 13/59 opens touch, keys and reports."""
        self.heard = (self.heard + data)[-64:]
        if READY in self.heard:
            self.heard = b""
            self.ready = True
            self.announce(True)

    def camera_reports(self, first):
        """Steering and sensors, only while reversing: on changes, and the first."""
        if self.ready and self.reverse:
            if first != "radar":
                self.send(0x16, 0x11, self.steering)
            if first != "steering":
                self.send(0x16, 0x10, self.radar)

    def happens(self, event):
        """One line from stdin."""
        kind, pressed = event.get("signal"), bool(event.get("pressed"))
        on = bool(event.get("on"))
        if "key" in event:
            code, on_release = KEYS.get(event["key"], (None, False))
            if code is None:
                if pressed:
                    say("the PCM 3.0 has no button for %s" % event["key"])
            elif self.ready and pressed != on_release:
                self.send(0x13, 0x21, [1, code])
                self.send(0x13, 0x21, [3, code])
        elif kind == "touch":
            at = [b for axis in "xy" for b in int(event[axis]).to_bytes(2, "big")] if pressed else [0] * 4
            down, self.finger = self.finger, pressed
            if self.ready and (down or pressed):
                self.send(0x13, 0x20, [(2 if down else 1) if pressed else 3, *at])
        elif kind == "headlight":
            if self.headlight != on:
                self.headlight = on
                if self.ready:
                    self.status()
        elif kind == "reverse":
            if self.reverse != on:
                self.reverse = on
                if self.ready:
                    self.status()
                    if on:
                        self.at(0.4, lambda: self.reverse and self.send(0x16, 0x16, [1]))
                        self.at(0.6, lambda: self.camera_reports(None))
        elif kind == "steering":
            self.steering = [int(event["side"]), 0, int(event["step"])]
            self.camera_reports("steering")
        elif kind == "radar":
            distances = list(bytes(event["d"]))
            if len(distances) != 8:
                raise ValueError("radar needs 8 bytes")
            self.radar = distances
            self.camera_reports("radar")
        else:
            raise ValueError("unknown event")


def build(name, source, tmp):
    tool = os.path.join(tmp, name)
    subprocess.check_call(["cc", "-O2", "-o", tool, os.path.join(HERE, source)], stdout=sys.stderr)
    return tool


def run(args, tmp, children):
    frames = recorded(args.replay) if args.replay else []
    if args.replay and not frames:
        sys.exit("%s holds no frames of a listener log" % args.replay)
    listener = build("p2000-mculisten", "../../k419/tools/mculisten.c", tmp)
    ready = build("p2000-mcu-ready", "p2000-mcu-ready.c", tmp)

    # The slave stays open here: the port is there before and after the tools.
    master, slave = pty.openpty()
    tty.setraw(slave)
    port = os.ttyname(slave)
    fifo = os.path.join(tmp, "keys")
    os.mkfifo(fifo)
    lines = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    # a writer of its own, or the FIFO would read as closed between two lines
    keep = os.open(fifo, os.O_WRONLY)

    log = os.path.abspath(args.record) if args.record else os.path.join(tmp, "mcu.log")
    with open(log, "wb") as out:
        children.append(subprocess.Popen([listener, port, "0", "keys=" + fifo, unit_key_map()],
                                         stdin=subprocess.DEVNULL, stdout=out, stderr=out))
    end = time.monotonic() + 10
    while b"listening on" not in open(log, "rb").read():
        if children[0].poll() is not None or time.monotonic() > end:
            sys.exit("the listener did not start: %s" % open(log).read())
        time.sleep(0.02)

    mcu = Mcu(lambda f: os.write(master, f), talk=not args.replay)
    for when, data in frames:
        mcu.at((when - frames[0][0]) / args.speed, lambda data=data: os.write(master, data))
    if frames:
        mcu.at((frames[-1][0] - frames[0][0]) / args.speed, lambda: say("replay done, %d frames" % len(frames)))
    elif not args.no_ready:
        children.append(subprocess.Popen([ready, "--send", "--tty", port],
                                         stdin=subprocess.DEVNULL, stdout=sys.stderr))

    typed, stdin_open, closing = b"", True, None
    while True:
        wait = mcu.due()
        if not stdin_open and closing is None and not (frames and mcu.later):
            closing = time.monotonic() + 0.3  # what is on its way still comes out
        if closing is not None and time.monotonic() >= closing:
            return
        wait = 0.1 if closing is not None or wait is None else min(wait, 1.0)
        for fd in select.select([master, lines] + [0] * stdin_open, [], [], wait)[0]:
            data = os.read(fd, 4096)
            if fd == master:
                if not frames:
                    mcu.hear(data)
            elif fd == lines:
                sys.stdout.buffer.write(data)
                sys.stdout.buffer.flush()
            elif not data:
                stdin_open = False
            else:
                *whole, typed = (typed + data).split(b"\n")
                for line in filter(None, map(bytes.strip, whole)):
                    if frames:
                        continue  # the recording is all there is
                    try:
                        mcu.happens(json.loads(line))
                    except (ValueError, KeyError, TypeError, AttributeError, OverflowError) as e:
                        say("ignored %s: %s" % (line.decode(errors="replace"), e))
        if children[0].poll() is not None:
            sys.exit("the listener ended")


def main():
    p = argparse.ArgumentParser(description="Play the PCM 3.0's MCU on a simulated serial port; "
                                            "see the head of this file.")
    p.add_argument("--record", metavar="FILE", help="keep the listener's log there")
    p.add_argument("--replay", metavar="FILE", help="send the frames of a listener log")
    p.add_argument("--speed", type=float, default=1.0, help="replay N times as fast")
    p.add_argument("--no-ready", action="store_true", help="do not send 13/59")
    args = p.parse_args()
    if args.speed <= 0:
        p.error("--speed must be above 0")
    if args.record and args.replay and os.path.realpath(args.record) == os.path.realpath(args.replay):
        p.error("--record would overwrite the recording that is replayed")
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    tmp = tempfile.mkdtemp(prefix="p2000-mcu-sim-")
    children = []
    try:
        run(args, tmp, children)
    except (KeyboardInterrupt, BrokenPipeError):
        # stdout's reader is gone: nothing left to flush into it
        os.dup2(os.open(os.devnull, os.O_WRONLY), 1)
    finally:
        # a listener without its port would spin, so it never outlives this
        for child in children:
            if child.poll() is None:
                child.terminate()
            child.wait()
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
