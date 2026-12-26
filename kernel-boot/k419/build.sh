#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# Fetch the LCD driver files that kernel-boot/k612/inner.sh reads from ArkMicro's Linux 4.19
# SDK, as published by Wh1terat and pinned to one commit, into a Docker volume.
# The diagnostic 4.19 image of the earlier stage was built from the P305 project's copy of the
# SDK (github.com/yogihybo/linux-arkmicro). This script no longer builds it (../README.md).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
IMAGE=p2000-k419:0.3	# kernel-boot/k419/Dockerfile
# Not p2000-k419-src: that older volume holds the P305 project's copy. Leave it alone.
VOLUME=${K419_SRC_VOLUME:-p2000-arkmicro-sdk-src}
REPO=https://github.com/Wh1terat/linux-arkmicro.git
COMMIT=6a717a73bec1f0f1134d7fcf443ba71f6706cdda
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -q -t "$IMAGE" "$HERE"
docker volume create "$VOLUME" >/dev/null
docker run --rm -v "$VOLUME":/src -v "$HERE":/k419:ro \
  -e REPO="$REPO" -e COMMIT="$COMMIT" -e FETCH_ONLY=1 "$IMAGE" sh /k419/inner.sh
