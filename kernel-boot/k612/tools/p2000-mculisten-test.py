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

    # 16/41: what the modified MCU application can do (format 2 of the openp2000-mcu project)
    MCU = {"signal": "mcu", "format": 2, "minor": 3, "build": 260, "slots": 32, "flags": 263, "platform": "bmw-cic"}
    hello = lambda name=b"bmw-cic", form=2: frame(0x16, 0x41, bytes([form, 3, 1, 4, 32, 2, 1, 7]) + name)
    got = feed(frame(0x16, 0x41, []))
    check(got == [], "16/41 with nothing in it: nothing (%s)" % got)
    got = feed(frame(0x16, 0x41, [1, 5, 255, 0]), hello(form=3), frame(0x16, 0x41, [2, 0, 0]))
    check(got == [{"signal": "mcu", "format": n} for n in (1, 3, 2)], "16/41 of another format, or too short: its number only (%s)" % got)
    got = feed(hello(b'a"\\\n{B' + b"x" * 40))
    check(got == [{**MCU, "platform": "a" + "x" * 23}], "16/41: only plain letters of the name, 24 at most (%s)" % got)
    got = feed(hello())
    check(got == [MCU], "16/41: format, build, slots and platform (%s)" % got)

    # 16/45: which camera shows, when it changes
    cam = lambda *b: frame(0x16, 0x45, bytes(b))
    CAM = lambda *v: {"signal": "camera", **dict(zip(("shown", "own", "round", "gear"), v))}
    got = feed(cam(2, 1, 1, 1, 1), cam(2, 1, 1, 1, 1), cam(2, 2, 1, 1, 1), cam(2, 2, 0, 255, 2))
    check(got == [CAM(1, 1, 1, 1), CAM(2, 1, 1, 1), CAM(2, 0, 255, 2)], "16/45: the camera, when it changes (%s)" % got)
    got = feed(cam(1, 0, 0, 1, 0), cam(2, 0, 0, 1), cam(2, 0, 0, 1, 0, 0), frame(0x16, 0x45, []))
    check(got == [], "16/45 of another format or length: nothing (%s)" % got)
    got = feed(hello(), cam(2, 2, 0, 255, 2))
    check(got == [MCU, CAM(2, 0, 255, 2)], "16/45 after a new 16/41: told again (%s)" % got)
    got = feed(hello())

    # 16/42: messages of the car, passed on as they are
    CIC, LONG = 1 << 29, 1 << 31
    can = lambda i, age, d, bus=0, **k: {"signal": "can", "bus": bus, "id": i, **k, "age": age, "d": list(bytes.fromhex(d))}
    entry = lambda key, age, d: key.to_bytes(4, "big") + bytes([age, len(d) // 2]) + bytes.fromhex(d)
    msg = lambda *e, form=2: frame(0x16, 0x42, bytes([form]) + b"".join(e))
    got = feed(msg(entry(0x31d, 4, "01fe")), msg(entry(0x31d, 5, "01fe")), msg(entry(0x31d, 0, "00fe")))
    check(got == [can(0x31d, 4, "01fe"), can(0x31d, 5, "01fe"), can(0x31d, 0, "00fe")], "16/42: every message, every time (%s)" % got)
    where = "deadbeefcafef00d"
    long = 0x1fffffff
    got = feed(msg(entry(CIC | 0x34a, 0, where), entry(LONG | 3 << 29 | long, 255, "ff" * 8), entry(0x7ff, 1, ""), entry(0x336, 2, "11a400fefffeff")))
    check(got == [can(0x34a, 0, where, 1), can(long, 255, "ff" * 8, 3, ext=True), can(0x7ff, 1, ""), can(0x336, 2, "11a400fefffeff")],
          "16/42: four in one frame, other buses, a long id, no bytes (%s)" % got)
    got = feed(msg(entry(0x31d, 1, "01fe"), form=1), frame(0x16, 0x42, []), msg(entry(0x31d, 1, "01fe")[:-1]), frame(0x16, 0x42, [2, 0, 0, 3]), msg())
    check(got == [], "16/42 of another format, empty or cut off: ignored (%s)" % got)
    got = feed(msg(entry(0x31d, 1, "01fe"), entry(0x31d, 1, "01fe")[:5] + b"\x09" + bytes(9)))
    check(got == [can(0x31d, 1, "01fe")], "16/42: what is whole before what is not (%s)" % got)
    for n in range(12):
        os.write(master, msg(entry(0x0aa, 0, "%02x" % n * 8)))
        time.sleep(0.02)
    got = feed()
    check(got == [can(0x0aa, 0, "%02x" % n * 8) for n in range(12)], "16/42: none lost in a row (%d)" % len(got))

    # 16/44: a unit's fault codes, for the UI to put together
    part = [[8, 0x10, 10, 0x58, 3, 0x27, 0x9e, 0x24], [6, 0x21, 0x27, 0xa7, 0x24, 0x29, 0, 0]]
    faults = lambda unit, job, result, *parts: {"signal": "faults", "unit": unit, "job": job, "result": result, "parts": list(parts)}
    fault = lambda *head, parts=(): frame(0x16, 0x44, bytes(head) + b"".join(map(bytes, parts)))
    got = feed(fault(2, 0x12, 1, 0), fault(2, 0x12, 1, 0, parts=part), fault(2, 0x01, 2, 1), fault(2, 0x72, 1, 0, parts=[[255] * 8] * 6))
    check(got == [faults(0x12, 1, 0), faults(0x12, 1, 0, *part), faults(1, 2, 1), faults(0x72, 1, 0, *[[255] * 8] * 6)], "16/44: result and parts (%s)" % got)
    got = feed(fault(1, 0x12, 1, 0), fault(2, 0x12, 1), fault(2, 0x12, 1, 0, 9), fault(2, 0x12, 1, 0, parts=[[1] * 8] * 7), frame(0x16, 0x44, []))
    check(got == [], "16/44 of another format, or not whole: ignored (%s)" % got)

    bad = bytearray(frame(0x16, 0x11, [0, 0, 9]))
    bad[-2] ^= 0xff
    got = feed(bytes(bad))
    check(got == [], "bad checksum ignored (%s)" % got)
    got = feed(frame(0x16, 0x11, [0, 0, 9]))
    check(got == [st(0, 9)], "stream recovers after a bad frame (%s)" % got)

    # the front or side camera: 16/16 00 starts it, 13/13 as it was ends it
    C = lambda on: {"signal": "othercam", "on": on}
    rear, other, status = (lambda: frame(0x16, 0x16, [1])), (lambda: frame(0x16, 0x16, [0])), (lambda b: frame(0x13, 0x13, [b]))
    feed(status(0x0e))
    check(feed(rear()) == [], "16/16 01: the rear camera is told by 13/13")
    got = feed(status(0x0c), other())
    check(got == [H(False), S(False), C(True)], "reverse to drive: the front camera (%s)" % got)
    got = feed(other())
    check(got == [], "16/16 00 again: not repeated (%s)" % got)
    got = feed(status(0x0d))
    check(got == [H(True)], "lamps on meanwhile: it stays (%s)" % got)
    got = feed(status(0x0d))
    check(got == [H(True), C(False)], "13/13 as it was: its end (%s)" % got)
    got = feed(other(), status(0x0f))
    check(got == [C(True), H(True), C(False), S(True)], "reverse ends it (%s)" % got)
    got = feed(other(), rear())
    check(got == [C(True), C(False)], "so does the rear camera (%s)" % got)
    got = feed(other())
    time.sleep(12.5)
    got += feed()
    check(got == [C(True), C(False)], "an end that was missed: 12 s (%s)" % got)
    got = feed(status(0x0e), status(0x0c), frame(0x16, 0x16, []))
    check(got == [H(False), H(False), S(False)], "no payload: nothing (%s)" % got)

    # A reader that comes later (the UI starts after the MCU's one 13/13 at its
    # start, car log 2026-12-22 run33) or again (a restarted UI) gets the whole
    # last state at once: headlight, steering, radar, then reverse.
    os.close(rd)
    for f in (frame(0x13, 0x13, [0x0c]), frame(0x13, 0x13, [0x0e]), frame(0x16, 0x11, [1, 0, 5])):
        os.write(master, f)
        time.sleep(0.15)
    time.sleep(0.3)
    snap = [MCU, H(False), st(1, 5), rad([1, 2, 3, 4, 5, 6, 7, 255]), S(True)]
    rd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    got = feed()
    check(got == snap, "late reader: the last state, the MCU's abilities first, reverse last (%s)" % got)
    got = feed(frame(0x13, 0x13, [0x0e]))
    check(got == [H(False)], "late reader: reverse not repeated after the state (%s)" % got)
    got = feed()
    check(got == [], "reader stays: nothing more (%s)" % got)
    os.close(rd)
    time.sleep(0.6)
    rd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    got = feed()
    check(got == snap, "reader again (UI restart in reverse): the state again (%s)" % got)
    got = feed(status(0x0c), other())
    os.close(rd)
    time.sleep(0.6)
    rd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    got = feed()
    check(got == snap[:-1] + [S(False), C(True)], "a reader during the front camera's view hears of it (%s)" % got)
    feed(cam(2, 2, 0, 3, 2))
    os.close(rd)
    time.sleep(0.6)
    rd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
    got = feed()
    check(got == snap[:-1] + [S(False), C(True), CAM(2, 0, 3, 2)], "a reader that comes later hears which camera shows, last (%s)" % got)

    p.terminate()
    out, _ = p.communicate(timeout=5)
    check(b"reader: state sent (reverse=1)" in out, "console logs the state sent to a new reader")
    check(b"radar" in out and b"steering" in out, "console decode still prints radar and steering")
    check(b"touch state=1 x=32640 y=65025" in out, "console decode prints touch")
    check(b"profile select 15" in out, "console decode prints the panel profile number")
    said = lambda n: out.count(b"message %03x," % n)
    check((said(0x31d), said(0x336), said(0x7ff)) == (3, 1, 1), "console: messages when they change (%d, %d, %d)" % (said(0x31d), said(0x336), said(0x7ff)))
    check(said(0x0aa) == 4, "console: four of one kind at once and no more (%d)" % said(0x0aa))
    check(b"rx 16/42" not in out and b"de ad be ef" not in out and b"34a" not in out and b"1fffffff" not in out,
          "console: nothing of another bus, where the position is")
    os.close(master)
    os.close(rd)
    print("%d failed" % failed)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
