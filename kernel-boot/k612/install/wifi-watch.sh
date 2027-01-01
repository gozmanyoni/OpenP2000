# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# wifi-watch.sh (NAND-ROOT install kernel, /lib/p2000/wifi-watch.sh): the
# access point's watcher and bounded self-recovery. Sourced by init
# (install/init-nand.patch) after flash-carry.sh and diag.sh; init starts
# wifi_watch once, in the background, before the network start. Defines
# functions only. research/wifi-recovery-and-diag.md (2026-12-06).
#
# Healthy = wlan0 exists, hostapd (pid file) is alive, the access point is
# up (wlan0's operstate "up": mac80211 turns the carrier on once the AP
# beacons; or, as a second opinion, hostapd's last AP event is AP-ENABLED),
# udhcpd runs, and Dropbear too while SSH is on (/bin/p2000-ssh's
# /run/p2000-ssh/want; off by default, Settings > SSH access). A good cold start reached that at 12.4 s (wlan0 8.2 s, access
# point 12.2 s, SSH 12.4 s); WW_DEADLINE_S (30 s) leaves 2.5 times that.
#
# Until healthy or the deadline: a check every 2 s (reads only, no action).
# At the deadline, and afterwards every WW_PERIOD_S (10 s) with two unhealthy
# checks in a row: the cause is classified and logged (ww_classify), and the
# cheapest step that applies is taken, then the next one if the cause stays:
#
#   1 hostapd   kill and restart hostapd (wlan0 present, net step done)
#   2 net       the network step again: wlan0 address, hostapd, udhcpd and
#               (SSH on) Dropbear through "p2000-ssh ensure", each only if it
#               is not running (net_up's commands)
#   3 driver    rtw88's USB interface unbound and bound again (firmware
#               loaded anew, a new wlan0); authorized 0/1 if it will not bind
#   4 usb1      the usb1 controller (e0400000.usb) re-initialised through its
#               driver: musb-hdrc unbound and bound, so the glue's set_mode
#               soft-resets the controller and power-cycles VBUS (GPIO 117,
#               10 ms low, 300 ms settle), as at boot. Before the bind the
#               watcher asks the glue for a long VBUS off time on usb1 only
#               (its sysfs attribute vbus_off_ms, kernel patch 0018):
#               WW_VBUS_OFF_MS (2000 ms) the first time in a budget, twice that
#               (at most 5000) the second, and 10 (the boot value) again when
#               the step is over. GPIO 117 is never touched directly (the glue owns it).
#
# Bounded: WW_MAX_ACTIONS (6) steps in one budget, at most WW_MAX_USB (2) of
# them step 4; a budget lasts until WW_HEAL_S (600 s) after its last step, or
# after the cap was reached (see the end of this comment). When every step
# that applies has been tried, the next round starts WW_RETRY_S (60 s) later
# at the earliest; once the cap is reached the watcher only records state
# changes until the budget is fresh. Steps 1 and 2 never run while init's
# own network start is still running (it would race them); steps 3 and 4
# may (they only make the wlan0 it waits for appear). Nothing here writes
# NAND or sends anything to the MCU. After a recovery, if the autostart had
# skipped LIVI for want of the carry, it is started late (p2000-autostart
# livi-late). Off: /run/p2000-wifi-watch.off, or p2000-wifi-watch.off on a
# stick (checked before every step; the state is still recorded).
# Everything goes to the RAM record (diag_note) and /run/p2000-wifi.status.
#
# A network start that never finishes (research/wifi-no-start-20261209.md):
# while init's net_up runs, no step applies, and before 2026-12-09 that stayed
# so for the whole run if net_up hung in "ifconfig wlan0 up" (rtw88's power-on
# and firmware download over usb1) or in hostapd before it went to the
# background. Now, WW_NETSTUCK_S (60 s; a good start needs 8 s) after the
# network start was first seen running, the cause becomes "netstuck" and ONE
# step per boot is allowed for it: the ifconfig, and a hostapd that has no
# live pid file, are killed (never anything else), so that net_up carries on
# to its own failure handling and writes its status; the ladder above then
# applies as for any failed start. Nothing is started by that step, so there
# is still never a second hostapd.
#
# What survives the boot (bootlog.sh, the flash state, only if it is mounted
# read-write): one history line when the access point first comes up by
# itself (the only write of a healthy boot), and for a boot whose access
# point was not up at the deadline, or went away later, a history line and
# the record at the deadline and again after each recovery round that changes
# the outcome (ww_persist; bounded there). The watcher itself writes no NAND.
#
# The chip stopped answering on USB (ww_latched, 2026-12-18,
# research/wifi-selfheal-20261218.md): rtw88 probed the chip, but at its first
# use every transfer failed (kernel: "read register 0x5 failed with -71",
# "failed to download firmware", musb "ep2 RX three-strikes error"), and steps
# 1 to 3 cannot help (seen on the car: step 3's USB reset got -71 too). The
# signature (WW_SIG_RE): rtw88 lines for usb1's device saying that the firmware
# download, the MAC power-on or leaving the idle power state failed, or that a
# register access failed with -71 (EPROTO); lines for usb0 never count. When
# such lines are newer than the last step:
#   - at boot, as soon as init's network start has failed (its status not 0)
#     or there is no wlan0, or (2026-12-18, research/wifi-locked-chip-20261218.md)
#     the network start succeeded but the access point has not come up for
#     WW_BOOT_SIG_S (the chip locked up about 1 s after "ifconfig wlan0 up",
#     while hostapd set the country), the watcher does not wait for the 30 s
#     deadline: the cause is "latched" and step 4 (the long VBUS off) is taken
#     at once;
#   - in a recovery round, step 4 is taken instead of the cause's cheapest
#     step, and a round starts after one unhealthy check, not two (the
#     pause after a failed round still applies), while WW_MAX_USB allows.
#     After that the ladder is as before (the caps, pauses and budgets above
#     are unchanged; WW_HEAL_S later a fresh budget allows step 4 again);
#   - with the access point called up (hostapd said AP-ENABLED, every check
#     passes, yet the chip receives nothing: 2026-12-18), step 4 is taken at
#     the first check that sees the signature if no station is in wlan0's ARP
#     table, or, with a station there, once wlan0's received packet count has
#     not moved for WW_RXERR_CHECKS checks (ww_up_latched). Receive errors are
#     not needed (rtw88 patch 0020: a chip locked at power-on has no receive
#     URBs and prints none). Otherwise the signature is only logged
#     ("signature seen while the access point is called up"). rxerr and deaf
#     (below) take step 4 instead of step 3 while the signature is new.
# Cost: at boot the kernel log is read only in the states above (a good start
# is up about 2.5 s after hostapd starts, within WW_BOOT_SIG_S, so it is not
# read for this); once the access point is up, one read per WW_PERIOD_S serves
# both the receive error count and the signature (the same single read the
# rxerr check made before).
#
# Up, but nobody came (ww_session_check): once per boot, WW_SESSION_S (240 s)
# after the start, with the access point healthy, LIVI's core log is looked at
# (reads only). Without a session line (WW_SESSION_RE: core's control
# connection from the phone or "RECORD (session started)"; core's "active
# session" comes at the Bluetooth stage and does not count) the fact is noted and one
# "nosession" history line and record are kept, with the cause: nophone (no
# "phone connected" over Bluetooth, no station on wlan0), btnosta (a phone
# connected over Bluetooth, no station joined) or stanosession (a station
# joined, no session). No step is taken for it: a drive without the phone looks
# the same. A station = an AP-STA-CONNECTED line in hostapd's log or a
# complete ARP entry on wlan0.
#
# Up, but deaf (ww_radio_check, 2026-12-17): the checks above can all pass
# while the radio receives nothing. rtw88 lost a receive URB on every USB
# error and, with four of them gone, the chip still beaconed, hostapd ran and
# wlan0 was up, but no phone could join (seen on the car: wireless CarPlay
# and SSH gone until a reset, wired CarPlay fine). Kernel patch 0016 now
# submits such URBs again; this is the watcher's side. Every period while
# healthy, two signs are checked (reads only):
#   rxerr  patch 0016's "rx: urb error ... (N so far)" count (for usb1's
#          device; a device on usb0 never counts) still rising
#          after WW_RXERR_CHECKS checks in a row: the retries do not get
#          through;
#   deaf   a phone connected over Bluetooth (LIVI's "phone connected") and
#          no station joined, no CarPlay session reached the unit (the
#          session lines above) and no station is in wlan0's ARP table,
#          WW_DEAF_START_S after LIVI sent CarPlayStartSession over
#          Bluetooth (the phone then has the Wi-Fi's details), or WW_DEAF_S
#          after the connection without one; with no Apple device on a USB
#          port (a wired session keeps the phone off the Wi-Fi). Once per
#          Bluetooth connection.
# Either takes step 3 (rtw88 unbound and bound, a new wlan0, the network step),
# or step 4 if the chip stopped answering on USB (see latched above), from the
# same budget, after a "radio" history line and record (with the filtered
# kernel log) in the flash state.
#
# The clock (ww_clock_note): once the phone has set the system clock, the Unix
# time this boot began goes into the boot history (one "clock" line), so the
# history gives the time from one start to the next.
#
# The budget is not for the whole boot any more: WW_HEAL_S (600 s) after the
# last step gives a fresh one, and WW_HEAL_S after the cap was
# reached the steps are tried again, so a unit that is never switched off is
# not left without Wi-Fi for good. hostapd, udhcpd and the watcher are kept
# out of the OOM killer's way (oom_score_adj -1000): nothing but the watcher
# restarts them.

