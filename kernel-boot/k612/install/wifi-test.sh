#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# wifi-test.sh K612_DIR - offline checks of the access point's watcher
# (install/wifi-watch.sh), the RAM diagnostic record and its dump
# (install/diag.sh) and the NAND autostart's livi-late, on the build host in a
# temporary directory. The kernel is a fake: sysfs (usb1 at e0400000.usb with
# the Wi-Fi chip, rtw88's bind/unbind, musb-hdrc's bind/unbind), wlan0, a
# process table, a clock that sleep advances, and every tool (hostapd, udhcpd,
# Dropbear, ifconfig, kill, pidof, dmesg) a stub that records what it would
# do. Each recovery branch, the attempt cap, the off switch, the causes no
# step can help, and today's good boot (no action at all). The dump is made
# with planted, clearly fake secrets (random at each run, never printed)
# that must not reach it. install/verify.sh runs it for VARIANT=nand; not part
# of the initramfs. Prints "ok:"/"FAIL:" lines; exit status = failures.
set -u
export LC_ALL=C
K=$1
T=$(mktemp -d) || exit 1
trap 'rm -rf "$T"' EXIT
fails=0
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fails=$((fails + 1)); }
rnd() { od -An -N9 -tx1 /dev/urandom | tr -d ' \n'; }
PASS=fakepass$(rnd) CRED=fakecred$(rnd) HKEY=fakehostkey$(rnd) CFGPASS=fakecfg$(rnd) OTHER=fakeother$(rnd)
# identifiers that are not secrets but must not reach a dump: an SSH host key fingerprint,
# the network name's unit suffix, and a network name set by hand
# fake pairing id, accessory key, phone USB identifier, USB serial number and pair-verify id, in the real line formats
PIID=0a1b2c3d-1111-2222-3333-444455556666 PKEY=a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4a1b2c3d4 USBID=0000FAKE00AB1234CD5678EF USBSER=FAKESERIAL0001 VERID=9e8d7c6b-5555-4444-3333-222211110000 CIDID=1a2b3c4d-9999-8888-7777-666655554444 VOLID=5e6f7a8b-1234-4321-abcd-0123456789ab SEQID=1234567890
FPB=Zq$(rnd)+/Ab SFX=$(rnd | cut -c1-4) SSID2=MyCar.$(rnd | cut -c1-6)

# ---- the fake unit -----------------------------------------------------------------------
USB2=platform/soc/e0400000.usb/musb-hdrc.1.auto/usb2
world() {
	R=$T/r; rm -rf "$R"; mkdir -p "$R"
	S=$R/sys
	mkdir -p "$S/devices/$USB2" "$S/devices/platform/soc/e0000000.usb/musb-hdrc.0.auto/usb1/1-1" \
		"$S/bus/usb/devices" "$S/bus/usb/drivers/rtw_8821cu" "$S/bus/usb/drivers/usb-storage" \
		"$S/bus/platform/devices" "$S/bus/platform/drivers/musb-hdrc" "$S/class/net" \
		"$R/run" "$R/varrun" "$R/logs" "$R/tmp" "$R/ps" "$R/diag" "$R/mnt" "$R/data" "$R/home" "$R/leases" "$R/bin"
	ln -s "$S/devices/$USB2" "$S/bus/usb/devices/usb2"
	ln -s "$S/devices/platform/soc/e0000000.usb/musb-hdrc.0.auto/usb1" "$S/bus/usb/devices/usb1"
	ln -s "$S/devices/platform/soc/e0000000.usb/musb-hdrc.0.auto/usb1/1-1" "$S/bus/usb/devices/1-1"
	echo 0781 > "$S/bus/usb/devices/1-1/idVendor"; echo 5567 > "$S/bus/usb/devices/1-1/idProduct"
	ln -s "$S/devices/platform/soc/e0400000.usb/musb-hdrc.1.auto" "$S/bus/platform/devices/musb-hdrc.1.auto"
	ln -s "$S/devices/platform/soc/e0000000.usb/musb-hdrc.0.auto" "$S/bus/platform/devices/musb-hdrc.0.auto"
	for f in bind unbind; do : > "$S/bus/usb/drivers/rtw_8821cu/$f"; : > "$S/bus/platform/drivers/musb-hdrc/$f"; done
	# the glues (patch 0018's vbus_off_ms, 10 at boot), usb0's and usb1's
	for g in e0000000.usb e0400000.usb; do
		ln -s "$S/devices/platform/soc/$g" "$S/bus/platform/devices/$g"; echo 10 > "$S/devices/platform/soc/$g/vbus_off_ms"
	done
	echo 0 > "$R/pidn"; : > "$R/trace"
	printf '#!/bin/sh\necho "LIVI_LATE $*" >> "%s/trace"\n' "$R" > "$R/bin/p2000-autostart"; chmod 755 "$R/bin/p2000-autostart"
	: > "$R/hostapd-bin"; chmod 755 "$R/hostapd-bin"
	# /bin/p2000-ssh's "ensure" (install/ssh-access-test.sh tests the real one): Dropbear
	printf '#!/bin/sh\necho "SSH_ENSURE $*" >> "%s/trace"\necho dropbear > "%s/ps/9000"; echo 9000 > "%s/varrun/dropbear.pid"\n' "$R" "$R" "$R" > "$R/bin/p2000-ssh"
	chmod 755 "$R/bin/p2000-ssh"; mkdir -p "$R/sshrun"
	CLOCK=4 LIMIT=200 AP_OK=1 DRV_OK=1 USB_OK=1 AUTO_NET=0 HOSTAPD_DIES=0 EV_AT= EV_CMD= TICK_CMD= DF_FREE=232 WALL=0
}
# the flash state mounted read-write at $R/state (without this call there is
# none, and bootlog.sh must write nothing); ST: its history, its records
state() { mkdir -p "$R/state"; echo "ubi2:p2000-state $R/state ubifs rw,sync,relatime 0 0" > "$R/mounts"; }
hist() { cat "$R/state/diag/history" 2>/dev/null; }
hkinds() { hist | cut -d' ' -f2 | tr '\n' ' '; }
nrec() { ls "$R/state/diag" 2>/dev/null | grep -c '^rec-'; }
nsess() { ls "$R/state/diag" 2>/dev/null | grep -c '^sess-'; }
# LIVI's core log in the fake root: session = a CarPlay session started this boot
# (2026-12-18's line formats, made-up addresses: core's "active session" comes at the
# Bluetooth stage, the control connection and RECORD once the phone is on the Wi-Fi)
core() { mkdir -p "$R/newroot/tmp"; printf '%s\n' "$@" >> "$R/newroot/tmp/livi-core.log"; }
session() { core "[00:00:20.800] [uptime 20.800] [helper] [bt] phone connected mac=DC:A6:32:00:00:2E" "[06:45:04.072] [uptime 21.400] [helper] [cp] bt: CarPlayStartSession sent" \
	"[06:45:04.091] [uptime 21.500] [core] active session #1" "[06:45:04.950] [uptime 22.300] [CpManager] control connection from fe80::1c2b:3cff:fe00:1%wlan0" \
	"[06:45:05.948] [uptime 23.300] [cpStack] RECORD (session started)"; }
# >>> fake (these helpers are copied into the watcher's harness too)
carry() {
	C=$R/carry; mkdir -p "$C"; chmod 700 "$C"
	printf '%s\n' interface=wlan0 driver=nl80211 ssid=carplay_eeff hw_mode=a channel=36 wpa=2 "wpa_passphrase=$PASS" > "$C/hostapd.conf"
	echo "192.168.43.1 255.255.255.0" > "$C/wlan0.addr"
	echo "interface wlan0" > "$C/udhcpd.conf"
	echo "$HKEY" > "$C/hostkey"; echo "$CRED" > "$C/owner.credential"
	printf '#!/bin/sh\necho "DROPBEAR $*" >> "%s/trace"\necho dropbear > "%s/ps/9000"; echo 9000 > "%s/varrun/dropbear.pid"\n' "$R" "$R" "$R" > "$C/dropbear"
	chmod 700 "$C/dropbear"
	# SSH on (a unit provisioned before the page: legacy, p2000-ssh boot)
	mkdir -p "$R/sshrun"; : > "$R/sshrun/want"
}
dev_add() {	# the Wi-Fi chip enumerated on usb2 (2-1, interface 2-1:1.0)
	D=$S/devices/$USB2/2-1; mkdir -p "$D/2-1:1.0"
	echo 0bda > "$D/idVendor"; echo c811 > "$D/idProduct"; echo 1 > "$D/authorized"
	ln -sfn "$D" "$S/bus/usb/devices/2-1"; ln -sfn "$D/2-1:1.0" "$S/bus/usb/devices/2-1:1.0"
}
dev_del() { rm -rf "$S/devices/$USB2/2-1" "$S/bus/usb/devices/2-1" "$S/bus/usb/devices/2-1:1.0" "$S/class/net/wlan0"; }
wlan_add() { mkdir -p "$S/class/net/wlan0"; echo down > "$S/class/net/wlan0/operstate"; }
dev_bind() { ln -sfn "$S/bus/usb/drivers/rtw_8821cu" "$S/devices/$USB2/2-1/2-1:1.0/driver"; wlan_add; }
spawn() { n=$(($(cat "$R/pidn") + 1)); echo "$n" > "$R/pidn"; echo "$1" > "$R/ps/$n"; echo "$n"; }
# today's good state: carry, network started (status 0), AP, DHCP, SSH
good() {
	[ -d "$R/carry" ] || carry
	[ -e "$S/class/net/wlan0" ] || { [ -e "$S/bus/usb/devices/2-1" ] || dev_add; dev_bind; }
	echo up > "$S/class/net/wlan0/operstate"; echo "1.0: wlan0: AP-ENABLED" >> "$R/logs/hostapd.log"
	spawn hostapd > "$R/varrun/hostapd.pid"; spawn udhcpd > /dev/null
	echo dropbear > "$R/ps/9000"; echo 9000 > "$R/varrun/dropbear.pid"
	: > "$R/run/p2000-carry.started"; echo 0 > "$R/run/p2000-net.status"
}
# the kernel lines of a chip that stopped answering on USB (2026-12-18's formats)
latch_lines() {
	printf '%s\n' "[ $CLOCK.51] musb-hdrc musb-hdrc.1.auto: ep2 RX three-strikes error" "[ $CLOCK.51] rtw_8821cu 2-1:1.0: read register 0x5 failed with -71" \
		"[ $CLOCK.62] rtw_8821cu 2-1:1.0: invalid fw checksum" "[ $CLOCK.62] rtw_8821cu 2-1:1.0: failed to download firmware" >> "$R/kmsg"
}
lock2() {	# lock2 BUS: the lock-up's kernel lines for a device on bus BUS
	printf '%s\n' "[ $CLOCK.93] musb-hdrc musb-hdrc.1.auto: ep2 RX three-strikes error" "[ $CLOCK.93] rtw_8821cu $1-1:1.0: rx: urb error -108, submitted again (1 so far)" \
		"[ $CLOCK.93] rtw_8821cu $1-1:1.0: write register 0x5 failed with -71" "[ $CLOCK.93] rtw_8821cu $1-1:1.0: rtw_usb_reg_sec: reg 0x4e0, usb write 1 fail, status: -71" \
		"[ $CLOCK.93] rtw_8821cu $1-1:1.0: read register 0x20 failed with -71" "[ $CLOCK.70] rtw_8821cu $1-1:1.0: failed to download firmware" \
		"[ $CLOCK.72] rtw_8821cu $1-1:1.0: leave idle state failed" "[ $CLOCK.72] rtw_8821cu $1-1:1.0: failed to leave ips state" >> "$R/kmsg"
}
# lock2n BUS: the same without receive errors (rtw88 patch 0020: no receive URBs before the chip is powered)
lock2n() { lock2 "$1"; grep -v 'rx: urb' "$R/kmsg" > "$R/k2"; mv "$R/k2" "$R/kmsg"; }
# <<< fake

# watch: the watcher on the fake unit until the clock reaches LIMIT
watch() {
	cat > "$T/w.sh" <<EOF
R=$R S=$S CLOCK=$CLOCK LIMIT=$LIMIT AP_OK=$AP_OK DRV_OK=$DRV_OK USB_OK=$USB_OK AUTO_NET=$AUTO_NET HOSTAPD_DIES=$HOSTAPD_DIES
EV_AT="$EV_AT" EV_CMD="$EV_CMD" USB2=$USB2
TICK_CMD='$TICK_CMD' DF_FREE=$DF_FREE WALL=$WALL
BL_STATE=$R/state BL_MOUNTS=$R/mounts BL_RUN=$R/run BL_STICK=$R/mnt BL_PROC=$R/proc BL_ROOT=$R/newroot BL_BTSHOW=btshow
WW_ROOT=$R/newroot WW_PROC=$R/proc
btshow() { tr_ BTSHOW; printf '%s\n' "Controller 00:E0:4C:AA:BB:CC (public)" "	Powered: yes" "	Discoverable: no" "	Pairable: yes"; }
PATH=$R/bin:\$PATH
DIAG_DIR=$R/diag DIAG_RUN=$R/run DIAG_CARRY=$R/carry DIAG_LOGS=$R/logs DIAG_TMPROOT=$R/tmp DIAG_SYS=$S DIAG_MNT=$R/mnt DIAG_DEV=$R/dev
WW_SYS=$S WW_CARRY=$R/carry WW_RUN=$R/run WW_VARRUN=$R/varrun WW_LOGS=$R/logs WW_TMP=$R/tmp WW_HOSTAPD_BIN=$R/hostapd-bin
WW_STICK=$R/mnt WW_DATA=$R/data WW_HOME=$R/home WW_LEASES=$R/leases WW_SSHRUN=$R/sshrun
$(sed -n '/^# >>> fake/,/^# <<< fake/p' "$0")
PASS=$PASS CRED=$CRED HKEY=$HKEY
. "$K/install/diag.sh"
. "$K/install/bootlog.sh"
. "$T/ww.sh"
tr_() { echo "\$*" >> "\$R/trace"; }
sync() { tr_ SYNC; }
df() { echo "Filesystem 1K-blocks Used Available Use% Mounted on"; echo "ubi2:p2000-state 1000 700 \$DF_FREE 75% /r/state"; }
ww_up() { echo "\$CLOCK"; }
# the system clock: 0 until the phone sets it (WALL = Unix time at clock 0)
ww_wall() { [ "\$WALL" = 0 ] && echo "\$CLOCK" || echo \$((WALL + CLOCK)); }
diag_up() { echo "\$CLOCK"; }
say() { tr_ "SAY \$*"; }
dmesg() { tr_ "DMESG \$CLOCK"; echo "[ 1.0] usb 2-1: fake kernel line at \$CLOCK"; cat "\$R/kmsg" 2>/dev/null; }
kill() { case \$1 in -0) [ -f "\$R/ps/\$2" ] ;; -9) rm -f "\$R/ps/\$2" ;; *) rm -f "\$R/ps/\$1" ;; esac; }
pidof() { r=; for f in "\$R"/ps/*; do [ -f "\$f" ] && [ "\$(cat "\$f")" = "\$1" ] && r="\$r \${f##*/}"; done; [ -n "\$r" ] && echo \$r; }
renice() { tr_ "RENICE \$*"; }
ifconfig() { tr_ "IFCONFIG \$*"; [ -e "\$S/class/net/wlan0" ] || return 1; [ ! -f "\$R/latched" ] || { latch_lines; return 1; }; }
udhcpd() { tr_ "UDHCPD \$*"; spawn udhcpd > /dev/null; }
hostapd() {
	tr_ "HOSTAPD \$*"
	n=\$(cat "\$R/hostapd-fails" 2>/dev/null || echo 0)
	if [ "\$n" -gt 0 ]; then echo \$((n - 1)) > "\$R/hostapd-fails"; echo "\$CLOCK: wlan0: Could not set channel for kernel driver" >> "\$R/logs/hostapd.log"; return 1; fi
	[ -e "\$S/class/net/wlan0" ] || return 1
	p=\$(spawn hostapd); echo "\$p" > "\$R/varrun/hostapd.pid"
	if [ "\$AP_OK" = 1 ]; then echo up > "\$S/class/net/wlan0/operstate"; echo "\$CLOCK: wlan0: AP-ENABLED" >> "\$R/logs/hostapd.log"
	else echo "\$CLOCK: wlan0: interface state UNINITIALIZED->HT_SCAN" >> "\$R/logs/hostapd.log"; fi
	[ "\$HOSTAPD_DIES" = 1 ] && rm -f "\$R/ps/\$p"
	return 0
}
# the kernel's side of bind/unbind, the timed event, init's own late network
tick() {
	u=\$S/bus/usb/drivers/rtw_8821cu
	if [ -f "\$u/unbind" ] && [ -s "\$u/unbind" ]; then : > "\$u/unbind"; tr_ DRV_UNBIND; rm -f "\$S/devices/\$USB2/2-1/2-1:1.0/driver"; rm -rf "\$S/class/net/wlan0"; fi
	if [ -f "\$u/bind" ] && [ -s "\$u/bind" ]; then : > "\$u/bind"; tr_ DRV_BIND
		[ "\$DRV_OK" = 1 ] && [ -e "\$S/bus/usb/devices/2-1" ] && dev_bind; fi
	p=\$S/bus/platform/drivers/musb-hdrc
	if [ -s "\$p/unbind" ]; then tr_ "USB_UNBIND \$(cat "\$p/unbind")"; : > "\$p/unbind"; rm -rf "\$S/devices/\$USB2/2-1" "\$S/bus/usb/devices/2-1" "\$S/bus/usb/devices/2-1:1.0" "\$S/class/net/wlan0"; fi
	if [ -s "\$p/bind" ]; then v=\$(cat "\$S/devices/platform/soc/e0400000.usb/vbus_off_ms" 2>/dev/null)
		tr_ "USB_BIND \$(cat "\$p/bind") vbus=\$v"; : > "\$p/bind"; [ "\$USB_OK" = 1 ] && { dev_add; dev_bind; }
		# a latched chip answers again after a VBUS off of at least \$R/latched ms
		if [ -f "\$R/latched" ] && [ "\${v:-0}" -ge "\$(cat "\$R/latched")" ]; then rm -f "\$R/latched"; tr_ HEALED; fi
	fi
	if [ -n "\$EV_AT" ] && [ "\$CLOCK" -ge "\$EV_AT" ]; then EV_AT=; eval "\$EV_CMD"; fi
	[ -z "\$TICK_CMD" ] || eval "\$TICK_CMD"
	if [ "\$AUTO_NET" = 1 ] && [ -e "\$S/class/net/wlan0" ] && [ ! -f "\$R/run/p2000-net.status" ]; then good; tr_ INIT_NET_UP; fi
}
sleep() { case \$1 in *.*) t=1 ;; *) t=\$1 ;; esac; CLOCK=\$((CLOCK + t)); tick; [ "\$CLOCK" -lt "\$LIMIT" ] || exit 0; }
wifi_watch
EOF
	sed "s#/tmp/hostapd-essential.conf#$R/tmp/hostapd-essential.conf#g" "$K/install/wifi-watch.sh" > "$T/ww.sh"
	sh "$T/w.sh" > "$T/out" 2>&1
	EV=$R/diag/events.log
}
tc() { grep -c -- "$1" "$R/trace"; }
ev() { grep -q -- "$1" "$EV"; }
acts() { grep -c ' wifi: action ' "$EV"; }
st() { cat "$R/run/p2000-wifi.status" 2>/dev/null; }
dump() { echo "[trace: $(tr '\n' '|' < "$R/trace" | cut -c1-600)] [events: $(cut -d' ' -f2- "$EV" 2>/dev/null | tr '\n' '|' | cut -c1-900)] [$(cat "$T/out" | head -c 300)]"; }

