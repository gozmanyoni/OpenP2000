#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
set -eu
cd "$(dirname "$0")/.."
mkdir -p panel screens icons phone
bin=$(mktemp)
trap 'rm -f "$bin"' EXIT
cc -Wall -O2 source/art.c $(pkg-config --cflags --libs cairo-ft) -lm -o "$bin"
"$bin" "${1:?supply a Roboto variable TTF}"
python3 source/finish.py