# ---- PARAMETERS ---------------------------------------------------------------
WW_DEADLINE_S=${WW_DEADLINE_S:-30}
WW_PERIOD_S=${WW_PERIOD_S:-10}
WW_BOOT_POLL_S=${WW_BOOT_POLL_S:-2}
WW_MAX_ACTIONS=${WW_MAX_ACTIONS:-6}
WW_MAX_USB=${WW_MAX_USB:-2}
WW_SETTLE_S=${WW_SETTLE_S:-15}		# per step: wait for health before the next
WW_WLAN_S=${WW_WLAN_S:-20}		# after steps 3/4: wait for wlan0
WW_CTRL=${WW_CTRL:-e0400000.usb}	# usb1, the soldered Wi-Fi chip's controller
WW_DRV=${WW_DRV:-rtw_8821cu}
WW_SYS=${WW_SYS:-/sys}
WW_CARRY=${WW_CARRY:-/carry}
WW_RUN=${WW_RUN:-/run}
WW_VARRUN=${WW_VARRUN:-/var/run}
WW_LOGS=${WW_LOGS:-/var/log}
WW_TMP=${WW_TMP:-/tmp}
WW_HOSTAPD_BIN=${WW_HOSTAPD_BIN:-/run/p2000-modules/bin/hostapd}
WW_STICK=${WW_STICK:-/mnt}
WW_DATA=${WW_DATA:-/data}		# net_up's paths for the leases and the credential
WW_HOME=${WW_HOME:-/root}
WW_LEASES=${WW_LEASES:-/var/lib/misc}
WW_RETRY_S=${WW_RETRY_S:-60}		# after every step failed: a new round this much later
WW_SSHRUN=${WW_SSHRUN:-/run/p2000-ssh}	# p2000-ssh's RAM state: "want" while SSH is on
WW_SSH=${WW_SSH:-p2000-ssh}		# starts Dropbear (ensure: only if SSH is on)
WW_NETSTUCK_S=${WW_NETSTUCK_S:-60}	# init's network start running this long: stuck
WW_SESSION_S=${WW_SESSION_S:-240}	# no CarPlay session by then: recorded (no step)
WW_ROOT=${WW_ROOT:-/newroot}		# the Debian root (LIVI's core log in its /tmp)
WW_PROC=${WW_PROC:-/proc}
WW_RXERR_CHECKS=${WW_RXERR_CHECKS:-3}	# receive errors still rising after this many checks: rxerr
WW_DEAF_S=${WW_DEAF_S:-90}		# a phone on Bluetooth this long, nothing on the Wi-Fi: deaf
WW_HEAL_S=${WW_HEAL_S:-600}		# healthy this long after the last step (or after the cap): a fresh budget
WW_VBUS_OFF_MS=${WW_VBUS_OFF_MS:-2000}	# step 4: usb1's VBUS off this long (twice that the second time, at most 5000)
WW_BOOT_SIG_S=${WW_BOOT_SIG_S:-4}	# boot: network start done, access point not up this long: the kernel log is read
WW_DEAF_START_S=${WW_DEAF_START_S:-20}	# CarPlayStartSession sent over Bluetooth, nothing on the Wi-Fi this long: deaf
WW_CLOCK_MIN=${WW_CLOCK_MIN:-1767225600}	# a system clock past this (2026-01-01 UTC) was set by the phone
WW_CLOCK_AFTER_S=${WW_CLOCK_AFTER_S:-60}	# the clock line is written no earlier than this uptime
# the chip stopped answering on USB: rtw88's messages for it (drivers/net/wireless/realtek/rtw88:
# usb.c register access, main.c firmware download and MAC power-on, ps.c and mac.c leaving idle)
WW_SIG_RE=${WW_SIG_RE:-'failed to download firmware|failed to leave ips state|mac power on failed|failed to power on mac|(read|write) register 0x[0-9a-f]+ failed with -71'}
# ---------------------------------------------------------------------------------

ww_actions=0 ww_usb=0 ww_step=0 ww_gave_up= ww_last= ww_livi_done= ww_retry_at=0 ww_net_before=0
ww_netwait_at= ww_unstuck= ww_pers= ww_before=0 ww_sess_done=
ww_sig_seen= ww_sig_why= ww_nact=0 ww_act_at=0 ww_gave_at=0 ww_rx_last=0 ww_rx_up=0 ww_bt_n= ww_bt_rxp= ww_bt_at= ww_bt_sta=0 ww_bt_ses=0 ww_sta_prev=0 ww_ses_prev=0 ww_self= ww_core_ino= ww_core_off=0 ww_cp=0 ww_cs=0
ww_k_fresh= ww_k_text= ww_k_rx=0 ww_k_ts=0 ww_k_sig= ww_sig_noted= ww_sig_nlog=0 ww_boot_bad_at= ww_cst=0 ww_cst_at= ww_cst_prev=0 ww_bt_cst=0 ww_clock_done= ww_sig_cur= ww_sig_rxp= ww_sig_n=0

WW_NL='
'
# The checks run below music, video and the UI (WW_NICE), the steps and everything that is
# started from here (hostapd, udhcpd, Dropbear, LIVI) at the normal priority.
WW_NICE=${WW_NICE:-10}
# (without -n: BusyBox adds a -n value to the present one)
ww_nice() { [ -z "$ww_self" ] || renice "$1" -p "$ww_self" > /dev/null 2>&1; }

