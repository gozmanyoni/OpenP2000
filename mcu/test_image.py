#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
"""Test a patched MCU package before it goes near a unit.

    python3 mcu/test_image.py cic-v3.8 VENDOR_PACKAGE PATCHED_PACKAGE
    python3 mcu/test_image.py cic-v3.8 --without-vendor-code

1. The files: only the calls and the version text differ from the vendor's
   application, and our code is behind it.
2. The code: QEMU (qemu-system-arm, a plain Cortex-M3 board) runs every patched
   call out of the patched package itself. Car messages and serial commands go
   in; what comes out is compared with mcu/PROTOCOL.md. Wherever our code calls
   the vendor's, the test stops, checks what is handed over and returns.

Not covered, because the vendor's application is not started: the vendor's own
code, timing on the real chip, the boot loader and flashing. The second form
needs no vendor file: it runs our code alone, for development and CI.

Needs Python 3.9 and QEMU (brew install qemu, apt install qemu-system-arm).
"""

from __future__ import annotations

import argparse
import random
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import patch as mcu
from mcu_xor_decode import HEADER_SIZE, xor_with_mask

GROUP = 0x16
FLASH, FLASH_END = 0x08000000, 0x08020000
RAM = 0x20000000
R11, SP, LR, PC, XPSR = 11, 13, 14, 15, 25


class Failure(Exception):
    pass


