#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# test-carplay-start.sh - offline checks of the lookups openp2000-carplay does before core's start
# with the shell's own read instead of programs (research/boot-wave3-scripts-20261218.md):
# running/pid (pgrep -x before), autostart_running (two greps of the timing record before) and
# webui_enabled (grep -qx before). The functions are taken from the script as it is; they run on
# made-up /proc trees and files, and, where /proc and pgrep exist (Linux), against pgrep on the
# processes that run. Nothing is started.
#   sh kernel-boot/k612/rootfs/test-carplay-start.sh
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
CP=$HERE/files/usr/local/sbin/openp2000-carplay
T=$(mktemp -d) || exit 1
trap 'rm -rf "$T"' EXIT
fails=0
ok() { echo "ok    $*"; }
bad() { echo "FAIL  $*"; fails=$((fails + 1)); }

for fn in running pid autostart_running webui_enabled; do
	f=$(sed -n "/^$fn() {/,/^}/p" "$CP")
	[ -n "$f" ] || { echo "FAIL  no $fn() in $CP"; exit 1; }
	case $f in *pgrep* | *grep\ *) bad "$fn() still runs a program" ;; esac
	eval "$f"
done
ok "running, pid, autostart_running and webui_enabled run no pgrep or grep"

# ---- the car's make and model, by carplay-config.sh's rules ------------------------------
f=$(sed -n "/^car_name() {/,/^}/p" "$CP"); [ -n "$f" ] || { echo "FAIL  no car_name() in $CP"; exit 1; }
eval "$f"
NAMEF=$T/car-name.conf
rule='*[!A-Za-z0-9\ .,:\'"'"'\&+\(\)/!?_-]*) continue ;; esac'
grep -qF -- "$rule" "$CP" && grep -qF -- "$rule" "$HERE/outer/carplay-config.sh" && ok "car_name: the same characters as in carplay-config.sh" || bad "car_name: the two scripts differ"
make=x model=x; car_name; [ -z "$make$model" ] && ok "car_name: no file, no names" || bad "car_name without a file: $make/$model"
printf 'make=Make\nmodel=Model (4S)' > "$NAMEF"; car_name; [ "$make/$model" = "Make/Model (4S)" ] && ok "car_name: make and model" || bad "car_name: $make/$model"
printf 'make=a;b\nmodel=1234567890123456789012345\nLIVI_X=1\n' > "$NAMEF"; car_name; [ -z "$make$model" ] && ok "car_name: other characters and more than 24 are left out" || bad "car_name: $make/$model"
a=$(sed -n '/^\t\tcar_name$/,/^\t\trotate/p' "$CP"); rotate() { :; }
printf 'make=Make\nmodel=Model 4S\n' > "$NAMEF"; set -- LIVI_CAR_MAKE=env; eval "${a%rotate*}"
[ "$#:$1:$2:$3" = "3:LIVI_CAR_MAKE=Make:LIVI_CAR_MODEL=Model 4S:LIVI_CAR_MAKE=env" ] && ok "core gets LIVI_CAR_MAKE and LIVI_CAR_MODEL as one word each, carplay.env still wins" || bad "core's variables: $*"
set --

