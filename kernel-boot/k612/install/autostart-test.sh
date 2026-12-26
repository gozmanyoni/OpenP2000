#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# autostart-test.sh K612_DIR - offline checks of the install autostart
# (install/p2000-autostart on top of initramfs/p2000-autostart) and of
# install/hostapd-wait. Both scripts are loaded as libraries; every primitive
# that would mount, load a module or touch the system is a stub that records
# what it would do, on a fake unit in a temporary directory. The stick hygiene
# (update -> update.done) runs its real code on files there. install/verify.sh
# runs it; not part of the initramfs. Prints "ok:"/"FAIL:" lines; exit status
# = number of failures.
set -u
export LC_ALL=C	# byte-wise tr/grep on the fake zImage (as BusyBox on the unit)
K=$1
T=$(mktemp -d) || exit 1
trap 'rm -rf "$T"' EXIT
fails=0
ok() { echo "ok: install: $*"; }
bad() { echo "FAIL: install: $*"; fails=$((fails + 1)); }
GROUPS_ALL="bt i2c audio media"
ID=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef

# A fake unit in $U: initramfs manifests in $U/mods, the stick in $U/mnt, the
# modules image content in $U/img (what kmod_mount "mounts" at $U/kmod).
fresh() {
	U=$T/u; rm -rf "$U"; mkdir -p "$U/mods" "$U/img/firmware/rtl_bt" "$U/state" "$U/root/etc" "$U/root/run" "$U/run" "$U/mnt" "$U/etc"
	: > "$U/root/etc/p2000-root"; : > "$U/state/carry"
	echo kid-1 > "$U/etc/p2000-kernel-id"; cp "$U/etc/p2000-kernel-id" "$U/img/p2000-kernel-id"
	for g in $GROUPS_ALL; do
		mkdir -p "$U/mods/$g" "$U/img/$g"
		for m in 1 2 3; do echo "$g-m$m.ko" >> "$U/mods/$g/load-order.txt"; echo "$g$m" > "$U/img/$g/$g-m$m.ko"; done
		echo "sums-$g" > "$U/mods/$g/SHA256SUMS"
		cp "$U/mods/$g/load-order.txt" "$U/mods/$g/SHA256SUMS" "$U/img/$g/"
	done
	: > "$U/mnt/p2000-modules.sqsh"
	mkdir -p "$U/img/bin"; printf '#!/bin/sh\n' > "$U/img/bin/p2000-mcu-ready"; chmod 755 "$U/img/bin/p2000-mcu-ready"
	mkdir -p "$U/img/revcam"; for m in i2c-algo-bit i2c-gpio ark-revcam; do echo "$m" > "$U/img/revcam/$m.ko"; done
	printf 'kernel\r\n' > "$U/mnt/update"
	zimage "$ID"
	echo "$ID" > "$U/state/dt-id"
	echo rw > "$U/state/mode"
}
# zimage ID: a fake zImage whose appended device tree names ID
zimage() {
	{ head -c 70000 /dev/urandom | tr -d 'p'; printf '\320\015\376\355\000\000\000\001\000\000\000\053%s\000\000\000\000\011' "$1"; } > "$U/mnt/zImage"
}
run() {
	cat > "$T/run.sh" <<EOF
P2000_INSTALL_LIB=1 P2000_AUTOSTART_BASE="$K/initramfs/p2000-autostart" P2000_HYGIENE_LIB="$K/install/stick-hygiene.sh"
. "$K/install/p2000-autostart"
U="$U"
ROOT=\$U/root MODS=\$U/mods STATUS=\$U/run/status LOCK=\$U/run/lock SETTINGS=\$U/mnt/p2000-openmmi.conf UI_BIN=/nonexistent
AUDIO_RC=\$U/run/audio-rc BT_RC=\$U/run/bt-rc TIMES_LINK=\$U/run/boot-times-link MCU_RC=\$U/run/mcu-rc
CORE_LOG=\$U/root/tmp/livi-core.log LIVI_T=\$U/run/livi-t MEDIA_RC=\$U/run/media-rc
# the shared autostart's background waits (initramfs/autostart-test.sh tests them): 0.3 s per poll
poll_pause() { echo >> "\$U/run/clock"; }
clock_ds() { echo \$((100 + \$(cat "\$U/run/clock" 2>/dev/null | wc -l) * 3)); }
wlan_present() { [ ! -e "\$U/state/nowlan" ]; }
STICK=\$U/mnt KMOD_IMG=\$U/mnt/p2000-modules.sqsh KMOD_DIR=\$U/kmod KERNEL_ID=\$U/etc/p2000-kernel-id
UPDATE_STATUS=\$U/run/update.status MCU_ENABLE=\$U/mnt/p2000-mcu-ready.enable MCU_LOG=\$U/run/mcu.log
rec() { printf '%s\n' "\$*" >> "\$U/trace"; }
now() { echo 1.0; }
pause() { :; }
fb_is_lcd() { [ -e "\$U/state/lcd" ]; }
lcd_start() { rec LCD_START; : > "\$U/state/lcd"; }
mod_loaded() { [ -e "\$U/state/mod-\$1" ]; }
group_ready() { [ -e "\$U/state/mod-\$1-m3.ko" ]; }
ui_running() { [ -e "\$U/state/ui" ]; }
ui_start() { rec UI_START; : > "\$U/state/ui"; }
outer() { rec "OUTER \$1"; }
in_root() { rec "ROOT \$*"; case "\$*" in "openp2000-carplay start") : > "\$U/state/livi" ;; esac; }
livi_running() { [ -e "\$U/state/livi" ]; }
config_present() { [ -e "\$U/state/config" ]; }
have_passphrase_source() { [ -e "\$U/state/carry" ]; }
net_settled() { :; }
write_config() { rec CONFIG; : > "\$U/state/config"; }
running_zimage_id() { cat "\$U/state/dt-id" 2>/dev/null; }
stick_mode() { cat "\$U/state/mode"; }
stick_remount() { rec "REMOUNT \$1"; [ ! -e "\$U/state/wp" ] || return 1; echo "\$1" > "\$U/state/mode"; }
fat_errors() { [ -e "\$U/state/faterr" ]; }
_real_rename() { mv -f "\$STICK/update" "\$STICK/update.done"; }
stick_rename() { [ "\$(cat "\$U/state/mode")" = rw ] || { echo "mv: Read-only file system" >&2; return 1; }; rec RENAME; _real_rename; }
kmod_mounted() { [ -e "\$U/state/mounted" ]; }
kmod_mount() { rec MOUNT; [ ! -e "\$U/state/mountfail" ] || return 1; mkdir -p "\$KMOD_DIR" && cp -R "\$U/img/." "\$KMOD_DIR/" && : > "\$U/state/mounted"; }
kmod_umount() { rec UMOUNT; rm -rf "\$KMOD_DIR" "\$U/state/mounted"; }
fw_path_set() { rec "FWPATH \$1"; }
mcu_ready_send() { rec MCU_SEND; return \$(cat "\$U/state/mcu-rc" 2>/dev/null || echo 0); }
kmod_insmod() { rec "INSMOD \${1#\$U/}"; [ -f "\$1" ] || return 1; : > "\$U/state/mod-\${1##*/}"; }
REVCAM_RC=\$U/run/revcam-rc REVCAM_ARGS=\$U/run/revcam.args REVCAM_VIEW=\$U/run/revcam.view REVCAM_STICK_WAIT_S=3 REVCAM_STICK_LOCK=\$U/run/revcam-stick.lock
revcam_rmmod() { rec RMMOD; rm -f "\$U/state/mod-ark-revcam.ko"; }
revcam_reversing() { [ -e "\$U/state/reversing" ]; }
revcam_insmod() { f=\$1; shift; rec "REVCAM \${f#\$U/} \$*"; [ ! -e "\$U/state/revcam-fail" ] || return 1; : > "\$U/state/mod-\${f##*/}"; }
$1
main
EOF
	: > "$U/trace"
	sh "$T/run.sh" > "$U/out" 2>&1
}
st() { grep "^1.0 $1 " "$U/run/status" | head -n 1 | cut -d' ' -f3-; }
last_status() { tail -n 1 "$U/run/status" | cut -d' ' -f2-; }