# ---- the watcher ---------------------------------------------------------------------------
# today's good boot: the carry and the network come at 12 s; nothing is done
world; dev_add; dev_bind; EV_AT=12 EV_CMD=good; LIMIT=150; watch
[ "$(acts)" = 0 ] && [ "$(tc HOSTAPD)" = 0 ] && [ "$(tc DRV_)" = 0 ] && [ "$(tc USB_)" = 0 ] && [ "$(tc IFCONFIG)" = 0 ] &&
	ev "access point up by 12 s" && ev "state at 4 s: carrywait" && case $(st) in "ok at "*" (0 steps taken)") true ;; *) false ;; esac &&
	[ "$(tc LIVI_LATE)" = 0 ] && ls "$R/diag" | grep -q '^kmsg-01-deadline-12s.txt$' &&
	ok "wifi: good boot (access point at 12 s): no step, no tool run, state recorded, kernel log kept at the deadline" || bad "wifi: good boot $(dump)"

# hostapd exits later: two checks, then step 1 only
world; good; EV_AT=60 EV_CMD='rm -f "$R/ps/$(cat "$R/varrun/hostapd.pid")"'; LIMIT=150; watch
[ "$(acts)" = 1 ] && ev "step 1 for 'hostapd'" && ev "recovered by step 1" && [ "$(tc HOSTAPD)" = 1 ] && [ "$(tc DRV_)" = 0 ] && [ "$(tc USB_)" = 0 ] &&
	grep -q "^HOSTAPD -B -t -f /var/log/hostapd.log -P /var/run/hostapd.pid $R/carry/hostapd.conf\$" "$R/trace" &&
	a=$(grep -n ' wifi: action 1/' "$EV" | cut -d: -f1) && [ "$(sed -n "${a}p" "$EV" | cut -d' ' -f1)" -ge 70 ] &&
	ok "wifi: hostapd gone after boot: noticed after two checks (10 s apart), restarted (step 1), recovered" || bad "wifi: hostapd later $(dump)"

# hostapd failed at boot (net_up status 1) and its first restart fails: step 1, then step 2
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 1 > "$R/run/p2000-net.status"; echo 2 > "$R/hostapd-fails"; LIMIT=120; watch
[ "$(acts)" = 2 ] && ev "action 1/6 at 30 s: step 1 for 'hostapd'" && ev "step hostapd: hostapd did not start (last: .*Could not set channel" &&
	ev "step 2 for 'hostapd'" && ev "recovered by step 2" && [ "$(tc UDHCPD)" = 1 ] && [ "$(tc 'SSH_ENSURE ensure')" = 1 ] && [ "$(tc DROPBEAR)" = 0 ] &&
	ok "wifi: hostapd failed at boot: step 1 fails, step 2 (the network step) starts hostapd, udhcpd and, SSH being on, Dropbear through p2000-ssh ensure" || bad "wifi: steps 1-2 $(dump)"
# the same with SSH off (the default): step 2 starts no Dropbear
world; carry; rm -f "$R/sshrun/want"; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 1 > "$R/run/p2000-net.status"; echo 2 > "$R/hostapd-fails"; LIMIT=120; watch
[ "$(acts)" = 2 ] && ev "recovered by step 2" && [ "$(tc UDHCPD)" = 1 ] && [ "$(tc SSH_ENSURE)" = 0 ] && [ "$(tc DROPBEAR)" = 0 ] && [ ! -e "$R/data/p2000-ssh" ] &&
	ok "wifi: SSH off: step 2 brings back hostapd and udhcpd, never Dropbear" || bad "wifi: step 2 with SSH off $(dump)"
# SSH off and no Dropbear is healthy: no step at all
world; dev_add; dev_bind; carry; rm -f "$R/sshrun/want"; good; rm -f "$R/ps/9000" "$R/varrun/dropbear.pid"; LIMIT=150; watch
[ "$(acts)" = 0 ] && [ "$(tc SSH_ENSURE)" = 0 ] && case $(st) in "ok at "*) true ;; *) false ;; esac &&
	ok "wifi: SSH off (the default) without Dropbear is a healthy access point: no step" || bad "wifi: ssh off healthy $(dump)"
# SSH on and Dropbear gone: two checks, then step 2 runs p2000-ssh ensure
world; good; EV_AT=60 EV_CMD='rm -f "$R/ps/9000"'; LIMIT=150; watch
[ "$(acts)" = 1 ] && ev "step 2 for 'ssh' (SSH is on but Dropbear is not running)" && [ "$(tc 'SSH_ENSURE ensure')" = 1 ] && ev "recovered by step 2" &&
	ok "wifi: SSH on and Dropbear gone: step 2, p2000-ssh ensure starts it again" || bad "wifi: ssh ensure $(dump)"

# rtw88 not bound (firmware download failed, run29): step 3; init's carry, still waiting for wlan0, carries on
world; dev_add; : > "$R/run/p2000-carry.started"; AUTO_NET=1; LIMIT=120; watch
[ "$(acts)" = 1 ] && ev "action 1/6 at 30 s: step 3 for 'unbound' (Wi-Fi chip 2-1 (0bda:c811) present, rtw_8821cu not bound" &&
	[ "$(tc DRV_BIND)" = 1 ] && [ "$(tc DRV_UNBIND)" = 0 ] && [ "$(tc USB_)" = 0 ] && [ "$(tc INIT_NET_UP)" = 1 ] && [ "$(tc HOSTAPD)" = 0 ] &&
	ev "recovered by step 3" && ok "wifi: rtw88 not bound: step 3 binds it (no unbind needed); init's own network start then finishes, the watcher starts nothing" || bad "wifi: step 3 $(dump)"
# bound but no wlan0: unbind, then bind
world; dev_add; ln -sfn "$S/bus/usb/drivers/rtw_8821cu" "$S/devices/$USB2/2-1/2-1:1.0/driver"; : > "$R/run/p2000-carry.started"; AUTO_NET=1; LIMIT=120; watch
[ "$(acts)" = 1 ] && ev "step 3 for 'nowlan'" && [ "$(tc DRV_UNBIND)" = 1 ] && [ "$(tc DRV_BIND)" = 1 ] && ev "recovered by step 3" &&
	ok "wifi: rtw88 bound without wlan0: unbound and bound again (step 3)" || bad "wifi: step 3 nowlan $(dump)"

# the chip never enumerated on usb1 (the cold-boot suspect): step 4, usb1's musb-hdrc re-bound
world; : > "$R/run/p2000-carry.started"; AUTO_NET=1; LIMIT=120; watch
[ "$(acts)" = 1 ] && ev "step 4 for 'nousb' (no USB device on usb1 (e0400000.usb)" && [ "$(tc 'USB_UNBIND musb-hdrc.1.auto')" = 1 ] &&
	[ "$(tc 'USB_BIND musb-hdrc.1.auto')" = 1 ] && [ "$(tc musb-hdrc.0.auto)" = 0 ] && ev "step usb1: wlan0 back" && ev "recovered by step 4" &&
	ok "wifi: no device on usb1: step 4 re-binds usb1's musb-hdrc only (never usb0's, the stick), wlan0 back, recovered" || bad "wifi: step 4 $(dump)"
# after a late recovery, LIVI that the autostart skipped is started (once)
world; : > "$R/run/p2000-carry.started"; AUTO_NET=1; LIMIT=150
printf '%s\n' "4.0 start 6.12" "20.0 config skipped (no access point configuration: no carry archive)" "20.1 livi not started" "25.0 done 0" > "$R/run/p2000-autostart.status"; watch
[ "$(tc 'LIVI_LATE livi-late')" = 1 ] && ev "starting it late" && ok "wifi: LIVI skipped by the autostart (no carry then) is started late, once, after the recovery" || bad "wifi: livi-late $(dump)"

# nothing helps: step 4 at 30 s, then again one round (60 s) later, then no more (2 at most)
world; : > "$R/run/p2000-carry.started"; USB_OK=0; LIMIT=500; watch
[ "$(tc 'USB_BIND')" = 2 ] && [ "$(acts)" = 2 ] && ev "every step that applies was tried for 'nousb'" && ev "step usb1: no wlan0 within 20 s" &&
	b=$(grep ' wifi: action 2/' "$EV" | cut -d' ' -f1) && [ "$b" -ge 125 ] &&
	ok "wifi: usb1 that never comes back: step 4 twice in all (WW_MAX_USB), the second only after the 60 s pause, then recorded only" || bad "wifi: usb twice $(dump)"

# ---- the chip stopped answering on USB (latched; research/wifi-selfheal-20261218.md) ----------
# init's "ifconfig wlan0 up" failed at about 5 s with the 2026-12-18 kernel lines (wlan0 present,
# network status 1). latched MS: that start, and a chip that answers again after a VBUS off of MS
latched() { world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 1 > "$R/run/p2000-net.status"; echo "$1" > "$R/latched"; latch_lines; }
v1() { cat "$S/devices/platform/soc/e0400000.usb/vbus_off_ms"; }
v0() { cat "$S/devices/platform/soc/e0000000.usb/vbus_off_ms"; }
steps() { grep ' wifi: action ' "$EV" | sed 's/.*: step \([0-9]\) for.*/\1/' | tr -d '\n'; }
# a long VBUS off heals it: step 4 at once (not at 30 s), 2000 ms, the network step; the record says latched
latched 1500; state; LIMIT=100; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1); r=$(grep ' wifi: recovered by step 4' "$EV" | cut -d' ' -f1)
[ "$(acts)" = 1 ] && [ "$a" -le 6 ] && ev "fast path at 4 s, before the 30 s deadline: the Wi-Fi chip stopped answering on USB (2 rtw88 lines: firmware download, power-on or register access failed, the last: 'rtw_8821cu 2-1:1.0: failed to download firmware'; 1 three-strikes errors on musb-hdrc.1.auto; network start status 1)" &&
	ev "step 4 for 'latched' (the Wi-Fi chip stopped answering on USB" && ev "step usb1: VBUS off 2000 ms at this bind" && [ "$(tc 'USB_BIND musb-hdrc.1.auto vbus=2000')" = 1 ] &&
	[ "$(tc HEALED)" = 1 ] && [ "$(v1)" = 10 ] && [ "$(v0)" = 10 ] && [ "$(tc DRV_)" = 0 ] && [ "$(tc musb-hdrc.0.auto)" = 0 ] && [ "$(tc HOSTAPD)" = 1 ] && [ "$(tc UDHCPD)" = 1 ] &&
	[ -n "$r" ] && [ "$r" -lt 30 ] && hist | grep -q '^1 noap at=4s steps=0 usb=0 cause=latched ' && [ "$(hkinds)" = "noap recovered " ] && ls "$R/diag" | grep -q '^kmsg-01-latched-4s.txt$' &&
	ok "wifi: chip silent on USB after init's ifconfig failed: step 4 at $a s (not at 30 s, no steps 1-3), usb1 VBUS off 2000 ms then 10 again (usb0 untouched), the network step, back at $r s; history noap (cause latched), recovered" || bad "wifi: latched fast $(hkinds) $(dump)"
# 2000 ms is not enough, 4000 ms is: the second step 4 follows in the same round with twice the time
latched 3000; LIMIT=150; watch
[ "$(acts)" = 2 ] && [ "$(steps)" = 44 ] && [ "$(tc 'vbus=2000')" = 1 ] && [ "$(tc 'vbus=4000')" = 1 ] && [ "$(tc HEALED)" = 1 ] && [ "$(v1)" = 10 ] &&
	ev "recovered by step 4" && [ "$(grep ' wifi: action 2/' "$EV" | cut -d' ' -f1)" -lt 30 ] && [ "$(tc DRV_)" = 0 ] &&
	ok "wifi: chip still silent after 2000 ms: step 4 again at once with 4000 ms, recovered; no steps 1-3" || bad "wifi: latched twice $(dump)"
# nothing brings it back: two long cycles, then the ladder as before; the cap of 6 holds
latched 99999; LIMIT=400; watch
[ "$(steps)" = 441231 ] && [ "$(tc USB_BIND)" = 2 ] && [ "$(tc 'vbus=2000')" = 1 ] && [ "$(tc 'vbus=4000')" = 1 ] && [ "$(v1)" = 10 ] &&
	ev "giving up at .*the cap of 6 steps is reached" && ! ev "action 7/" &&
	ok "wifi: chip never answers again: step 4 twice (2000, 4000 ms), then steps 1 2 3 1 as before, given up at the cap of 6" || bad "wifi: latched never $(steps) $(dump)"
# a kernel without patch 0018 (no vbus_off_ms): step 4 as before, said so, no file made
latched 1500; rm -f "$S/devices/platform/soc/e0400000.usb/vbus_off_ms"; LIMIT=60; watch
[ "$(steps)" = 44 ] && ev "the glue has no vbus_off_ms (kernel without patch 0018): VBUS off 10 ms" && [ ! -e "$S/devices/platform/soc/e0400000.usb/vbus_off_ms" ] && [ "$(tc HEALED)" = 0 ] &&
	ok "wifi: glue without vbus_off_ms: step 4 still runs (10 ms, as before), the log says so" || bad "wifi: latched old glue $(dump)"
