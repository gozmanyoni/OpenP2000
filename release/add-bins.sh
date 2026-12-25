#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# release/add-bins.sh ROOT.sqsh BINS EPOCH OUT - for `build-release.sh --dev-ui` only: the Debian root
# that rootfs/build.sh makes without the LIVI binaries, plus those binaries, without installing
# Debian again.
#
# rootfs/build.sh treats both roots the same except for one step: rootfs/install-bins.sh, which
# creates /opt/openp2000 (the five binaries and MANIFEST.sha256). It runs after trim.sh, so the
# binaries do not decide which packages, plugins or libraries stay. This script runs that same
# install-bins.sh on the finished root and packs it with build.sh's options; EPOCH stamps every file
# as there. The data is laid out differently in the squashfs (build.sh packs a tar), so the file is
# not the same byte for byte; its contents are.
# BINS holds openp2000-app/ and openp2000-ui-armv7. Writes OUT/p2000-root.sqsh, OUT/openp2000-binaries.sha256.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
abs() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
SRC=$(abs "$1") BINS=$(abs "$2") EPOCH=$3 OUT=$(abs "$4")
for b in livi-core livi-helperd livi-gst-host openp2000-keys; do [ -f "$BINS/openp2000-app/$b" ] || { echo "add-bins: no $b" >&2; exit 1; }; done
[ -f "$BINS/openp2000-ui-armv7" ] || { echo "add-bins: no openp2000-ui-armv7" >&2; exit 1; }
rm -f "$OUT/p2000-root.sqsh"
docker run --rm --network none -v "$SRC":/src.sqsh:ro -v "$BINS/openp2000-app":/p2000-bins:ro -v "$BINS/openp2000-ui-armv7":/p2000-ui:ro \
	-v "$HERE/../kernel-boot/k612/rootfs/install-bins.sh":/install-bins.sh:ro -v "$OUT":/out -e T="$EPOCH" p2000-k419:0.3 sh -ec '
	unsquashfs -no-progress -d /r /src.sqsh > /dev/null
	[ ! -e /r/opt/openp2000 ] || { echo "add-bins: the root already has /opt/openp2000" >&2; exit 1; }
	sh /install-bins.sh	# into this container'"'"'s own /opt/openp2000
	cp -a /opt/openp2000 /r/opt/openp2000
	mksquashfs /r /out/p2000-root.sqsh -comp lz4 -Xhc -b 65536 -noappend -no-progress -all-root -mkfs-time "$T" -all-time "$T" > /tmp/log 2>&1 ||
		{ tail -n 20 /tmp/log >&2; exit 1; }
	cp /opt/openp2000/MANIFEST.sha256 /out/openp2000-binaries.sha256'
