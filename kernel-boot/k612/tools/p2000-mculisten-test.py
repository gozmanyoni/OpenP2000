#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
"""Host test for the car-signal JSON lines of p2000-mculisten (no hardware).

    python3 -I p2000-mculisten-test.py [path/to/p2000-mculisten-host]

Without an argument the listener is compiled from ../../k419/tools/mculisten.c
with the host's cc. MCU frames are written to a pty; the listener forwards
JSON lines to a FIFO (keys=), which this test reads. Checks: reverse (13/13
bit 1) on change only, headlight on every status frame (unchanged behaviour),
steering and radar on change only, touch (13/20) press, move and release,
short payloads ignored, bad checksums ignored, and the whole last state
written to a reader that comes later or comes again. /dev/mem is not readable
on the host; the listener only warns.
"""
import json
import os
import pty
import select
import subprocess
import sys
import tempfile
import termios
import time

HERE = os.path.dirname(os.path.abspath(__file__))
failed = 0


def check(cond, what):
    global failed
    print(("ok   " if cond else "FAIL ") + what)
    if not cond:
        failed += 1


def frame(grp, cmd, payload, seq=0):
    f = bytes([0xFA, seq, grp, cmd, len(payload)]) + bytes(payload)
    x = 0
    for b in f:
        x ^= b
    return f + bytes([x, 0xAF])