# the off switch also stops the fast path
latched 1500; : > "$R/run/p2000-wifi-watch.off"; LIMIT=60; watch
[ "$(acts)" = 0 ] && [ "$(tc USB_)" = 0 ] && ev "recovery off (p2000-wifi-watch.off)" && ok "wifi: p2000-wifi-watch.off stops the fast path too" || bad "wifi: latched off $(dump)"
# the same lines for a device on usb0 (a USB Wi-Fi stick on the outside port, 1-1): no fast path; the old ladder at 30 s
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 1 > "$R/run/p2000-net.status"; echo 2 > "$R/hostapd-fails"
printf '%s\n' "[ 5.51] rtw_8821cu 1-1:1.0: read register 0x5 failed with -71" "[ 5.62] rtw_8821cu 1-1:1.0: failed to download firmware" > "$R/kmsg"; LIMIT=120; watch
[ "$(acts)" = 2 ] && ev "action 1/6 at 30 s: step 1 for 'hostapd'" && ! ev "fast path" && [ "$(tc USB_)" = 0 ] &&
	ok "wifi: the same kernel lines for a device on usb0: not the chip, no fast path, steps 1-2 at the deadline as before" || bad "wifi: latched usb0 $(dump)"
# later in the run (up at first, then hostapd gone and the chip silent): step 4 after one unhealthy check
world; good; EV_AT=60 EV_CMD='rm -f "$R/ps/$(cat "$R/varrun/hostapd.pid")"; echo 1500 > "$R/latched"; latch_lines'; LIMIT=150; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(acts)" = 1 ] && [ "$(steps)" = 4 ] && [ "$a" -le 70 ] && ev "unhealthy and the Wi-Fi chip stopped answering on USB" && [ "$(tc HEALED)" = 1 ] && ev "recovered by step 4" &&
	ok "wifi: chip silent later in the run: step 4 at $a s after one unhealthy check, recovered" || bad "wifi: latched later $(dump)"
# a healthy boot reads the kernel log only for the deadline's snapshot (the fast path's check never runs)
world; dev_add; dev_bind; EV_AT=12 EV_CMD=good; LIMIT=13; watch
[ "$(tc DMESG)" = 1 ] && [ "$(tc USB_)" = 0 ] && ok "wifi: a healthy boot never reads the kernel log for the fast path (one read: the deadline snapshot)" || bad "wifi: healthy dmesg reads $(tc DMESG) $(dump)"

# the cap: an access point that never comes up runs steps 1-4, then 1-2 a round later, and stops at 6
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 1 > "$R/run/p2000-net.status"; AP_OK=0; LIMIT=700; watch
[ "$(acts)" = 6 ] && ev "action 6/6" && ! ev "action 7/" && ev "giving up at .*the cap of 6 steps is reached" &&
	[ "$(grep ' wifi: action ' "$EV" | sed 's/.*: step \([0-9]\) for.*/\1/' | tr -d '\n')" = 123412 ] && [ "$(tc USB_BIND)" = 1 ] &&
	case $(st) in "gave up: the cap of 6 steps"*) true ;; *) false ;; esac &&
	ok "wifi: cap: steps 1 2 3 4, a round later 1 2, then given up at 6 for the boot (status says so)" || bad "wifi: cap $(dump)"
# ... and WW_HEAL_S (600 s) after the cap, a fresh budget: the steps are tried again, never more than 6 at a time
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 1 > "$R/run/p2000-net.status"; AP_OK=0; LIMIT=1000; watch
g=$(grep ' wifi: giving up at ' "$EV" | head -n 1 | cut -d' ' -f1); f=$(grep ' wifi: the cap was reached at ' "$EV" | head -n 1 | cut -d' ' -f1)
[ -n "$g" ] && [ -n "$f" ] && [ "$f" -ge $((g + 600)) ] && [ "$(acts)" -gt 6 ] && [ "$(acts)" -le 12 ] && ev "steps are tried again with a fresh budget" &&
	ok "wifi: cap reached: $(acts) steps by 1000 s, a fresh budget only 600 s after giving up (a unit never switched off is not left without Wi-Fi)" || bad "wifi: cap retry g=$g f=$f $(dump)"
# a step, then 600 s with the access point up: a fresh budget, said once
world; good; EV_AT=60 EV_CMD='rm -f "$R/ps/$(cat "$R/varrun/hostapd.pid")"'; LIMIT=720; watch
[ "$(acts)" = 1 ] && [ "$(grep -c ' wifi: 600 s after the last step: a fresh budget (1 steps, 0 usb1 taken before)' "$EV")" = 1 ] &&
	ok "wifi: 600 s after the last step the budget is fresh again (logged once)" || bad "wifi: heal $(dump)"

# ---- up, but deaf (ww_radio_check) ----------------------------------------------------------
# at TIME: the timed event runs the commands written to $R/ev.sh before
at() { EV_AT=$1 EV_CMD='. "$R/ev.sh"'; }
phone() { printf '%s\n' 'mkdir -p "$R/newroot/tmp"' 'echo "[  50.0] [helper] [helperd] phone connected mac=DC:A6:32:00:00:2E" >> "$R/newroot/tmp/livi-core.log"'; }
seen() { [ -s "$R/newroot/tmp/livi-core.log" ] && ! grep -q -E 'Syntax error|not found' "$T/out"; }
# kernel patch 0016's receive errors keep rising: step 3 (rtw88 rebound, the network step), once
world; good; TICK_CMD='[ "$CLOCK" -ge 60 ] && ! grep -q DRV_UNBIND "$R/trace" && echo "rtw_8821cu 2-1:1.0: rx: urb error -108, submitted again ($CLOCK so far)" >> "$R/kmsg"'; LIMIT=200; watch
[ "$(acts)" = 1 ] && ev "step 3 for 'rxerr' (the Wi-Fi chip's receive keeps failing" && [ "$(tc DRV_UNBIND)" = 1 ] && [ "$(tc DRV_BIND)" = 1 ] &&
	[ "$(tc HOSTAPD)" = 1 ] && [ "$(tc USB_)" = 0 ] && ev "access point back after step 3" &&
	ok "wifi: receive errors still rising over 3 checks: rtw88 rebound (step 3), the network step on the new wlan0, once" || bad "wifi: rxerr $(dump)"
# one burst of receive errors that patch 0016 got through: nothing
world; good; echo 'echo "rtw_8821cu 2-1:1.0: rx: urb error -71, submitted again (4 so far)" >> "$R/kmsg"' > "$R/ev.sh"; at 60; LIMIT=200; watch
[ "$(acts)" = 0 ] && [ "$(tc DRV_)" = 0 ] && [ -s "$R/kmsg" ] && ! grep -q -E 'Syntax error|not found' "$T/out" &&
	ok "wifi: a burst of receive errors that stops: no step" || bad "wifi: rx burst $(dump)"
# a phone on Bluetooth and nobody on the Wi-Fi for 90 s: step 3, a radio record, then recovered
world; state; good; phone > "$R/ev.sh"; at 50; LIMIT=230; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(acts)" = 1 ] && ev "step 3 for 'deaf' (a phone connected over Bluetooth at 5[0-9] s and none joined the access point in 90 s)" &&
	[ -n "$a" ] && [ "$a" -ge 140 ] && [ "$(tc DRV_UNBIND)" = 1 ] && [ "$(hkinds)" = "ok radio recovered " ] && [ "$(nrec)" = 1 ] &&
	grep -q 'usb 2-1: fake kernel line' "$R/state/diag"/rec-*.txt &&
	ok "wifi: a phone on Bluetooth, no station in 90 s: step 3 at $a s, history ok radio recovered, the record keeps the kernel log" || bad "wifi: deaf $(hkinds) $(dump)"
# the phone joins after Bluetooth, or joins in the same 10 s: nothing
world; good; phone > "$R/ev.sh"; at 50; TICK_CMD='[ "$CLOCK" -ge 62 ] && ! grep -q STA "$R/logs/hostapd.log" && echo "$CLOCK: wlan0: AP-STA-CONNECTED 11:22:33:44:55:66" >> "$R/logs/hostapd.log"'; LIMIT=230; watch
[ "$(acts)" = 0 ] && [ "$(tc DRV_)" = 0 ] && seen && ok "wifi: the phone joins the access point after Bluetooth: no step" || bad "wifi: deaf joined $(dump)"
world; good; { phone; echo 'echo "50: wlan0: AP-STA-CONNECTED 11:22:33:44:55:66" >> "$R/logs/hostapd.log"'; } > "$R/ev.sh"; at 50; LIMIT=230; watch
[ "$(acts)" = 0 ] && [ "$(tc DRV_)" = 0 ] && seen && ok "wifi: the phone joins within the same check as its Bluetooth connection: no step" || bad "wifi: deaf joined fast $(dump)"
# a CarPlay session reached the unit (core's control connection; wired or not) since the check before: nothing
world; good; { phone; echo 'echo "[06:45:04.950] [uptime 55.000] [CpManager] control connection from fe80::1c2b:3cff:fe00:1%wlan0" >> "$R/newroot/tmp/livi-core.log"'; } > "$R/ev.sh"; at 50; LIMIT=230; watch
[ "$(acts)" = 0 ] && seen && ok "wifi: a session (control connection) started with the Bluetooth connection: no step" || bad "wifi: deaf session $(dump)"
# an Apple device on USB (wired CarPlay keeps the phone off the Wi-Fi): logged, nothing
world; good; echo 05ac > "$S/bus/usb/devices/1-1/idVendor"; phone > "$R/ev.sh"; at 50; LIMIT=230; watch
[ "$(acts)" = 0 ] && seen && ev "but an Apple device is on USB (wired): no step" && ok "wifi: phone on Bluetooth without Wi-Fi while an Apple device is on USB: no step" || bad "wifi: deaf wired $(dump)"
# the same for an Android phone in accessory mode (wired Android Auto)
world; good; echo 18d1 > "$S/bus/usb/devices/1-1/idVendor"; echo 2d01 > "$S/bus/usb/devices/1-1/idProduct"; phone > "$R/ev.sh"; at 50; LIMIT=230; watch
[ "$(acts)" = 0 ] && seen && ev "but an Android phone is on USB (wired): no step" && ok "wifi: an Android phone in accessory mode on USB: no step" || bad "wifi: deaf wired Android $(dump)"
# a station on the access point since before the Bluetooth connection (Android Auto without a session, 2026-12-23):
# heard (packets still come in): nothing; not heard any more, or gone: step 3 as before
rxp='f=$S/class/net/wlan0/statistics/rx_packets; [ -f "$f" ] && echo $(($(cat "$f") + 5)) > "$f"'
early() { world; good; mkdir -p "$S/class/net/wlan0/statistics"; echo 100 > "$S/class/net/wlan0/statistics/rx_packets"; echo "20: wlan0: AP-STA-CONNECTED 11:22:33:44:55:66" >> "$R/logs/hostapd.log"; phone > "$R/ev.sh"; at 50; LIMIT=230; }
early; TICK_CMD=$rxp; watch
[ "$(acts)" = 0 ] && seen && ev "a station is on the access point and is heard: no step" && ok "wifi: a station from before the Bluetooth connection that is still heard: no step" || bad "wifi: deaf early station $(dump)"
early; watch
[ "$(acts)" = 1 ] && ev "step 3 for 'deaf'" && ok "wifi: ... that is not heard any more: step 3" || bad "wifi: deaf early station silent $(dump)"
early; echo "30: wlan0: AP-STA-DISCONNECTED 11:22:33:44:55:66" >> "$R/logs/hostapd.log"; TICK_CMD=$rxp; watch
[ "$(acts)" = 1 ] && ev "step 3 for 'deaf'" && ok "wifi: ... that has left: step 3" || bad "wifi: deaf early station left $(dump)"

# ---- the chip locks up after the access point started (2026-12-18, research/wifi-locked-chip-20261218.md) ----
# run12's line formats, made-up addresses: rtw88 on usb1 (2-1) and patch 0016's receive errors
# rxtick BUS: receive errors that keep rising while the chip is locked (one line per tick, device BUS-1)
rxtick() { echo '[ -f "$R/latched" ] && [ "$CLOCK" -ge 30 ] && echo "[ $CLOCK.0] rtw_8821cu '"$1"'-1:1.0: rx: urb error -108, submitted again ($CLOCK so far)" >> "$R/kmsg"'; }
# init's network start succeeded (status 0, wlan0, hostapd running, udhcpd, Dropbear), hostapd still setting the country
upstart() {
	world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 0 > "$R/run/p2000-net.status"
	spawn hostapd > "$R/varrun/hostapd.pid"; spawn udhcpd > /dev/null; echo dropbear > "$R/ps/9000"; echo 9000 > "$R/varrun/dropbear.pid"
	echo "4.0: wlan0: interface state UNINITIALIZED->COUNTRY_UPDATE" >> "$R/logs/hostapd.log"
}
# hostapd reaches AP-ENABLED at 19 s by itself (as in run12, after the lock-up)
APAT19='[ "$CLOCK" -ge 19 ] && [ -f "$R/ps/$(cat "$R/varrun/hostapd.pid" 2>/dev/null)" ] && ! grep -q AP-ENABLED "$R/logs/hostapd.log" && { echo up > "$S/class/net/wlan0/operstate"; echo "$CLOCK: wlan0: AP-ENABLED" >> "$R/logs/hostapd.log"; }'
# run12 at boot: network status 0, the chip locks up at 8 s, the access point not up yet: the fast path, step 4 (not 3)
upstart; echo 'lock2 2; echo 1500 > "$R/latched"' > "$R/ev.sh"; at 8; TICK_CMD="$APAT19"; LIMIT=60; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(steps)" = 4 ] && [ -n "$a" ] && [ "$a" -le 16 ] && ev "fast path at .*(state: apdown); step 4" && ev "the last: 'rtw_8821cu 2-1:1.0: failed to leave ips state'" &&
	[ "$(tc DRV_)" = 0 ] && [ "$(tc HEALED)" = 1 ] && ev "recovered by step 4" && [ "$(tc 'USB_BIND musb-hdrc.1.auto vbus=2000')" = 1 ] &&
	ok "wifi: chip locked up after init's network start succeeded (status 0, access point not up yet): step 4 at $a s (fast path, not step 3, not at 30 s), recovered" || bad "wifi: locked after net up $(dump)"
# the same lines for usb0's device (1-1): no fast path, no step; the access point comes up at 19 s
upstart; echo 'lock2 1' > "$R/ev.sh"; at 8; TICK_CMD="$APAT19"; LIMIT=60; watch
[ "$(acts)" = 0 ] && [ "$(tc USB_)$(tc DRV_)" = 00 ] && ! ev "fast path" && ev "state at 2[0-9] s: ok" &&
	ok "wifi: the same lock-up lines for a device on usb0: no fast path, no step" || bad "wifi: locked usb0 at boot $(dump)"
# a healthy start whose access point takes 2 s after the network start: the boot loop reads no kernel log
upstart; TICK_CMD='[ "$CLOCK" -ge 6 ] && ! grep -q AP-ENABLED "$R/logs/hostapd.log" && { echo up > "$S/class/net/wlan0/operstate"; echo "$CLOCK: wlan0: AP-ENABLED" >> "$R/logs/hostapd.log"; }'; LIMIT=13; watch
[ "$(acts)" = 0 ] && [ "$(tc DMESG)" = 1 ] && ev "state at 4 s: apdown" && ev "access point up by 6 s" &&
	ok "wifi: healthy start (access point 2 s after the network start): no step, the kernel log read once (the deadline snapshot)" || bad "wifi: healthy apdown reads $(tc DMESG) $(dump)"
# run12 after the access point was called up: AP-ENABLED, every check passes, the lock-up lines for usb1 and receive errors
# rising, no station: step 4 at the first check that sees them (not step 3, not after 3 checks)
world; state; good; echo 'lock2 2; echo 1500 > "$R/latched"' > "$R/ev.sh"; at 26; TICK_CMD=$(rxtick 2); LIMIT=120; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(steps)" = 4 ] && [ -n "$a" ] && [ "$a" -le 34 ] && ev "signature seen while the access point is called up: the Wi-Fi chip stopped answering on USB.*receive errors rising" &&
	ev "step 4 for 'latched'" && [ "$(tc DRV_)" = 0 ] && [ "$(tc HEALED)" = 1 ] && ev "access point back after step 4" && [ "$(hkinds)" = "ok radio recovered " ] &&
	hist | grep -q '^1 radio at=[0-9]*s steps=0 usb=0 cause=latched ' &&
	ok "wifi: lock-up while the access point is called up (rx errors rising, no station): step 4 at $a s, not step 3; history ok radio(latched) recovered" || bad "wifi: locked while up $(hkinds) $(dump)"
