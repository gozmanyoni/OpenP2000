#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Thomas Hack
# keep-test.sh K612_DIR - offline checks of the NAND autostart's keeper (keep in
# install/p2000-autostart-nand): the UI and livi-core started again after they ended, how often and
# how soon, when not; the kernel's restart after a panic; the cap of core's log. /proc is a folder,
# the clock goes on by the keeper's own pause, ui_start and openp2000-carplay are stubs.
# install/verify.sh runs it for VARIANT=nand; not part of the initramfs. Prints "ok:"/"FAIL:" lines;
# exit status = failures.
set -u
export LC_ALL=C
K=$1
T=$(mktemp -d) || exit 1
trap 'rm -rf "$T"' EXIT
fails=0
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fails=$((fails + 1)); }

# run LIMIT EVENTS: the keeper from 20 s of uptime to LIMIT. EVENTS: shell code run at each step,
# with $C the clock. proc NAME PID [STATE], gone PID, UI_OK=0: what ui_start starts dies at once.
run() {
	U=$T/u; rm -rf "$U"; mkdir -p "$U/run" "$U/root/run" "$U/root/tmp" "$U/mnt" "$U/proc" "$U/ui"
	printf '%s\n' "1.0 start x" "5.0 ui started" "12.0 livi started" "19.0 done 0" > "$U/run/status"
	echo 0 > "$U/panic"; : > "$U/trace"; : > "$U/root/run/want"; echo "first life" > "$U/ui/log"; echo "core's first life" > "$U/root/tmp/livi-core.log"
	cat > "$T/k.sh" <<END
P2000_NAND_LIB=1 P2000_INSTALL_AUTOSTART="$K/install/p2000-autostart" P2000_AUTOSTART_BASE="$K/initramfs/p2000-autostart" P2000_HYGIENE_LIB="$K/install/stick-hygiene.sh"
KEEP_PROC=$U/proc KEEP_PANIC=$U/panic KEEP_RESTARTED=$U/run/restarted KEEP_OFF=$U/run/off KEEP_WANT=$U/root/run/want KEEP_UI_LOG=$U/ui/log KEEP_LOG_MAX=1000
. "$K/install/p2000-autostart-nand"
ROOT=$U/root STATUS=$U/run/status STICK=$U/mnt TIMES=$U/run/times CORE_LOG=$U/root/tmp/livi-core.log
C=20 UI_OK=1 CORE_OK=1 NEXT=500
now() { echo "\$C.5"; }
rec() { echo "\$C \$*" >> "$U/trace"; }
proc() { mkdir -p "$U/proc/\$2"; echo "\$2 (\$1) \${3:-S} 1 1" > "$U/proc/\$2/stat"; }
gone() { rm -rf "$U/proc/\$1"; }
ui_start() { rec UI; NEXT=\$((NEXT + 1)); echo "life \$NEXT" > "$U/ui/log"; [ "\$UI_OK" = 0 ] || proc openp2000-ui "\$NEXT"; }
in_root() { rec "ROOT \$*"; NEXT=\$((NEXT + 1)); [ "\$CORE_OK" = 0 ] || proc livi-core "\$NEXT"; }
pause() { C=\$((C + \$1)); events; [ "\$C" -lt $1 ] || exit 0; }
events() { :; $2
}
proc sh 1; proc openp2000-ui 310; proc livi-core 669
events
keep
END
	sh "$T/k.sh" > "$T/out" 2>&1
}
trace() { tr '\n' '|' < "$U/trace"; }
see() { echo "[$(trace)] [$(tail -n +5 "$U/run/status" | tr '\n' '|')] [$(head -c 300 "$T/out")]"; }
# what the keeper itself printed besides the status lines mark() says
noise() { grep -v '^p2000-autostart: ' "$T/out"; }

run 200 ""
[ ! -s "$U/trace" ] && [ ! -e "$U/run/restarted" ] && [ -z "$(noise)" ] && ok "keep: both run: nothing is started" || bad "keep: quiet $(see)"
[ "$(cat "$U/panic")" = 10 ] && grep -q '^60.5 panic restarts the unit after 10 s from now on$' "$U/run/status" && ok "keep: from 60 s of uptime a panic restarts the unit" || bad "keep: panic $(cat "$U/panic") $(see)"
run 55 ""
[ "$(cat "$U/panic")" = 0 ] && ok "keep: before that a panic stays on the screen" || bad "keep: panic early"

run 200 '[ $C != 100 ] || gone 310'
[ "$(trace)" = "100 UI|" ] && grep -q '^100.5 ui-restart 1 of 3 (the UI had ended)$' "$U/run/status" && [ "$(cat "$U/ui/log.crash")" = "first life" ] && [ -e "$U/run/restarted" ] &&
	ok "keep: the UI ended: started again at the next look, its log kept" || bad "keep: ui $(see)"