# ---- the whole run --------------------------------------------------------------
fresh; run ""
[ "$(last_status)" = "done 0" ] && ok "fresh unit: every step, done 0" || { cat "$U/out"; bad "fresh unit: status $(last_status)"; }
# (the Bluetooth and MFi groups load in the background from right after these: their lines can
# come anywhere before services-bt, see "Bluetooth's part" below)
[ "$(cut -d' ' -f2 "$U/run/status" | grep -v -x -e bt -e i2c | sed -n '1,5p' | tr '\n' ' ')" = "start update modules mcu-ready lcd " ] &&
	ok "status: start, update, modules, mcu-ready, then the shared steps" || bad "status order: $(cut -d' ' -f2 "$U/run/status" | tr '\n' ' ')"
[ ! -e "$U/mnt/update" ] && [ "$(cat "$U/mnt/update.done")" = "$(printf 'kernel\r')" ] && [ "$(st update)" = "renamed to update.done" ] &&
	ok "kernel-only update with the running kernel's zImage: renamed to update.done" || bad "update not renamed: $(st update)"
# audio loads in the background (from services-bt on): its own order only
want="INSMOD kmod/bt/bt-m1.ko INSMOD kmod/bt/bt-m2.ko INSMOD kmod/bt/bt-m3.ko INSMOD kmod/i2c/i2c-m1.ko INSMOD kmod/i2c/i2c-m2.ko INSMOD kmod/i2c/i2c-m3.ko INSMOD kmod/media/media-m1.ko INSMOD kmod/media/media-m2.ko INSMOD kmod/media/media-m3.ko"
[ "$(grep '^INSMOD' "$U/trace" | grep -v -e /audio/ -e /revcam/ | tr '\n' ' ' | sed 's/ $//')" = "$want" ] &&
	[ "$(grep '^INSMOD kmod/audio/' "$U/trace" | tr '\n' ' ' | sed 's/ $//')" = "INSMOD kmod/audio/audio-m1.ko INSMOD kmod/audio/audio-m2.ko INSMOD kmod/audio/audio-m3.ko" ] &&
	ok "modules: read from the mounted p2000-modules.sqsh, bt i2c media in order, audio in its own order" || bad "module paths: $(grep '^INSMOD' "$U/trace" | tr '\n' ' ')"
grep -qx "FWPATH $U/kmod/firmware" "$U/trace" && [ "$(grep -n -m1 FWPATH "$U/trace" | cut -d: -f1)" -lt "$(grep -n -m1 INSMOD "$U/trace" | cut -d: -f1)" ] &&
	ok "firmware path set to the image's firmware/ before the first module" || bad "firmware path: $(grep FWPATH "$U/trace")"
[ "$(grep -c '^MOUNT$' "$U/trace")" = 1 ] && [ -f "$U/kmod/bt/bt-m1.ko" ] && [ -f "$U/mods/bt/load-order.txt" ] && ! grep -q UMOUNT "$U/trace" &&
	ok "image mounted once and kept; nothing deleted from it; manifests kept" || bad "image handling: $(tr '\n' '|' < "$U/trace")"
grep -q "^1.0 modules from p2000-modules.sqsh (kid-1)$" "$U/run/status" && ok "status names the kernel id" || bad "modules status: $(st modules)"

# second run, lock held: nothing at all
: > "$U/trace"; run ""; [ ! -s "$U/trace" ] && ok "a second instance while the lock is held does nothing" || bad "lock not respected"
# re-run with the lock removed: image already mounted, no second mount, update now absent
rm -rf "$U/run/lock"; run ""
! grep -q '^MOUNT$\|^INSMOD' "$U/trace" && [ "$(st update)" = "none on the stick" ] && [ "$(last_status)" = "done 0" ] &&
	ok "re-run: no second mount or insmod, no update file reported as none" || bad "re-run: $(tr '\n' '|' < "$U/trace") / $(st update)"

# ---- update hygiene cases --------------------------------------------------------
fresh; printf 'kernel userdata\r\n' > "$U/mnt/update"; run ""
[ -f "$U/mnt/update" ] && [ ! -e "$U/mnt/update.done" ] && [ "$(st update)" = "kept (not kernel-only)" ] &&
	ok "update with another token: kept" || bad "other token: $(st update)"
fresh; { printf 'kernel\n'; head -c 100 /dev/zero | tr '\0' ' '; } > "$U/mnt/update"; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "kept (not kernel-only)" ] && ok "over-long update file: kept" || bad "long update: $(st update)"
fresh; printf 'KERNEL\r\n' > "$U/mnt/update"; run ""
[ -f "$U/mnt/update" ] && ok "only the exact token kernel counts" || bad "KERNEL renamed"
fresh; rm "$U/mnt/update"; run ""
[ "$(st update)" = "none on the stick" ] && [ ! -e "$U/mnt/update.done" ] && [ "$(last_status)" = "done 0" ] && ok "no update file: nothing to do" || bad "no update: $(st update)"
fresh; zimage fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "kept (the stick's zImage is not the running kernel)" ] &&
	ok "stick zImage of another build (a pending flash): kept" || bad "other zImage: $(st update)"
fresh; rm "$U/mnt/zImage"; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "kept (the stick's zImage is not the running kernel)" ] && ok "no zImage on the stick: kept" || bad "no zImage: $(st update)"
fresh; rm "$U/state/dt-id"; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "kept (this kernel has no zImage id)" ] && ok "kernel without a zImage id: kept" || bad "no id: $(st update)"
fresh; mkdir "$U/mnt/update.done"; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "kept (update.done is not a file)" ] && ok "update.done a directory: kept" || bad "update.done dir: $(st update)"
fresh; echo old > "$U/mnt/update.done"; run ""
[ ! -e "$U/mnt/update" ] && [ "$(cat "$U/mnt/update.done")" = "$(printf 'kernel\r')" ] && ok "an old update.done is replaced" || bad "old update.done: $(st update)"
fresh; echo ro > "$U/state/mode"; run ""
[ ! -e "$U/mnt/update" ] && [ "$(grep '^REMOUNT' "$U/trace" | tr '\n' ' ')" = "REMOUNT rw REMOUNT ro " ] &&
	[ "$(cat "$U/state/mode")" = ro ] && [ "$(st update)" = "renamed to update.done (stick read-write for the rename)" ] &&
	ok "read-only stick: opened for the rename only, read-only again" || bad "ro stick: $(st update) / $(grep REMOUNT "$U/trace" | tr '\n' ' ')"
fresh; echo ro > "$U/state/mode"; : > "$U/state/faterr"; run ""
[ -f "$U/mnt/update" ] && ! grep -q REMOUNT "$U/trace" && [ "$(st update)" = "kept (stick read-only after FAT errors)" ] &&
	ok "read-only after FAT errors: kept, never remounted" || bad "fat errors: $(st update)"
fresh; echo ro > "$U/state/mode"; : > "$U/state/wp"; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "kept (stick read-only, write-protected?)" ] && [ "$(last_status)" = "done 0" ] &&
	ok "write-protected stick: kept, the run goes on (done 0)" || bad "write-protected: $(st update) / $(last_status)"
fresh; echo none > "$U/state/mode"; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "kept (stick not mounted)" ] && ok "stick not in the mount table: kept" || bad "unmounted: $(st update)"

# ---- modules image refusals ---------------------------------------------------------
fresh; rm "$U/mnt/p2000-modules.sqsh"; run ""
[ "$(st modules)" = "failed (no p2000-modules.sqsh on the stick)" ] && grep -q "bt failed (insmod bt-m1.ko)" "$U/run/status" &&
	grep -q "ROOT openp2000-carplay start" "$U/trace" && [ ! -e "$U/mnt/update" ] &&
	ok "no modules image: reported, groups fail, the rest (update, UI, services, LIVI) still runs" || bad "no image: $(tr '\n' '|' < "$U/run/status")"
fresh; echo kid-2 > "$U/img/p2000-kernel-id"; run ""
grep -qx UMOUNT "$U/trace" && ! grep -q FWPATH "$U/trace" && [ "$(st modules)" = "failed (p2000-modules.sqsh was built for another kernel: id)" ] &&
	[ -z "$(ls "$U/state" | grep '^mod-')" ] && ok "image from another build (id): unmounted, no firmware path, nothing loaded from it" || bad "id mismatch: $(st modules)"
