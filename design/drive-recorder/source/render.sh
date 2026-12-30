#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
set -eu
cd "$(dirname "$0")/.."
bin=$(mktemp)
trap 'rm -f "$bin"' EXIT
cc -O2 source/directions.c $(pkg-config --cflags --libs cairo-ft) -lm -o "$bin"
"$bin" "${1:?pass Roboto variable font file}"
python3 - <<'PY'
import pathlib,struct,zlib
chunk=b'sRGB\0'
for p in pathlib.Path('directions').glob('*/*.png'):
    data=p.read_bytes()
    if b'sRGB' not in data:
        data=data[:33]+struct.pack('>I',1)+chunk+struct.pack('>I',zlib.crc32(chunk))+data[33:]
        p.write_bytes(data)
    print(p,len(data),struct.unpack('>IIBB',data[16:26]))
PY
