#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
# make-car-header.sh CAR - prints car.h, the C header of cars/CAR/car.conf, for the device trees
# (ark1668-p2000-*.dts) and the camera driver (src/revcam). Run by inner.sh and install/inner.sh.
# Every number becomes a macro of the same name; CAR_CAMERA becomes CAR_CAMERA_W, _H, _X and _Y.
# A line it does not understand or a missing value stops it.
set -eu
CONF=$(cd "$(dirname "$0")" && pwd)/${1:?make-car-header.sh CAR}/car.conf
[ -f "$CONF" ] || { echo "make-car-header.sh: no $CONF" >&2; exit 1; }
awk -F= '
	/^#/ || /^$/ { next }
	!/^CAR_[A-Z0-9_]+=[A-Za-z0-9_.,\/-]+$/ { print "make-car-header.sh: line " NR ": " $0 > "/dev/stderr"; bad = 1; exit 1 }
	{ v[$1] = $2 }
	$1 == "CAR_SPLASH" { next }
	$1 == "CAR_CAMERA" {
		if ($2 !~ /^[0-9]+,[0-9]+,[0-9]+,[0-9]+$/) { print "make-car-header.sh: CAR_CAMERA is not width,height,x,y" > "/dev/stderr"; bad = 1; exit 1 }
		split($2, c, ",")
		out = out "#define CAR_CAMERA_W " c[1] "\n#define CAR_CAMERA_H " c[2] "\n#define CAR_CAMERA_X " c[3] "\n#define CAR_CAMERA_Y " c[4] "\n"
		next
	}
	$2 !~ /^(0x[0-9a-f]+|[0-9]+)$/ { print "make-car-header.sh: " $1 " is not a number" > "/dev/stderr"; bad = 1; exit 1 }
	{ out = out "#define " $1 " " $2 "\n" }
	END {
		if (bad) exit 1
		n = split("CAR_PANEL_W CAR_PANEL_H CAR_LCD_CLOCK CAR_LCD_HFP CAR_LCD_HBP CAR_LCD_HSYNC CAR_LCD_VFP CAR_LCD_VBP " \
			"CAR_LCD_VSYNC CAR_LCD_HSYNC_HIGH CAR_LCD_CLKREG CAR_CAMERA CAR_SPLASH", need, " ")
		for (i = 1; i <= n; i++) if (!(need[i] in v)) { print "make-car-header.sh: no " need[i] > "/dev/stderr"; exit 1 }
		printf "/* made by cars/make-car-header.sh from car.conf: do not edit */\n#ifndef P2000_CAR_H\n#define P2000_CAR_H\n%s#endif\n", out
	}' "$CONF"