# the same lines for usb0's device (signature and receive errors on 1-1): nothing at all
world; good; echo 'lock2 1; echo 99999 > "$R/latched"' > "$R/ev.sh"; at 26; TICK_CMD=$(rxtick 1); LIMIT=120; watch
[ "$(acts)" = 0 ] && [ "$(tc USB_)$(tc DRV_)" = 00 ] && ! ev "signature seen" && [ "$(grep -c 'rtw_8821cu 1-1' "$R/kmsg")" -ge 10 ] &&
	ok "wifi: lock-up lines and rising receive errors for a device on usb0 while up: no step" || bad "wifi: locked usb0 while up $(dump)"
# a station on wlan0 (a phone served): the signature is only logged; receive errors still rising after 3 checks: rxerr, then step 4 (not 3)
world; good; echo 'lock2 2; echo 1500 > "$R/latched"' > "$R/ev.sh"; at 26; TICK_CMD=$(rxtick 2)
mkdir -p "$R/proc/net"; printf '%s\n' "IP address       HW type     Flags       HW address            Mask     Device" "192.168.43.20    0x1         0x2         aa:bb:cc:dd:ee:ff     *        wlan0" > "$R/proc/net/arp"; LIMIT=120; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(steps)" = 4 ] && ev "signature seen while the access point is called up: .*a station on wlan0 (received packets unknown), receive errors rising: yes; no step yet" && ev "step 4 for 'rxerr'" &&
	ev "cause 'rxerr' and the chip stopped answering on USB: step 4" && [ "$a" -ge 50 ] && [ "$(tc DRV_)" = 0 ] && [ "$(tc HEALED)" = 1 ] &&
	ok "wifi: signature while a station is on wlan0: logged, no step; rxerr after 3 checks then takes step 4 at $a s, not step 3" || bad "wifi: locked rxerr $(dump)"
# rtw88 patch 0020: the lock-up prints NO receive errors. Signature lines only, no station: step 4 at the first check
world; state; good; echo 'lock2n 2; echo 1500 > "$R/latched"' > "$R/ev.sh"; at 26; LIMIT=120; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(steps)" = 4 ] && [ "$a" = 34 ] && ! grep -q 'rx: urb' "$R/kmsg" && ev "step 4 for 'latched' (.*no station on wlan0 (receive errors rising: no))" &&
	[ "$(tc DRV_)" = 0 ] && [ "$(tc HEALED)" = 1 ] && [ "$(hkinds)" = "ok radio recovered " ] &&
	ok "wifi: lock-up while up with signature lines only (no receive errors), no station: step 4 at $a s (the first check after it)" || bad "wifi: locked no rx $(dump)"
# signature lines only, a station in the ARP table, wlan0's received packets frozen: step 4 after 3 more checks
arp1() { mkdir -p "$R/proc/net"; printf '%s\n' "IP address       HW type     Flags       HW address            Mask     Device" "192.168.43.20    0x1         0x2         aa:bb:cc:dd:ee:ff     *        wlan0" > "$R/proc/net/arp"; }
world; good; arp1; mkdir -p "$S/class/net/wlan0/statistics"; echo 5000 > "$S/class/net/wlan0/statistics/rx_packets"
echo 'lock2n 2; echo 1500 > "$R/latched"' > "$R/ev.sh"; at 26; LIMIT=120; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(steps)" = 4 ] && [ "$a" = 64 ] && ev "a station on wlan0 (received packets 5000), receive errors rising: no; no step yet" && ev "no packet received in 3 checks" &&
	[ "$(tc DRV_)" = 0 ] && [ "$(tc HEALED)" = 1 ] &&
	ok "wifi: signature only, a station in ARP, nothing received for 3 checks: step 4 at $a s" || bad "wifi: locked arp frozen $(dump)"
# the same with the packets still coming in (a phone in a session): logged, never a step
world; good; arp1; mkdir -p "$S/class/net/wlan0/statistics"; echo 5000 > "$S/class/net/wlan0/statistics/rx_packets"
echo 'lock2n 2' > "$R/ev.sh"; at 26; TICK_CMD='f=$S/class/net/wlan0/statistics/rx_packets; [ -f "$f" ] && echo $(($(cat "$f") + 100)) > "$f"'; LIMIT=200; watch
[ "$(acts)" = 0 ] && [ "$(tc USB_)$(tc DRV_)" = 00 ] && ev "no step yet" && ok "wifi: signature only, a station whose packets keep coming: no step" || bad "wifi: locked arp alive $(dump)"
# rxerr without the signature: step 3 as before (covered above); deaf with the signature: step 4
# a phone on Bluetooth, CarPlayStartSession sent, core's "active session #1", no station and no control connection: deaf
cp_bt() { printf '%s\n' 'mkdir -p "$R/newroot/tmp"' \
	'echo "[00:00:50.930] [uptime 50.930] [helper] [bt] phone connected mac=DC:A6:32:00:00:2E" >> "$R/newroot/tmp/livi-core.log"' \
	'echo "[06:49:44.040] [uptime 51.470] [helper] [cp] bt: CarPlayStartSession sent" >> "$R/newroot/tmp/livi-core.log"' \
	'echo "[06:49:44.140] [uptime 51.570] [core] active session #1" >> "$R/newroot/tmp/livi-core.log"'; }
world; state; good; cp_bt > "$R/ev.sh"; at 50; LIMIT=230; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(acts)" = 1 ] && ev "step 3 for 'deaf' (a phone connected over Bluetooth at 5[0-9] s, CarPlayStartSession was sent at 51 s, and in 20 s no station joined the access point and no control connection came)" &&
	[ -n "$a" ] && [ "$a" -le 84 ] && [ "$(tc DRV_UNBIND)" = 1 ] && [ "$(hkinds)" = "ok radio recovered " ] &&
	ok "wifi: phone on Bluetooth, StartSession sent and core's 'active session #1', but no station and no control connection: deaf, step 3 at $a s" || bad "wifi: deaf active session $(hkinds) $(dump)"
# ... and with the lock-up lines present (no receive errors, no ARP): step 4 at the first check, before deaf
world; good; lock2n 2; echo 1500 > "$R/latched"; cp_bt > "$R/ev.sh"; at 10; LIMIT=60; watch
a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1)
[ "$(steps)" = 4 ] && ev "step 4 for 'latched'" && [ "$a" = 14 ] && [ "$(tc DRV_)" = 0 ] && [ "$(tc HEALED)" = 1 ] &&
	ok "wifi: phone on Bluetooth and the lock-up signature from the start: step 4 at the first check (14 s), not step 3" || bad "wifi: deaf latched a=$a steps=$(steps) heal=$(tc HEALED) drv=$(tc DRV_)"
# the phone joins and its control connection comes after StartSession: nothing
world; good; { cp_bt; echo 'echo "50: wlan0: AP-STA-CONNECTED 11:22:33:44:55:66" >> "$R/logs/hostapd.log"'
	echo 'echo "[06:49:45.000] [uptime 52.300] [CpManager] control connection from fe80::1c2b:3cff:fe00:1%wlan0" >> "$R/newroot/tmp/livi-core.log"'; } > "$R/ev.sh"; at 50; LIMIT=230; watch
[ "$(acts)" = 0 ] && seen && ok "wifi: StartSession, then a station and a control connection: no step" || bad "wifi: deaf cp ok $(dump)"

# what is counted in core's log: read piece by piece, the same counts as from the whole
cat > "$T/cc.sh" <<EOF
. "$T/ww.sh"
WW_ROOT=$T/cc; L=\$WW_ROOT/tmp/livi-core.log; rm -rf "\$WW_ROOT"; mkdir -p "\$WW_ROOT/tmp"
see() { ww_core_counts; printf '%s/%s/%s/%s ' "\$ww_cp" "\$ww_cs" "\$ww_cst" "\$ww_cst_at"; }
see; echo "[uptime 20.1] phone connected" > "\$L"; see; see
echo "[uptime 21.4] bt: CarPlayStartSession sent" >> "\$L"; printf '[uptime 22.3] control conn' >> "\$L"; see
echo "ection from fe80::1" >> "\$L"; echo other >> "\$L"; see
echo "[uptime 30.0] phone connected" >> "\$L"; cp "\$L" "\$L.1"; : > "\$L"; see
echo "[uptime 31.0] RECORD (session started)" >> "\$L"; see
echo "[uptime 32.0] bt: CarPlayStartSession sent" >> "\$L"; mv "\$L" "\$L.1"; echo "[uptime 40.0] phone connected" > "\$L"; see; see
EOF
r=$(sh "$T/cc.sh" 2>&1)
[ "$r" = "0/0/0/ 1/0/0/ 1/0/0/ 1/0/1/21 1/1/1/21 2/1/1/21 2/2/1/21 3/2/2/32 3/2/2/32 " ] &&
	ok "wifi: core's log is read on from the last look: a line in two pieces once, nothing lost or twice when it is emptied or rotated" || bad "wifi: core counts: $r"
# the checks run at a lower priority, the steps and what they start do not
world; good; mkdir -p "$R/proc/self"; echo "4242 (sh) S" > "$R/proc/self/stat"; EV_AT=60 EV_CMD='rm -f "$R/ps/$(cat "$R/varrun/hostapd.pid")"'; LIMIT=150; watch
[ "$(grep -E '^RENICE|^HOSTAPD' "$R/trace" | cut -d' ' -f1,2 | tr '\n' ' ')" = "RENICE 10 RENICE 0 HOSTAPD -B RENICE 10 " ] &&
	ok "wifi: the watcher checks at nice 10 and starts hostapd at nice 0" || bad "wifi: nice $(grep -E 'RENICE|HOSTAPD' "$R/trace" | tr '\n' '|')"