ww_up() { wv_u=; read -r wv_u _ 2>/dev/null < /proc/uptime; echo "${wv_u%%.*}"; }
ww_log() { diag_note "wifi: $*"; }
ww_status() { echo "$*" > "$WW_RUN/p2000-wifi.status"; }
ww_alive() { wv_p=; read -r wv_p 2>/dev/null < "$1"; [ -n "$wv_p" ] && kill -0 "$wv_p" 2>/dev/null; }
ww_read() { wv_v=; read -r wv_v 2>/dev/null < "$1"; echo "$wv_v"; }
ww_running() { pidof "$1" > /dev/null 2>&1; }
ww_off() { [ -e "$WW_RUN/p2000-wifi-watch.off" ] || [ -e "$WW_STICK/p2000-wifi-watch.off" ]; }

# The USB root hub of usb1 (usbN) and the devices on it.
ww_bus() {
	for wv_h in "$WW_SYS"/bus/usb/devices/usb[0-9]*; do
		case $(readlink -f "$wv_h" 2>/dev/null) in */"$WW_CTRL"/*) echo "${wv_h##*usb}"; return 0 ;; esac
	done
	return 1
}
# ww_dev: sets ww_d (the first device on usb1, e.g. 2-1) and ww_if (its first
# interface, 2-1:1.0) and ww_ids (vendor:product); 1 if there is none.
ww_dev() {
	ww_d= ww_if= ww_ids=
	wv_b=$(ww_bus) || return 1
	for wv_d in "$WW_SYS"/bus/usb/devices/"$wv_b"-*; do
		case ${wv_d##*/} in *:*) continue ;; esac
		[ -f "$wv_d/idVendor" ] || continue
		ww_d=${wv_d##*/} ww_ids="$(ww_read "$wv_d/idVendor"):$(ww_read "$wv_d/idProduct")"
		ww_if=$ww_d:1.0
		return 0
	done
	return 1
}
ww_bound() { [ "$(readlink "$WW_SYS/bus/usb/devices/$ww_if/driver" 2>/dev/null | sed 's#.*/##')" = "$WW_DRV" ]; }

# ---- the chip stopped answering on USB (see the top: latched) ---------------------------
# ww_kscan: ONE read of the kernel log for a check. Sets ww_k_rx (the count in
# patch 0016's newest "rx: urb error ... (N so far)" line for usb1's device, 0
# without one),
# ww_k_ts (usb1's musb "three-strikes" errors) and ww_k_sig ("COUNT LAST": the
# rtw88 lines of WW_SIG_RE for a device on usb1's bus; lines for usb0 never
# count), and ww_k_fresh (the next ww_latched uses this read, not a new one).
# grep first, for the plain words every such line has: awk alone needs seconds of the
# one processor for a full kernel log, at every check. The same lines as last time: awk
# is not run again.
ww_kscan() {
	wv_b=$(ww_bus) || wv_b=none
	wv_m=$(ww_musb) || wv_m=none
	wv_d="$WW_DRV $wv_b-[0-9.]+:[0-9.]+: "
	ww_k_fresh=1
	wv_k="$wv_b $wv_m $(dmesg 2>/dev/null | grep -F -e "$WW_DRV $wv_b-" -e 'three-strikes error')"
	[ "$wv_k" != "$ww_k_text" ] || return 0
	ww_k_text=$wv_k
	ww_k=$(printf '%s\n' "${wv_k#* * }" | awk -v sig="$wv_d($WW_SIG_RE)" -v rx="${wv_d}rx: urb error [-0-9]+, submitted again [(][0-9]+ so far[)]" -v ts="$wv_m: ep[0-9]* [RT]X three-strikes error" '
		$0 ~ rx { s = $0; sub(/.*submitted again \(/, "", s); sub(/ so far\).*/, "", s); r = s + 0 }
		$0 ~ sig { n++; l = $0 }
		$0 ~ ts { t++ }
		END { print r + 0, t + 0, n + 0, l }')
	ww_k_rx=${ww_k%% *}; ww_k=${ww_k#* }
	ww_k_ts=${ww_k%% *}; ww_k_sig=${ww_k#* }
}
# ww_sig: "COUNT LAST" of those lines now (ww_act keeps it at each step)
ww_sig() { ww_kscan; echo "$ww_k_sig"; }
# ww_latched: such lines, newer than the last step (ww_act keeps the state at
# its start); sets ww_sig_why. 0 = latched. Uses the check's ww_kscan if there
# was one since the last call, otherwise reads the kernel log itself.
ww_latched() {
	[ -n "$ww_k_fresh" ] || ww_kscan
	ww_k_fresh=
	wv_g=$ww_k_sig
	case $wv_g in '' | 0 | "0 "*) return 1 ;; esac
	[ "$wv_g" != "$ww_sig_seen" ] || return 1
	wv_m=$(ww_musb) || wv_m=usb1
	ww_sig_why="the Wi-Fi chip stopped answering on USB (${wv_g%% *} rtw88 lines: firmware download, power-on or register access failed, the last: '$(echo "${wv_g#* }" | sed 's/^\[[ 0-9.]*\] //' | cut -c1-90)'; ${ww_k_ts:-0} three-strikes errors on $wv_m; network start status $(ww_read "$WW_RUN/p2000-net.status"))"
	return 0
}
# ww_boot_latched: the boot's fast path (see the top). Reads the kernel log
# only while init's network start has failed, or there is no wlan0, or the
# network start succeeded but the access point has not been up for
# WW_BOOT_SIG_S (the chip can stop answering after "ifconfig wlan0 up",
# 2026-12-18): a good start's access point is up about 2.5 s after hostapd
# starts, so a healthy boot does not read it here.
ww_boot_latched() {
	if [ -e "$WW_SYS/class/net/wlan0" ]; then
		case $(ww_read "$WW_RUN/p2000-net.status") in
		'' | none) return 1 ;;
		0)
			case $ww_cause in apdown | hostapd) ;; *) ww_boot_bad_at=; return 1 ;; esac
			[ -n "$ww_boot_bad_at" ] || ww_boot_bad_at=$(ww_up)
			[ $(($(ww_up) - ww_boot_bad_at)) -ge "$WW_BOOT_SIG_S" ] || return 1
			;;
		esac
	fi
	ww_latched
}
# ww_up_latched: with the access point called up (every check passed): 0 = the
# chip stopped answering on USB (step 4 now); sets ww_cause latched. Needs a
# signature newer than the last step, and either
#   - no station in wlan0's ARP table (nobody uses the Wi-Fi: act at once), or
#   - a station in it, but wlan0's received packet count has not moved for
#     WW_RXERR_CHECKS checks since the signature was first seen (a phone in a
#     session sends all the time; a locked chip receives nothing).
# Receive errors are not needed: with rtw88 patch 0020 a chip that locks up
# at power-on has no receive URBs, so it prints none. Otherwise the signature
# is only logged (once per change, at most 5 times a boot), no step: a chip
# that still receives from a phone is never cut off for it.
ww_rxp() { ww_read "$WW_SYS/class/net/wlan0/statistics/rx_packets"; }
ww_up_latched() {
	[ "$ww_usb" -lt "$WW_MAX_USB" ] && ww_latched || { ww_sig_cur= ww_sig_rxp= ww_sig_n=0; return 1; }
	wv_p=$(ww_rxp)
	if [ "$ww_k_sig" != "$ww_sig_cur" ]; then ww_sig_cur=$ww_k_sig ww_sig_rxp=$wv_p ww_sig_n=0
	else ww_sig_n=$((ww_sig_n + 1)); fi
	wv_r=no; [ "$ww_rx_up" -ge 1 ] && wv_r=yes
	if ! ww_sta_arp; then
		ww_cause=latched ww_why="$ww_sig_why, the access point called up; no station on wlan0 (receive errors rising: $wv_r)"
		ww_log "signature seen while the access point is called up: $ww_why; step 4"
		return 0
	fi
	if [ -n "$wv_p" ] && [ "$wv_p" = "$ww_sig_rxp" ] && [ "$ww_sig_n" -ge "$WW_RXERR_CHECKS" ]; then
		ww_cause=latched ww_why="$ww_sig_why, the access point called up; a station in wlan0's ARP table but no packet received in $ww_sig_n checks"
		ww_log "signature seen while the access point is called up: $ww_why; step 4"
		return 0
	fi
	if [ "$ww_k_sig" != "$ww_sig_noted" ] && [ "$ww_sig_nlog" -lt 5 ]; then
		ww_sig_noted=$ww_k_sig ww_sig_nlog=$((ww_sig_nlog + 1))
		ww_log "signature seen while the access point is called up: $ww_sig_why; a station on wlan0 (received packets ${wv_p:-unknown}), receive errors rising: $wv_r; no step yet"
	fi
	return 1
}

