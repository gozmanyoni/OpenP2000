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
list() { tree_list "$R" HEAD "$@"; }
key() { echo "$1=$(sha_in)"; }
# downloads: source archives, the Rust toolchain and crates
{ list kernel-boot/k612/build.sh kernel-boot/k612/rootfs/ffmpeg-slim/build.sh ssh/build-dropbear.sh audio/aec3-spa/source.json release/build-release.sh
	list livi/native | grep -E '/Cargo\.(toml|lock)$'; } | key downloads
# built: the kernel, the first Debian root, the slim FFmpeg
{ kernel_inputs "$R" HEAD; list $ROOT1_PATHS audio/aec3-spa ssh/Dockerfile.toolchain release/build-release.sh release/cache-keys.sh; } | key built
# images: docker save archives of the build images
{ list kernel-boot/k419/Dockerfile docker_build/Dockerfile.rootfs-tools docker_build/Dockerfile.livi-base ssh/Dockerfile.toolchain audio/aec3-spa/Dockerfile livi/platform/p2000/Dockerfile; } | key images
