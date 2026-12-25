#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# release/ci-cache-keys.sh - the keys of CI's three caches (.github/workflows/release.yml), as
# "name=hash" lines. actions/cache never writes to a key that exists, so each key must change whenever
# something new has to be stored; and every new key stores the whole cache again (10 GB per
# repository), so it should change no more often than that. What is IN the caches is checked by
# build-release.sh on its own keys and hashes: a key here that is too narrow costs time, never a wrong image.
set -eu
R=$(cd "$(dirname "$0")/.." && pwd)
. "$R/release/cache-keys.sh"
P=kernel-boot/k612/research/patches-proposed
list() { tree_list "$R" HEAD "$@"; }
# the committed UI patches that change a file of the fork matching the pattern
patches() { git -C "$R" grep -lE "^diff --git a/$1 " HEAD -- "$P/openp2000-0*.patch" | sed 's/^HEAD://' | while read -r f; do list "$f"; done; }
key() { echo "$1=$(sha_in)"; }
# downloads: source archives, the Rust toolchain and crates, the LIVI commit
{ list kernel-boot/k612/build.sh kernel-boot/k612/rootfs/ffmpeg-slim/build.sh ssh/build-dropbear.sh audio/aec3-spa/source.json release/build-release.sh
	patches 'native/([^ ]*/)?Cargo\.(toml|lock)'; } | key downloads
# built: the kernel, the first Debian root, the slim FFmpeg
{ kernel_inputs "$R" HEAD; list $ROOT1_PATHS audio/aec3-spa ssh/Dockerfile.toolchain release/build-release.sh release/cache-keys.sh; } | key built
# images: docker save archives of the build images
{ list kernel-boot/k419/Dockerfile docker_build/Dockerfile.rootfs-tools docker_build/Dockerfile.livi-base ssh/Dockerfile.toolchain audio/aec3-spa/Dockerfile
	patches 'platform/p2000/Dockerfile'; } | key images