# hostapd, udhcpd: oom_score_adj -1000
world; good; for p in $(cat "$R/varrun/hostapd.pid") $(cd "$R/ps" && grep -l udhcpd *); do mkdir -p "$R/proc/$p"; echo 0 > "$R/proc/$p/oom_score_adj"; done; LIMIT=80; watch
n=0; for f in "$R"/proc/*/oom_score_adj; do [ "$(cat "$f")" = -1000 ] && n=$((n + 1)); done
[ "$n" = 2 ] && ok "wifi: hostapd and udhcpd get oom_score_adj -1000" || bad "wifi: oom n=$n $(dump)"

# causes no step can help: recorded, nothing done
world; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo none > "$R/run/p2000-net.status"
echo "userdata: no usable p2000-ssh/dropbear_ed25519_host_key (SSH not provisioned?)" > "$R/run/p2000-carry.why"; LIMIT=150; watch
[ "$(acts)" = 0 ] && ev "nocarry (no carry: userdata: no usable" && [ "$(tc HOSTAPD)$(tc DRV_)$(tc USB_)" = 000 ] &&
	ok "wifi: no carry (flash carry refused): the reason recorded, no step" || bad "wifi: nocarry $(dump)"
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; rm -f "$R/hostapd-bin"; LIMIT=150; watch
[ "$(acts)" = 0 ] && ev "nohostapd (no hostapd yet: the modules image is not attached" && [ "$(tc HOSTAPD)$(tc DRV_)$(tc USB_)" = 000 ] &&
	ok "wifi: hostapd not attached (modules image missing or autostart off): recorded, no step" || bad "wifi: nohostapd $(dump)"
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; EV_AT=40 EV_CMD=good; LIMIT=150; watch
[ "$(acts)" = 0 ] && ev "state at 4 s: netwait" && ev "state at 40 s: ok" && ok "wifi: init's network start still running at the deadline: waited for, no step" || bad "wifi: netwait $(dump)"
world; : > "$R/run/p2000-wifi-watch.off"; LIMIT=120; watch
[ "$(acts)" = 0 ] && [ "$(tc USB_)" = 0 ] && ev "recovery off (p2000-wifi-watch.off)" && ok "wifi: /run/p2000-wifi-watch.off: cause recorded, no step" || bad "wifi: off $(dump)"
world; mkdir -p "$R/mnt"; : > "$R/mnt/p2000-wifi-watch.off"; LIMIT=120; watch
[ "$(acts)" = 0 ] && [ "$(tc USB_)" = 0 ] && ok "wifi: p2000-wifi-watch.off on a stick: no step" || bad "wifi: stick off $(dump)"

# ---- a network start that never finishes (netstuck) -------------------------------------------
# init's net_up hangs in "ifconfig wlan0 up": one step stops it, net_up then fails by itself
# (status 1) and the ordinary ladder brings the access point up
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; spawn ifconfig > /dev/null
TICK_CMD='[ -f "$R/run/p2000-net.status" ] || pidof ifconfig > /dev/null || { echo 1 > "$R/run/p2000-net.status"; tr_ INIT_NET_FAILED; }'; LIMIT=200; watch
[ "$(acts)" = 2 ] && ev "step 1 for 'netstuck' (init's network start has not finished 60 s after it began (running: ifconfig)" &&
	ev "step unstick: stopped ifconfig; init's network start carries on by itself" && [ "$(tc INIT_NET_FAILED)" = 1 ] &&
	ev "step 2 for 'hostapd'" && ev "recovered by step 2" && [ "$(tc HOSTAPD)" = 1 ] && [ "$(tc DRV_)$(tc USB_)" = 00 ] &&
	a=$(grep ' wifi: action 1/' "$EV" | cut -d' ' -f1) && [ "$a" -ge 64 ] &&
	ok "wifi: net_up stuck in ifconfig: after 60 s one step stops it (nothing is started), net_up fails by itself, step 2 brings the access point up" || bad "wifi: netstuck ifconfig $(dump)"
# net_up hangs in hostapd before it went to the background (no pid file): it is stopped; net_up's
# own fallback then starts the access point, the watcher starts no hostapd
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; spawn hostapd > /dev/null
TICK_CMD='[ -f "$R/run/p2000-net.status" ] || pidof hostapd > /dev/null || { good; tr_ INIT_NET_UP; }'; LIMIT=200; watch
[ "$(acts)" = 1 ] && ev "step unstick: stopped hostapd" && ev "recovered by step 1" && [ "$(tc HOSTAPD)" = 0 ] && [ "$(tc INIT_NET_UP)" = 1 ] &&
	ok "wifi: net_up stuck in a foreground hostapd: stopped once; init's own fallback starts the access point, the watcher starts none" || bad "wifi: netstuck hostapd $(dump)"
# net_up hangs after the access point is serving (hostapd has a live pid file): nothing is killed,
# and no second step ever follows (step 2 would start a second hostapd beside init's)
world; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo up > "$S/class/net/wlan0/operstate"
spawn hostapd > "$R/varrun/hostapd.pid"; spawn udhcpd > /dev/null; spawn p2000-ssh > /dev/null; LIMIT=400; watch
[ "$(acts)" = 1 ] && ev "step unstick: nothing to stop (running: hostapd udhcpd p2000-ssh)" && [ "$(tc HOSTAPD)$(tc UDHCPD)$(tc DRV_)$(tc USB_)" = 0000 ] &&
	[ -f "$R/ps/$(cat "$R/varrun/hostapd.pid")" ] && ev "cause 'netstuck'.*(no recovery step applies)" &&
	ok "wifi: net_up stuck after the access point serves: the serving hostapd is left alone, one step only, never the network step" || bad "wifi: netstuck serving $(dump)"
# the watcher's own hostapd starts keep hostapd's messages (its output went nowhere before)
grep -c 'hostapd -B -t -f [^;|&]*\.conf >> "\$WW_LOGS/hostapd-watch.log" 2>&1' "$K/install/wifi-watch.sh" | grep -q '^2$' &&
	grep -q '^CONFIG_DEBUG_FILE=y$' "$K/../k419/hostapd/hostapd.config" &&
	ok "wifi: hostapd started by the watcher logs to hostapd-watch.log; hostapd is built with CONFIG_DEBUG_FILE (-f was ignored without it)" || bad "wifi: hostapd logging"

# ---- what survives the boot (bootlog.sh, called by the watcher) --------------------------------
# a healthy boot: exactly one appended history line, no record, one sync; the next boot is number 2
world; state; session; dev_add; dev_bind; EV_AT=12 EV_CMD=good; LIMIT=400; watch
[ "$(hist | wc -l)" -eq 1 ] && ev "a CarPlay session started within 240 s" && [ "$(tc BTSHOW)" = 0 ] && hist | grep -q -E '^1 ok at=12s steps=0 usb=0 cause=ok k=[A-Za-z0-9._-]+$' && [ "$(nrec)" = 0 ] && [ "$(tc SYNC)" = 1 ] &&
	[ "$(ls -A "$R/state/diag" | tr '\n' ' ')" = "history " ] && [ "$(acts)" = 0 ] &&
	ok "bootlog: a healthy boot (access point at 12 s, a CarPlay session) writes one history line and nothing else: no record, one sync, for the whole run" || bad "bootlog: healthy $(hist) $(ls -A "$R/state/diag" 2>&1) sync=$(tc SYNC) $(dump)"
rm -rf "$T/keep"; cp -R "$R/state" "$T/keep"
world; state; cp -R "$T/keep/diag" "$R/state/"; dev_add; dev_bind; EV_AT=12 EV_CMD=good; LIMIT=100; watch
[ "$(hkinds)" = "ok ok " ] && hist | tail -n 1 | grep -q '^2 ok at=12s ' && ok "bootlog: the next healthy boot is number 2, one more line" || bad "bootlog: second boot $(hist)"
# slow but healthy (the network start finishes at 40 s, after the deadline): still only "ok"
world; state; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; EV_AT=40 EV_CMD=good; LIMIT=150; watch
[ "$(hkinds)" = "ok " ] && hist | grep -q '^1 ok at=4[0-9]s steps=0 ' && [ "$(nrec)" = 0 ] && ok "bootlog: a slow healthy start (up at 40 s, no step) is one ok line with its time, no record" || bad "bootlog: slow $(hist)"
# the chip never enumerates and nothing helps: noap at the deadline, failed after the round; one record
world; state; : > "$R/run/p2000-carry.started"; USB_OK=0; LIMIT=500; watch
O=$R/state/diag/rec-1.txt
[ "$(hkinds)" = "noap failed " ] && hist | grep -q '^1 noap at=30s steps=0 usb=0 cause=nousb ' && hist | grep -q '^1 failed at=[0-9]*s steps=1 usb=1 cause=nousb ' &&
	[ "$(nrec)" = 1 ] && grep -q '^boot 1: failed at ' "$O" && grep -q '^cause: nousb: no USB device on usb1' "$O" && grep -q "step 4 for 'nousb'" "$O" &&
	grep -q '^no wlan0$' "$O" && grep -q 'usb 2-1: fake kernel line' "$O" && grep -q '^musb-hdrc.1.auto -> ' "$O" && [ "$(wc -c < "$O")" -le 16384 ] &&
	[ "$(stat -c %a "$R/state/diag" 2>/dev/null || stat -f %Lp "$R/state/diag")" = 700 ] && ! ls -A "$R/state/diag" | grep -q 'new$' &&
	ok "bootlog: Wi-Fi chip absent for the whole boot: history noap (30 s) and failed, one record (cause, steps, USB and musb state, events, kernel lines), 0700, under 16 KiB" || bad "bootlog: nousb $(hist) $(ls -A "$R/state/diag" 2>&1) $(head -c 600 "$O" 2>&1)"
# hostapd never brings the access point up (the cap): noap, failed, gaveup; secrets and addresses never in the record
world; state; carry; dev_add; dev_bind; : > "$R/run/p2000-carry.started"; echo 1 > "$R/run/p2000-net.status"; AP_OK=0
{ echo "net: start at 6.3 s"; echo "net: stray $PASS"; echo "net: wpa_passphrase=abcdefgh1234"; echo "wlan0 up as 192.168.43.1"; echo "ssid carplay_eeff"; } > "$R/logs/net.log"
{ echo "2.0: wlan0: AP-STA-CONNECTED aa:bb:cc:dd:ee:ff"; echo "4.0: login $CRED"; } > "$R/logs/hostapd.log"
mkdir -p "$R/state/wifi"; echo "statepass$PASS" > "$R/state/wifi/passphrase"; echo "net: again statepass$PASS" >> "$R/logs/net.log"
LIMIT=700; watch
O=$R/state/diag/rec-1.txt
[ "$(hkinds)" = "noap failed gaveup " ] && [ "$(nrec)" = 1 ] && grep -q '^boot 1: gaveup at ' "$O" && grep -q 'watcher: ' "$O" &&
	! grep -r -q -F -e "$PASS" -e "$CRED" -e "$HKEY" -e abcdefgh1234 "$R/state/diag" && ! grep -r -q -E 'aa:bb:cc:dd:ee:ff|192\.168\.43\.1|carplay_eeff' "$R/state/diag" &&
	grep -q 'carplay_<id>' "$O" && grep -q 'wlan0 up as <ip4>' "$O" && grep -q 'AP-STA-CONNECTED <addr>' "$O" && grep -q 'running: hostapd=' "$O" &&
	[ "$(tc SYNC)" -le 20 ] && [ ! -e "$R/diag/bl.watch" ] && [ ! -e "$R/diag/.secrets" ] &&
	ok "bootlog: no planted secret (passphrase from the carry and the flash state, credential, a key=value line; no carry file), no MAC/IP/network-name suffix in the flash state; three history lines, one record rewritten in place" ||
	bad "bootlog: cap/secrets $(hist) leak=$(grep -r -l -F -e "$PASS" -e "$CRED" -e "$HKEY" "$R/state/diag" 2>/dev/null | tr '\n' ' ') $(grep -c . "$O" 2>&1) sync=$(tc SYNC)"
# rtw88 not bound, step 3 recovers: noap then recovered; the record says how
world; state; dev_add; : > "$R/run/p2000-carry.started"; AUTO_NET=1; LIMIT=150; watch
[ "$(hkinds)" = "noap recovered " ] && hist | grep -q '^1 recovered at=[0-9]*s steps=1 usb=0 cause=ok ' && grep -q '^boot 1: recovered at ' "$R/state/diag/rec-1.txt" &&
	grep -q 'recovered by step 3' "$R/state/diag/rec-1.txt" && ok "bootlog: a boot the watcher repaired (step 3): noap, then recovered, with the record of how" || bad "bootlog: recovered $(hist)"
# up, then hostapd dies at 60 s and step 1 brings it back: ok, down, recovered
world; state; good; EV_AT=60 EV_CMD='rm -f "$R/ps/$(cat "$R/varrun/hostapd.pid")"'; LIMIT=200; watch
[ "$(hkinds)" = "ok down recovered " ] && hist | grep -q '^1 down at=[0-9]*s steps=0 usb=0 cause=hostapd ' && [ "$(nrec)" = 1 ] &&
	ok "bootlog: access point lost later and restarted: ok, down (cause hostapd), recovered; one record" || bad "bootlog: down $(hist)"
# no flash state (not mounted, or mounted read-only), the off switch, or too little free space: nothing is written
world; mkdir -p "$R/state"; : > "$R/run/p2000-carry.started"; USB_OK=0; LIMIT=200; watch; a=$(ls -A "$R/state")
world; mkdir -p "$R/state"; echo "ubi2:p2000-state $R/state ubifs ro,relatime 0 0" > "$R/mounts"; : > "$R/run/p2000-carry.started"; USB_OK=0; LIMIT=200; watch; b=$(ls -A "$R/state")
world; state; : > "$R/run/p2000-bootlog.off"; : > "$R/run/p2000-carry.started"; USB_OK=0; LIMIT=200; watch; c=$(ls -A "$R/state")
world; state; DF_FREE=40; : > "$R/run/p2000-carry.started"; USB_OK=0; LIMIT=100; watch; d=$(nrec)$(hkinds)
[ -z "$a$b$c" ] && [ "$d" = "0noap failed " ] && [ "$(acts)" = 1 ] &&
	ok "bootlog: nothing written without a read-write flash state or with p2000-bootlog.off; under 96 KiB free only the history lines, no record; the watcher works as before" || bad "bootlog: guards a=$a b=$b c=$c d=$d"
# the access point is up but no CarPlay session within 240 s: recorded once, in its own slot, no step
world; state; dev_add; dev_bind; EV_AT=12 EV_CMD='good; spawn bluetoothd > /dev/null'; LIMIT=500; watch
O=$R/state/diag/sess-1.txt
[ "$(hkinds)" = "ok nosession " ] && hist | grep -q '^1 nosession at=24[0-9]s steps=0 usb=0 cause=nophone ' && [ "$(nrec)" = 0 ] && [ "$(nsess)" = 1 ] && [ "$(acts)" = 0 ] &&
	grep -q '^boot 1: nosession at ' "$O" && grep -q '^cause: nophone: no phone connected over Bluetooth and none joined' "$O" && grep -q '^Powered: yes$' "$O" &&
	grep -q "^core log has 'phone connected': 0$" "$O" && grep -q '^stations with an address on wlan0 (ARP): 0' "$O" && ! grep -q '00:E0:4C' "$O" && [ "$(tc BTSHOW)" = 1 ] &&
	[ "$(tc HOSTAPD)$(tc DRV_)$(tc USB_)" = 000 ] &&
	ok "bootlog: access point up, no phone over Bluetooth, no station, no session by 240 s: ok + nosession (nophone), one sess record with the Bluetooth state, no step" || bad "bootlog: nophone $(hist) $(ls -A "$R/state/diag" 2>&1) $(dump)"
# a phone connected over Bluetooth but never joined the access point; LIVI's log tail is masked
world; state; dev_add; dev_bind; EV_AT=12 EV_CMD=good; LIMIT=300
core "[  20.8] [helper] [helperd] phone connected mac=DC:A6:32:00:00:2E" "[  21.0] [core] wifiPassword=$CFGPASS" "[  21.1] [core] waiting for the phone on 192.168.43.1"; watch
O=$R/state/diag/sess-1.txt
hist | grep -q '^1 nosession at=24[0-9]s .* cause=btnosta ' && grep -q 'phone connected mac=<addr>' "$O" && grep -q 'waiting for the phone on <ip4>' "$O" &&
	! grep -r -q -F -e "$CFGPASS" -e DC:A6:32 "$R/state/diag" && grep -q "^core log has 'phone connected': 1$" "$O" &&
	ok "bootlog: phone on Bluetooth but no station: nosession (btnosta); LIVI's log tail in the record with addresses masked and its secret lines dropped" || bad "bootlog: btnosta $(hist) $(grep -n 'phone\|core' "$O" 2>&1 | head -5)"
# a station joined (a complete ARP entry on wlan0) but no session; a later nosession boot replaces the slot, rec-* stay
world; state; mkdir -p "$R/state/diag"; echo "boot 3 record" > "$R/state/diag/rec-3.txt"; echo "boot 4 sess" > "$R/state/diag/sess-4.txt"
echo "4 nosession at=240s steps=0 usb=0 cause=nophone k=x" > "$R/state/diag/history"
mkdir -p "$R/proc/net"; printf '%s\n' "IP address       HW type     Flags       HW address            Mask     Device" "192.168.43.20    0x1         0x2         aa:bb:cc:dd:ee:ff     *        wlan0" > "$R/proc/net/arp"
dev_add; dev_bind; EV_AT=12 EV_CMD=good; LIMIT=300; watch
hist | tail -n 1 | grep -q '^5 nosession at=24[0-9]s .* cause=stanosession ' && [ "$(ls "$R/state/diag" | tr '\n' ' ')" = "history rec-3.txt sess-5.txt " ] &&
	grep -q '^stations with an address on wlan0 (ARP): 1' "$R/state/diag/sess-5.txt" && ! grep -q 'aa:bb:cc' "$R/state/diag/sess-5.txt" &&
	ok "bootlog: a station joined but no session: nosession (stanosession); the one sess slot is replaced, the failed boots' records stay" || bad "bootlog: stanosession $(hist) $(ls "$R/state/diag" | tr '\n' ' ')"
# the phone sets the system clock: one "clock" line with the Unix time the boot began, once
world; state; session; dev_add; dev_bind; EV_AT=12 EV_CMD=good; WALL=1797570000; LIMIT=80; watch
[ "$(hkinds)" = "ok clock " ] && hist | grep -q -E '^1 clock at=62s steps=0 usb=0 cause=set start=1797570000 k=[A-Za-z0-9._-]+$' && [ "$(nrec)" = 0 ] &&
	ev "the system clock is set (by the phone): this boot began at Unix time 1797570000 (seen at 62 s)" &&
	ok "bootlog: the phone set the clock: one clock line with start= (Unix time at boot), not before 60 s of uptime, no record" || bad "bootlog: clock $(hist)"
# a healthy boot's watcher is the same with and without the record: no step, no tool
world; state; dev_add; dev_bind; EV_AT=12 EV_CMD=good; LIMIT=150; watch
[ "$(acts)" = 0 ] && [ "$(tc HOSTAPD)$(tc DRV_)$(tc USB_)$(tc IFCONFIG)$(tc UDHCPD)" = 00000 ] && ok "bootlog: on a healthy boot the watcher runs no tool and takes no step (ifconfig is not even read)" || bad "bootlog: healthy tools $(dump)"

# the watcher starts hostapd, udhcpd and Dropbear exactly as init's net_up does
patch -s -o "$T/init-install" "$K/initramfs/init" "$K/install/init.patch" > /dev/null &&
	patch -s -o "$T/init" "$T/init-install" "$K/install/init-nand.patch" > /dev/null || bad "wifi: init patches do not apply"
same() { a=$(grep -o -E -- "$1" "$T/init" | sort -u); b=$(grep -o -E -- "$1" "$K/install/wifi-watch.sh" | sort -u)
	[ -n "$a" ] && [ "$a" = "$b" ]; }
same 'hostapd -B -t -f [^;|&]*\.conf' && same "grep -E '\\^\\(interface[^']*'" && same 'udhcpd \$c/udhcpd\.conf' &&
	ok "wifi: hostapd (and its essential-settings fallback) and udhcpd command lines are init's net_up's" || bad "wifi: command lines differ from net_up"
# the glue's vbus_off_ms: only usb1's ($WW_CTRL), in one place
[ "$(grep -c 'vbus_off_ms$' "$K/install/wifi-watch.sh")" = 1 ] && grep -q '^	wv_f=\$WW_SYS/bus/platform/devices/\$WW_CTRL/vbus_off_ms$' "$K/install/wifi-watch.sh" &&
	ok "wifi: the watcher writes vbus_off_ms of usb1's glue (WW_CTRL) only, in one function" || bad "wifi: vbus_off_ms written elsewhere"
# Dropbear: only /bin/p2000-ssh starts it (net_up: boot; the watcher: ensure)
grep -q '^	p2000-ssh boot ' "$T/init" && ! grep -q 'dropbear -E' "$T/init" && grep -q '"\$WW_SSH" ensure' "$K/install/wifi-watch.sh" &&
	! grep -q 'dropbear -E' "$K/install/wifi-watch.sh" && grep -q 'c/dropbear -E -j -k -T 3 -r ' "$K/install/p2000-ssh" &&
	ok "wifi: Dropbear is started only by p2000-ssh (init's net_up: boot, the watcher: ensure), with the stock options" || bad "wifi: Dropbear started elsewhere"
grep -n 'mtd\|ubi\|nandwrite\|flash_erase\|p2000-mcu-ready\|/dev/ttyAMA\|gpio/export\|/sys/class/gpio' "$K/install/wifi-watch.sh" | grep -v '^[0-9]*:#' && bad "wifi: the watcher touches NAND, the MCU or a GPIO" ||
	ok "wifi: the watcher has no NAND, MCU or GPIO access (VBUS only through musb-hdrc's own bind and the glue's vbus_off_ms)"

# ---- the RAM record and its dump -------------------------------------------------------------
world; good; mkdir -p "$R/newroot/tmp" "$R/newroot/root/.config/LIVI" "$R/tmp/openp2000-ui"
sed "s/^ssid=.*/ssid=$SSID2/" "$R/carry/hostapd.conf" > "$R/k2"; cat "$R/k2" > "$R/carry/hostapd.conf"
printf '{"wifiSsid":"carplay_eeff","wifiPassword":"%s"}\n' "$CFGPASS" > "$R/newroot/root/.config/LIVI/config.json"
cp "$R/carry/hostapd.conf" "$R/tmp/hostapd-essential.conf"
{ echo "net: start at 6.3 s"; echo "net: passphrase check $PASS"; echo "wlan0 192.168.43.1 ok"
	echo "p2000-ssh: SSH ready on 192.168.43.1:22 at 8.43 s (host key: state; login: set; SHA256:$FPB)"; } > "$R/logs/net.log"
{ echo "1.0: wlan0: AP-ENABLED"; echo "2.0: wlan0: AP-STA-CONNECTED aa:bb:cc:dd:ee:ff"; echo "3.0: wpa_passphrase=$PASS"; echo "4.0: psk=$OTHER"; } >> "$R/logs/hostapd.log"
echo "Child connection from 192.168.43.23:50123" > "$R/logs/dropbear.log"
{ echo "4.5 start 6.12"; echo "25.2 done 0"; } > "$R/run/p2000-autostart.status"
echo "p2000-autostart: config: written" > "$R/logs/p2000-autostart.log"
{ echo "core: session from fe80::1c2b:3cff:fe4d:5e6f%wlan0"; echo "core: network $SSID2 up"; echo "core: wifiPassword=$CFGPASS"; echo "helper: secret $OTHER"; echo "core: plain line $CRED"; echo "core: video 30 fps"
	echo "[08:10:29.064] [uptime 19.026] [helper] [cp] CarPlayAvailability wired=Some(CarPlayAvailabilityWiredAttributes { available: Some(true), usb_transport_identifier: Some(\"$USBID\") }) wireless=Some(CarPlayAvailabilityWirelessAttributes { available: Some(true), bluetooth_transport_identifier: Some(\"DC:A6:32:00:00:2E\") })"
	echo "[08:10:32.000] [uptime 21.012] [cp] pair-verify M3->M4, verified $VERID"
	echo "[08:10:32.100] [uptime 21.100] [cp] opening iAP relay (cid=$CIDID, mtu 1400)"; echo "[08:10:32.200] [uptime 21.200] [cp-sock] tunnel up (cid=$CIDID)"; echo "[08:10:32.300] [uptime 21.300] [cp] fid=$CIDID mcid=$CIDID kept"
	echo "[08:10:30.000] [uptime 20.000] [helper] [bt] paging 7A:5B:3C:2D:1E:0F first: last session"
	echo "[08:10:30.100] [uptime 20.100] [helper] [bt] phone connected: Zelda Moonbeam's Phone"
	echo "[08:10:33.000] [uptime 22.500] [helper] [vpu] reg 0x05 = 0x1f, decoder v6.12.118 ready"; } > "$R/newroot/tmp/livi-core.log"