# ---- a made-up /proc ----------------------------------------------------------------------
P=$T/proc
mk() { mkdir -p "$P/$1"; [ $# -lt 2 ] || printf '%s\n' "$2" > "$P/$1/comm"; }
mk 1 init; mk 12 livi-core; mk 7 livi-core; mk 300 bluetoothd; mk 45; mk 99 livi-core-x; mk 5 livi-cor
mk 1000 openp2000-ui; mk 200 'kworker/0:1H-kb'; mkdir -p "$P/self" "$P/sys"; printf 'livi-core\n' > "$P/self/comm"
PROC=$P
running livi-core && [ "$(pid livi-core)" = 7 ] && ok "a name two processes have: found, the lowest pid (7, not 12)" || bad "livi-core: $(pid livi-core)"
running bluetoothd && [ "$(pid bluetoothd)" = 300 ] && running openp2000-ui && [ "$(pid openp2000-ui)" = 1000 ] &&
	ok "pids compared as numbers (300 and 1000, not by their text)" || bad "bluetoothd/ui: $(pid bluetoothd) $(pid openp2000-ui)"
! running avahi-daemon && [ -z "$(pid avahi-daemon)" ] && ok "a name no process has: not running, no pid" || bad "avahi-daemon found"
running livi-cor && [ "$(pid livi-cor)" = 5 ] && ! running livi && ! running livi-core-xy &&
	ok "the whole name only (livi-cor is its own process; livi and livi-core-xy match nothing)" || bad "exact match"
running 'kworker/0:1H-kb' && ok "a name with / and : is compared as text" || bad "kworker"
PROC=$T/none
! running livi-core && [ -z "$(pid livi-core)" ] && ok "no /proc: nothing found, no error" || bad "no /proc"

# ---- against pgrep on the processes that run here ---------------------------------------
if [ -r /proc/1/comm ] && command -v pgrep > /dev/null 2>&1; then
	PROC=/proc
	sleep 30 & s1=$!; sleep 30 & s2=$!
	# processes with the names the script looks for (copies of sleep), where this temp dir may run programs
	extra=
	for n in livi-core livi-core bluetoothd openp2000-ui; do
		cp "$(command -v sleep)" "$T/$n" 2> /dev/null && chmod 755 "$T/$n" && { "$T/$n" 30 2> /dev/null & extra="$extra $!"; }
	done
	sleep 0.3
	names=$( { for c in /proc/[0-9]*/comm; do read -r n < "$c" && echo "$n"; done; } 2> /dev/null | sort -u | head -n 25)
	m=0 k=0
	for n in $names livi-core bluetoothd openp2000-ui avahi-daemon nothere-xyz; do
		# (the shells and tools of this loop come and go while it looks: left out)
		case $n in sh | dash | bash | head | sort | sed | pgrep) continue ;; esac
		# pgrep takes its pattern as a regular expression: a name such as systemd's (sd-pam) needs its characters escaped
		pat=$(printf '%s' "$n" | sed 's/[][\\.^$*+?(){}|]/\\&/g')
		a=$(pgrep -x "$pat" | head -n 1) b=$(pid "$n")
		if running "$n"; then r=1; else r=0; fi
		if pgrep -x "$pat" > /dev/null; then g=1; else g=0; fi
		if [ "$r" = "$g" ] && [ "$a" = "$b" ]; then k=$((k + 1)); else m=$((m + 1)); echo "  differs for $n: pgrep '$a' ($g), here '$b' ($r)"; fi
	done
	[ "$(pid sleep)" -le "$s1" ] && [ "$(pid sleep)" -le "$s2" ] || m=$((m + 1))
	kill "$s1" "$s2" $extra 2> /dev/null; wait 2> /dev/null
	[ "$m" = 0 ] && ok "against pgrep -x on this system's processes: $k names agree (found or not, first pid)" || bad "$m name(s) differ from pgrep -x"
else
	ok "no /proc or no pgrep here: the comparison with pgrep is not run (run in Linux, for example p2000-k419:0.3)"
fi

# ---- autostart_running: what the two greps said ----------------------------------------
TIMES=$T/times
grep_says() { grep -q ' autostart start ' "$TIMES" 2> /dev/null && ! grep -q ' autostart done ' "$TIMES" 2> /dev/null; }
k=0
for c in none '' '3.02 autostart start 6.12' '3.02 autostart start 6.12\n9.13 services bt up' \
	'3.02 autostart start 6.12\n21.36 autostart done 0' '3.02 autostart start 6.12\n21.36 autostart done 0\n' \
	'3.02 autostart start 6.12\n9.0 carplay start' '3.02 autostart started\n' '3.0 autostart start x\r\n4 autostart done 1' \
	'1 autostart done 0\n2 autostart start y' 'autostart start x' ' autostart start \n'; do
	if [ "$c" = none ]; then rm -f "$TIMES"; else printf "$c" > "$TIMES"; fi
	if grep_says; then w=1; else w=0; fi
	if autostart_running; then h=1; else h=0; fi
	[ "$w" = "$h" ] && k=$((k + 1)) || bad "autostart_running for '$c': greps $w, here $h"
done
[ "$k" = 12 ] && ok "autostart_running = the two greps in 12 cases (no file, empty, running, done, no newline at the end, CRLF)"
printf '3.02 autostart start 6.12\n' > "$TIMES"; autostart_running && ok "while the autostart runs: running" || bad "running not seen"

# ---- webui_enabled: what grep -qx said -----------------------------------------------------
WEBCONF=$T/webui.conf
k=0
for c in none '' 'enabled=1\n' 'enabled=1' 'enabled=0\n' 'enabled=10\n' ' enabled=1\n' 'enabled=1\r\n' 'x=1\nenabled=1\n' '#enabled=1\n'; do
	if [ "$c" = none ]; then rm -f "$WEBCONF"; else printf "$c" > "$WEBCONF"; fi
	if grep -qx 'enabled=1' "$WEBCONF" 2> /dev/null; then w=1; else w=0; fi
	if webui_enabled; then h=1; else h=0; fi
	[ "$w" = "$h" ] && k=$((k + 1)) || bad "webui_enabled for '$c': grep $w, here $h"
done
[ "$k" = 10 ] && ok "webui_enabled = grep -qx enabled=1 in 10 cases (missing, empty, no newline, CRLF, spaces, other lines)"

[ "$fails" = 0 ] && echo "all checks pass" || echo "$fails check(s) failed"
exit "$fails"