# ww_classify: sets ww_cause (a code) and ww_why (one line); 0 = healthy.
# ww_first: the cheapest step for that cause (0 = none can help).
ww_classify() {
	ww_first=0
	wv_net_done=0; [ -f "$WW_RUN/p2000-net.status" ] && wv_net_done=1
	if [ ! -e "$WW_SYS/class/net/wlan0" ]; then
		if ! ww_dev; then
			ww_cause=nousb ww_why="no USB device on usb1 ($WW_CTRL): the Wi-Fi chip did not enumerate" ww_first=4
		elif ww_bound; then
			ww_cause=nowlan ww_why="$WW_DRV bound to $ww_if ($ww_ids) but no wlan0" ww_first=3
		else
			ww_cause=unbound ww_why="Wi-Fi chip $ww_d ($ww_ids) present, $WW_DRV not bound (probe or firmware failed: kernel log)" ww_first=3
		fi
		return 1
	fi
	if [ ! -d "$WW_CARRY" ]; then
		if [ "$wv_net_done" = 1 ]; then
			ww_cause=nocarry ww_why="no carry: $(ww_read "$WW_RUN/p2000-carry.why")"
		else
			ww_cause=carrywait ww_why="the carry is still being built"
		fi
		return 1
	fi
	if [ ! -x "$WW_HOSTAPD_BIN" ]; then
		ww_cause=nohostapd ww_why="no hostapd yet: the modules image is not attached (autostart status)"
		return 1
	fi
	if [ "$wv_net_done" = 0 ]; then
		[ -n "$ww_netwait_at" ] || ww_netwait_at=$(ww_up)
		if [ $(($(ww_up) - ww_netwait_at)) -ge "$WW_NETSTUCK_S" ]; then
			ww_cause=netstuck ww_why="init's network start has not finished $WW_NETSTUCK_S s after it began (running:$(ww_net_children))"
			# one step per boot: stop what it hangs in (ww_step_unstick)
			[ -n "$ww_unstuck" ] || ww_first=1
			return 1
		fi
		ww_cause=netwait ww_why="init's network start is still running"
		return 1
	fi
	if ! ww_alive "$WW_VARRUN/hostapd.pid"; then
		ww_cause=hostapd ww_why="hostapd is not running (last: $(ww_hostapd_last))" ww_first=1
		return 1
	fi
	wv_os=$(ww_read "$WW_SYS/class/net/wlan0/operstate")
	if [ "$wv_os" != up ] && [ "$wv_os" != unknown ] && ! ww_ap_enabled; then
		ww_cause=apdown ww_why="hostapd runs but the access point is not up (wlan0 $wv_os; last: $(ww_hostapd_last))" ww_first=1
		return 1
	fi
	if ! ww_running udhcpd; then
		ww_cause=dhcp ww_why="udhcpd is not running" ww_first=2
		return 1
	fi
	if [ -e "$WW_SSHRUN/want" ] && ! ww_alive "$WW_VARRUN/dropbear.pid"; then
		ww_cause=ssh ww_why="SSH is on but Dropbear is not running" ww_first=2
		return 1
	fi
	ww_cause=ok ww_why="access point up"
	return 0
}
# the last AP event in hostapd's log is AP-ENABLED (a second opinion before
# a running hostapd is called down: operstate "up" is inferred, not measured)
ww_ap_enabled() {
	[ "$(grep -o -E 'AP-ENABLED|AP-DISABLED|INTERFACE-DISABLED|CTRL-EVENT-TERMINATING' "$WW_LOGS/hostapd.log" 2>/dev/null | tail -n 1)" = AP-ENABLED ]
}
# the last hostapd event or error line (no addresses: masked in the dump anyway)
ww_hostapd_last() {
	wv_l=$(grep -E 'AP-ENABLED|AP-DISABLED|INTERFACE-DISABLED|TERMINATING|[Ff]ail|[Ee]rror|not allowed|[Cc]ould not' "$WW_LOGS/hostapd.log" 2>/dev/null | tail -n 1 | cut -c1-160)
	echo "${wv_l:-no hostapd log}"
}

# which of net_up's commands are running now (names only)
ww_net_children() {
	wv_c=
	for wv_n in ifconfig hostapd udhcpd p2000-ssh; do ww_running "$wv_n" && wv_c="$wv_c $wv_n"; done
	echo "${wv_c:- none of ifconfig, hostapd, udhcpd, p2000-ssh}"
}

# ww_persist KIND: the flash state's boot history and record (bootlog.sh), if
# init sourced it; ww_pers keeps the last kind. Never fails the watcher.
ww_persist() {
	ww_pers=$1
	type bl_event > /dev/null 2>&1 || return 0
	bl_event "$1" "$(ww_up)" "$ww_actions" "$ww_usb" "$ww_cause" "$ww_why"
	return 0
}

# A CarPlay session that reached the unit: core's control connection from the
# phone or the RTSP RECORD that starts it (LIVI's core log, 2026-12-18 formats:
# "[CpManager] control connection from <ip6>", "[cpStack] RECORD (session
# started)"). Not "active session": core prints that at the Bluetooth stage,
# before the phone is on the Wi-Fi.
WW_SESSION_RE='control connection from|RECORD [(]session started[)]'
# ww_core_new: does $1 (new text of core's log) have any line ww_core_counts counts? The same
# words as its grep, for the shell alone.
ww_core_new() {
	case $1 in *'phone connected'* | *'CarPlayStartSession sent'* | *'control connection from'* | *'RECORD (session started)'*) return 0 ;; esac
	return 1
}
# LIVI's core log holds a line matching $1
ww_core_has() { cat "$WW_ROOT/tmp/livi-core.log.1" "$WW_ROOT/tmp/livi-core.log" 2>/dev/null | grep -q -a -E "$1"; }
# a station joined the access point at some time this boot
ww_sta_seen() {
	grep -q 'AP-STA-CONNECTED' "$WW_LOGS/hostapd.log" 2>/dev/null && return 0
	ww_sta_arp
}
# a complete ARP entry on wlan0 now (a station that talked to the unit lately)
ww_sta_arp() {
	[ -r "$WW_PROC/net/arp" ] || return 1
	while read -r wv_a wv_b wv_f wv_c wv_d wv_e; do
		[ "$wv_e" = wlan0 ] && [ "$wv_f" != 0x0 ] && return 0
	done < "$WW_PROC/net/arp"
	return 1
}
# ww_session_check: once per boot, with the access point healthy (see the top).
ww_session_check() {
	[ -z "$ww_sess_done" ] && [ "$(ww_up)" -ge "$WW_SESSION_S" ] || return 0
	ww_sess_done=1
	ww_core_has "$WW_SESSION_RE" && { ww_log "a CarPlay session started within $WW_SESSION_S s"; return 0; }
	if ww_sta_seen; then wv_k=stanosession wv_w="a station joined the access point but no CarPlay session started"
	elif ww_core_has 'phone connected'; then wv_k=btnosta wv_w="a phone connected over Bluetooth but none joined the access point"
	else wv_k=nophone wv_w="no phone connected over Bluetooth and none joined the access point"; fi
	ww_log "access point up, but no CarPlay session $WW_SESSION_S s after the start: $wv_w (recorded; no step)"
	type bl_event > /dev/null 2>&1 || return 0
	bl_event nosession "$(ww_up)" "$ww_actions" "$ww_usb" "$wv_k" "$wv_w"
	return 0
}