echo "ui: started" > "$R/tmp/openp2000-ui/log"
# bluetoothd's output in the root's RAM (openp2000-services): the same phone as in the core log's paging line
# (7A:5B:..., twice, as an address and in BlueZ's object path), the phone from the availability line (DC:A6:...),
# and a line that carries a secret-looking word
# (with the uptime in front of each line, as btstamp writes it, and in three chunks: head .0, previous .1, current)
echo "1.50 bluetoothd[281]: Bluetooth daemon 5.82" > "$R/newroot/tmp/bluetoothd.log.0"
echo "9.10 bluetoothd[281]: src/adapter.c:adapter_start() adapter /org/bluez/hci0 has been enabled" > "$R/newroot/tmp/bluetoothd.log.1"
{ echo "20.10 bluetoothd[281]: src/device.c:device_bonding_failed() status 14 for 7a:5b:3c:2d:1e:0f"
	echo "20.20 bluetoothd[281]: profiles/audio/avdtp.c: /org/bluez/hci0/dev_7A_5B_3C_2D_1E_0F: no transport"; echo "20.30 bluetoothd[281]: Authentication Failed DC:A6:32:00:00:2E"
	echo "20.40 bluetoothd[281]: link key passphrase $PASS"; echo "20.50 bluetoothd[281]: uptime 0x05 0x1f and 7A:5B:3C:2D:1E:0F:99:88 stay generic"
	echo "20.60 bluetoothd[281]: profiles/audio/control.c:init_uinput() AVRCP: failed to init uinput for Zelda Moonbeam's Phone"
	echo "20.70 bluetoothd[281]: src/device.c:device_connect() connecting Zelda Moonbeam's Phone, then Orion Pad"; } > "$R/newroot/tmp/bluetoothd.log"
# a bluetoothctl that answers like BlueZ 5.82 (two known devices, one bonded), and a btmon -r that prints a trace
# (text in the format of btmon; key, PIN and passkey values invented, to be found nowhere in the dump)
cat > "$R/btctl" <<'BTCTL_EOF'
#!/bin/sh
case $1 in
show) printf 'Controller 00:1A:7D:DA:71:13 (public)\n\tName: OpenP2000\n\tAlias: OpenP2000\n\tPowered: yes\n\tDiscoverable: yes\n\tPairable: yes\n\tDiscovering: no\n' ;;
devices) printf "Device 7A:5B:3C:2D:1E:0F Zelda Moonbeam's Phone\nDevice 11:AA:22:BB:33:CC Orion Pad\n" ;;
info) case $2 in
	7A:5B:3C:2D:1E:0F) printf "Device 7A:5B:3C:2D:1E:0F (public)\n\tName: Zelda Moonbeam's Phone\n\tAlias: Zelda Moonbeam's Phone\n\tPaired: yes\n\tBonded: yes\n\tTrusted: yes\n\tBlocked: no\n\tConnected: no\n" ;;
	*) printf 'Device 11:AA:22:BB:33:CC (public)\n\tName: Orion Pad\n\tAlias: Orion Pad\n\tPaired: no\n\tBonded: no\n\tTrusted: no\n\tBlocked: no\n\tConnected: yes\n' ;;
	esac ;;
esac
BTCTL_EOF
chmod +x "$R/btctl"
cat > "$R/btmon.txt" <<'BTMON_EOF'
= New Index: 00:1A:7D:DA:71:13 (Primary,USB,hci0)                                   [hci0] 0.000000
= Note: Linux version 6.12.118 (armv7l)                                              0.000001
= bluetoothd: Connecting Zelda Moonbeam's Phone with key 99887766                    0.000002
< HCI Command: Link Key Request Reply (0x01|0x000b) plen 22                  #31 [hci0] 100.100000
        Address: 7A:5B:3C:2D:1E:0F (Apple, Inc.)
        Link key: 00112233445566778899aabbccddeeff
> HCI Event: Link Key Notification (0x18) plen 23                            #32 [hci0] 101.100000
        Address: 7A:5B:3C:2D:1E:0F (Apple, Inc.)
        Link key: ffeeddccbbaa99887766554433221100
        Key type: Unauthenticated Combination key from P-192 (0x04)
< HCI Command: PIN Code Request Reply (0x01|0x000d) plen 23                  #33 [hci0] 102.100000
        Address: 7A:5B:3C:2D:1E:0F (Apple, Inc.)
        PIN length: 4
        PIN: 424242
> HCI Event: User Passkey Notification (0x3b) plen 10                        #34 [hci0] 103.100000
        Address: 7A:5B:3C:2D:1E:0F (Apple, Inc.)
        Passkey: 737373
> HCI Event: User Confirmation Request (0x33) plen 10                        #35 [hci0] 104.100000
        Address: 7A:5B:3C:2D:1E:0F (Apple, Inc.)
        Confirmation value: 818181
> HCI Event: Remote Name Req Complete (0x07) plen 255                        #36 [hci0] 105.100000
        Status: Success (0x00)
        Address: 7A:5B:3C:2D:1E:0F (Apple, Inc.)
        Name: Zelda Moonbeam's Phone
> HCI Event: LE Meta Event (0x3e) plen 29                                    #37 [hci0] 106.100000
      LE Long Term Key Request (0x05)
        Handle: 64
        Long Term Key: 5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a
        Identity resolving key: 3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c
< ACL Data TX: Handle 256 flags 0x00 dlen 12                                 #40 [hci0] 107.100000
      L2CAP: Information Request (0x0a) ident 3 len 2
        Type: Extended features supported (0x0002)
        PSM: 25 (0x0019)
        Data: 414141414141414141414141
      de ad be ef 00 11 22 33 44 55 66 77 88 99 aa bb
> HCI Event: Disconnect Complete (0x05) plen 4                               #41 [hci0] 108.100000
        Status: Success (0x00)
        Handle: 256
        Reason: Remote User Terminated Connection (0x13)
        Reason: leaked 0123456789abcdef0123456789abcdef
BTMON_EOF
printf '\001\002btsnoop' > "$R/newroot/tmp/btmon-a.snoop"; printf 'btsnoop\003' > "$R/newroot/tmp/btmon-b.snoop"
printf '#!/bin/sh\ncat "%s/btmon.txt"\n' "$R" > "$R/btmonfake"; chmod +x "$R/btmonfake"
# the start's timing record, and LIVI's CarPlay identity and pairings (kept in the flash state; never dumped)
mkdir -p "$R/newroot/run" "$R/newroot/root/.config/LIVI/cp"
# the media host's GStreamer registry (binary, with bytes the masking would alter: a drop word, a serial line, NUL, CR)
mkdir -p "$R/newroot/root/.cache/gstreamer-1.0"
{ printf 'GstR\000\001\r\n\377\376'; echo "/usr/lib/arm-linux-gnueabihf/gstreamer-1.0/libgstv4l2codecs.so password psk=1 SerialNumber: x v4l2slh264dec"; head -c 3000 /dev/zero; } > "$R/newroot/root/.cache/gstreamer-1.0/registry.armv8l.bin"
{ echo "5.10 autostart lcd started"; echo "9.80 services bluetoothd ready"; echo "12.40 carplay core start"; } > "$R/newroot/run/p2000-boot-times"
CPPRIV=c0ffee11c0ffee22c0ffee33c0ffee44c0ffee55c0ffee66c0ffee77c0ffee88 CPPEER=feedbeef01feedbeef02feedbeef03feedbeef04feedbeef05feedbeef06feed
printf '{"priv":"%s","pub":"ab","pi":"5b0e6a2c-fake"}' "$CPPRIV" > "$R/newroot/root/.config/LIVI/cp/identity.json"
printf '{"phone-1":"%s"}' "$CPPEER" > "$R/newroot/root/.config/LIVI/cp/pairings.json"
printf '{"sender-1":"%s"}' "$CPPEER" > "$R/newroot/root/.config/LIVI/cp/airplay-pairings.json"
mkdir -p "$R/state/diag"; echo "7 noap at=30s steps=0 usb=0 cause=nousb k=6.12.118-install-nand" > "$R/state/diag/history"
{ echo "boot 7: noap at 30 s; earlier record line"; echo "an old record: ssid carplay_$SFX, SHA256:$FPB, $SSID2"; echo "[uptime 19.0] [cp] CarPlayAvailability wired=Some(X { available: Some(true), usb_transport_identifier: Some(\"$USBID\") })"; } > "$R/state/diag/rec-7.txt"
# a fake /proc for the summary's CPU section (diag_cpu): process 845 is core, 1250 the media host
pst() { mkdir -p "$R/proc/$1/task/$2"; echo "$2 ($3) S 1 1 1 0 -1 4194560 $7 0 $6 0 $4 $5 0 0 20 0 1 0 100 1000 100 1 1 1 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0" > "$R/proc/$1/task/$2/stat"; }
pst 845 845 livi-core 200 100 7 5000; pst 845 850 tokio-rt-worker 300 50 2 100; pst 845 851 "odd (name)" 10 0 0 1
pst 1250 1250 livi-gst-host 20 10 3 900; pst 1250 1260 rtpjitterbuffer0:src 400 60 1 10
# process-level stat: core's own time with an ended thread (+40), its reaped children 25+5;
# init's reaped children (the exited start scripts) 300+200
echo "845 (livi-core) S 1 1 1 0 -1 4194560 5101 0 9 0 550 150 25 5 20 0 3 0 100 1000 100" > "$R/proc/845/stat"
mkdir -p "$R/proc/1/task/1"; echo "1 (init) S 0 1 1 0 -1 4194560 10 0 0 0 30 20 300 200 20 0 1 0 1 1000 100" > "$R/proc/1/stat"
cp "$R/proc/1/stat" "$R/proc/1/task/1/stat"
printf 'cpu  1000 0 500 3000 20 5 40 0 0 0\n' > "$R/proc/stat"
printf 'pgfault 12345\npgmajfault 77\npgpgin 4200\npgpgout 90\nworkingset_refault_file 321\npgsteal_kswapd 4000\npgscan_kswapd 4500\npgscan_direct 7\nnr_free_pages 9\n' > "$R/proc/vmstat"
# flash reads (diag_flash): disk counters of the mtd/ubi devices, the MTD and UBI statistics, no other disk
printf '   8       0 sda 1 0 2 3 4 0 5 6\n  31       6 mtdblock6 120 0 9600 40 0 0 0 0\n 252       0 ubiblock0_0 33 0 2640 12 0 0 0 0\n' > "$R/proc/diskstats"
mkdir -p "$S/class/mtd/mtd6" "$S/class/ubi/ubi0" "$S/class/ubi/ubi0_0"
echo 4096 > "$S/class/mtd/mtd6/erasesize"; echo 670 > "$S/class/ubi/ubi0/total_eraseblocks"; echo 2 > "$S/class/ubi/ubi0/bad_peb_count"; echo 17 > "$S/class/ubi/ubi0/max_ec"; echo root > "$S/class/ubi/ubi0_0/name"
echo "31:6" > "$S/class/mtd/mtd6/dev"
mkdir -p "$S/module/ark_nand_ro/parameters"
echo "reads=22153 read_us=5160000 us_per_read=232 pages=22153 fast_pages=22153 short_pages=22153 burst_pages=22153 corrected_bits=0 failed_steps=0 timeouts=0 fallbacks=0 timing=fast(5,4) delay_us=35 burst=on" > "$S/module/ark_nand_ro/parameters/stats"
# the re-read evidence and tunables (diag_flash_summary)
printf 'MemTotal: 174000 kB\nMemFree: 20000 kB\nCached: 61000 kB\nMapped: 30000 kB\nActive(file): 40000 kB\nInactive(file): 18000 kB\nSwapTotal: 0 kB\n' > "$R/proc/meminfo"
mkdir -p "$S/module/squashfs/parameters" "$S/block/ubiblock0_0/queue" "$S/block/sda/queue" "$S/class/bdi/252:0" "$R/proc/sys/vm"
echo 8 > "$S/module/squashfs/parameters/fake_param"; echo 128 > "$S/block/ubiblock0_0/queue/read_ahead_kb"; echo 99 > "$S/block/sda/queue/read_ahead_kb"; echo 128 > "$S/class/bdi/252:0/read_ahead_kb"
echo 100 > "$R/proc/sys/vm/vfs_cache_pressure"
printf '/dev/ubiblock0_1 /r/ro squashfs ro,relatime 0 0\ntmpfs /run tmpfs rw 0 0\n' > "$R/proc/mounts"
cat > "$T/d.sh" <<EOF
R=$R S=$S
DIAG_PROC=$R/proc
DIAG_DIR=$R/diag DIAG_RUN=$R/run DIAG_CARRY=$R/carry DIAG_LOGS=$R/logs DIAG_TMPROOT=$R/tmp DIAG_SYS=$S DIAG_ROOT=$R/newroot DIAG_MNT=$R/mnt DIAG_MAX=2000 DIAG_SNAPS=3 DIAG_BTCTL=$R/btctl DIAG_BTMON=$R/btmonfake
BL_STATE=$R/state BL_MOUNTS=$R/mounts BL_RUN=$R/run BL_STICK=$R/mnt
. "$K/install/diag.sh"
. "$K/install/bootlog.sh"
diag_up() { echo 77.5; }
dmesg() { printf '%s\n' "[ 1.35] musb-ark e0400000.usb: host mode (controller reset, VBUS power-cycled)" "[ 8.19] p2000-612: wlan0 up as 192.168.43.1 after 8.16 s" \
	"[ 12.2] p2000-612: access point started (same network name and passphrase as the stock system)" "[ 12.3] p2000-612: stray $PASS" "[ 12.4] p2000-coldboot: sys +1ec: 0 -> 1" "[ 13.0] wlan0: STA 11:22:33:44:55:66 IEEE 802.11: authenticated" \
	"[ 5.09] p2000-612: flash carry: SSH identity from nowhere (none in userdata), access point (ssid carplay_$SFX; passphrase from the flash state), DHCP and Dropbear from our root" \
	"[ 4.1] usb 1-1: SerialNumber: $USBSER" "[ 3.2] UBIFS (ubi0:1): UBIFS: mounted UBI device 0, volume 1, name \"root\"" "[ 3.3] UBIFS (ubi0:1): FS size: 1 bytes; UUID $VOLID, small LPT model" "[ 3.35] ubi0: max/mean erase counter: 2/1, WL threshold: 4096, image sequence number: $SEQID" "[ 3.39] input: Zelda Moonbeam's Phone (AVRCP) as /devices/virtual/input/input7" "[ 3.38] input: gpio-keys as /devices/platform/gpio-keys/input/input0" "[ 3.4] bluetoothd: /livi/cp/iap_client/00000000-deca-fade-deca-deafdecacafe registered" "[ 4.2] p2000-612: vpu reg 0x05 = 0x1f, version 6.12.118, uptime 7.25" "[ 8.64] p2000-612: ssh: SSH ready on 192.168.43.1:22 at 8.43 s (host key: state; login: set; SHA256:$FPB)" "[ 8.70] p2000-612: access point $SSID2 started"; }