def main():
    tool = sys.argv[1] if len(sys.argv) > 1 else None
    tmp = tempfile.mkdtemp(prefix="mculisten-test-")
    if not tool:
        tool = os.path.join(tmp, "p2000-mculisten-host")
        subprocess.check_call(["cc", "-O2", "-Wall", "-Wextra", "-Werror", "-o", tool,
                               os.path.join(HERE, "..", "..", "k419", "tools", "mculisten.c")])

    # the captured frames of research/reverse-camera.md, and the frame builder
    check(frame(0x13, 0x13, [0x0e], 0x4e).hex(" ") == "fa 4e 13 13 01 0e bb af", "builder: 13/13 0e matches the capture")
    check(frame(0x16, 0x11, [0, 0, 6], 0x8f).hex(" ") == "fa 8f 16 11 03 00 00 06 77 af", "builder: 16/11 matches the capture")
    check(frame(0x16, 0x10, [0, 0, 0, 0, 6, 6, 0, 0], 0x74).hex(" ") == "fa 74 16 10 08 00 00 00 00 06 06 00 00 80 af",
          "builder: 16/10 matches the capture")

    master, slave = pty.openpty()
    t = termios.tcgetattr(slave)
    t[3] &= ~termios.ECHO
    termios.tcsetattr(slave, termios.TCSANOW, t)
    fifo = os.path.join(tmp, "keys")
    os.mkfifo(fifo)
    rd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    p = subprocess.Popen([tool, os.ttyname(slave), "0", "keys=" + fifo],
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    time.sleep(0.5)

    buf = b""

    def feed(*frames):
        nonlocal buf
        for f in frames:
            os.write(master, f)
            time.sleep(0.15)
        end = time.time() + 0.4
        while time.time() < end:
            r, _, _ = select.select([rd], [], [], 0.05)
            if r:
                # the listener looks for a reader by opening the FIFO (and closing it) every
                # 0.25 s: on Linux select can report the last close and a read then find the
                # next look's writer and no data
                try:
                    buf += os.read(rd, 4096)
                except BlockingIOError:
                    pass
        lines = [json.loads(l) for l in buf.decode().splitlines()]
        buf = b""
        return lines

    S = lambda on: {"signal": "reverse", "on": on}
    H = lambda on: {"signal": "headlight", "on": on}
    # 0e = acc, bit2, reverse, no headlight; 0c = reverse off; 0f = reverse + headlight
    got = feed(frame(0x13, 0x13, [0x0e], 0x4e))
    check(got == [H(False), S(True)], "13/13 0e: headlight false, reverse true (%s)" % got)
    got = feed(frame(0x13, 0x13, [0x0e], 0x4f))
    check(got == [H(False)], "13/13 0e again: reverse not repeated (%s)" % got)
    got = feed(frame(0x13, 0x13, [0x0c]))
    check(got == [H(False), S(False)], "13/13 0c: reverse false (%s)" % got)
    got = feed(frame(0x13, 0x13, [0x0f]))
    check(got == [H(True), S(True)], "13/13 0f: headlight true, reverse true (%s)" % got)

    st = lambda side, step: {"signal": "steering", "side": side, "step": step}
    got = feed(frame(0x16, 0x11, [0, 0, 6], 0x8f))
    check(got == [st(0, 6)], "16/11 side 0 step 6 (%s)" % got)
    got = feed(frame(0x16, 0x11, [0, 0, 6], 0x90))
    check(got == [], "16/11 unchanged: nothing (%s)" % got)
    got = feed(frame(0x16, 0x11, [1, 0, 20]))
    check(got == [st(1, 20)], "16/11 side 1 step 20 (%s)" % got)
    got = feed(frame(0x16, 0x11, [1, 0, 0]))
    check(got == [st(1, 0)], "16/11 step 0 (%s)" % got)
    got = feed(frame(0x16, 0x11, [1, 0]))
    check(got == [], "16/11 short payload ignored (%s)" % got)

    rad = lambda d: {"signal": "radar", "d": d}
    got = feed(frame(0x16, 0x10, [0, 0, 0, 0, 6, 6, 0, 0], 0x74))
    check(got == [rad([0, 0, 0, 0, 6, 6, 0, 0])], "16/10 first report (%s)" % got)
    got = feed(frame(0x16, 0x10, [0, 0, 0, 0, 6, 6, 0, 0], 0x75))
    check(got == [], "16/10 unchanged: nothing (%s)" % got)
    got = feed(frame(0x16, 0x10, [0] * 8))
    check(got == [rad([0] * 8)], "16/10 all zero (%s)" % got)
    got = feed(frame(0x16, 0x10, [1, 2, 3, 4, 5, 6, 7, 255]))
    check(got == [rad([1, 2, 3, 4, 5, 6, 7, 255])], "16/10 raw bytes up to 255 (%s)" % got)
    got = feed(frame(0x16, 0x10, [1, 2, 3]))
    check(got == [], "16/10 short payload ignored (%s)" % got)

    # 13/20: state, x, y big-endian; 3 = released, without coordinates. Built from
    # the static analysis in docs/vendor-system/MCU.md, not captured on a unit.
    down = lambda x, y: {"signal": "touch", "pressed": True, "x": x, "y": y}
    up = {"signal": "touch", "pressed": False}
    got = feed(frame(0x13, 0x20, [0, 0, 0, 0, 0]))
    check(got == [], "13/20 all-zero announcement: nothing (%s)" % got)
    got = feed(frame(0x13, 0x20, [3, 0, 0, 0, 0]))
    check(got == [], "13/20 release without a press: nothing (%s)" % got)
    got = feed(frame(0x13, 0x20, [1, 0x7f, 0x80, 0xfe, 0x01]))
    check(got == [down(0x7f80, 0xfe01)], "13/20 press, 16-bit big-endian (%s)" % got)
    got = feed(frame(0x13, 0x20, [2, 0x7f, 0x80, 0xfe, 0x01]))
    check(got == [], "13/20 held at the same place: nothing (%s)" % got)
    got = feed(frame(0x13, 0x20, [2, 0, 0xff, 0xfe, 0x01]))
    check(got == [down(0xff, 0xfe01)], "13/20 move (%s)" % got)
    got = feed(frame(0x13, 0x20, [3, 0, 0, 0, 0]), frame(0x13, 0x20, [3, 0, 0, 0, 0]))
    check(got == [up], "13/20 release once (%s)" % got)
    got = feed(frame(0x13, 0x20, [1, 0, 0xff, 0xfe, 0x01]), frame(0x13, 0x20, [3, 0, 0, 0, 0]))
    check(got == [down(0xff, 0xfe01), up], "13/20 second tap at the same place (%s)" % got)
    got = feed(frame(0x13, 0x20, [1, 0, 1, 0]))
    check(got == [], "13/20 short payload ignored (%s)" % got)
    got = feed(frame(0x16, 0x04, [0, 15]))
    check(got == [], "16/04 panel profile: console only (%s)" % got)

    bad = bytearray(frame(0x16, 0x11, [0, 0, 9]))
    bad[-2] ^= 0xff
    got = feed(bytes(bad))
    check(got == [], "bad checksum ignored (%s)" % got)
    got = feed(frame(0x16, 0x11, [0, 0, 9]))
    check(got == [st(0, 9)], "stream recovers after a bad frame (%s)" % got)

    # A reader that comes later (the UI starts after the MCU's one 13/13 at its
    # start, car log 2026-12-22 run33) or again (a restarted UI) gets the whole
    # last state at once: headlight, steering, radar, then reverse.
    os.close(rd)
    for f in (frame(0x13, 0x13, [0x0c]), frame(0x13, 0x13, [0x0e]), frame(0x16, 0x11, [1, 0, 5])):
        os.write(master, f)
        time.sleep(0.15)
    time.sleep(0.3)
    snap = [H(False), st(1, 5), rad([1, 2, 3, 4, 5, 6, 7, 255]), S(True)]
    rd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    got = feed()
    check(got == snap, "late reader: the last state, reverse last (%s)" % got)
    got = feed(frame(0x13, 0x13, [0x0e]))
    check(got == [H(False)], "late reader: reverse not repeated after the state (%s)" % got)
    got = feed()
    check(got == [], "reader stays: nothing more (%s)" % got)
    os.close(rd)
    time.sleep(0.6)
    rd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    got = feed()
    check(got == snap, "reader again (UI restart in reverse): the state again (%s)" % got)

    p.terminate()
    out, _ = p.communicate(timeout=5)
    check(b"reader: state sent (reverse=1)" in out, "console logs the state sent to a new reader")
    check(b"radar" in out and b"steering" in out, "console decode still prints radar and steering")
    check(b"touch state=1 x=32640 y=65025" in out, "console decode prints touch")
    check(b"profile select 15" in out, "console decode prints the panel profile number")
    os.close(master)
    os.close(rd)
    print("%d failed" % failed)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