fresh; echo other > "$U/img/audio/SHA256SUMS"; run ""
[ "$(st modules)" = "failed (p2000-modules.sqsh was built for another kernel: audio)" ] && grep -qx UMOUNT "$U/trace" &&
	ok "image whose audio SHA256SUMS differ: refused" || bad "sums mismatch: $(st modules)"
fresh; : > "$U/state/mountfail"; run ""
[ "$(st modules)" = "failed (cannot mount p2000-modules.sqsh)" ] && ok "mount failure reported" || bad "mount failure: $(st modules)"

# ---- init already did the hygiene ------------------------------------------------
fresh; echo "renamed to update.done" > "$U/run/update.status"; run ""
[ -f "$U/mnt/update" ] && [ "$(st update)" = "renamed to update.done (by init at the stick mount)" ] &&
	ok "init's hygiene result is reported, the rule is not applied twice" || bad "init status: $(st update)"

# ---- MCU ready command (opt-in) -----------------------------------------------------
fresh; run ""
[ "$(st mcu-ready)" = "off (no p2000-mcu-ready.enable on the stick, no /etc/openp2000/mcu-ready.enable in the root)" ] && ! grep -q MCU_SEND "$U/trace" &&
	ok "mcu-ready: nothing sent with neither the stick's nor the root's enable file" || bad "mcu-ready default: $(st mcu-ready)"
fresh; : > "$U/mnt/p2000-mcu-ready.enable"; run ""
[ "$(st mcu-ready)" = "sent (enabled by p2000-mcu-ready.enable on the stick)" ] && [ "$(grep -c MCU_SEND "$U/trace")" = 1 ] && [ "$(last_status)" = "done 0" ] &&
	ok "mcu-ready: one send with the enable file on the stick, status names it" || bad "mcu-ready enabled: $(st mcu-ready)"
# the send runs in the background: a slow one (1 s here) holds neither the LCD, the UI nor Bluetooth;
# its status line comes when it has finished, at the latest right before "done"
fresh; : > "$U/mnt/p2000-mcu-ready.enable"; run 'mcu_ready_send() { sleep 1; rec MCU_SEND; return 0; }'
o=$(cut -d' ' -f2 "$U/run/status" | tr '\n' ' ')
[ "$(grep -n -m1 '^MCU_SEND' "$U/trace" | cut -d: -f1)" -gt "$(grep -n -m1 '^UI_START' "$U/trace" | cut -d: -f1)" ] &&
	[ "$(grep -n -m1 '^MCU_SEND' "$U/trace" | cut -d: -f1)" -gt "$(grep -n -m1 '^INSMOD kmod/bt/bt-m3.ko' "$U/trace" | cut -d: -f1)" ] &&
	case "$o" in "start update modules lcd "*" mcu-ready revcam done ") true ;; *) false ;; esac &&
	[ "$(st mcu-ready)" = "sent (enabled by p2000-mcu-ready.enable on the stick)" ] && [ "$(last_status)" = "done 0" ] &&
	grep -q "autostart mcu-ready sending in the background" "$U/root/run/p2000-boot-times" &&
	ok "mcu-ready: same gate and send, in the background (LCD, UI, Bluetooth do not wait); marked before done" || bad "mcu-ready background: $o / $(tr '\n' '|' < "$U/trace")"
fresh; mkdir -p "$U/root/etc/openp2000"; : > "$U/root/etc/openp2000/mcu-ready.enable"; run ""
[ "$(st mcu-ready)" = "sent (enabled by /etc/openp2000/mcu-ready.enable in the root)" ] && [ "$(grep -c MCU_SEND "$U/trace")" = 1 ] &&
	ok "mcu-ready: one send with the root's /etc/openp2000/mcu-ready.enable (no stick file), status names it" || bad "mcu-ready root: $(st mcu-ready)"
fresh; mkdir -p "$U/root/etc/openp2000"; : > "$U/root/etc/openp2000/mcu-ready.enable"; : > "$U/mnt/p2000-mcu-ready.enable"; run ""
[ "$(st mcu-ready)" = "sent (enabled by p2000-mcu-ready.enable on the stick)" ] && [ "$(grep -c MCU_SEND "$U/trace")" = 1 ] &&
	ok "mcu-ready: both enable files: one send (the stick's named)" || bad "mcu-ready both: $(st mcu-ready)"
fresh; mkdir -p "$U/root/etc/openp2000"; : > "$U/root/etc/openp2000/mcu-ready.enable"; : > "$U/mnt/p2000-mcu-ready.enable"; : > "$U/mnt/p2000-mcu-ready.off"; run ""
[ "$(st mcu-ready)" = "off (p2000-mcu-ready.off on the stick)" ] && ! grep -q MCU_SEND "$U/trace" && [ "$(last_status)" = "done 0" ] &&
	ok "mcu-ready: p2000-mcu-ready.off on the stick overrides both enable files, nothing sent" || bad "mcu-ready off: $(st mcu-ready)"
fresh; mkdir -p "$U/root/etc/openp2000"; : > "$U/root/etc/openp2000/mcu-ready.enable"; : > "$U/mnt/p2000-mcu-ready.off"; run ""
[ "$(st mcu-ready)" = "off (p2000-mcu-ready.off on the stick)" ] && ! grep -q MCU_SEND "$U/trace" &&
	ok "mcu-ready: p2000-mcu-ready.off overrides the root's enable file" || bad "mcu-ready off root: $(st mcu-ready)"
fresh; : > "$U/mnt/p2000-mcu-ready.enable"; echo 3 > "$U/state/mcu-rc"; run ""
[ "$(st mcu-ready)" = "failed (port cannot transmit: receive-only or no transmit gate in the device tree; enabled by p2000-mcu-ready.enable on the stick)" ] && [ "$(last_status)" = "done 1" ] &&
	grep -q "ROOT openp2000-carplay start" "$U/trace" && ok "mcu-ready: port without a gate reported (exit 3), the run goes on" || bad "mcu-ready rx-only: $(st mcu-ready)"
fresh; : > "$U/mnt/p2000-mcu-ready.enable"; echo 4 > "$U/state/mcu-rc"; run ""
[ "$(st mcu-ready)" = "failed (gate reports a wrong byte count; see /var/log/mcu.log; enabled by p2000-mcu-ready.enable on the stick)" ] && [ "$(grep -c MCU_SEND "$U/trace")" = 1 ] &&
	[ "$(last_status)" = "done 1" ] && ok "mcu-ready: a wrong gate count reported (exit 4), not retried, the run goes on" || bad "mcu-ready gate count: $(st mcu-ready)"
fresh; : > "$U/mnt/p2000-mcu-ready.enable"; rm "$U/mnt/p2000-modules.sqsh"; run ""
[ "$(st mcu-ready)" = "failed (no p2000-mcu-ready: modules image not attached; enabled by p2000-mcu-ready.enable on the stick)" ] && ! grep -q MCU_SEND "$U/trace" &&
	ok "mcu-ready: no tool without the modules image" || bad "mcu-ready no image: $(st mcu-ready)"

# ---- the LCD start under the boot splash (research/boot-branding.md) -------------------
SPL='lcd_start() { splash_lcd_start; }
splash_state() { cat "$U/state/splash" 2>/dev/null; }
splash_write() { rec "SPLASH $1"; s=$(cat "$U/state/splash" 2>/dev/null); case $1 in redraw) [ "$s" = splash ] || [ "$s" = off ] ;; console) [ "$s" = splash ] && echo console > "$U/state/splash" ;; *) return 1 ;; esac; }
lcd_driver_start() { rec LCD_DRIVER; [ -e "$U/state/lcdfail" ] && return 0; : > "$U/state/lcd"; case "$(cat "$U/state/splash" 2>/dev/null)" in splash|console) echo off > "$U/state/splash" ;; esac; }
console_quiet() { rec QUIET; }
console_bind() { rec "BIND $1"; }
console_say() { rec "CONSOLE_SAY $*"; }
console_log_tail() { rec LOGTAIL; }
FB_MARK=$U/state/fbmark/x'
seq_of() { grep -E '^(QUIET|LCD_DRIVER|BIND|SPLASH|UI_START|OUTER prep|CONSOLE_SAY|LOGTAIL)' "$U/trace" | sed 's/^CONSOLE_SAY.*/CONSOLE_SAY/' | tr '\n' ' ' | sed 's/ $//'; }
fresh; echo splash > "$U/state/splash"; run "$SPL"
[ "$(seq_of)" = "QUIET LCD_DRIVER BIND 0 SPLASH redraw OUTER prep UI_START" ] && [ -e "$U/state/fbmark/x" ] && [ "$(st lcd)" = started ] &&
	[ "$(last_status)" = "done 0" ] && grep -q "splash: kept on the LCD's first page" "$U/out" &&
	ok "splash: console quiet, LCD start, fbcon unbound, picture redrawn, prep's clear skipped, then the UI" || bad "splash: sequence $(seq_of)"