run 200 '[ $C != 100 ] || proc openp2000-ui 310 Z'
[ "$(trace)" = "100 UI|" ] && ok "keep: a zombie is not running" || bad "keep: zombie $(see)"
run 200 '[ $C != 100 ] || proc other 310'
[ "$(trace)" = "100 UI|" ] && ok "keep: another program with the UI's old pid is not the UI" || bad "keep: pid taken $(see)"
run 400 'UI_OK=0; [ $C != 100 ] || gone 310'
[ "$(trace)" = "100 UI|110 UI|140 UI|" ] && [ "$(grep -c ' ui-restart given up after 3$' "$U/run/status")" = 1 ] && [ "$(cat "$U/ui/log.crash")" = "first life" ] &&
	ok "keep: a UI that always dies: three starts with 10 and 30 s between them, then none" || bad "keep: crash loop $(see)"
run 1000 '[ $C != 100 ] || gone 310; [ $C != 900 ] || gone 501; [ $C != 905 ] || gone 502'
[ "$(trace)" = "100 UI|900 UI|910 UI|" ] && [ "$(grep -c 'ui-restart 1 of 3' "$U/run/status")" = 2 ] && ok "keep: after ten good minutes the count starts again" || bad "keep: count $(see)"

run 200 '[ $C != 100 ] || gone 669'
[ "$(trace)" = "105 ROOT openp2000-carplay restart|" ] && grep -q '^105.5 livi-restart 1 of 3 (livi-core had ended)$' "$U/run/status" && [ "$(cat "$U/root/tmp/livi-core.log.crash")" = "core's first life" ] &&
	ok "keep: livi-core ended: restarted after two looks, its log kept" || bad "keep: core $(see)"
run 200 '[ $C != 100 ] || gone 669; [ $C != 105 ] || proc livi-core 700'
[ ! -s "$U/trace" ] && ok "keep: a restart by hand in between: left alone" || bad "keep: gap $(see)"
run 200 "[ \$C != 100 ] || { gone 669; rm -f '$T/u/root/run/want'; }"
[ ! -s "$U/trace" ] && ok "keep: stopped with openp2000-carplay stop: not started again" || bad "keep: stop $(see)"
run 400 'CORE_OK=0; [ $C != 100 ] || gone 669'
[ "$(grep -c ROOT "$U/trace")" = 3 ] && grep -q ' livi-restart given up after 3$' "$U/run/status" && ok "keep: a core that always dies: three restarts, then none" || bad "keep: core loop $(see)"
run 200 '[ $C != 100 ] || { gone 310; gone 669; }'
[ "$(trace)" = "100 UI|105 ROOT openp2000-carplay restart|" ] && ok "keep: both ended: the UI first (else core would start the key bridge)" || bad "keep: both $(see)"
run 200 ": > '$T/u/mnt/p2000-keep.off'; [ \$C != 100 ] || { gone 310; gone 669; }"
[ ! -s "$U/trace" ] && [ "$(cat "$U/panic")" = 0 ] && ok "keep: p2000-keep.off on the stick: nothing" || bad "keep: off $(see)"
run 200 "[ \$C != 100 ] || { : > '$T/u/run/off'; gone 310; gone 669; }"
[ ! -s "$U/trace" ] && ok "keep: switched off in /run while it runs: nothing" || bad "keep: off in /run $(see)"

run 200 "[ \$C != 30 ] || head -c 1500 /dev/zero | tr '\\0' x > '$T/u/root/tmp/livi-core.log'"
[ "$(wc -c < "$U/root/tmp/livi-core.log.1" | tr -d ' ')" = 1500 ] && [ ! -s "$U/root/tmp/livi-core.log" ] && ok "keep: core's log over the limit: now .1, and empty" || bad "keep: log $(ls -l "$U/root/tmp")"
run 200 ""
[ ! -e "$U/root/tmp/livi-core.log.1" ] && ok "keep: a short log is left alone" || bad "keep: short log"
# core must append, or its next line after the cut would leave a hole as long as the old log
grep -q 'setsid "$APP/livi-core" >> "$CLOG"' "$K/rootfs/files/usr/local/sbin/openp2000-carplay" && ok "keep: openp2000-carplay starts core with an appending log" || bad "keep: core's log is not appended to"

# the add-on root's failure counter (addon_watch): a start in which the keeper had to help is not healthy
watch() {
	U=$T/w; rm -rf "$U"; mkdir -p "$U/state"; : > "$U/out"
	printf '%s\n' "5.0 ui started" "12.0 livi started" "19.0 done 0" > "$U/status"
	[ -z "$1" ] || : > "$U/restarted"
	(
		ADDON_STATE_DIR=$U/state ADDON_STATUS=$U/status ADDON_RESTARTED=$U/restarted
		. "$K/install/addon-root.sh"
		say() { echo "$*" >> "$U/out"; }
		grep() { case $* in *"/proc/mounts") return 0 ;; esac; command grep "$@"; }
		sleep() { :; }; sync() { :; }; pidof() { echo 1; }
		addon_watch 7
	)
}
watch ""
[ "$(cat "$T/w/state/openmmi-addon/boots")" = "7 0" ] && ok "keep: a healthy start clears the add-on's failure counter" || bad "keep: add-on counter $(cat "$T/w/state/openmmi-addon/boots") $(cat "$T/w/out")"
watch 1
[ "$(cat "$T/w/state/openmmi-addon/boots")" = "7 1" ] && ok "keep: a start with a restart in it does not" || bad "keep: add-on counter after a restart $(cat "$T/w/state/openmmi-addon/boots") $(cat "$T/w/out")"

echo "keeper checks failed: $fails"
exit "$fails"