ps() { echo "  1 root init"; echo "  8 root /usr/bin/avahi-publish-service -f LIVI _airplay._tcp 40431 deviceid=11:22:33:44:55:66 features=0x44540380,0x61 flags=0x4 model=LIVI srcvers=950.7.1 protovers=1.1 pi=$PIID pk=$PKEY"; echo "  9 root hostapd -B -t -f /var/log/hostapd.log -P /var/run/hostapd.pid /carry/hostapd.conf"; }
netstat() { :; }
ifconfig() { echo "wlan0 Link encap:Ethernet HWaddr 00:E0:4C:12:EE:FF inet addr:192.168.43.1"; }
diag_init
i=0; while [ \$i -lt 120 ]; do diag_note "wifi: state note \$i"; i=\$((i + 1)); done
diag_snap deadline-30s; diag_snap before-step-1-3; diag_snap a; diag_snap b; diag_snap c
diag_save "$R/mnt/p2000-diag/run1" && echo "SAVED \$diag_files"
EOF
sh "$T/d.sh" > "$T/dout" 2>&1
O=$R/mnt/p2000-diag/run1
leaks() { for kv in "fingerprint=$FPB" "ssid-suffix=carplay_$SFX" "ssid=$SSID2" "passphrase=$PASS" "credential=$CRED" "hostkey=$HKEY" "config.json=$CFGPASS" "other-psk=$OTHER" "cp-identity=$CPPRIV" "cp-pairing=$CPPEER" "cp-pairing-id=5b0e6a2c-fake" "accessory-pi=$PIID" "accessory-pk=$PKEY" "usb-transport-id=$USBID" "usb-serial=$USBSER" "pair-verify-id=$VERID"; do
	grep -r -q -F -- "${kv#*=}" "$O" 2>/dev/null && printf '%s ' "${kv%%=*}"; done; }
[ -z "$(leaks)" ] && ok "diag: no planted secret (passphrase, credential, host key, LIVI config password, a psk=) and no host key fingerprint or network name in the dump" ||
	bad "diag: leaked: $(leaks)"
[ ! -e "$O/hostapd.conf" ] && [ ! -e "$O/config.json" ] && [ ! -e "$O/hostkey" ] && [ ! -e "$O/owner.credential" ] && ! ls "$O" | grep -q carry &&
	[ ! -e "$R/diag/.secrets" ] && [ ! -e "$R/diag/out" ] && ok "diag: no carry file, credential or config.json copied; the secrets list and staging gone from RAM" || bad "diag: files $(ls -a "$O" "$R/diag" | tr '\n' ' ')"
for f in README.txt summary.txt events.log kmsg-now.txt coldboot.txt net.log hostapd.log dropbear.log autostart.log livi-core.log ui.log bootlog.txt done.txt; do
	[ -s "$O/$f" ] || { bad "diag: $f missing or empty"; continue; }
done
grep -q "^12.40 carplay core start$" "$O/boot-times.txt" && grep -q "^9.80 services bluetoothd ready$" "$O/summary.txt" &&
	! ls "$O" | grep -q -i 'identity\|pairing' &&
	ok "diag: the timing record (/run/p2000-boot-times) in boot-times.txt and the summary; no CarPlay identity or pairing file" || bad "diag: boot times $(ls "$O" | tr '\n' ' ')"
grep -q '^7 noap at=30s ' "$O/bootlog.txt" && grep -q '^== rec-7.txt$' "$O/bootlog.txt" && grep -q 'earlier record line' "$O/bootlog.txt" &&
	ok "diag: the stick dump carries the flash state's boot history and kept records (bootlog.txt)" || bad "diag: bootlog.txt $(cat "$O/bootlog.txt" 2>&1 | head -5)"
# the fingerprint and the network names are masked, not dropped, in every file that had them
grep -q 'SHA256:<fp>' "$O/net.log" && grep -q 'SHA256:<fp>' "$O/kmsg-now.txt" && grep -q 'ssid carplay_<id>;' "$O/kmsg-now.txt" && grep -q 'access point <ssid> started' "$O/kmsg-now.txt" &&
	grep -q 'SHA256:<fp>' "$O/kmsg-01-deadline-30s.txt" && grep -q 'carplay_<id>' "$O/kmsg-01-deadline-30s.txt" && grep -q 'network <ssid> up' "$O/livi-core.log" &&
	grep -q 'an old record: ssid carplay_<id>, SHA256:<fp>, <ssid>' "$O/bootlog.txt" && [ ! -e "$R/diag/.ssid" ] &&
	ok "diag: host key fingerprint, carplay_ suffix and the live network name masked in net.log, the kernel logs, LIVI's log and bootlog.txt; the name list gone from RAM" ||
	bad "diag: ids $(grep -h -c -e '<fp>' -e '<id>' -e '<ssid>' "$O/net.log" "$O/kmsg-now.txt" "$O/bootlog.txt" 2>&1 | tr '\n' ' ')"
# the pairing id, accessory key, USB identifier, serial and pair-verify id: the key stays, the value goes; analysis values stay
grep -q 'pi=<id> pk=<id>' "$O/summary.txt" && grep -q 'usb_transport_identifier: Some("<id>")' "$O/livi-core.log" && grep -q 'usb_transport_identifier: Some("<id>")' "$O/bootlog.txt" &&
	grep -q 'SerialNumber: <serial>' "$O/kmsg-now.txt" && grep -q 'pair-verify M3->M4, verified <id>' "$O/livi-core.log" &&
	ok "diag: pairing id (pi=), accessory key (pk=), the phone's USB transport identifier, a USB serial number and the pair-verify id masked, the key names kept (summary, LIVI log, bootlog.txt, kernel log)" ||
	bad "diag: identifiers: $(grep -r -h -E 'pi=|usb_transport|SerialNumber|verified' "$O" | cut -c1-120 | head -5)"
grep -q 'opening iAP relay (cid=<id>, mtu 1400)' "$O/livi-core.log" && grep -q 'tunnel up (cid=<id>)' "$O/livi-core.log" && grep -q 'fid='"$CIDID"' mcid='"$CIDID"' kept' "$O/livi-core.log" &&
	grep -q 'FS size: 1 bytes; UUID <id>, small LPT model' "$O/kmsg-now.txt" && ! grep -r -q "$VOLID" "$O" && ! grep -r -q "$SEQID" "$O" && grep -q 'WL threshold: 4096, image sequence number: <id>$' "$O/kmsg-now.txt" && grep -q 'iap_client/00000000-deca-fade-deca-deafdecacafe' "$O/kmsg-now.txt" &&
	ok "diag: connection id (cid=), the UBIFS volume UUID and the UBI image sequence number masked, other keys ending in cid and the fixed iap_client profile path kept" || bad "diag: cid/UUID: $(grep -r -h -E 'cid=|UUID|iap_client' "$O" | cut -c1-120 | head -5)"
grep -q 'vpu reg 0x05 = 0x1f, version 6.12.118, uptime 7.25' "$O/kmsg-now.txt" && grep -q '^\[08:10:33.000\] \[uptime 22.500\] \[helper\] \[vpu\] reg 0x05 = 0x1f, decoder v6.12.118 ready$' "$O/livi-core.log" &&
	ok "diag: uptime stamps, register values (0x05, 0x1f) and version strings are not rewritten by the masking" || bad "diag: values damaged: $(grep -r -h -E 'reg 0x05' "$O" | head -3)"
# the CPU budget in the summary: per process and per thread since the boot, the faults, no command line
c=$(sed -n '/^== cpu since boot/,/^== mounts/p' "$O/summary.txt")
printf '%s\n' "$c" | grep -q '^1000 0 500 3000 20 5 40' && printf '%s\n' "$c" | grep -q '^pgmajfault 77$' && ! printf '%s\n' "$c" | grep -q nr_free_pages &&
	printf '%s\n' "$c" | grep -q '^ *8.6% 660 9 5101 livi-core$' && printf '%s\n' "$c" | grep -q '^ *6.0% 460 1 1260 rtpjitterbuffer0:src (livi-gst-host)$' &&
	printf '%s\n' "$c" | grep -q '^ *4.5% 350 2 850 tokio-rt-worker (livi-core)$' && printf '%s\n' "$c" | grep -q 'odd (name) (livi-core)' &&
	printf '%s\n' "$c" | grep -q '^== cpu not in a live thread (live threads 710, ended threads of live processes 40, reaped children 530); ' &&
	printf '%s\n' "$c" | grep -q '^500 0 1 init$' && printf '%s\n' "$c" | grep -q '^30 40 845 livi-core$' &&
	[ ! -e "$R/diag/.cpu" ] &&
	ok "diag: the summary has the CPU budget (processes and threads by CPU ticks since boot, major faults, /proc/stat, vmstat), no scratch left" || bad "diag: CPU section: $c"
# the flash reads: counters of the NAND devices only, the paging counters, MTD and UBI statistics, the processes by major faults
f=$O/flash-reads.txt
grep -q '^== uptime 77.5 s$' "$f" && grep -q '^ *31 *6 mtdblock6 120 0 9600 40' "$f" &&
	grep -q '^== ark_nand_ro reads=22153 read_us=5160000 us_per_read=232 .* fallbacks=0 timing=fast(5,4) delay_us=35 burst=on$' "$f" && grep -q 'ubiblock0_0 33 0 2640' "$f" && ! grep -q ' sda ' "$f" &&
	grep -q '^pgpgin 4200$' "$f" && grep -q '^pgmajfault 77$' "$f" && ! grep -q '^nr_free_pages' "$f" &&
	grep -q '^erasesize 4096$' "$f" && grep -q '^bad_peb_count 2$' "$f" && grep -q '^max_ec 17$' "$f" && grep -q '^name root$' "$f" && ! grep -q '^dev ' "$f" &&
	[ "$(sed -n '/^== processes by major faults/,$p' "$f" | sed -n 2p)" = "845 livi-core 9 550 150" ] &&
	sed -n '/^== processes by major faults/,$p' "$f" | grep -q '^1 init 0 30 20$' &&
	ok "diag: flash-reads.txt has the NAND disk counters, the NAND driver's stats line, paging counters, MTD and UBI statistics and the processes by major faults; no other disk, nothing identifying" ||
	bad "diag: flash-reads.txt: $(head -30 "$f" 2>&1)"
# the summary of reads: MiB from sectors (2640 sectors = 1.2 MiB), reclaim and refault counters, the page cache, the tunables of squashfs and the
# ubiblock device only (not sda), the bdi and VM settings, the squashfs mount
grep -q '^== summary (computed at dump time, uptime 77.5 s)$' "$f" && grep -q '^ubiblock read: 33 requests, 2640 sectors of 512 bytes = 1.2 MiB, 12 ms in the driver$' "$f" &&
	grep -q '^pgpgin: 4200 KiB = 4.1 MiB read from all block devices' "$f" && grep -q '^workingset_refault_file 321$' "$f" && grep -q '^pgsteal_kswapd 4000$' "$f" &&
	grep -q '^pgscan_direct 7$' "$f" && grep -q '^Cached: *61000 kB$' "$f" && grep -q '^Mapped: *30000 kB$' "$f" &&
	grep -q '^Active(file): *40000 kB$' "$f" && grep -q '^Inactive(file): *18000 kB$' "$f" && ! grep -q 'SwapTotal' "$f" &&
	grep -q '^squashfs fake_param 8$' "$f" && grep -q '^ubiblock0_0 queue/read_ahead_kb 128$' "$f" && ! grep -q '^sda ' "$f" && grep -q '^bdi 252:0 read_ahead_kb 128$' "$f" &&
	grep -q '^vm.vfs_cache_pressure 100$' "$f" && grep -q '^mount: /dev/ubiblock0_1 /r/ro squashfs ro,relatime' "$f" && ! grep -q 'tmpfs' "$f" &&
	ok "diag: flash-reads.txt has the re-read summary: MiB read, pgpgin, reclaim and refault counters, page cache sizes and the squashfs/ubiblock/VM tunables, only what exists" ||
	bad "diag: flash-reads.txt summary: $(sed -n '/^== summary/,/^== processes/p' "$f" 2>&1 | head -40)"
RG=$R/newroot/root/.cache/gstreamer-1.0/registry.armv8l.bin
cmp -s "$RG" "$O/gst-registry.bin" && grep -q "^gst-registry.bin: .*registry.armv8l.bin), $(wc -c < "$RG" | tr -d ' ') bytes, sha256 $(sha256sum < "$RG" | cut -c1-64);" "$O/README.txt" &&
	ok "diag: the media host's GStreamer registry is in the dump as gst-registry.bin, byte for byte (not masked), with its size and SHA-256 in README.txt" || bad "diag: gst-registry.bin $(ls -l "$O/gst-registry.bin" 2>&1) $(tail -1 "$O/README.txt")"
# without the tunables: the files leave the lines out and the dump completes
rm -rf "$S/module/squashfs" "$S/block/ubiblock0_0"
sed 's#p2000-diag/run1#p2000-diag/run3#' "$T/d.sh" > "$T/d3.sh"; sh "$T/d3.sh" > "$T/dout3" 2>&1
O3=$R/mnt/p2000-diag/run3
grep -q '^SAVED ' "$T/dout3" && ! grep -q '^squashfs ' "$O3/flash-reads.txt" && ! grep -q '^ubiblock0_0 queue' "$O3/flash-reads.txt" &&
	grep -q '^ubiblock read: ' "$O3/flash-reads.txt" && grep -q '^SAVED ' "$T/dout3" &&
	ok "diag: without the tunables the lines are left out and the dump completes" || bad "diag: missing inputs: $(head -5 "$O3/flash-reads.txt" 2>&1)"
# without a registry: no file, no README line, and the dump is complete all the same
rm -f "$RG"; sed 's#p2000-diag/run1#p2000-diag/run2#' "$T/d.sh" > "$T/d2.sh"; sh "$T/d2.sh" > "$T/dout2" 2>&1
[ ! -e "$R/mnt/p2000-diag/run2/gst-registry.bin" ] && ! grep -q 'gst-registry' "$R/mnt/p2000-diag/run2/README.txt" && grep -q "^saved at 77.5 s, " "$R/mnt/p2000-diag/run2/done.txt" && grep -q "^SAVED " "$T/dout2" &&
	ok "diag: without a GStreamer registry the dump has no gst-registry.bin and no README line, and completes" || bad "diag: no-registry dump $(ls "$R/mnt/p2000-diag/run2" 2>&1 | tr '\n' ' ') $(cat "$T/dout2")"
grep -q "^saved at 77.5 s, " "$O/done.txt" && grep -q "^SAVED " "$T/dout" && [ "$(ls "$O"/kmsg-0*.txt | wc -l)" -eq 3 ] &&
	ok "diag: summary, record, kernel logs (3 snapshots kept, DIAG_SNAPS), service and LIVI logs written, done.txt last" || bad "diag: layout $(ls "$O" | tr '\n' ' ') $(cat "$T/dout")"