fresh; echo console > "$U/state/splash"; run "$SPL"
[ "$(seq_of)" = "LCD_DRIVER OUTER prep UI_START" ] && [ ! -e "$U/state/fbmark/x" ] &&
	ok "splash: console showing (p2000-diag.on): the LCD start as before" || bad "splash: console case $(seq_of)"
fresh; run "$SPL"
[ "$(seq_of)" = "LCD_DRIVER OUTER prep UI_START" ] && ok "splash: a kernel without the splash: the LCD start as before" || bad "splash: no-splash case $(seq_of)"
fresh; echo splash > "$U/state/splash"; echo CP_UI=0 > "$U/mnt/p2000-openmmi.conf"; run "$SPL"
[ "$(seq_of)" = "LCD_DRIVER OUTER prep" ] && [ "$(st ui)" = "off (CP_UI=0)" ] && ! grep -q '^BIND 1' "$U/trace" &&
	ok "splash: CP_UI=0: no redraw (nothing would replace it), the start as before" || bad "splash: CP_UI=0 $(seq_of)"
fresh; echo splash > "$U/state/splash"; run "$SPL
ui_start() { rec UI_START; return 1; }"
[ "$(seq_of)" = "QUIET LCD_DRIVER BIND 0 SPLASH redraw OUTER prep UI_START BIND 1 CONSOLE_SAY" ] && grep -q "^1.0 ui failed" "$U/run/status" &&
	grep -q "^CONSOLE_SAY OpenP2000: the UI is not running" "$U/trace" &&
	ok "splash: the UI fails after the redraw: fbcon back on the LCD with a message" || bad "splash: ui failed $(seq_of)"
fresh; echo splash > "$U/state/splash"; : > "$U/state/lcdfail"; run "$SPL"
grep -q "^1.0 lcd failed" "$U/run/status" && [ "$(seq_of)" = "QUIET LCD_DRIVER SPLASH console CONSOLE_SAY LOGTAIL" ] && [ "$(cat "$U/state/splash")" = console ] &&
	ok "splash: the LCD driver does not come up: no unbind, the console shown with the kernel's last lines" || bad "splash: lcd failed $(seq_of)"

# ---- the audio wait's trigger: core's real log lines ------------------------------
# poll N adds $U/state/log-at-N to core's log (both background waits poll)
LOGPOLL='poll_pause() {
	echo >> "$U/run/clock"; pn=$(wc -l < "$U/run/clock"); rec POLL
	for lf in "$U"/state/log-at-*; do
		[ -e "$lf" ] && [ "${lf##*-}" -le "$pn" ] || continue
		mkdir -p "${CORE_LOG%/*}"; mv "$lf" "$U/state/used-${lf##*/}" && cat "$U/state/used-${lf##*/}" >> "$CORE_LOG"
	done
	# state/livi-at-N: at poll N the clock stands until the LIVI start is recorded. The
	# clock counts polls; without this a fast machine reaches the caps during a real sleep.
	[ -e "$U/state/livi-at-$pn" ] || return 0
	w=0; while [ ! -s "$LIVI_T" ] && [ $w -lt 200 ]; do sleep 0.05; w=$((w + 1)); done
}'
# the lines as core writes them on the unit (run5, 2026-12-18; a made-up address in place of the masked one)
PUBLISHED='[00:00:17.077] [uptime 17.077] [helper] [cp] published _airplay._tcp port=59145 deviceid=02:00:00:00:00:01'
ADAPTER='[00:00:18.692] [uptime 18.692] [helper] [helper] adapter 02:00:00:00:00:01 up (RFCOMM ch 3)'
CONNECTED='[00:00:20.688] [uptime 20.688] [helper] [bt] phone connected mac=02:00:00:00:00:02'
SESSION='[00:00:21.428] [uptime 21.428] [core] active session #1'
polls_before_audio() { awk '/^POLL$/{n++} /^ROOT openp2000-services start audio$/{print n; exit}' "$U/trace"; }
fresh; echo "$PUBLISHED" > "$U/state/log-at-2"; echo "$ADAPTER" > "$U/state/log-at-8"; run "$LOGPOLL"
grep -q "^1.0 audio-wait adapter up after " "$U/run/status" && [ "$(polls_before_audio)" -ge 8 ] && [ "$(last_status)" = "done 0" ] &&
	ok "audio waits for core's real 'adapter ... up (RFCOMM' line, not the Bonjour line before it" ||
	bad "audio trigger: $(polls_before_audio) polls, $(tr '\n' '|' < "$U/run/status")"
fresh; echo "$PUBLISHED" > "$U/state/log-at-2"; run "$LOGPOLL"
grep -q "^1.0 audio-wait livi + 8.0 s after " "$U/run/status" && grep -q "^1.0 services-audio ok$" "$U/run/status" &&
	ok "the Bonjour line alone does not start audio; the livi + 8 s cap still does" || bad "published alone: $(tr '\n' '|' < "$U/run/status")"
# core's log is read only once LIVI's start is recorded (carplay start returns after poll 5 here)
fresh; echo "$ADAPTER" > "$U/state/log-at-1"; : > "$U/state/livi-at-5"; run "$LOGPOLL
in_root() { rec \"ROOT \$*\"; case \"\$*\" in \"openp2000-carplay start\") w=0; while [ \"\$(wc -l < \"\$U/run/clock\" 2>/dev/null || echo 0)\" -lt 5 ] && [ \$w -lt 100 ]; do sleep 0.05; w=\$((w + 1)); done; : > \"\$U/state/livi\" ;; esac; }"
grep -q "^1.0 audio-wait adapter up after " "$U/run/status" && [ "$(polls_before_audio)" -ge 5 ] &&
	ok "core's log is not read before LIVI's start is recorded; then its adapter line counts" ||
	bad "log read before LIVI's start: $(polls_before_audio) polls, $(tr '\n' '|' < "$U/run/status")"
fresh; echo "$CONNECTED" > "$U/state/log-at-3"; run "$LOGPOLL"
grep -q "^1.0 audio-wait adapter up after " "$U/run/status" && ok "without the adapter line, the phone's connect starts audio" || bad "connect: $(tr '\n' '|' < "$U/run/status")"
fresh; echo "$SESSION" > "$U/state/log-at-3"; run "$LOGPOLL"
grep -q "^1.0 audio-wait adapter up after " "$U/run/status" && ok "a session (wired too) starts audio" || bad "session: $(tr '\n' '|' < "$U/run/status")"
! grep -q '02:00:00' "$U/run/status" "$U/root/run/p2000-boot-times" "$U/out" && ok "no address from core's log in the records" || bad "an address in a record"
# the override is the shared audio_start with only its trigger line changed
b=$(sed -n '/^audio_start() {/,/^}/p' "$K/initramfs/p2000-autostart" | grep -v 'core_log_has')
i=$(sed -n '/^audio_start() {/,/^}/p' "$K/install/p2000-autostart" | grep -v 'core_log_has')
[ -n "$b" ] && [ "$b" = "$i" ] && ok "install audio_start() = the shared one but for the trigger" || bad "install audio_start() drifted from the shared one"

# ---- Bluetooth's part from the start, beside the picture (research/boot-wave3-scripts-20261218.md) ----
# The services' start waits (5 s at most) until LIVI's configuration is written, and the LCD's
# start waits until the services' start has been asked for: in the shared order (services after
# the LCD, the UI and the groups, and before the config) both would time out ("LATE").
BTBG='lcd_start() { w=0; while ! grep -q "^ROOT openp2000-services start bt$" "$U/trace" && [ $w -lt 100 ]; do sleep 0.05; w=$((w + 1)); done
	if [ $w -lt 100 ]; then rec LCD_START; else rec LCD_START_LATE; fi; : > "$U/state/lcd"; }