class Board:
    """A Cortex-M3 with the image in its flash, driven over QEMU's GDB port."""

    def __init__(self, image: bytes, base: int, qemu: str):
        self.dir = tempfile.TemporaryDirectory()
        path = Path(self.dir.name) / "image"
        path.write_bytes(image)
        listener = Path(self.dir.name) / "gdb"
        self.process = subprocess.Popen(
            [qemu, "-M", "netduino2", "-display", "none", "-monitor", "none", "-serial", "none", "-S",
             "-chardev", f"socket,id=gdb,path={listener},server=on,wait=off", "-gdb", "chardev:gdb",
             "-device", f"loader,file={path},addr={base:#x},force-raw=on"],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(10)
        for _ in range(200):
            try:
                self.socket.connect(str(listener))
                break
            except OSError:
                if self.process.poll() is not None:
                    raise Failure("QEMU did not start: " + self.process.stderr.read().decode()) from None
                time.sleep(0.02)
        else:
            raise Failure("QEMU's GDB port did not open")
        self.buffer = b""
        self.ask("?")

    def close(self) -> None:
        self.socket.close()
        self.process.kill()
        self.process.wait()
        self.process.stderr.close()
        self.dir.cleanup()

    def ask(self, text: str) -> str:
        self.socket.sendall(b"$%s#%02x" % (text.encode(), sum(text.encode()) & 255))
        try:
            while True:
                start = self.buffer.find(b"$")
                end = self.buffer.find(b"#", start)
                if start >= 0 and 0 <= end <= len(self.buffer) - 3:
                    reply, self.buffer = self.buffer[start + 1:end], self.buffer[end + 3:]
                    self.socket.sendall(b"+")
                    return reply.decode()
                data = self.socket.recv(65536)
                if not data:
                    raise Failure("QEMU ended: the code crashed")
                self.buffer += data
        except TimeoutError:
            raise Failure("the code did not come back: it hangs or crashed") from None

    def do(self, text: str) -> None:
        if self.ask(text) != "OK":
            raise Failure(f"QEMU refused {text[:20]}")

    def read(self, at: int, size: int) -> bytes:
        return b"".join(bytes.fromhex(self.ask(f"m{at + o:x},{min(1024, size - o):x}")) for o in range(0, size, 1024))

    def write(self, at: int, data: bytes) -> None:
        for o in range(0, len(data), 1024):
            part = data[o:o + 1024]
            self.do(f"M{at + o:x},{len(part):x}:{part.hex()}")

    def register(self, n: int) -> int:
        return struct.unpack("<I", bytes.fromhex(self.ask(f"p{n:x}")))[0]

    def set_register(self, n: int, value: int) -> None:
        self.do(f"P{n:x}={struct.pack('<I', value).hex()}")

    def registers(self) -> list[int]:
        return list(struct.unpack("<16I", bytes.fromhex(self.ask("g"))[:64]))

    def stop_at(self, at: int) -> None:
        self.do(f"Z0,{at:x},2")

    def run(self) -> int:
        self.ask("c")
        return self.register(PC)


class Mcu:
    """The patched calls, with the vendor's functions answered by the test."""

    def __init__(self, board: Board, profile: dict):
        self.board, self.profile = board, profile
        t = profile["test"]
        self.at = {k: mcu.number(v) for k, v in t.items() if isinstance(v, str)}
        self.calls = {c["what"]: mcu.number(c["at"]) for c in profile["calls"]}
        self.stock = {mcu.number(c["stock"]): c["what"] for c in profile["calls"]}
        self.sent: list[bytes] = []
        for at in {*self.stock, self.at["send"], self.at["xor"], *(a + 4 for a in self.calls.values())}:
            board.stop_at(at)
        # Above the stack top, far from the code's own state: what is handed to the code.
        self.box = RAM + 0x8000
        board.write(self.at["state"], b"\xa5" * 0x400)     # RAM is not empty after a restart
        self.ready(True)
        self.busy(False)
        self.call("init", ())

    def ready(self, on: bool) -> None:
        self.board.write(self.at["ready"], bytes([on]))

    def busy(self, on: bool) -> None:
        self.board.write(self.at["tx_busy"], bytes([on]))

    def call(self, what: str, args: tuple[int, ...]) -> None:
        """One patched call. The vendor's function has to get the same arguments, once."""
        b, start, stack = self.board, self.calls[what], self.at["stack_top"] - 0x100
        for n in range(4, 12):
            b.set_register(n, 0x11111111 * n)
        for n in range(4):
            b.set_register(n, args[n] if n < len(args) else 0xDEAD0000 + n)
        b.set_register(SP, stack)
        b.set_register(XPSR, 1 << 24)
        b.set_register(PC, start)
        handed = 0
        while (pc := b.run()) != start + 4:
            r = b.registers()
            if pc in self.stock:
                if self.stock[pc] != what or tuple(r[:len(args)]) != args:
                    raise Failure(f"{what}: the vendor's function gets something else")
                handed += 1
            elif pc == self.at["send"]:
                head = b.read(r[0], 3)
                self.sent.append(head + b.read(r[0] + 3, head[2]))
                b.set_register(0, 1)
            elif pc == self.at["xor"]:
                x = 0
                for v in b.read(r[0], r[1]):
                    x ^= v
                b.set_register(0, x)
            else:
                raise Failure(f"{what}: stopped at {pc:#x}, a crash")
            b.set_register(PC, r[LR] & ~1)
        r = b.registers()
        if r[SP] != stack or any(r[n] != 0x11111111 * n for n in range(4, 12)):
            raise Failure(f"{what}: registers or stack not as before")
        ours = what == "serial command" and self.is_ours
        if handed != (0 if ours else 1):
            raise Failure(f"{what}: the vendor's function was called {handed} times")

    is_ours = False

    def can(self, ident: int, data: bytes, cic: bool = False, extended: bool = False, remote: bool = False) -> None:
        frame = struct.pack("<IIBBB", ident, 0, extended, remote, len(data)) + data.ljust(8, b"\0") + b"\0"
        self.board.write(self.box, frame)
        self.call("CAN message from the CIC" if cic else "CAN message from the car", (self.box,))
        if self.board.read(self.box, len(frame)) != frame:
            raise Failure("a CAN message was changed on its way to the vendor's code")

    def raw(self, frame: bytes, ours: bool) -> None:
        self.board.write(self.box, frame)
        self.is_ours = ours
        self.call("serial command", (self.box, len(frame)))
        if not ours and self.board.read(self.box, len(frame)) != frame:
            raise Failure("a serial command was changed on its way to the vendor's code")

    def command(self, group: int, cmd: int, payload: bytes, ours: bool = True) -> None:
        self.raw(serial(group, cmd, payload), ours)

    def tick(self, n: int = 1) -> list[bytes]:
        """n tenths of a second of the main loop; what was sent meanwhile."""
        before = len(self.sent)
        for _ in range(n):
            for count in (49, 0):       # the vendor's 2 ms count, which goes round at 50
                self.board.write(self.at["tick"], bytes([count]))
                self.call("main loop", ())
        return self.sent[before:]


def serial(group: int, cmd: int, payload: bytes) -> bytes:
    frame = bytes([0xFA, 0, group, cmd, len(payload)]) + payload
    x = 0
    for v in frame:
        x ^= v
    return frame + bytes([x, 0xAF])


def words(*ids: int) -> bytes:
    return b"".join(i.to_bytes(2, "big") for i in ids)


CAR = {     # what a car sends: 1500 rpm, 100 Nm, pedal 40, 80 and 90 degrees, 62.5 km/h, 14.1 V, 54 l, 418 km, 18.5 degrees
    0x0AA: bytes([1, 2, 3, 40, 0x70, 0x17, 0, 0]), 0x0A8: bytes([1, 0x80, 0x0C, 0, 0, 0, 0, 0]),
    0x1D0: bytes([128, 138, 0, 0xCD, 0, 0, 0, 0]), 0x1A0: bytes([0x71, 0x02, 0, 0, 0, 0, 0, 0]),
    0x3B4: bytes([0xAC, 0xF3, 0, 0, 0, 0, 0, 0]), 0x330: bytes([0x10, 0x27, 1, 54, 27, 27, 0x20, 0x1A]),
    0x2CA: bytes([117, 0]), 0x1D2: bytes([0x78, 0, 0, 0, 0]),
}
REPORT = bytes([GROUP, 0x40, 20, 1, 0, 0xFF, 0x17, 0x70, 0x0C, 0x80, 40, 128, 138, 0x02, 0x71,
                0x03, 0xAC, 54, 117, 0x1A, 0x20, 0x78, 0])


def expect(what: str, got, want) -> None:
    if got != want:
        show = lambda v: [x.hex() for x in v] if isinstance(v, list) else v
        raise Failure(f"{what}: {show(got)}, expected {show(want)}")


def test_silent_until_asked(m: Mcu) -> None:
    for ident, data in CAR.items():
        m.can(ident, data)
    expect("without a request", m.tick(15), [])


def test_says_what_it_can(m: Mcu) -> None:
    m.command(0x13, 0x59, b"\2\0", ours=False)
    expect("after 13/59", m.tick(3), [bytes([GROUP, 0x41, 4, 1, 5, 0xFF, 0])])
    m.raw(serial(0x13, 0x59, b"\2\0")[:-2] + b"\0\xaf", ours=False)
    expect("after a damaged 13/59", m.tick(3), [])


def test_reports(m: Mcu) -> None:
    m.command(GROUP, 0xC0, b"\2")
    for ident, data in CAR.items():
        m.can(ident, data)
    expect("a report every 0.2 s", m.tick(6), [REPORT] * 3)
    m.command(GROUP, 0xC0, b"\0")
    expect("switched off", m.tick(6), [])


def test_old_values_go(m: Mcu) -> None:
    m.command(GROUP, 0xC0, b"\1")
    for ident, data in CAR.items():
        m.can(ident, data)
    expect("after 2.8 s all are there", m.tick(28)[-1][5], 0xFF)
    expect("after 3.2 s battery and fuel are left", m.tick(4)[-1][5], 0x30)
    expect("after 12.2 s only the fuel", m.tick(90)[-1][5], 0x20)


def test_ends_by_itself(m: Mcu) -> None:
    m.command(GROUP, 0xC0, bytes([10]))
    expect("30 s after the request", len(m.tick(330)), 29)


def test_bad_requests(m: Mcu) -> None:
    good = serial(GROUP, 0xC0, b"\1")
    m.raw(good[:-2] + bytes([good[-2] ^ 1]) + good[-1:], ours=False)
    m.raw(good[:-1] + b"\0", ours=False)
    m.command(GROUP, 0xC0, b"\1\1", ours=False)
    m.command(GROUP, 0xC0, bytes([m.profile["test"]["max_period"] + 1]))
    m.command(GROUP, 0xC1, b"\1", ours=False)
    m.command(GROUP, 0xC1, words(*range(1, m.profile["test"]["relay_slots"] + 2)), ours=False)
    m.can(0x0AA, CAR[0x0AA])
    expect("no bad request is followed", m.tick(12), [])


def passed_on(frames: list[bytes]) -> list[bytes]:
    return [f[4:] for f in frames if f[:4] == bytes([GROUP, 0x42, 12, 2])]


def test_passes_messages_on(m: Mcu) -> None:
    m.command(GROUP, 0xC1, words(0x31D, 0x834A, 0x4336 | 1 << 11, 0x2FC))
    m.command(GROUP, 0xC0, bytes([10]))
    m.can(0x31D, b"\1\xfe")
    m.can(0x34A, b"\1" * 8)                         # the wrong side
    m.can(0x336, bytes([0x10, 9, 9, 9]))            # another part
    m.can(0x2FC, b"\x81" * 7, extended=True)
    m.can(0x2FC, b"\x81" * 7, remote=True)
    m.can(0x123, b"\1" * 8)
    expect("only what was asked for", passed_on(m.tick(5)), [words(0x31D) + b"\0\1\xfe" + b"\xff" * 6])
    m.can(0x34A, bytes(range(8)), cic=True)
    m.can(0x336, bytes([0x11, 164, 0]))
    expect("from the CIC's side, and a part of a list", sorted(x[:2] + x[3:] for x in passed_on(m.tick(4))),
           sorted([words(0x834A) + bytes(range(8)), words(0x4B36) + bytes([0x11, 164, 0]) + b"\xff" * 5]))
    m.can(0x31D, b"\1\xfe")
    quiet = passed_on(m.tick(30))
    expect("unchanged ones about once a second", 2 <= len(quiet) <= 4, True)
    m.command(GROUP, 0xC1, b"")
    m.can(0x31D, b"\0\xfe")
    expect("an empty list ends it", passed_on(m.tick(15)), [])


def test_never_in_the_way(m: Mcu) -> None:
    """Not while Linux is not ready or the vendor's code is sending."""
    m.command(GROUP, 0xC1, words(0x0AA))
    m.command(GROUP, 0xC0, b"\1")
    m.command(0x13, 0x59, b"\2\0", ours=False)
    m.can(0x0AA, CAR[0x0AA])
    m.busy(True)
    expect("while the line is busy", m.tick(5), [])
    m.busy(False)
    m.ready(False)
    expect("while Linux is not ready", m.tick(5), [])
    m.ready(True)
    expect("afterwards", len(m.tick(5)) >= 4, True)


def test_random_traffic(m: Mcu) -> None:
    """Anything goes in: well-formed frames come out and the vendor's RAM is left alone."""
    rnd = random.Random(1)
    seen = set()
    before = m.board.read(RAM + 0x20, m.at["stack_top"] - 0x400 - RAM - 0x20)
    ids = [*CAR, 0x31D, 0x336, 0x34A, 0x7FF, 0]
    for turn in range(500):
        kind = rnd.randrange(8)
        if kind < 5:
            m.can(rnd.choice(ids), rnd.randbytes(rnd.randrange(9)), rnd.random() < .3, rnd.random() < .1, rnd.random() < .1)
        elif kind == 5:
            frame = bytearray(serial(GROUP, rnd.choice((0xC0, 0xC1, 0xC2)), rnd.randbytes(rnd.randrange(40))))
            if len(frame) > 9 and rnd.random() < .5:
                frame[-2] ^= 1 + rnd.randrange(255)
            good = frame == serial(frame[2], frame[3], bytes(frame[5:-2]))
            size = frame[4]
            m.raw(bytes(frame), good and (frame[3] == 0xC0 and size == 1 or frame[3] == 0xC1 and size <= 32 and size % 2 == 0))
        elif kind == 6:
            m.command(GROUP, 0xC1, words(*(rnd.choice(ids) | rnd.choice((0, 0x8000)) for _ in range(rnd.randrange(17)))))
            m.command(GROUP, 0xC0, bytes([rnd.randrange(1, 4)]))
        else:
            for f in m.tick(rnd.randrange(1, 4)):
                seen.add(f[1])
                expect("the form of a frame", (f[0], {0x40: (20, 1), 0x41: (4, 1), 0x42: (12, 2)}.get(f[1])), (GROUP, (f[2], f[3])))
    after = m.board.read(RAM + 0x20, len(before))
    busy = m.at["tx_busy"] - RAM - 0x20
    expect("the vendor's RAM", after[:busy] + after[busy + 1:] == before[:busy] + before[busy + 1:], True)
    expect("reports and messages were seen", {0x40, 0x42} <= seen, True)


def check_files(vendor: bytes, patched: bytes, profile: dict, code: bytes) -> str:
    want = mcu.patch_package(vendor, profile, code)
    expect("the header", patched[:HEADER_SIZE], vendor[:HEADER_SIZE])
    old, new = (xor_with_mask(p[HEADER_SIZE:]) for p in (vendor, patched))
    allowed = set()
    for at, size in [(c["at"], 4) for c in profile["calls"]] + [(profile["version"]["at"], len(profile["version"]["stock"]))]:
        offset = mcu.number(at) - mcu.number(profile["base"])
        allowed |= set(range(offset, offset + size))
    changed = {i for i, (a, b) in enumerate(zip(old, new)) if a != b}
    if not changed <= allowed:
        raise Failure(f"{len(changed - allowed)} bytes of the vendor's application differ that should not")
    if patched != want:
        raise Failure("this is not the package mcu/patch.py makes")
    return f"{len(changed)} bytes changed in {len(profile['calls'])} calls and the version, {len(code)} bytes of ours behind it"


def empty_image(profile: dict, code: bytes) -> bytes:
    """Our code and the calls to it, with nothing of the vendor's around them."""
    base = mcu.number(profile["base"])
    image = bytearray(b"\xff" * (mcu.number(profile["code_at"]) - base) + code)
    for call in profile["calls"]:
        at = mcu.number(call["at"])
        image[at - base:at - base + 4] = mcu.bl(at, mcu.number(call["hook"]))
    return bytes(image)


def run_tests(image: bytes, profile: dict, qemu: str) -> int:
    failed = 0
    for name, test in [(n, f) for n, f in globals().items() if n.startswith("test_")]:
        started, result = time.time(), "PASS"
        board = Board(image, mcu.number(profile["base"]), qemu)
        try:
            test(Mcu(board, profile))
        except (Failure, IndexError) as failure:      # IndexError: nothing was sent
            failed += 1
            result = f"FAIL {failure}\n    "
        finally:
            board.close()
        print(f"{result} {name[5:].replace('_', ' ')} ({time.time() - started:.1f} s)", flush=True)
    return failed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("platform")
    parser.add_argument("vendor", nargs="?", type=Path, help="the vendor's package")
    parser.add_argument("patched", nargs="?", type=Path, help="the package mcu/patch.py wrote")
    parser.add_argument("--without-vendor-code", action="store_true", help="only our code, no package needed")
    args = parser.parse_args()
    if args.without_vendor_code == bool(args.patched):
        parser.error("give the vendor's package and the patched one, or --without-vendor-code")
    qemu = shutil.which("qemu-system-arm")
    try:
        profile, code = mcu.load(args.platform)
        if args.patched:
            patched = args.patched.read_bytes()
            print("PASS the files:", check_files(args.vendor.read_bytes(), patched, profile, code))
            image = xor_with_mask(patched[HEADER_SIZE:])
        else:
            image = empty_image(profile, code)
        if not qemu:
            raise Failure("qemu-system-arm is not installed: the code was not tested")
        failed = run_tests(image, profile, qemu)
    except (mcu.PatchError, Failure, OSError) as error:
        print(f"FAIL {error}", file=sys.stderr)
        return 1
    print("all passed" if not failed else f"{failed} failed: do not flash this")
    return bool(failed)


if __name__ == "__main__":
    raise SystemExit(main())