# ---- the radio itself (see the top: rxerr, deaf) -------------------------------------
# ww_core_counts: sets ww_cp ("phone connected" lines), ww_cs (WW_SESSION_RE
# lines: a CarPlay session on the Wi-Fi or USB), ww_cst ("CarPlayStartSession
# sent" lines) and ww_cst_at (the uptime in the newest of those, whole seconds)
# from LIVI's core log. Only what was written since the last look is read: the
# log grows during a drive, and reading all of it at every check cost more the
# longer the drive was. The counts only ever go up. When the log is shorter than
# what was read, or another file, it was rotated (core started again) or
# emptied (the keeper's cap): the rest of it is in .1, then the new one from its start.
ww_core_counts() {
	set -- $(ls -i -l "$WW_ROOT/tmp/livi-core.log" 2>/dev/null)
	wv_z=${6:-0} wv_n=${1:-}
	case $wv_z in *[!0-9]*) return 0 ;; esac
	if [ "$wv_n" != "$ww_core_ino" ] || [ "$wv_z" -lt "$ww_core_off" ]; then
		ww_core_read "$WW_ROOT/tmp/livi-core.log.1" ""
		ww_core_ino=$wv_n ww_core_off=0
	fi
	[ "$wv_z" -gt "$ww_core_off" ] || return 0
	ww_core_read "$WW_ROOT/tmp/livi-core.log" "$wv_z"
}
# ww_core_read FILE SIZE: counts the whole lines of FILE from ww_core_off on, up to SIZE
# (empty: to its end), and moves ww_core_off behind the last of them
ww_core_read() {
	[ -f "$1" ] || return 0
	wv_x=$(tail -c "+$((ww_core_off + 1))" "$1" 2>/dev/null | if [ -n "$2" ]; then head -c $(($2 - ww_core_off)); else cat; fi; echo x)
	wv_x=${wv_x%x}
	# a line core is still writing is left for the next look
	wv_r=${wv_x##*"$WW_NL"}
	[ -z "$2" ] || ww_core_off=$(($2 - ${#wv_r}))
	ww_core_new "$wv_x" || return 0
	set -- $(printf '%s' "${wv_x%"$wv_r"}" | grep -a -E "phone connected|CarPlayStartSession sent|$WW_SESSION_RE" |
		awk -v se="$WW_SESSION_RE" '/phone connected/ { p++ } $0 ~ se { s++ }
			/CarPlayStartSession sent/ { c++; a = ""; if (match($0, /\[uptime [0-9]+/)) a = substr($0, RSTART + 8, RLENGTH - 8) }
			END { print p + 0, s + 0, c + 0, a }')
	ww_cp=$((ww_cp + ${1:-0})) ww_cs=$((ww_cs + ${2:-0}))
	[ "${3:-0}" = 0 ] || { ww_cst=$((ww_cst + $3)); ww_cst_at=${4:-}; }
}
ww_sta_count() { wv_c=$(grep -c 'AP-STA-CONNECTED' "$WW_LOGS/hostapd.log" 2>/dev/null); echo "${wv_c:-0}"; }
# a station that joined and has not left
ww_sta_on() {
	wv_c=$(grep -c 'AP-STA-DISCONNECTED' "$WW_LOGS/hostapd.log" 2>/dev/null)
	[ "$(ww_sta_count)" -gt "${wv_c:-0}" ]
}
# an Apple device, or an Android phone in accessory mode (Android Auto), on any USB port: a
# phone with a wired session does not join the Wi-Fi. Sets ww_wired.
ww_wired_phone() {
	for wv_v in "$WW_SYS"/bus/usb/devices/*/idVendor; do
		case "$(ww_read "$wv_v"):$(ww_read "${wv_v%idVendor}idProduct")" in
		05ac:*) ww_wired="an Apple device"; return 0 ;;
		18d1:2d0[0-5]) ww_wired="an Android phone"; return 0 ;;
		esac
	done
	return 1
}
# ww_radio_check: with the access point healthy. 0 = nothing seen; 1 = the
# radio looks deaf, ww_cause (rxerr or deaf) and ww_why set.
ww_radio_check() {
	wv_n=${ww_k_rx:-0}	# (the check's ww_kscan)
	if [ "$wv_n" -gt "$ww_rx_last" ]; then ww_rx_up=$((ww_rx_up + 1)); else ww_rx_up=0; fi
	ww_rx_last=$wv_n
	if [ "$ww_rx_up" -ge "$WW_RXERR_CHECKS" ]; then
		ww_rx_up=0
		ww_cause=rxerr ww_why="the Wi-Fi chip's receive keeps failing ($wv_n USB receive errors so far, still rising after $WW_RXERR_CHECKS checks)"
		return 1
	fi
	# a new Bluetooth connection: from now, against the stations and sessions
	# as of the check before (the phone may have joined, and its session
	# started, since then)
	ww_core_counts
	wv_s=$ww_sta_prev wv_e=$ww_ses_prev
	ww_sta_prev=$(ww_sta_count) ww_ses_prev=$ww_cs
	if [ "$ww_cp" != "${ww_bt_n:-0}" ]; then
		ww_bt_n=$ww_cp ww_bt_rxp= ww_bt_at=$(ww_up) ww_bt_sta=$wv_s ww_bt_ses=$wv_e ww_bt_cst=$ww_cst_prev
		ww_cst_prev=$ww_cst
		return 0
	fi
	ww_cst_prev=$ww_cst
	[ -n "$ww_bt_at" ] || return 0
	# a station that was there before the Bluetooth connection and still sends: the radio hears
	# (2026-12-23: an Android phone on the access point, no Android Auto yet, no ARP entry)
	[ -n "$ww_bt_rxp" ] || ww_bt_rxp=$(ww_rxp)
	wv_now=$(ww_up) wv_st=
	if [ "$ww_cst" != "$ww_bt_cst" ]; then
		# CarPlayStartSession went over Bluetooth: the phone has the Wi-Fi's
		# details and joins within seconds (0.9 s to its control connection in
		# a good start); from the newest such line's uptime
		wv_st=$ww_cst_at; case $wv_st in '' | *[!0-9]*) wv_st=$ww_bt_at ;; esac
	fi
	if [ -n "$wv_st" ] && [ $((wv_now - wv_st)) -ge "$WW_DEAF_START_S" ]; then :
	elif [ $((wv_now - ww_bt_at)) -ge "$WW_DEAF_S" ]; then wv_st=
	else return 0; fi
	wv_at=$ww_bt_at wv_rx=$ww_bt_rxp; ww_bt_at= ww_bt_rxp=
	[ "$ww_sta_prev" = "$ww_bt_sta" ] && [ "$ww_cs" = "$ww_bt_ses" ] && ! ww_sta_arp || return 0
	if ww_wired_phone; then
		ww_log "a phone connected over Bluetooth at $wv_at s and none joined the access point, but $ww_wired is on USB (wired): no step"
		return 0
	fi
	wv_p=$(ww_rxp)
	if ww_sta_on && [ -n "$wv_p" ] && [ -n "$wv_rx" ] && [ "$wv_p" != "$wv_rx" ]; then
		ww_log "a phone connected over Bluetooth at $wv_at s without a session, but a station is on the access point and is heard: no step"
		return 0
	fi
	if [ -n "$wv_st" ]; then
		ww_cause=deaf ww_why="a phone connected over Bluetooth at $wv_at s, CarPlayStartSession was sent at $wv_st s, and in $WW_DEAF_START_S s no station joined the access point and no control connection came"
	else
		ww_cause=deaf ww_why="a phone connected over Bluetooth at $wv_at s and none joined the access point in $WW_DEAF_S s"
	fi
	return 1
}
# ww_radio_step: for latched (ww_up_latched), and for rxerr/deaf: step 3, or
# step 4 when the chip stopped answering on USB (ww_latched, while WW_MAX_USB
# allows: step 3's USB reset turns that chip into "no device on USB", seen on
# the car 2026-12-18), within the budget; the main loop's ladder takes over if
# the access point is not healthy after it.
ww_radio_step() {
	ww_note_state
	if [ -n "$ww_gave_up" ] || [ "$ww_actions" -ge "$WW_MAX_ACTIONS" ]; then
		ww_log "cause '$ww_cause': $ww_why; no step (the cap of $WW_MAX_ACTIONS steps is reached)"; return 1
	fi
	if ww_off; then ww_log "cause '$ww_cause': $ww_why; recovery off (p2000-wifi-watch.off)"; return 1; fi
	wv_s=3
	if [ "$ww_cause" = latched ]; then wv_s=4
	elif [ "$ww_usb" -lt "$WW_MAX_USB" ] && ww_latched; then
		wv_s=4 ww_why="$ww_why; and $ww_sig_why"
		ww_log "cause '$ww_cause' and the chip stopped answering on USB: step 4 (usb1 re-bound, long VBUS off), not step 3"
	fi
	ww_persist radio
	ww_status "recovering: step $wv_s for $ww_cause ($ww_actions/$WW_MAX_ACTIONS steps, $ww_usb usb1)"
	ww_act "$wv_s"
	wv_i=0
	while [ "$wv_i" -lt "$WW_SETTLE_S" ]; do
		ww_classify && { ww_log "access point back after step $wv_s at $(ww_up) s"; say "wifi: access point back after recovery step $wv_s"; return 0; }
		sleep 1; wv_i=$((wv_i + 1))
	done
	ww_log "not healthy after step $wv_s: $ww_cause ($ww_why)"
	return 1
}
# ww_clock_note: once per boot, when the system clock has been set (by the
# phone: there is no RTC, every start begins at the Unix epoch), the Unix time
# this boot began goes into the RAM record and the boot history (bl_clock),
# so that the history gives the time from one start to the next. Not before
# WW_CLOCK_AFTER_S of uptime (the write stays out of the CarPlay start); then a
# `date` per period until the clock is set.
ww_wall() { date +%s 2>/dev/null; }
ww_clock_note() {
	[ -z "$ww_clock_done" ] && [ "$(ww_up)" -ge "$WW_CLOCK_AFTER_S" ] || return 0
	wv_w=$(ww_wall); case $wv_w in '' | *[!0-9]*) return 0 ;; esac
	[ "$wv_w" -ge "$WW_CLOCK_MIN" ] || return 0
	ww_clock_done=1
	wv_u=$(ww_up); wv_w=$((wv_w - wv_u))
	ww_log "the system clock is set (by the phone): this boot began at Unix time $wv_w (seen at $wv_u s)"
	type bl_clock > /dev/null 2>&1 || return 0
	bl_clock "$wv_u" "$ww_actions" "$ww_usb" "$wv_w"
	return 0
}
# ww_heal: a fresh budget WW_HEAL_S after the last step (or WW_HEAL_S after
# the cap was reached): at most WW_MAX_ACTIONS steps in any WW_HEAL_S or so.
ww_heal() {
	if [ -n "$ww_gave_up" ]; then
		[ $(($(ww_up) - ww_gave_at)) -ge "$WW_HEAL_S" ] || return 0
		ww_log "the cap was reached at $ww_gave_at s: steps are tried again with a fresh budget"
	else
		[ "$ww_actions" -gt 0 ] && [ $(($(ww_up) - ww_act_at)) -ge "$WW_HEAL_S" ] || return 0
		ww_log "$WW_HEAL_S s after the last step: a fresh budget ($ww_actions steps, $ww_usb usb1 taken before)"
	fi
	ww_actions=0 ww_usb=0 ww_gave_up= ww_retry_at=0
}
# hostapd, udhcpd and the watcher: oom_score_adj -1000 (see the top)
ww_protect() {
	for wv_q in $(pidof hostapd) $(pidof udhcpd) $ww_self; do
		wv_f=$WW_PROC/$wv_q/oom_score_adj
		[ -f "$wv_f" ] && [ "$(ww_read "$wv_f")" != -1000 ] && echo -1000 > "$wv_f" 2>/dev/null
	done
	return 0
}

# ---- the steps ----------------------------------------------------------------------
ww_kill() {	# ww_kill NAME PIDFILE: stop it, at most ~3 s
	wv_p=; read -r wv_p 2>/dev/null < "$2"
	[ -n "$wv_p" ] && kill "$wv_p" 2>/dev/null
	for wv_q in $(pidof "$1" 2>/dev/null); do kill "$wv_q" 2>/dev/null; done
	wv_i=0; while ww_running "$1" && [ "$wv_i" -lt 6 ]; do sleep 0.5; wv_i=$((wv_i + 1)); done
	for wv_q in $(pidof "$1" 2>/dev/null); do kill -9 "$wv_q" 2>/dev/null; done
	rm -f "$2"
}
ww_ifup() {
	read -r addr mask < "$WW_CARRY/wlan0.addr" && ifconfig wlan0 "$addr" netmask "$mask" up
}
# hostapd as net_up starts it (same arguments, same fallback to the essential
# settings; install/wifi-test.sh checks that the command lines match init's).
ww_hostapd_start() {
	c=$WW_CARRY
	mkdir -p "$WW_VARRUN/hostapd"
	# (its messages before it goes to the background: the watcher's own output
	# goes nowhere, so they are kept in RAM; diag_mask covers them in a dump)
	hostapd -B -t -f /var/log/hostapd.log -P /var/run/hostapd.pid $c/hostapd.conf >> "$WW_LOGS/hostapd-watch.log" 2>&1 && return 0
	(umask 077; grep -E '^(interface|driver|ctrl_interface|ssid|hw_mode|channel|ieee80211n|ht_capab|wmm_enabled|auth_algs|wpa|wpa_passphrase|wpa_key_mgmt|wpa_pairwise|rsn_pairwise|ignore_broadcast_ssid|dtim_period|preamble)=' \
		$c/hostapd.conf > /tmp/hostapd-essential.conf)
	hostapd -B -t -f /var/log/hostapd.log -P /var/run/hostapd.pid /tmp/hostapd-essential.conf >> "$WW_LOGS/hostapd-watch.log" 2>&1
}
# init's network start is stuck: stop the command it hangs in, start nothing.
# Only ifconfig, and hostapd while it has no live pid file (still in the
# foreground of net_up); a hostapd that is serving is left alone.
ww_step_unstick() {
	ww_unstuck=1
	wv_k=
	if ww_running ifconfig; then ww_kill ifconfig "$WW_VARRUN/ifconfig.none"; wv_k="$wv_k ifconfig"; fi
	if ww_running hostapd && ! ww_alive "$WW_VARRUN/hostapd.pid"; then ww_kill hostapd "$WW_VARRUN/hostapd.pid"; wv_k="$wv_k hostapd"; fi
	if [ -z "$wv_k" ]; then ww_log "step unstick: nothing to stop (running:$(ww_net_children))"; return 1; fi
	ww_log "step unstick: stopped$wv_k; init's network start carries on by itself"
	return 0
}
ww_step_hostapd() {
	ww_kill hostapd "$WW_VARRUN/hostapd.pid"
	ww_ifup || { ww_log "step hostapd: ifconfig wlan0 failed"; return 1; }
	ww_hostapd_start || { ww_log "step hostapd: hostapd did not start (last: $(ww_hostapd_last))"; return 1; }
}
# The network step: what net_up does after wlan0 appeared, each part only if
# it is not running ($1 = new: wlan0 is a new device, restart hostapd and udhcpd).
ww_step_net() {
	c=$WW_CARRY
	ww_ifup || { ww_log "step net: ifconfig wlan0 failed"; return 1; }
	if [ "${1:-}" = new ] || ! ww_alive "$WW_VARRUN/hostapd.pid" ||
	   [ "$(ww_read "$WW_SYS/class/net/wlan0/operstate")" != up ]; then
		ww_kill hostapd "$WW_VARRUN/hostapd.pid"
		ww_hostapd_start || { ww_log "step net: hostapd did not start (last: $(ww_hostapd_last))"; return 1; }
	fi
	# a new wlan0: udhcpd's socket belonged to the old one
	[ "${1:-}" = new ] && ww_kill udhcpd "$WW_VARRUN/udhcpd.none"
	if ! ww_running udhcpd; then
		mkdir -p "$WW_DATA" "$WW_LEASES" && touch "$WW_LEASES/udhcpd.leases" "$WW_DATA/udhcpd.leases"
		udhcpd $c/udhcpd.conf || ww_log "step net: udhcpd did not start"
	fi
	# SSH only while it is on (p2000-ssh decides and starts it, as at boot)
	if [ -e "$WW_SSHRUN/want" ] && ! ww_alive "$WW_VARRUN/dropbear.pid"; then
		"$WW_SSH" ensure > /dev/null 2>&1 || ww_log "step net: dropbear did not start (p2000-ssh ensure)"
	fi
	return 0
}
ww_wait_wlan() {
	wv_i=0
	while [ ! -e "$WW_SYS/class/net/wlan0" ] && [ "$wv_i" -lt "$WW_WLAN_S" ]; do sleep 1; wv_i=$((wv_i + 1)); done
	[ -e "$WW_SYS/class/net/wlan0" ]
}
# after steps 3/4: wlan0 back, then the network step if init's had already
# finished before the step (otherwise init's own start, which was still
# waiting for wlan0, carries on by itself: no second hostapd).
ww_after_usb() {
	ww_wait_wlan || { ww_log "$1: no wlan0 within $WW_WLAN_S s"; return 1; }
	ww_log "$1: wlan0 back at $(ww_up) s"
	[ -d "$WW_CARRY" ] && [ "$ww_net_before" = 1 ] || return 0
	ww_step_net new
}
ww_step_driver() {
	if ! ww_dev; then ww_log "step driver: no USB device on usb1"; return 1; fi
	wv_drv=$WW_SYS/bus/usb/drivers/$WW_DRV
	if ww_bound; then echo "$ww_if" > "$wv_drv/unbind" 2>/dev/null; sleep 1; fi
	if ! echo "$ww_if" > "$wv_drv/bind" 2>/dev/null; then
		# will not bind: let the USB core re-read the device and re-probe
		ww_log "step driver: bind $ww_if refused; authorized 0/1 on $ww_d"
		echo 0 > "$WW_SYS/bus/usb/devices/$ww_d/authorized" 2>/dev/null
		sleep 1
		echo 1 > "$WW_SYS/bus/usb/devices/$ww_d/authorized" 2>/dev/null
	fi
	ww_after_usb "step driver"
}
# the musb-hdrc device of usb1 (musb-hdrc.N.auto under e0400000.usb)
ww_musb() {
	for wv_m in "$WW_SYS"/bus/platform/devices/musb-hdrc.*; do
		case $(readlink -f "$wv_m" 2>/dev/null) in */"$WW_CTRL"/*) echo "${wv_m##*/}"; return 0 ;; esac
	done
	return 1
}
# the glue's VBUS off time for usb1's next bind (patch 0018), never usb0's;
# 1 if this kernel's glue has no such attribute
ww_vbus_set() {
	wv_f=$WW_SYS/bus/platform/devices/$WW_CTRL/vbus_off_ms
	[ -f "$wv_f" ] && echo "$1" > "$wv_f" 2>/dev/null
}
ww_step_usb() {
	wv_m=$(ww_musb) || { ww_log "step usb1: no musb-hdrc device under $WW_CTRL"; return 1; }
	wv_p=$WW_SYS/bus/platform/drivers/musb-hdrc
	ww_usb=$((ww_usb + 1))
	echo "$wv_m" > "$wv_p/unbind" 2>/dev/null || ww_log "step usb1: unbind $wv_m refused"
	sleep 1
	wv_o=$((WW_VBUS_OFF_MS * ww_usb)); [ "$wv_o" -le 5000 ] || wv_o=5000
	if ww_vbus_set "$wv_o"; then
		ww_log "step usb1: VBUS off $wv_o ms at this bind (the glue's vbus_off_ms; the boot uses 10 ms)"
	else
		ww_log "step usb1: the glue has no vbus_off_ms (kernel without patch 0018): VBUS off 10 ms, as at boot"
	fi
	# (the kernel spends the off time inside this write; the boot value is put
	# back once the step is over)
	echo "$wv_m" > "$wv_p/bind" 2>/dev/null || { ww_vbus_set 10; ww_log "step usb1: bind $wv_m refused (usb1 is now off until a restart)"; return 1; }
	ww_log "step usb1: $wv_m bound at $(ww_up) s"
	ww_after_usb "step usb1"; wv_r=$?
	ww_vbus_set 10
	return "$wv_r"
}

# ww_act STEP: one step, counted; logged with the kernel log before it.
ww_act() {
	ww_actions=$((ww_actions + 1)) ww_nact=$((ww_nact + 1)) ww_act_at=$(ww_up)
	ww_net_before=0; [ -f "$WW_RUN/p2000-net.status" ] && ww_net_before=1
	ww_sig_seen=$(ww_sig)
	diag_snap "before-step-$ww_nact-$1"
	ww_log "action $ww_actions/$WW_MAX_ACTIONS at $(ww_up) s: step $1 for '$ww_cause' ($ww_why)"
	say "wifi: $ww_why; recovery step $1 ($ww_actions of at most $WW_MAX_ACTIONS)"
	ww_nice 0
	case $1 in
	1) if [ "$ww_cause" = netstuck ]; then ww_step_unstick; else ww_step_hostapd; fi ;;
	2) ww_step_net ;;
	3) ww_step_driver ;;
	4) ww_step_usb ;;
	esac
	wv_r=$?
	ww_nice "$WW_NICE"
	ww_log "step $1 returned $wv_r"
	return $wv_r
}

# ww_recover: one episode. From the cause's cheapest step upwards until
# healthy, a cause no step can help, every step tried, or the cap.
ww_recover() {
	ww_step=0
	while :; do
		ww_classify && return 0
		if [ "$ww_usb" -lt "$WW_MAX_USB" ] && ww_latched; then
			# the chip stopped answering: step 4 (the long VBUS off), not 1 to 3
			ww_cause=latched ww_why=$ww_sig_why wv_s=4
		else
			# (netstuck has a first step only until its one step ran: never step 2,
			# which would start a second hostapd beside init's)
			if [ "$ww_first" = 0 ]; then ww_log "cause '$ww_cause': $ww_why (no recovery step applies)"; return 1; fi
			wv_s=$ww_first; [ "$wv_s" -gt "$ww_step" ] || wv_s=$((ww_step + 1))
			[ "$wv_s" = 4 ] && [ "$ww_usb" -ge "$WW_MAX_USB" ] && wv_s=5
		fi
		if [ "$wv_s" -gt 4 ]; then
			ww_retry_at=$(($(ww_up) + WW_RETRY_S))
			ww_log "every step that applies was tried for '$ww_cause' ($ww_why); next round after $ww_retry_at s"
			say "wifi: no access point after recovery steps ($ww_why); next round in $WW_RETRY_S s"
			return 1
		fi
		if [ "$ww_actions" -ge "$WW_MAX_ACTIONS" ]; then
			ww_gave_up="the cap of $WW_MAX_ACTIONS steps is reached" ww_gave_at=$(ww_up); break
		fi
		if ww_off; then ww_log "cause '$ww_cause': $ww_why; recovery off (p2000-wifi-watch.off)"; return 1; fi
		ww_step=$wv_s
		ww_status "recovering: step $wv_s for $ww_cause ($ww_actions/$WW_MAX_ACTIONS steps, $ww_usb usb1)"
		ww_act "$wv_s"
		# settle: healthy within WW_SETTLE_S, else the next step
		wv_i=0
		while [ "$wv_i" -lt "$WW_SETTLE_S" ]; do
			ww_classify && { ww_log "recovered by step $wv_s at $(ww_up) s"; say "wifi: access point back after recovery step $wv_s"; return 0; }
			case $ww_cause in netwait | netstuck | carrywait | nohostapd) ;; *) [ "$wv_i" -ge 5 ] && [ "$wv_s" -lt "$ww_first" ] && break ;; esac
			sleep 1; wv_i=$((wv_i + 1))
		done
	done
	ww_log "giving up at $(ww_up) s: $ww_gave_up; last cause '$ww_cause': $ww_why"
	say "wifi: no access point; recovery stopped ($ww_gave_up): $ww_why"
	return 1
}

