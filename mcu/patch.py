#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
"""Add OpenP2000's listen-only car data to the vendor's MCU application.

    python3 mcu/patch.py --list
    python3 mcu/patch.py cic-v3.8 LP2021_bmwCIC_App_v3.8.bin --output DIR

You bring the vendor's own update package. This directory holds only our code
(PLATFORM/hook.c and its built form hook.hex) and where it goes (profile.json).
The patched package has the vendor's code in it: do not publish or share it.

Nothing is written unless the package is byte for byte the one the profile was
made for, every call to be redirected is the one expected, and the result is
the one that was tested. The file keeps the package's own header and name.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import struct
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "scripts"))
from mcu_xor_decode import HEADER_SIZE, xor_with_mask  # noqa: E402

# The first 13 blocks of the payload carry a second mask (docs/vendor-system/MCU.md).
# Nothing is changed there, so it is left alone.
SECOND_MASK_END = 13 * 128


class PatchError(Exception):
    pass


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def number(text: str) -> int:
    return int(text, 16)


def platforms() -> list[str]:
    return sorted(p.parent.name for p in HERE.glob("*/profile.json"))


def load(platform: str) -> tuple[dict, bytes]:
    """The profile and our code."""
    path = HERE / platform / "profile.json"
    if platform not in platforms():
        raise PatchError(f"no such platform: {platform} (there are: {', '.join(platforms())})")
    profile = json.loads(path.read_text())
    code = bytes.fromhex("".join((path.parent / profile["code"]).read_text().split()))
    if sha256(code) != profile["code_sha256"]:
        raise PatchError(f"{profile['code']} is not the code the profile was made for")
    return profile, code


def bl(at: int, to: int) -> bytes:
    """Thumb-2 BL at address `at`."""
    offset = to - (at + 4)
    if offset % 2 or not -(1 << 24) <= offset < 1 << 24:
        raise PatchError(f"a call from {at:#x} does not reach {to:#x}")
    s, i1, i2 = offset >> 24 & 1, offset >> 23 & 1, offset >> 22 & 1
    return struct.pack("<HH", 0xF000 | s << 10 | offset >> 12 & 0x3FF,
                       0xD000 | (1 - (i1 ^ s)) << 13 | (1 - (i2 ^ s)) << 11 | offset >> 1 & 0x7FF)


def patch_image(image: bytes, profile: dict, code: bytes) -> bytes:
    """The decoded application with our code behind it and its calls redirected."""
    base, code_at, page = number(profile["base"]), number(profile["code_at"]), profile["flash_page"]
    gap = code_at - base - len(image)
    if not 0 <= gap < 16:
        raise PatchError("our code does not follow the application")
    out = bytearray(image + b"\xff" * gap + code)
    out += b"\xff" * (-len(out) % 4)
    # A longer image must not make the boot loader touch a flash page the vendor's does not.
    if (base + len(out) - 1) // page != (base + len(image) - 1) // page:
        raise PatchError("the patched application would need another flash page")

    def replace(at: int, old: bytes, new: bytes, what: str) -> None:
        offset = at - base
        if offset < SECOND_MASK_END or image[offset:offset + len(old)] != old or len(old) != len(new):
            raise PatchError(f"{what} is not at {at:#x}")
        out[offset:offset + len(new)] = new

    for call in profile["calls"]:
        at = number(call["at"])
        replace(at, bl(at, number(call["stock"])), bl(at, number(call["hook"])), f"the call ({call['what']})")
    version = profile["version"]
    replace(number(version["at"]), version["stock"].encode(), version["patched"].encode(), "the version")
    return bytes(out)


def patch_package(package: bytes, profile: dict, code: bytes) -> bytes:
    want = profile["package"]
    if sha256(package) != want["sha256"]:
        raise PatchError(f"this is not the {want['file']} the patch was made for\n"
                         f"  expected SHA-256 {want['sha256']}, {want['size']} bytes\n"
                         f"  this file        {sha256(package)}, {len(package)} bytes")
    out = package[:HEADER_SIZE] + xor_with_mask(patch_image(xor_with_mask(package[HEADER_SIZE:]), profile, code))
    if sha256(out) != profile["patched_sha256"]:
        raise PatchError("the result is not the package that was tested; nothing is written")
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("platform", nargs="?")
    parser.add_argument("package", nargs="?", type=Path, help="the vendor's update package")
    parser.add_argument("--output", "-o", type=Path, help="directory for the patched package")
    parser.add_argument("--list", action="store_true", help="the platforms there are")
    args = parser.parse_args()
    if args.list:
        for name in platforms():
            profile = load(name)[0]
            print(f"{name}: {profile['platform']}; {profile['state']}\n  needs {profile['package']['file']}")
        return 0
    if not (args.platform and args.package and args.output):
        parser.error("needs a platform, the vendor's package and --output DIR (or --list)")
    try:
        profile, code = load(args.platform)
        patched = patch_package(args.package.read_bytes(), profile, code)
        args.output.mkdir(parents=True, exist_ok=True)
        path = args.output / profile["package"]["file"]
        if path.exists() and path.read_bytes() != patched:
            raise PatchError(f"{path} exists and is another file: choose an empty directory")
        path.write_bytes(patched)
    except (PatchError, OSError) as error:
        print(f"patch.py: {error}", file=sys.stderr)
        return 1
    print(f"{path}\n  SHA-256 {sha256(patched)}\n  reports itself as {profile['version']['patched']}\n"
          "  contains the vendor's code: do not share it. Test it with mcu/test_image.py before flashing.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
