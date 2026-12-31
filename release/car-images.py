#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
"""The images of the cars in release/CARS besides the BMW CIC, for .github/workflows/release.yml.

    car-images.py build PACKAGES             build and pack each of them, after the CIC's build
    car-images.py pack CAR OUT PACKAGES      pack one finished build (release/build-release.sh's OUT)
    car-images.py publish KIND PACKAGES OUT  put the packages next to the CIC's files in OUT and into its
                                             SHA256SUMS; KIND is versioned or rolling

The unit's boot loader reads fixed file names and does not check which car they are for. The CIC's
files are published under those names; every other car's come as one ZIP that names the car.
A car marked "latest" in release/CARS is left out of versioned releases, and its failed build is a
warning: it does not hold up the others.
"""
import hashlib
import os
import pathlib
import re
import shutil
import subprocess
import sys
import zipfile

REPO = pathlib.Path(__file__).resolve().parents[1]
FIRST = "cic"
FILES = ("zImage", "rootfs.img", "update", "BUILDINFO", "packages.txt", "packages-source.txt")
README = """OpenP2000 {version} for the {unit} ONLY.

Do not install these files in another car. The unit does not check them, and the wrong image
can leave it without a picture.

{status}Copy zImage, rootfs.img and update into the top directory of the USB stick, not the folder.
Read docs/INSTALL.md and docs/SAFETY.md first:
https://github.com/ygoz88/OpenP2000

The source is in the two source archives of the same release; BUILDINFO names the commit.
"""


def cars(path=None):
    """[(car, releases, unit)] of release/CARS"""
    out = []
    for line in (path or REPO / "release/CARS").read_text().splitlines():
        if line and not line.startswith("#"):
            car, releases, unit = line.split("\t")
            if releases not in ("all", "latest"):
                sys.exit(f"release/CARS: {car} is '{releases}', not all or latest")
            out.append((car, releases, unit))
    return out


def sha(data):
    return hashlib.sha256(data).hexdigest()


def pack(car, out, packages):
    out, packages = pathlib.Path(out), pathlib.Path(packages)
    known = {c: (r, u) for c, r, u in cars()}
    if car not in known:
        sys.exit(f"{car} is not in release/CARS")
    info = (out / "BUILDINFO").read_text()
    version = re.match(r"OpenP2000 (\S+)\n", info)
    built = re.search(r"(?m)^car +(\S+) ", info)
    if not version or not built or built[1] != car:
        sys.exit(f"{out} was built for {built[1] if built else 'an unnamed car'}, not {car}")
    if re.search(r"(?m)^DEV BUILD", info):
        sys.exit(f"{out} is a dev build")
    if re.search(r"(?m)^OWN PICTURES", info):
        sys.exit(f"{out} has an owner's own pictures")
    sums = dict(reversed(l.split("  ", 1)) for l in (out / "SHA256SUMS").read_text().splitlines())
    data = {f: (out / f).read_bytes() for f in FILES}
    for f, d in data.items():
        if sums.get(f) != sha(d):
            sys.exit(f"{out}/{f} does not match SHA256SUMS")
    releases, unit = known[car]
    status = "" if releases == "all" else "Untested: this image has not run on a unit.\n\n"
    data["README.txt"] = README.format(version=version[1], unit=unit, status=status).encode()
    data["SHA256SUMS"] = "".join(f"{sha(d)}  {f}\n" for f, d in data.items()).encode()
    name = f"openp2000-{version[1]}-{car}"
    packages.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(packages / (name + ".zip"), "w", zipfile.ZIP_DEFLATED) as z:
        for f, d in data.items():
            entry = zipfile.ZipInfo(f"{name}/{f}")    # a fixed date: the same files give the same ZIP
            entry.compress_type, entry.external_attr = zipfile.ZIP_DEFLATED, 0o644 << 16
            z.writestr(entry, d)
    print(f"{packages / (name + '.zip')}: {unit}")


def build(packages):
    failed = False
    for car, releases, unit in cars():
        if car == FIRST:
            continue
        out = REPO / f"release/out-{car}"
        env = dict(os.environ, CAR=car, RELEASE_WORK=str(REPO / f"release/work-{car}"), RELEASE_OUT=str(out))
        steps = (["sh", str(REPO / "release/build-release.sh")],
                 [sys.executable, "-I", __file__, "pack", car, str(out), packages])
        if all(subprocess.run(s, env=env).returncode == 0 for s in steps):
            continue
        level = "error" if releases == "all" else "warning"
        print(f"::{level}::the image for the {unit} ({car}) was not built", flush=True)
        failed |= releases == "all"
    return failed


def publish(kind, packages, out):
    if kind not in ("versioned", "rolling"):
        sys.exit("KIND is versioned or rolling")
    out = pathlib.Path(out)
    for car, releases, unit in cars():
        if car == FIRST:
            continue
        found = sorted(pathlib.Path(packages).glob(f"openp2000-*-{car}.zip"))
        if kind == "versioned" and releases != "all":
            print(f"{unit}: not in a versioned release (release/CARS)")
        elif len(found) == 1:
            shutil.copy(found[0], out)
            with open(out / "SHA256SUMS", "a") as f:
                f.write(f"{sha(found[0].read_bytes())}  {found[0].name}\n")
            print(f"{unit}: {found[0].name}")
        elif releases == "all" or found:
            sys.exit(f"{len(found)} packages for the {unit} ({car}), expected one")
        else:
            print(f"::warning::no package for the {unit} ({car})")


def main(argv):
    if len(argv) == 2 and argv[0] == "build":
        return build(argv[1])
    if len(argv) == 4 and argv[0] == "pack":
        return pack(*argv[1:])
    if len(argv) == 4 and argv[0] == "publish":
        return publish(*argv[1:])
    sys.exit(__doc__.strip())


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