# LIVI late: the autostart skipped LIVI because the carry was not there yet.
ww_livi() {
	[ -z "$ww_livi_done" ] || return 0
	grep -q '^[0-9.]* done ' "$WW_RUN/p2000-autostart.status" 2>/dev/null || return 0
	grep -q -E '^[0-9.]* (config skipped|livi not started)' "$WW_RUN/p2000-autostart.status" 2>/dev/null || return 0
	ww_livi_done=1
	ww_log "the autostart skipped LIVI (no carry then): starting it late"
	ww_nice 0
	p2000-autostart livi-late >> "$WW_LOGS/p2000-autostart.log" 2>&1 < /dev/null
	ww_log "livi-late returned $?"
	ww_nice "$WW_NICE"
}

# ww_note_state: record a change of the classification (once per change).
ww_note_state() {
	[ "$ww_cause" = "$ww_last" ] && return 0
	ww_last=$ww_cause
	ww_log "state at $(ww_up) s: $ww_cause ($ww_why)"
}

# ww_persist_round STEPS_BEFORE: after a recovery round, its outcome, once per
# change of outcome; a round that took no step and changed nothing says nothing
# new (the state before it is already recorded).
ww_persist_round() {
	if [ "$ww_cause" = ok ]; then wv_k=recovered
	elif [ -n "$ww_gave_up" ]; then wv_k=gaveup
	else wv_k=failed; [ "$ww_actions" != "$1" ] || return 0; fi
	[ "$wv_k" = "$ww_pers" ] || ww_persist "$wv_k"
	return 0
}