in_root() { rec "ROOT $*"; case "$*" in
	"openp2000-services start bt") w=0; while [ ! -e "$U/state/config" ] && [ $w -lt 100 ]; do sleep 0.05; w=$((w + 1)); done
		if [ $w -lt 100 ]; then rec BT_UP; else rec BT_UP_LATE; fi ;;
	"openp2000-carplay start") : > "$U/state/livi" ;; esac; }'
steps_of() { cut -d' ' -f2 "$U/run/status" | grep -x -E "$1" | tr '\n' ' ' | sed 's/ $//'; }
fresh; run "$BTBG"
! grep -q LATE "$U/trace" && [ "$(steps_of 'ui|config|keys|services-bt|livi')" = "ui config keys services-bt livi" ] &&
	[ "$(st services-bt)" = ok ] && [ "$(st livi)" = started ] && [ "$(last_status)" = "done 0" ] &&
	[ "$(grep -n -m1 'autostart services-bt starting in the background' "$U/root/run/p2000-boot-times" | cut -d: -f1)" -lt "$(grep -n -m1 'autostart lcd ' "$U/root/run/p2000-boot-times" | cut -d: -f1)" ] &&
	ok "Bluetooth's services start before the LCD and run beside it; config and keys while they start; LIVI after services-bt" ||
	bad "Bluetooth in the background: $(steps_of '.*') / $(grep -E 'LATE|^BT_UP|^LCD' "$U/trace" | tr '\n' ' ')"
grep -n '' "$U/trace" | grep -E ':(INSMOD kmod/(bt|i2c)/|ROOT openp2000-services start bt$)' | cut -d: -f2- | tr '\n' ' ' | grep -q "^INSMOD kmod/bt/bt-m1.ko INSMOD kmod/bt/bt-m2.ko INSMOD kmod/bt/bt-m3.ko INSMOD kmod/i2c/i2c-m1.ko INSMOD kmod/i2c/i2c-m2.ko INSMOD kmod/i2c/i2c-m3.ko ROOT openp2000-services start bt" &&
	[ "$(grep -n -m1 '^ROOT openp2000-carplay start$' "$U/trace" | cut -d: -f1)" -gt "$(grep -n -m1 '^BT_UP' "$U/trace" | cut -d: -f1)" ] &&
	ok "in the background: the Bluetooth group, the MFi group, then the services; core's start only after they are up" ||
	bad "Bluetooth order: $(tr '\n' '|' < "$U/trace")"
# the network part not there yet at the UI: the shared order (services-bt and audio, then the wait, config, keys)
fresh; rm "$U/state/carry"; run 'net_settled() { [ -e "$U/state/netdone" ]; }
pause() { rec "PAUSE $1"; [ "$(grep -c "^PAUSE 0.2$" "$U/trace")" -lt 3 ] || : > "$U/state/carry"; }'
[ "$(steps_of 'services-bt|config|keys|livi')" = "services-bt config keys livi" ] && [ "$(grep -c '^PAUSE 0.2$' "$U/trace")" = 3 ] &&
	[ "$(st config)" = written ] && [ "$(last_status)" = "done 0" ] &&
	ok "carry late: services-bt first, then the wait for the network (0.2 s polls), config, keys and LIVI as before" ||
	bad "carry late: $(steps_of '.*') / $(grep -c '^PAUSE' "$U/trace") pauses"
# CONFIG_DURING_BT: the carry comes while Bluetooth's services still start (they wait, 5 s at
# most, for the configuration): config and keys then, LIVI after services-bt
line_of() { grep -n -m1 -x -e "$1" "$U/trace" | cut -d: -f1; }
BTWAIT='net_settled() { [ -e "$U/state/netdone" ]; }
in_root() { rec "ROOT $*"; case "$*" in
	"openp2000-services start bt") w=0; while [ ! -e "$U/state/config" ] && [ $w -lt 100 ]; do sleep 0.05; w=$((w + 1)); done
		if [ $w -lt 100 ]; then rec BT_UP; else rec BT_UP_LATE; fi ;;
	"openp2000-carplay start") : > "$U/state/livi" ;; esac; }'
fresh; rm "$U/state/carry"; run "$BTWAIT"'
pause() { rec "PAUSE $1"; [ "$(grep -c "^PAUSE 0.1$" "$U/trace")" -lt 2 ] || : > "$U/state/carry"; }'
! grep -q LATE "$U/trace" && [ "$(steps_of 'services-bt|config|keys|livi')" = "config keys services-bt livi" ] &&
	[ "$(grep -c '^PAUSE 0.1$' "$U/trace")" -ge 2 ] && [ "$(st config)" = written ] && [ "$(st livi)" = started ] &&
	[ "$(last_status)" = "done 0" ] && grep -q "^1.0 autostart config while Bluetooth starts$" "$U/root/run/p2000-boot-times" &&
	[ "$(line_of BT_UP)" -lt "$(line_of 'ROOT openp2000-carplay start')" ] &&
	ok "carry during Bluetooth's start: config and keys at once (0.1 s polls), services-bt, then LIVI; a boot-times line" ||
	bad "carry during Bluetooth: $(steps_of '.*') / $(grep -E 'LATE|^BT_UP|^PAUSE|^CONFIG' "$U/trace" | tr '\n' ' ')"
# ... and wlan0 later still: config during Bluetooth's start, the wait for wlan0 after services-bt
fresh; rm "$U/state/carry"; : > "$U/state/nowlan"; run "$BTWAIT"'
pause() { rec "PAUSE $1"; [ "$(grep -c "^PAUSE 0.1$" "$U/trace")" -lt 2 ] || : > "$U/state/carry"; [ "$(grep -c "^PAUSE 0.2$" "$U/trace")" -lt 2 ] || rm -f "$U/state/nowlan"; }'
! grep -q LATE "$U/trace" && [ "$(steps_of 'services-bt|config|keys|livi')" = "config keys services-bt livi" ] &&
	[ "$(grep -c '^PAUSE 0.2$' "$U/trace")" = 2 ] && [ "$(line_of CONFIG)" -lt "$(line_of BT_UP)" ] &&
	[ "$(line_of BT_UP)" -lt "$(line_of 'PAUSE 0.2')" ] && [ "$(line_of 'PAUSE 0.2')" -lt "$(line_of 'ROOT openp2000-carplay start')" ] &&
	[ "$(st livi)" = started ] && [ "$(last_status)" = "done 0" ] &&
	ok "carry during Bluetooth's start, wlan0 after it: config first, LIVI only once wlan0 is there (0.2 s polls)" ||
	bad "wlan0 late: $(steps_of '.*') / $(grep -E 'LATE|^BT_UP|^PAUSE|^CONFIG|carplay' "$U/trace" | tr '\n' ' ')"
# CONFIG_DURING_BT=0: the shared order even when the carry comes during Bluetooth's start
fresh; rm "$U/state/carry"; run 'CONFIG_DURING_BT=0
net_settled() { [ -e "$U/state/netdone" ]; }
pause() { rec "PAUSE $1"; }
in_root() { rec "ROOT $*"; case "$*" in
	"openp2000-services start bt") : > "$U/state/carry"; sleep 0.5; rec BT_UP ;;
	"openp2000-carplay start") : > "$U/state/livi" ;; esac; }'
[ "$(steps_of 'services-bt|config|keys|livi')" = "services-bt config keys livi" ] && ! grep -q '^PAUSE 0.1$' "$U/trace" &&
	[ "$(line_of BT_UP)" -lt "$(line_of CONFIG)" ] && ! grep -q "config while Bluetooth" "$U/root/run/p2000-boot-times" &&
	[ "$(last_status)" = "done 0" ] &&
	ok "CONFIG_DURING_BT=0: services-bt, then config and keys, as before" ||
	bad "CONFIG_DURING_BT=0: $(steps_of '.*') / $(grep -E '^BT_UP|^PAUSE|^CONFIG' "$U/trace" | tr '\n' ' ')"
