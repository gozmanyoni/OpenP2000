#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
#
# Builds hook.c for the address in profile.json and compares it with hook.hex, the form that
# mcu/patch.py uses. Only needed when hook.c changes:
#   sh mcu/cic-v3.8/build.sh            compare
#   sh mcu/cic-v3.8/build.sh --write    replace hook.hex, and print the new addresses for profile.json
# Needs clang with the ARM target and an ARM GNU ld, objcopy and nm (CROSS, default arm-none-eabi-).
# Another compiler version can give other bytes for the same source: test those before use.
set -eu
cd "$(dirname "$0")"
CROSS=${CROSS:-arm-none-eabi-}
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
AT=$(python3 -c 'import json; print(json.load(open("profile.json"))["code_at"])')
${CLANG:-clang} --target=thumbv7m-none-eabi -mcpu=cortex-m3 -mthumb -Os -ffreestanding -fno-builtin \
	-fomit-frame-pointer -mno-unaligned-access -Wall -c hook.c -o "$T/hook.o"
echo "SECTIONS{ . = $AT; .text : { *(.h.*) *(.text*) *(.rodata*) *(.data*) } /DISCARD/ : { *(.ARM.*) *(.comment*) *(.note*) } }" > "$T/l.ld"
"${CROSS}ld" -T "$T/l.ld" "$T/hook.o" -o "$T/hook.elf"
"${CROSS}objcopy" -O binary "$T/hook.elf" "$T/hook.bin"
python3 -c 'import sys; d = open(sys.argv[1], "rb").read(); print("\n".join(d[i:i + 32].hex() for i in range(0, len(d), 32)))' "$T/hook.bin" > "$T/hook.hex"
if [ "${1:-}" = --write ]; then
	cp "$T/hook.hex" hook.hex
	"${CROSS}nm" "$T/hook.elf" | grep ' T '
	python3 -c 'import hashlib, sys; print("code_sha256", hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$T/hook.bin"
elif cmp -s "$T/hook.hex" hook.hex; then echo "hook.hex is what hook.c gives"
else echo "hook.hex is not what this compiler makes of hook.c" >&2; exit 1; fi