wifi_watch() {
	ww_status "booting"
	read -r ww_self _ 2>/dev/null < "$WW_PROC/self/stat"
	# boot: reads only, until healthy, the deadline, or the chip stopped
	# answering (the fast path, see the top: latched)
	wv_fast=
	while ! ww_classify && [ "$(ww_up)" -lt "$WW_DEADLINE_S" ]; do
		ww_note_state
		if ww_boot_latched; then wv_fast=1; break; fi
		sleep "$WW_BOOT_POLL_S"
	done
	ww_note_state
	if [ -n "$wv_fast" ]; then diag_snap "latched-$(ww_up)s"; else diag_snap "deadline-$(ww_up)s"; fi
	if [ "$ww_cause" = ok ]; then
		ww_log "access point up by $(ww_up) s"
		ww_persist ok
	else
		# a start still in progress gets up to 30 s more before anything is done
		wv_i=0
		while [ -z "$wv_fast" ] && ! ww_classify && [ "$wv_i" -lt 15 ]; do
			case $ww_cause in netwait | carrywait | nohostapd) ;; *) break ;; esac
			sleep 2; wv_i=$((wv_i + 1))
		done
		[ -z "$wv_fast" ] || ww_classify
		ww_note_state
		if [ "$ww_cause" = ok ]; then
			ww_persist ok
		elif [ -n "$wv_fast" ]; then
			ww_log "fast path at $(ww_up) s, before the $WW_DEADLINE_S s deadline: $ww_sig_why (state: $ww_cause); step 4 (usb1 re-bound, VBUS off $WW_VBUS_OFF_MS ms) now, steps 1 to 3 skipped"
			ww_cause=latched ww_why=$ww_sig_why
			ww_persist noap
			ww_before=$ww_actions
			ww_recover
			ww_persist_round "$ww_before"
		else
			ww_log "not up at the deadline ($(ww_up) s): $ww_cause ($ww_why)"
			ww_persist noap
			ww_before=$ww_actions
			ww_recover
			ww_persist_round "$ww_before"
		fi
	fi
	ww_nice "$WW_NICE"
	[ "$ww_cause" = ok ] && ww_livi
	wv_bad=0
	while :; do
		if [ -n "$ww_gave_up" ]; then ww_status "gave up: $ww_gave_up; now $ww_cause ($ww_why)"
		elif [ "$ww_cause" = ok ]; then ww_status "ok at $(ww_up) s ($ww_actions steps taken)"
		else ww_status "not ok: $ww_cause ($ww_why)"; fi
		sleep "$WW_PERIOD_S"
		ww_k_fresh=
		ww_heal
		if ww_classify; then
			wv_bad=0; ww_note_state; ww_livi; ww_session_check; ww_protect; ww_clock_note
			# one kernel log read per period: receive errors and the signature
			ww_kscan
			if ! ww_radio_check; then ww_radio_step; continue; fi
			if ww_up_latched; then ww_radio_step; continue; fi
			# up by itself after a failure that was recorded
			case $ww_pers in ok | recovered) ;; *) ww_persist recovered ;; esac
			continue
		fi
		ww_note_state
		wv_bad=$((wv_bad + 1))
		# (a cause no step can help is recorded by ww_note_state only)
		[ -z "$ww_gave_up" ] && [ "$(ww_up)" -ge "$ww_retry_at" ] || continue
		if [ "$wv_bad" -ge 2 ] && [ "$ww_first" != 0 ]; then
			ww_log "unhealthy twice in a row: $ww_cause ($ww_why)"
		elif [ "$ww_usb" -lt "$WW_MAX_USB" ] && ww_latched; then
			ww_log "unhealthy and $ww_sig_why: a recovery round now"
		else
			continue
		fi
		# it was up and went away: the state before any step
		case $ww_pers in ok | recovered) ww_persist down ;; esac
		ww_before=$ww_actions
		ww_recover && ww_livi
		ww_persist_round "$ww_before"
		wv_bad=0
	done
}

# init: start it once, in the background, its output in the record only.
wifi_watch_start() {
	[ -e "$WW_RUN/p2000-wifi.watch" ] && return 0
	: > "$WW_RUN/p2000-wifi.watch"
	(wifi_watch > /dev/null 2>&1 < /dev/null) &
}