# no carry ever and the network start finished during Bluetooth's start: config skipped, no LIVI
fresh; rm "$U/state/carry"; run 'net_settled() { [ -e "$U/state/netdone" ]; }
in_root() { rec "ROOT $*"; case "$*" in "openp2000-services start bt") sleep 0.5; rec BT_UP ;; "openp2000-carplay start") : > "$U/state/livi" ;; esac; }
pause() { rec "PAUSE $1"; [ "$(grep -c "^PAUSE 0.1$" "$U/trace")" -lt 2 ] || : > "$U/state/netdone"; }'
[ "$(st config)" = "skipped (no access point configuration: no carry archive)" ] && [ "$(st livi)" = "not started" ] &&
	! grep -q '^CONFIG$\|^ROOT openp2000-carplay start$' "$U/trace" && [ "$(st services-bt)" = ok ] &&
	ok "network start finished without a carry during Bluetooth's start: config skipped, LIVI not started, as before" ||
	bad "no carry: $(steps_of '.*') / $(st config) / $(st livi)"
# the background part's failures are counted in "done"
fresh; run 'in_root() { rec "ROOT $*"; case "$*" in "openp2000-services start bt") return 1 ;; "openp2000-carplay start") : > "$U/state/livi" ;; esac; }'
[ "$(st services-bt)" = failed ] && [ "$(last_status)" = "done 1" ] && ok "services-bt failed: marked as before, counted in done" ||
	bad "services-bt failure: $(st services-bt) / $(last_status)"
fresh; rm "$U/img/bt/bt-m2.ko"; run ""
[ "$(st bt)" = "failed (insmod bt-m2.ko)" ] && [ "$(st i2c)" = loaded ] && [ "$(st services-bt)" = ok ] && [ "$(last_status)" = "done 1" ] &&
	ok "a Bluetooth module that fails in the background: marked, the MFi group and the services still run, counted in done" ||
	bad "bt group failure: $(tr '\n' '|' < "$U/run/status")"
fresh; run 'lcd_start() { rec LCD_START; }
pause() { rec "PAUSE $1"; [ "$(grep -c "^PAUSE" "$U/trace")" -lt 7 ] || : > "$U/state/lcd"; }'
[ "$(grep -c '^PAUSE 0.05$' "$U/trace")" = 7 ] && [ "$(grep -c '^PAUSE' "$U/trace")" = 7 ] && [ "$(st lcd)" = started ] &&
	ok "the LCD's wait polls every 0.05 s" || bad "LCD poll: $(grep '^PAUSE' "$U/trace" | sort | uniq -c | tr '\n' ' ')"
fresh; run 'lcd_start() { rec LCD_START; }
pause() { rec "PAUSE $1"; }'
[ "$(grep -c '^PAUSE 0.05$' "$U/trace")" = 200 ] && [ "$(st lcd)" = "failed (fb0 is not the LCD driver)" ] && ! grep -q UI_START "$U/trace" &&
	ok "an LCD that never comes: 200 polls of 0.05 s (10 s, as before), lcd failed, no UI" || bad "LCD never: $(grep -c '^PAUSE' "$U/trace") / $(st lcd)"

# the install main() (with bt_bg_start, bt_join and net_config) does the shared main's steps: the
# same status steps, the same calls into the services, the outer script and the background parts.
# A step added to the shared main fails this until the install main has it too.
steps_in() { sed -n "$2" "$1" | grep -v '^[[:space:]]*#' |
	grep -oE '(mark [a-z-]+|load_group|audio_start|audio_wait|media_start|media_wait|before_done|write_config|ui_start|lcd_start|settings_show|settings|in_root [a-z0-9-]+ [a-z]+( bt| audio)?|outer [a-z]+|rm -f "\$LIVI_T"|rm -f "\$MODS)' | sort -u; }
sb=$(steps_in "$K/initramfs/p2000-autostart" '/^main() {/,/^}/p')
ib=$(steps_in "$K/install/p2000-autostart" '/^bt_bg_start() {/,/^}/p; /^bt_join() {/,/^}/p; /^net_config() {/,/^}/p; /^main() {/,/^}/p')
[ -n "$sb" ] && [ "$sb" = "$ib" ] && ok "install main() has the shared main's steps ($(printf '%s\n' "$sb" | wc -l | tr -d ' ') kinds), only in another order" ||
	bad "install main() and the shared main differ in their steps: $(printf '%s\n' "$sb" > "$T/sb"; printf '%s\n' "$ib" > "$T/ib"; diff "$T/sb" "$T/ib" | grep '^[<>]' | tr '\n' ' ')"

# ---- reverse camera (revcam group, revcam.conf, the UI's flag) ---------------------------
D="mode=2 layer=3 prio=1 hide_video2=1 frame_timeout_ms=250 status_ms=200 out_w=848 out_h=480 out_x=0 out_y=0 fit=0 cam_mode=ntsc ahd=1 detect=1"
fresh; run ""
grep -q "^REVCAM kmod/revcam/ark-revcam.ko $D\$" "$U/trace" && grep -q "^INSMOD kmod/revcam/i2c-algo-bit.ko\$" "$U/trace" &&
	grep -q "^INSMOD kmod/revcam/i2c-gpio.ko\$" "$U/trace" && [ "$(st revcam)" = "loaded ($D; settings: defaults)" ] &&
	[ "$(sed -n '/LCD_START/=' "$U/trace")" -lt "$(sed -n '/^REVCAM /=' "$U/trace")" ] && [ "$(last_status)" = "done 0" ] &&
	ok "revcam: no revcam.conf: the I2C pair, then ark-revcam with the defaults, after the LCD; done 0" ||
	bad "revcam defaults: $(st revcam) / $(grep -i revcam "$U/trace" | tr '\n' '|')"
fresh; printf '# test\r\nREVCAM_PRIO=0\r\nREVCAM_LAYER=5\nREVCAM_OUT=1280,480,0,0\nREVCAM_TIMEOUT_MS=abc\nREVCAM_FOO=1\nREVCAM_CAMERA=pal\nnot a pair\nREVCAM_OUT=1280,480,10,0\n' > "$U/mnt/p2000-revcam.conf"
mkdir -p "$U/root/etc/openp2000"; echo REVCAM=0 > "$U/root/etc/openp2000/revcam.conf"
run ""
E="mode=2 layer=3 prio=0 hide_video2=1 frame_timeout_ms=250 status_ms=200 out_w=1280 out_h=480 out_x=0 out_y=0 fit=0 cam_mode=pal ahd=1 detect=1"
grep -q "^REVCAM kmod/revcam/ark-revcam.ko $E\$" "$U/trace" && [ "$(st revcam)" = "loaded ($E; settings: $U/mnt/p2000-revcam.conf)" ] &&
	grep -q "line 3: bad value for REVCAM_LAYER" "$U/out" && grep -q "line 5: bad value for REVCAM_TIMEOUT_MS" "$U/out" &&
	grep -q "line 6: unknown key REVCAM_FOO" "$U/out" && grep -q "line 8: not KEY=value" "$U/out" && grep -q "line 9: bad value for REVCAM_OUT" "$U/out" &&
	ok "revcam.conf on the stick wins over the root's (never merged); CRs, comments, bad values (default kept), unknown keys, a rectangle off the panel" ||
	bad "revcam.conf: $(st revcam) / $(grep -i revcam "$U/out" | tr '\n' '|')"
cmp -s "$U/mnt/p2000-revcam.conf" "$U/root/var/lib/openp2000/revcam.conf" && [ "$(cat "$U/run/revcam.args")" = "$E" ] &&
	ok "revcam: the stick's file at the start is kept as /var/lib/openp2000/revcam.conf; the loaded parameters recorded" ||
	bad "revcam keep at start: $(ls "$U/root/var/lib/openp2000" 2>&1) / $(cat "$U/run/revcam.args" 2>&1)"
fresh; mkdir -p "$U/root/var/lib/openp2000" "$U/root/etc/openp2000"; echo REVCAM_CAMERA=pal > "$U/root/var/lib/openp2000/revcam.conf"
echo REVCAM=0 > "$U/root/etc/openp2000/revcam.conf"; run ""
P="mode=2 layer=3 prio=1 hide_video2=1 frame_timeout_ms=250 status_ms=200 out_w=848 out_h=480 out_x=0 out_y=0 fit=0 cam_mode=pal ahd=1 detect=1"
grep -q "^REVCAM kmod/revcam/ark-revcam.ko $P\$" "$U/trace" && [ "$(st revcam)" = "loaded ($P; settings: $U/root/var/lib/openp2000/revcam.conf)" ] &&
	ok "revcam: no stick at the start: the copy kept from an earlier stick wins over the root's" || bad "revcam kept copy: $(st revcam)"