! grep -r -q -E 'aa:bb:cc:dd:ee:ff|11:22:33:44:55:66|00:E0:4C|192\.168\.43\.(1|23)|fe80::1c2b' "$O" && grep -q '<addr>' "$O/hostapd.log" && grep -q '<ip4>' "$O/dropbear.log" &&
	grep -q '<ip6>' "$O/livi-core.log" && ok "diag: MAC, IPv4 and IPv6 addresses masked (openp2000-carplay's rules)" || bad "diag: addresses: $(grep -r -h -E 'aa:bb|11:22|00:E0|192\.168|fe80' "$O" | head -3)"
# Bluetooth addresses in the two files that tie lines to a phone (the core log, bluetoothd's log): one stable pseudonym per
# address in a dump (first seen is bt:A), the same in both files, nothing of the address kept; everywhere else <addr> as before
BT7=$(sed -n 's/.*\[bt\] paging \(bt:[A-Z]*\) first.*/\1/p' "$O/livi-core.log")
BTD=$(sed -n 's/.*status 14 for \(bt:[A-Z]*\)$/\1/p' "$O/bluetoothd.log")
BTP=$(sed -n 's#.*hci0/dev_\(bt:[A-Z]*\):.*#\1#p' "$O/bluetoothd.log")
BTV=$(sed -n 's/.*Authentication Failed \(bt:[A-Z]*\)$/\1/p' "$O/bluetoothd.log")
BTW=$(sed -n 's/.*bluetooth_transport_identifier: Some(\\"\(bt:[A-Z]*\)\\").*/\1/p' "$O/livi-core.log")
[ -s "$O/bluetoothd.log" ] && [ -n "$BT7" ] && [ "$BT7" = "$BTD" ] && [ "$BT7" = "$BTP" ] && [ -n "$BTV" ] && [ "$BTV" != "$BT7" ] &&
	! grep -q -i -E '7a[:_]5b|dc[:_]a6|1e[:_]0f|00[:_]2e' "$O/livi-core.log" "$O/bluetoothd.log" &&
	grep -q '^1.50 bluetoothd\[281\]: Bluetooth daemon 5.82$' "$O/bluetoothd.log" && ! grep -q 'passphrase' "$O/bluetoothd.log" &&
	grep -q '^20.50 bluetoothd.*uptime 0x05 0x1f and <addr> stay generic' "$O/bluetoothd.log" && grep -q 'has been enabled' "$O/bluetoothd.log" &&
	ok "diag: bluetoothd.log is in the dump; a Bluetooth address is the same numbered pseudonym ($BT7) in it and in livi-core.log, in both forms, a second phone gets another, none of the address is kept; secret lines dropped, longer hex strings still <addr>" ||
	bad "diag: Bluetooth pseudonyms: core=$BT7 daemon=$BTD path=$BTP other=$BTV $(cat "$O/bluetoothd.log" 2>&1 | head -6)"
{ [ "$BT7" = bt:A ] || [ "$BT7" = bt:B ]; } && [ "$BTV" != "$BT7" ] && { [ "$BTV" = bt:A ] || [ "$BTV" = bt:B ]; } &&
	! grep -r -l -E 'bt:[A-Z]' "$O" | grep -v -E 'livi-core.log|bluetoothd.log|bluetooth.txt|btmon.txt' | grep -q . &&
	sh -c ". '$K/install/diag.sh'; DIAG_DIR=$R/diag2; diag_init; : > \$DIAG_DIR/.btmap; printf '%s\n' 'x 01:02:03:04:05:06' 'y 07:08:09:0a:0b:0c' 'z 01:02:03:04:05:06' | diag_mask '' bt; diag_secrets_drop" | tr '\n' ' ' | grep -q '^x bt:A y bt:B z bt:A $' &&
	[ ! -e "$R/diag/.btmap" ] &&
	ok "diag: the pseudonyms are numbered in order of appearance and repeat for the same address; no other file uses them; the table is gone from RAM after the dump" ||
	bad "diag: pseudonym numbering ($BT7 $BTV)"
# device names: a stand-in (name:A ...), the same in every file, nothing of the name kept; by line format and by the
# names bluetoothctl reported; the unit's own devices in the kernel log (gpio-keys) are not names of phones
NAMES='Zelda Moonbeam|Orion Pad'
! grep -r -q -E "$NAMES" "$O" &&
	grep -q 'failed to init uinput for name:[A-Z]$' "$O/bluetoothd.log" &&
	grep -q 'connecting name:[A-Z], then name:[A-Z]$' "$O/bluetoothd.log" &&
	grep -q 'phone connected: name:[A-Z]$' "$O/livi-core.log" &&
	grep -q '^\[ *3.39\] input: name:[A-Z] (AVRCP) as /devices/virtual/input/input7$' "$O/kmsg-now.txt" &&
	grep -q 'input: gpio-keys as /devices/platform/gpio-keys' "$O/kmsg-now.txt" &&
	ok "diag: device names are masked (name:A ...) in bluetoothd.log, livi-core.log and the kernel log, by line format (uinput for, input: ... as /devices/virtual) and by the names bluetoothctl reported" ||
	bad "diag: names: $(grep -r -h -E "$NAMES" "$O" | head -3) $(grep -h 'uinput\|input:' "$O/bluetoothd.log" "$O/kmsg-now.txt")"
NZ1=$(sed -n 's/.*failed to init uinput for \(name:[A-Z]\)$/\1/p' "$O/bluetoothd.log"); NZ2=$(sed -n 's/.*phone connected: \(name:[A-Z]\)$/\1/p' "$O/livi-core.log")
NZ3=$(sed -n 's/^\[ *3.39\] input: \(name:[A-Z]\) (AVRCP) as .*/\1/p' "$O/kmsg-now.txt"); NZ4=$(sed -n 's/.*Alias: \(name:[A-Z]\)$/\1/p' "$O/bluetooth.txt" | head -n 1)
NO1=$(sed -n 's/.*then \(name:[A-Z]\)$/\1/p' "$O/bluetoothd.log")
[ -n "$NZ1" ] && [ "$NZ1" = "$NZ2" ] && [ "$NZ1" = "$NZ3" ] && [ "$NZ1" = "$NZ4" ] && [ -n "$NO1" ] && [ "$NO1" != "$NZ1" ] &&
	[ ! -e "$R/diag/.namemap" ] && [ ! -e "$R/diag/.names" ] && [ ! -e "$R/diag/.btstate" ] &&
	ok "diag: one name is one stand-in ($NZ1) in the daemon log, the core log, the kernel log and the device list; a second name is another one; the tables and the raw state are gone from RAM" ||
	bad "diag: name stand-ins $NZ1 $NZ2 $NZ3 $NZ4 other=$NO1"
# the adapter state and the bonded devices (bluetooth.txt)
BP=$(sed -n 's/^device \(bt:[A-Z]\) paired=yes bonded=yes trusted=yes connected=no blocked=no Alias: name:[A-Z]$/\1/p' "$O/bluetooth.txt")
[ -n "$BP" ] && [ "$BP" = "$BT7" ] && grep -q '^adapter Powered: yes$' "$O/bluetooth.txt" && grep -q '^adapter Discoverable: yes$' "$O/bluetooth.txt" &&
	grep -q '^adapter Pairable: yes$' "$O/bluetooth.txt" && grep -q '^adapter Discovering: no$' "$O/bluetooth.txt" &&
	grep -q '^device bt:[A-Z] paired=no bonded=no trusted=no connected=yes blocked=no Alias: name:[A-Z]$' "$O/bluetooth.txt" &&
	! grep -q -i -E 'openp2000|7a:5b|11:aa' "$O/bluetooth.txt" &&
	ok "diag: bluetooth.txt has the adapter state (Powered, Discoverable, Pairable, Discovering) and each device with paired/bonded/trusted/connected/blocked, as stand-ins (the bonded phone is $BP, the same as in the core log)" ||
	bad "diag: bluetooth.txt: $(cat "$O/bluetooth.txt")"
# a bluetoothd that does not answer: the dump still finishes, says so, and asks nothing further
printf '#!/bin/sh\nexit 124\n' > "$R/btctl-dead"; chmod +x "$R/btctl-dead"
sh -c ". '$K/install/diag.sh'; DIAG_DIR=$R/diag3; DIAG_BTCTL=$R/btctl-dead; diag_init; diag_btstate; cat \$DIAG_DIR/.btstate" | grep -q 'bluetoothctl show: no answer (exit 124); the devices were not asked' &&
	ok "diag: a bluetoothctl that times out is reported in one line and the device questions are skipped" || bad "diag: dead bluetoothctl"
# the HCI trace: an allow-list. Headers and a few status fields only; no key, PIN, passkey, name, hash, payload or hex dump
BTM="$O/btmon.txt"
[ -s "$BTM" ] && grep -q '^# btmon-[ab].snoop, oldest file first' "$BTM" && grep -q '^< HCI Command: Link Key Request Reply (0x01|0x000b) plen 22' "$BTM" &&
	grep -q '^> HCI Event: Link Key Notification' "$BTM" && grep -q '^        Reason: Remote User Terminated Connection (0x13)$' "$BTM" &&
	grep -q '^        Status: Success (0x00)$' "$BTM" && grep -q '^        Address: bt:[A-Z]$' "$BTM" && grep -q '^        L2CAP: Information Request' "$BTM" &&
	! grep -q -i -E '00112233|ffeeddcc|424242|737373|818181|5a5a5a5a|3c3c3c3c|de ad be ef|41414141|0123456789abcdef|99887766|Zelda|Apple|7a:5b|Key type|PIN length|PIN:|Passkey:|Confirmation value|Identity|Long Term Key:|Link key:|Name:|Data:|Type:' "$BTM" &&
	! grep -q -E '^= bluetoothd' "$BTM" && grep -q '^= Note: ' "$BTM" &&
	ok "diag: btmon.txt (HCI text) keeps the packet headers and status/reason/handle fields with addresses as stand-ins, and has no link key, PIN, passkey, confirmation value, long term key, IRK, name, payload or hex dump" ||
	bad "diag: btmon.txt: $(cat "$BTM" 2>&1 | head -30)"
[ ! -e "$O/btmon-a.snoop" ] && ! ls "$O" | grep -q -i 'snoop' && ! grep -r -q -a 'btsnoop' "$O" &&
	ok "diag: the raw HCI trace files are not copied to the stick" || bad "diag: raw btsnoop in the dump"
# the same filter and masks under BusyBox awk too, if there is one
if command -v busybox > /dev/null 2>&1 && busybox awk 'BEGIN{}' > /dev/null 2>&1; then
	mkdir -p "$R/bbin"; ln -sf "$(command -v busybox)" "$R/bbin/awk"
	cat > "$R/bb.sh" <<'BB_EOF'
. "$K/install/diag.sh"; DIAG_DIR=$R/diag4; diag_init; : > "$DIAG_DIR/.btmap"; : > "$DIAG_DIR/.namemap"
printf '%s\n' "Zelda Moonbeam's Phone" > "$DIAG_DIR/.names"
{ echo "x failed to init uinput for Zelda Moonbeam's Phone"; echo 'y Name (complete): Orion Pad'; echo "z 01:02:03:04:05:06 Zelda Moonbeam's Phone"; } | diag_mask '' bt
diag_btmon_filter < "$R/btmon.txt" | grep -c -E 'Link key:|PIN:|Passkey:|Name:|Long Term Key:'
diag_secrets_drop
BB_EOF
	BBX=$(K=$K R=$R PATH="$R/bbin:$PATH" sh "$R/bb.sh" | tr '\n' '|')
	[ "$BBX" = "x failed to init uinput for name:A|y Name (complete): name:B|z bt:A name:A|0|" ] &&
		ok "diag: name masking, the address stand-ins and the btmon filter give the same result under BusyBox awk" || bad "diag: BusyBox awk result: $BBX"
fi
! grep -q 'bt:' "$R/mnt/p2000-diag/run2/hostapd.log" && grep -q '<addr>' "$O/hostapd.log" &&
	ok "diag: the other files keep the plain <addr> masking" || bad "diag: other files"
grep -q 'access point started (same network name and passphrase' "$O/kmsg-now.txt" && grep -q 'core: video 30 fps' "$O/livi-core.log" &&
	grep -q 'AP-ENABLED' "$O/hostapd.log" && grep -q 'host mode (controller reset, VBUS power-cycled)' "$O/kmsg-now.txt" &&
	ok "diag: init's own lines that say 'passphrase' in prose are kept; ordinary log lines kept" || bad "diag: too much dropped"
[ "$(wc -c < "$R/diag/events.log")" -le 2000 ] && [ -f "$R/diag/events.log.1" ] && grep -q 'state note 119' "$O/events.log" &&
	ok "diag: the record stays bounded (one older generation of events.log kept)" || bad "diag: events.log bound"
m=$(sed -n '/^mask() {/,/^}/p' "$K/rootfs/files/usr/local/sbin/openp2000-carplay")
printf '%s' "$m" | grep -q -F -- "grep -a -v -i -E '$(sed -n "s/^DIAG_DROP_RE='\(.*\)'\$/\1/p" "$K/install/diag.sh")'" &&
	printf '%s' "$m" | grep -q -F -- "sed -E '$(sed -n "s/^DIAG_ADDR_RE='\(.*\)'\$/\1/p" "$K/install/diag.sh")'" &&
	ok "diag: the drop and address rules are openp2000-carplay's mask(), unchanged" || bad "diag: mask rules differ from openp2000-carplay"

# ---- livi-late (install/p2000-autostart-nand) ----------------------------------------------
lrun() {	# lrun SETUP: livi_late on a fake autostart state; trace in $T/l
	U=$T/u; rm -rf "$U"; mkdir -p "$U/run" "$U/root/etc" "$U/mnt"; : > "$T/l"
	eval "$1"
	cat > "$T/l.sh" <<EOF
P2000_NAND_LIB=1 P2000_INSTALL_AUTOSTART="$K/install/p2000-autostart" P2000_AUTOSTART_BASE="$K/initramfs/p2000-autostart" P2000_HYGIENE_LIB="$K/install/stick-hygiene.sh"
ROOT_RO="$U/ro" ROOT_SRC="$U/run/root.src"
. "$K/install/p2000-autostart-nand"
ROOT=$U/root STATUS=$U/run/status SETTINGS=$U/mnt/p2000-openmmi.conf STICK=$U/mnt
now() { echo 99.0; }
rec() { echo "\$*" >> "$T/l"; }
livi_running() { [ -e "$U/livi" ]; }
have_passphrase_source() { [ -e "$U/carry" ]; }
config_present() { [ -e "$U/config" ]; }
write_config() { rec WRITE_CONFIG; : > "$U/config"; }
in_root() { rec "ROOT \$*"; }
livi_late
EOF
	sh "$T/l.sh" > "$T/lout" 2>&1
}
SKIP='printf "%s\n" "1.0 start x" "20.0 config skipped (no access point configuration: no carry archive)" "20.1 livi not started" "25.0 done 0" > "$U/run/status"; : > "$U/carry"'
lrun "$SKIP"
[ "$(cat "$T/l")" = "$(printf 'WRITE_CONFIG\nROOT openp2000-carplay start')" ] && grep -q '^99.0 livi-late started (config written late)$' "$U/run/status" &&
	ok "livi-late: after a skipped LIVI, config written and openp2000-carplay started, status line added" || bad "livi-late: $(cat "$T/l" "$T/lout" | tr '\n' '|')"
lrun "$SKIP; echo '30.0 livi-late started (config written late)' >> \"\$U/run/status\""
[ ! -s "$T/l" ] && ok "livi-late: at most once" || bad "livi-late twice"
lrun 'printf "%s\n" "1.0 start x" "20.0 config written" "20.1 livi started" "25.0 done 0" > "$U/run/status"; : > "$U/carry"'
[ ! -s "$T/l" ] && ok "livi-late: nothing when the autostart started LIVI itself" || bad "livi-late on a normal boot"
lrun 'printf "%s\n" "1.0 start x" "20.0 config skipped (no access point configuration: no carry archive)" > "$U/run/status"; : > "$U/carry"'
[ ! -s "$T/l" ] && ok "livi-late: nothing while the autostart has not finished" || bad "livi-late before done"
lrun "$SKIP; : > \"\$U/livi\""
[ ! -s "$T/l" ] && grep -q 'livi-late not needed (livi-core running)' "$U/run/status" && ok "livi-late: nothing when livi-core already runs" || bad "livi-late with core running"

echo "wifi/diag checks failed: $fails"
exit "$fails"