# Settings > Car > Camera format: the UI's four keys in the kept copy, a stick's others beside them
fresh; mkdir -p "$U/root/var/lib/openp2000"
printf 'REVCAM_PRIO=0\nREVCAM=1\nREVCAM_CAMERA=pal\nREVCAM_AHD=0\nREVCAM_DETECT=0\n' > "$U/root/var/lib/openp2000/revcam.conf"; run ""
F="${P% ahd=*} ahd=0 detect=0"; F="${F%% prio=1*} prio=0${F#* prio=1}"
grep -q "^REVCAM kmod/revcam/ark-revcam.ko $F\$" "$U/trace" && ! grep -q "revcam.conf line" "$U/out" &&
	ok "revcam: a fixed format from the UI: PAL, small buffers, no detection; the stick's REVCAM_PRIO stays" || bad "revcam UI choice: $(st revcam)"
fresh; mkdir -p "$U/root/var/lib/openp2000"; printf 'REVCAM_AHD=2\nREVCAM_DETECT=\n' > "$U/root/var/lib/openp2000/revcam.conf"; run ""
grep -q "line 1: bad value for REVCAM_AHD" "$U/out" && grep -q "line 2: bad value for REVCAM_DETECT" "$U/out" && [ "$(cat "$U/run/revcam.args")" = "$D" ] &&
	ok "revcam: bad REVCAM_AHD and REVCAM_DETECT: the defaults kept" || bad "revcam bad AHD/DETECT: $(st revcam)"
# Settings > Car > Camera size and Camera shape
fresh; mkdir -p "$U/root/var/lib/openp2000"
printf 'REVCAM_FIT=crop\nREVCAM_OUT=1280,480,0,0\nREVCAM_PANEL=1\nREVCAM_PRIO=1\nREVCAM_FIT=round\nREVCAM_PANEL=2\n' > "$U/root/var/lib/openp2000/revcam.conf"; run ""
V="${D% out_w=848*} out_w=1280 out_h=480 out_x=0 out_y=0 fit=2 cam_mode=${D#*cam_mode=}"
[ "$(cat "$U/run/revcam.args")" = "$V" ] && grep -q "line 5: bad value for REVCAM_FIT" "$U/out" && grep -q "line 6: bad value for REVCAM_PANEL" "$U/out" &&
	ok "revcam: the UI's camera size and shape go to the driver; bad values: the one before kept" || bad "revcam size and shape: $(cat "$U/run/revcam.args") / $(grep revcam "$U/out" | tr '\n' '|')"
fresh; run ""
grep -q "revcam: defaults (no p2000-revcam.conf on a stick at the start, none kept from an earlier stick, no /etc/openp2000/revcam.conf)" "$U/out" &&
	ok "revcam: defaults say where nothing was found" || bad "revcam defaults message: $(grep revcam "$U/out" | tr '\n' '|')"
# A stick plugged in while the unit runs (car log 2026-12-22 run33: the stick came at 53 s,
# after the start had read "no revcam.conf"): init hands its file to revcam-stick.
stick_hot() {	# stick_hot FILE-CONTENT [setup]: the driver loaded with $D, then revcam-stick
	fresh; mkdir -p "$U/kmod"; cp -R "$U/img/." "$U/kmod/"; : > "$U/state/mod-ark-revcam.ko"; echo "$D" > "$U/run/revcam.args"
	printf "$1" > "$U/hot.conf"; eval "${2:-:}"
	run 'main() { revcam_stick "$U/hot.conf"; }'
}
stick_hot 'REVCAM_CAMERA=pal\r\n'
grep -q '^RMMOD$' "$U/trace" && grep -q "^REVCAM kmod/revcam/ark-revcam.ko $P\$" "$U/trace" &&
	[ "$(sed -n '/^RMMOD$/=' "$U/trace")" -lt "$(sed -n '/^REVCAM /=' "$U/trace")" ] &&
	[ "$(st revcam-stick)" = "loaded again ($P; kept for the next starts)" ] && cmp -s "$U/hot.conf" "$U/root/var/lib/openp2000/revcam.conf" &&
	[ "$(cat "$U/run/revcam.args")" = "$P" ] &&
	ok "revcam-stick: a stick plugged in later: kept, the driver unloaded and loaded with its settings" ||
	bad "revcam-stick: $(st revcam-stick) / $(tr '\n' '|' < "$U/trace")"
stick_hot 'REVCAM_CAMERA=pal\n' 'mkdir -p "$U/root/var/lib/openp2000"; cp "$U/hot.conf" "$U/root/var/lib/openp2000/revcam.conf"; echo "$P" > "$U/run/revcam.args"'
! grep -q '^RMMOD\|^REVCAM ' "$U/trace" && [ "$(st revcam-stick)" = "unchanged ($P; the same as the kept one)" ] &&
	[ "$(cat "$U/run/revcam.view")" = "848 480 0 0 0" ] &&
	ok "revcam-stick: the same settings again: nothing reloaded, the picture set again" || bad "revcam-stick unchanged: $(st revcam-stick)"
stick_hot 'REVCAM_CAMERA=pal\n' ': > "$U/state/reversing"'
! grep -q '^RMMOD\|^REVCAM ' "$U/trace" && [ "$(st revcam-stick)" = "not applied now (still reversing after 3 s; kept for the next starts)" ] &&
	cmp -s "$U/hot.conf" "$U/root/var/lib/openp2000/revcam.conf" &&
	ok "revcam-stick: never reloaded while reversing; kept for the next start" || bad "revcam-stick reversing: $(st revcam-stick)"
stick_hot '# off\nREVCAM=0\n'
grep -q '^RMMOD$' "$U/trace" && ! grep -q '^REVCAM ' "$U/trace" && [ ! -e "$U/run/revcam.args" ] &&
	[ "$(st revcam-stick)" = "off (REVCAM=0: driver unloaded; the UI's camera area follows at the next start; kept for the next starts)" ] &&
	ok "revcam-stick: REVCAM=0 unloads the driver" || bad "revcam-stick off: $(st revcam-stick)"
stick_hot '# defaults\n' 'rm -f "$U/state/mod-ark-revcam.ko" "$U/run/revcam.args"'
! grep -q '^RMMOD$' "$U/trace" && grep -q "^REVCAM kmod/revcam/ark-revcam.ko $D\$" "$U/trace" && [ "$(st revcam-stick)" = "loaded again ($D; kept for the next starts)" ] &&
	ok "revcam-stick: a file without settings: the defaults, loaded when it was not" || bad "revcam-stick defaults: $(st revcam-stick)"
# init's side (diag.sh): the stick's file copied to RAM, then revcam-stick in the background
mkdir -p "$T/dg/mnt" "$T/dg/run" "$T/dg/logs"; printf 'REVCAM_PRIO=0\n' > "$T/dg/mnt/p2000-revcam.conf"
printf '#!/bin/sh\necho "$*" > "%s/dg/called"; cat "$2" > "%s/dg/seen"\n' "$T" "$T" > "$T/dg/as"; chmod 755 "$T/dg/as"
( DIAG_MNT=$T/dg/mnt DIAG_RUN=$T/dg/run DIAG_LOGS=$T/dg/logs DIAG_AUTOSTART=$T/dg/as; . "$K/install/diag.sh"; diag_note() { echo "$*" >> "$T/dg/notes"; }; diag_revcam_stick )
i=0; while [ ! -s "$T/dg/seen" ] && [ "$i" -lt 30 ]; do sleep 0.1; i=$((i + 1)); done
[ "$(cat "$T/dg/called" 2>/dev/null)" = "revcam-stick $T/dg/run/p2000-revcam.stick" ] && [ "$(cat "$T/dg/seen")" = REVCAM_PRIO=0 ] &&
	grep -q "p2000-revcam.conf on the stick: kept and applied" "$T/dg/notes" &&
	ok "diag.sh: a hot-plugged stick's p2000-revcam.conf goes to p2000-autostart revcam-stick (a RAM copy)" ||
	bad "diag revcam-stick hook: $(cat "$T/dg/called" "$T/dg/notes" 2>&1 | tr '\n' '|')"
grep -q 'revcam-stick) revcam_stick "${2:-}" ;;' "$K/install/p2000-autostart-nand" &&
	ok "p2000-autostart-nand dispatches revcam-stick" || bad "no revcam-stick in p2000-autostart-nand"
fresh; mkdir -p "$U/root/etc/openp2000"; printf 'REVCAM=0\n' > "$U/root/etc/openp2000/revcam.conf"; run ""
! grep -q -i 'revcam' "$U/trace" && [ "$(st revcam)" = "off (REVCAM=0 in $U/root/etc/openp2000/revcam.conf)" ] && [ "$(last_status)" = "done 0" ] &&
	ok "revcam: REVCAM=0 in the root's revcam.conf: nothing loaded, done 0" || bad "REVCAM=0: $(st revcam)"
fresh; : > "$U/state/revcam-fail"; run ""
[ "$(st revcam)" = "failed (insmod ark-revcam $D: see the kernel log)" ] && [ "$(last_status)" = "done 1" ] && [ "$(st livi)" = started ] &&
	ok "revcam: a failed insmod is marked and counted; the rest of the start goes on" || bad "revcam insmod fail: $(st revcam) / $(st livi)"
fresh; rm -rf "$U/img/revcam"; run ""
[ "$(st revcam)" = "failed (no revcam/ark-revcam.ko in the modules: not attached, or built without it)" ] && ! grep -q '^REVCAM ' "$U/trace" &&
	ok "revcam: modules without the revcam group: failed, nothing loaded" || bad "revcam missing: $(st revcam)"
fresh; run 'lcd_start() { rec LCD_START; }
pause() { :; }'
! grep -q '^REVCAM \|revcam' "$U/trace" && [ -z "$(st revcam)" ] && ok "revcam: no LCD, no reverse camera (its exports need the LCD driver)" || bad "revcam without LCD: $(st revcam)"
( P2000_INSTALL_LIB=1 P2000_AUTOSTART_BASE="$K/initramfs/p2000-autostart" P2000_HYGIENE_LIB="$K/install/stick-hygiene.sh"; . "$K/install/p2000-autostart"
  revcam_ui || exit 1; REVCAM_MODE=1; ! revcam_ui || exit 1; REVCAM_MODE=2 REVCAM=0; ! revcam_ui || exit 1; REVCAM=1 REVCAM_UI=0; ! revcam_ui ) &&
	ok "revcam: the UI follows the driver only with REVCAM=1, mode 2 and REVCAM_UI=1" || bad "revcam_ui"
b=$(sed -n '/^ui_start() {/,/^}/p' "$K/initramfs/p2000-autostart" | sed 's/ --core </ --core "$@" </')
i=$(sed -n '/^ui_start() {/,/^}/p' "$K/install/p2000-autostart" | grep -v 'revcam_ui; then set --')
[ -n "$b" ] && [ "$b" = "$i" ] && ok "install ui_start() = the shared one + the --reverse-camera argument" || bad "install ui_start() drifted from the shared one"

# ---- settings without a program per line ----------------------------------------------
# The same file through the shared settings() and the install one: the same values and messages;
# the shared one runs tr for each line, the install one none.
printf '# comment\r\nCP_HAND=rhd\r\nCP_DOCK=bo\rttom\r\n\r\nCP_DPI=1234\nCP_SAFE=1,2,3,4\r\nCP_VIEW=1,,2,3\nnot a pair\r\nCP_FOO=1\r\nCP_INPUT=touch\r\r\nCP_UI=0' > "$T/conf"
settings_with() {
	P2000_AUTOSTART_LIB=1 P2000_INSTALL_LIB=1 P2000_AUTOSTART_BASE="$K/initramfs/p2000-autostart" P2000_HYGIENE_LIB="$K/install/stick-hygiene.sh" sh -c '
		. "$1"; TRLOG=$2.tr; tr() { echo TR >> "$TRLOG"; command tr "$@"; }
		settings "$3"; settings_show' sh "$1" "$T/s-$2" "$T/conf" > "$T/s-$2" 2>&1
}
rm -f "$T"/s-*; settings_with "$K/initramfs/p2000-autostart" shared; settings_with "$K/install/p2000-autostart" install
[ -s "$T/s-shared" ] && cmp -s "$T/s-shared" "$T/s-install" && [ ! -e "$T/s-install.tr" ] && [ "$(grep -c TR "$T/s-shared.tr")" = 11 ] &&
	grep -q "^CP_HAND=rhd CP_DOCK=bottom CP_DPI=0 CP_SAFE=1,2,3,4 CP_VIEW=0,0,0,0 CP_INPUT=touch CP_UI=0$" "$T/s-install" &&
	ok "settings: CRs (end and middle), comments, bad values, unknown keys: as the shared one, without a tr per line" ||
	bad "settings differ: $(diff "$T/s-shared" "$T/s-install" | tr '\n' '|') tr: $(cat "$T/s-install.tr" 2>/dev/null | wc -l)"
b=$(sed -n '/^settings() {/,/^}/p' "$K/initramfs/p2000-autostart" | grep -v '| tr -d ')
i=$(sed -n '/^settings() {/,/^}/p' "$K/install/p2000-autostart" | grep -v 'CR_')
[ -n "$b" ] && [ "$b" = "$i" ] && ok "install settings() = the shared one but for the CR line" || bad "install settings() drifted from the shared one"
printf 'ark1668_lcdfb\n' > "$T/fbname"
( P2000_INSTALL_LIB=1 P2000_AUTOSTART_BASE="$K/initramfs/p2000-autostart" P2000_HYGIENE_LIB="$K/install/stick-hygiene.sh"; . "$K/install/p2000-autostart"
  FB0_NAME=$T/fbname; fb_is_lcd || exit 1; echo simplefb > "$T/fbname"; ! fb_is_lcd || exit 1; FB0_NAME=$T/none; ! fb_is_lcd || exit 1
  SPLASH=$T/splash; echo splash > "$SPLASH"; [ "$(splash_state)" = splash ] || exit 1; SPLASH=$T/none; [ -z "$(splash_state)" ] ) &&
	ok "fb_is_lcd and splash_state with the shell's read: LCD / not / no file; splash / no file" || bad "fb_is_lcd or splash_state"

# ---- the shared parts are the shared file ----------------------------------------
grep -q '^\. "${P2000_AUTOSTART_BASE:-/lib/p2000/p2000-autostart.sh}"$' "$K/install/p2000-autostart" &&
	ok "loads the shared autostart from /lib/p2000/p2000-autostart.sh" || bad "shared autostart path"
b=$(sed -n '/^mark() {/,/^}/p' "$K/initramfs/p2000-autostart" | sed '1d;$d')
i=$(sed -n '/^mark() {/,/^}/p' "$K/install/p2000-autostart" | sed '1d;$d' | head -n "$(printf '%s\n' "$b" | wc -l)")
[ "$b" = "$i" ] && ok "install mark() = the shared mark() + the start hook" || bad "install mark() no longer matches the shared one"

# ---- hostapd-wait ------------------------------------------------------------------
H=$K/install/hostapd-wait
printf '#!/bin/sh\necho "real hostapd $*"\n' > "$T/hostapd"; chmod 755 "$T/hostapd"
[ "$(P2000_HOSTAPD=$T/hostapd sh "$H" -B -t -f /var/log/hostapd.log /carry/hostapd.conf)" = "real hostapd -B -t -f /var/log/hostapd.log /carry/hostapd.conf" ] &&
	ok "hostapd-wait runs the image's hostapd with the same arguments" || bad "hostapd-wait does not pass through"
rm -f "$T/late"; (sleep 1; cp "$T/hostapd" "$T/late"; chmod 755 "$T/late") &
[ "$(P2000_HOSTAPD=$T/late sh "$H" -B x)" = "real hostapd -B x" ] && ok "hostapd-wait waits for the image to be mounted" || bad "hostapd-wait does not wait"
wait
P2000_HOSTAPD=$T/never P2000_HOSTAPD_WAIT=3 sh "$H" -B x > "$T/h.out" 2>&1; rc=$?
[ "$rc" = 1 ] && grep -q "did not appear" "$T/h.out" && ok "hostapd-wait gives up with a message (exit 1) if it never appears" || bad "hostapd-wait timeout rc=$rc"
echo "install autostart checks failed: $fails"
exit "$fails"
