# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# diag.sh (NAND-ROOT install kernel, /lib/p2000/diag.sh): a diagnostic record
# kept in RAM from boot, and its copy to any FAT stick plugged in while the
# unit runs. Sourced by init (install/init.patch, early: the files init writes
# to the stick go through diag_mask too); defines functions only.
# research/wifi-recovery-and-diag.md (2026-12-06).
#
# Without a stick the unit has nowhere to keep a log (NAND is read-only for
# us, RAM is lost at power-off). So:
#
#   record   /run/p2000-diag/ (RAM, 0700): events.log (the Wi-Fi watcher's
#            causes and actions, and init's notes; at most DIAG_MAX bytes,
#            one older generation kept), kmsg-*.txt (the kernel log taken at
#            the watcher's deadline and before each recovery action, so the
#            boot survives the 128 KiB ring).
#   dump     diag_save DIR: the record plus the current state (kernel log,
#            autostart status and log, the start's timing record
#            /run/p2000-boot-times as boot-times.txt, net.log, hostapd/Dropbear logs, the
#            Wi-Fi driver's state, USB devices, the LIVI core/key/UI log
#            tails, bluetoothd's log (bluetoothd.log; there and in livi-core.log a Bluetooth
#            address is a numbered pseudonym, bt:A, bt:B, the same in both, and a device name is name:A, name:B in every file;
#            bluetooth.txt: adapter state and the known devices; btmon.txt: the HCI trace as an allow-listed text),
#            the audio section audio.txt (a choppy call: PipeWire, WirePlumber and echo-canceller
#            log tails, pw-top, the ALSA PCM state, per-thread scheduling, a 5 s CPU sample, softirqs,
#            UDP counters, Wi-Fi station statistics as sta1, sta2 ..., and the core log's drop/late/lost counts),
#            the media host's output.log and its [vstats] video lines as
#            video-stats.txt, and the media host's GStreamer plugin registry as gst-registry.bin, a binary copy
#            that is not masked) into DIR (p2000-diag/runN/ on the stick), done.txt last.
#            init calls it when a stick is plugged in after the root is in
#            use (hot plug, polled every DIAG_POLL_S while quiet), and for a
#            stick present at start once the autostart is done.
#
# Never written: the carry directory (/carry: host key, credential,
# hostapd.conf with the passphrase, Dropbear), /data/p2000-ssh, /run/p2000-ssh
# and the flash state's ssh/ (password hash, host key), LIVI's
# config.json, its CarPlay identity and pairings (root/.config/LIVI/cp/),
# the flash state (/r/state; only its diag/ directory, the boot history and
# the records of failed boots that bootlog.sh keeps there, already masked, go
# into the dump as bootlog.txt), /tmp/hostapd-essential.conf. Every text that is written goes
# through diag_mask: IPv4/IPv6/MAC addresses masked (openp2000-carplay's rules),
# the network name (the live one, and any carplay_ with a four-digit suffix) and
# SSH key fingerprints (SHA256:...) masked,
# lines that look like they carry a secret dropped (openp2000-carplay's rule for
# the LIVI logs; for the system logs the key=value form of it), and any line
# holding the unit's live passphrase or credential dropped (the values are
# read into a 0600 file in RAM for grep -F only, never printed, removed after).

# ---- PARAMETERS ---------------------------------------------------------------
DIAG_DIR=${DIAG_DIR:-/run/p2000-diag}
DIAG_MAX=${DIAG_MAX:-65536}		# bytes per events.log generation
DIAG_SNAPS=${DIAG_SNAPS:-8}		# kernel log snapshots kept in RAM
DIAG_POLL_S=${DIAG_POLL_S:-5}		# hot-plug poll while init is quiet
DIAG_STATUS=${DIAG_STATUS:-/run/p2000-diag.status}
DIAG_CARRY=${DIAG_CARRY:-/carry}
DIAG_ROOT=${DIAG_ROOT:-/newroot}
DIAG_LOGS=${DIAG_LOGS:-/var/log}
DIAG_TMPROOT=${DIAG_TMPROOT:-/tmp}
DIAG_RUN=${DIAG_RUN:-/run}
DIAG_SYS=${DIAG_SYS:-/sys}
DIAG_MNT=${DIAG_MNT:-/mnt}
DIAG_DEV=${DIAG_DEV:-/dev}
DIAG_PROC=${DIAG_PROC:-/proc}
DIAG_BTCTL=${DIAG_BTCTL:-timeout 5 p2000-root bluetoothctl}	# one-shot bluetoothctl in the root, bounded
DIAG_BTMON=${DIAG_BTMON:-timeout 60 p2000-root nice -n 19 btmon}	# renders a btsnoop file (-r FILE) in the root
DIAG_BTMON_TEXT=${DIAG_BTMON_TEXT:-1048576}	# bytes of filtered HCI text kept in the dump
DIAG_BTDEV_MAX=${DIAG_BTDEV_MAX:-12}	# devices asked about in bluetooth.txt
DIAG_TOP=${DIAG_TOP:-30}		# processes and threads listed by diag_cpu
DIAG_AUDIO_SLEEP=${DIAG_AUDIO_SLEEP:-sleep 5}	# length of diag_audio's CPU sample window
DIAG_AUDIO_TOP=${DIAG_AUDIO_TOP:-25}	# threads listed by the window sample
DIAG_AUDIO_RE=${DIAG_AUDIO_RE:-pipewire|pw-|data-loop|main-loop|wireplumber|wp-|livi|tokio|gst|rtp|alsa|aec|ksoftirqd|rtw|rtl|usb|musb|irq/}	# threads (comm or process) diag_audio lists
DIAG_PWTOP=${DIAG_PWTOP:-timeout 10 p2000-root env XDG_RUNTIME_DIR=/run/user/0 pw-top -b -n 3}	# bounded, in the root
DIAG_IW=${DIAG_IW:-timeout 5 iw}	# station statistics (the access point's interface)
# ---------------------------------------------------------------------------------

diag_up() { dg_u=; read -r dg_u _ 2>/dev/null < /proc/uptime; echo "${dg_u:-0}"; }
diag_init() { mkdir -p "$DIAG_DIR" && chmod 700 "$DIAG_DIR"; }

# diag_note MSG: one line in the record (RAM). No secrets, by the callers.
diag_note() {
	dg_f=$DIAG_DIR/events.log
	[ -d "$DIAG_DIR" ] || diag_init
	echo "$(diag_up) $*" >> "$dg_f"
	dg_sz=$(wc -c < "$dg_f" 2>/dev/null); dg_sz=$((dg_sz + 0))
	[ "$dg_sz" -le "$DIAG_MAX" ] || mv -f "$dg_f" "$dg_f.1"
	return 0
}

# diag_snap NAME: the kernel log now, as kmsg-NN-NAME.txt (at most DIAG_SNAPS).
diag_snap() {
	[ -d "$DIAG_DIR" ] || diag_init
	dg_k=0
	for dg_s in "$DIAG_DIR"/kmsg-*.txt; do [ -f "$dg_s" ] && dg_k=$((dg_k + 1)); done
	[ "$dg_k" -lt "$DIAG_SNAPS" ] || return 0
	dmesg > "$DIAG_DIR/kmsg-$(printf %02d $((dg_k + 1)))-$1.txt" 2>/dev/null
	return 0
}

# ---- masking ------------------------------------------------------------------------
# The address rules of openp2000-carplay's mask() (rootfs/files/usr/local/sbin/
# openp2000-carplay; install/wifi-test.sh checks that they stay the same).
DIAG_ADDR_RE='s/[0-9]{1,3}(\.[0-9]{1,3}){3}/<ip4>/g; s/[Ff][Ee]80:[0-9A-Fa-f:.]*(%[A-Za-z0-9._-]+)?/<ip6>/g; s/[0-9A-Fa-f]{0,4}(:[0-9A-Fa-f]{0,4}){3,7}/<addr>/g'
# openp2000-carplay's drop rule, for the LIVI logs ...
DIAG_DROP_RE='pass(word|phrase)|psk|secret|wifiPassword|private'
# ... and its key=value form for the system logs (kernel, init, autostart,
# hostapd), whose own messages say "passphrase" in prose ("same network name
# and passphrase as the stock system") but never print one.
DIAG_DROP_KV_RE='(pass(word|phrase)|psk|secret|credential)[^[:space:]]*[[:space:]]*[=:]|wifiPassword|private'
# Unit identifiers that are not addresses: the network name's suffix (carplay_
# and four hex digits of the MAC, flash-carry.sh) and SSH key fingerprints
# (p2000-ssh's "SSH ready ... SHA256:..." in net.log and the kernel log).
#
# The accessory's pairing id and public key in the Bonjour record LIVI publishes
# (avahi-publish-service ... pi=<uuid> pk=<64 hex>, in the process list), the
# phone's USB transport identifier (LIVI's CarPlayAvailability line), a USB
# device's serial number (the kernel's "SerialNumber:" line) and the phone's
# pairing id in LIVI's "pair-verify ... verified <uuid>" line, its connection id
# (cid=<uuid>) and the UBIFS volume UUID in the kernel log ("UUID <uuid>") and the UBI image sequence number ("image sequence number: N", per unit and per volume). The key stays,
# the value goes. Not touched: uptime stamps, versions, register values (0x05).
DIAG_ID_RE='s/carplay_[0-9A-Fa-f]{4}/carplay_<id>/g; s/SHA256:[A-Za-z0-9+\/=]+/SHA256:<fp>/g; s/(usb_transport_identifier[:=][[:space:]]*(Some\()?")[^"]*"/\1<id>"/g; s/(^|[^A-Za-z0-9_])(pi|pk)=[^[:space:]]+/\1\2=<id>/g; s/(SerialNumber[:=][[:space:]]*)[^[:space:]].*/\1<serial>/; s/(verified )[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}/\1<id>/g; s/(^|[^A-Za-z0-9_])(cid=)[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}/\1\2<id>/g; s/(UUID )[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}/\1<id>/g; s/(image sequence number:[[:space:]]*)[0-9]+/\1<id>/g'

# diag_secrets: the live secret values (passphrase, PSK, credential) into a
# 0600 file in RAM, one per line, for grep -v -F. Values under 6 characters
# are not used (they would drop ordinary lines; hostapd needs 8 anyway).
diag_secrets() {
	dg_sec=$DIAG_DIR/.secrets
	(umask 077; : > "$dg_sec")
	for dg_f in "$DIAG_CARRY/hostapd.conf" "$DIAG_TMPROOT/hostapd-essential.conf"; do
		[ -f "$dg_f" ] && sed -n -E 's/^[[:space:]]*(wpa_passphrase|wpa_psk|sae_password)=//p' "$dg_f" 2>/dev/null >> "$dg_sec"
	done
	for dg_f in "$DIAG_CARRY/owner.credential" /data/p2000-ssh/owner.credential; do
		[ -f "$dg_f" ] && cat "$dg_f" >> "$dg_sec" 2>/dev/null
	done
	# keep values of 6 characters or more, one per line, without CR
	(umask 077; tr -d '\r' < "$dg_sec" | while IFS= read -r dg_v; do [ "${#dg_v}" -ge 6 ] && printf '%s\n' "$dg_v"; done > "$dg_sec.n") 2>/dev/null
	mv -f "$dg_sec.n" "$dg_sec"
	# the live network name, masked as <ssid> (a name set by hand need not be
	# carplay_ and four hex digits); only a name of 4 to 32 letters, digits,
	# '_', '-' and '.', so that it is safe in a sed pattern ('.' escaped)
	dg_v=$(sed -n -E 's/^[[:space:]]*ssid=//p' "$DIAG_CARRY/hostapd.conf" "$DIAG_TMPROOT/hostapd-essential.conf" 2>/dev/null | tr -d '\r' | head -n 1)
	: > "$DIAG_DIR/.ssid"
	case $dg_v in ????*) case $dg_v in *[!A-Za-z0-9_.-]* | ?????????????????????????????????*) ;; *)
		printf '%s\n' "$dg_v" | sed 's/\./\\./g' > "$DIAG_DIR/.ssid" ;; esac ;; esac
	dg_v=
}
diag_secrets_drop() { rm -f "$DIAG_DIR/.secrets" "$DIAG_DIR/.secrets.n" "$DIAG_DIR/.ssid" "$DIAG_DIR/.btmap" "$DIAG_DIR/.namemap" "$DIAG_DIR/.names" "$DIAG_DIR/.btstate"; }

# diag_btmask: stdin to stdout, every Bluetooth address (aa:bb:cc:dd:ee:ff, or BlueZ's
# dev_AA_BB_CC_DD_EE_FF) replaced by a pseudonym: the first address seen in this dump is
# bt:A, the next bt:B, and so on (AA after Z). The same address gets the same token in every
# file of one dump (the table is $DIAG_DIR/.btmap, in RAM, 0600, removed with the secrets), so
# the lines of the Bluetooth daemon and of LIVI's core log can be tied to one phone. The token
# is its number in the order of appearance: no part of the address is kept, and a later dump
# starts afresh. Only for the files that need it (diag_put NAME "" bt); it runs before the
# general rules, and what it does not take (7 groups, IPv6) is masked as <addr> as before.
diag_btmask() {
	[ -d "$DIAG_DIR" ] || diag_init
	(umask 077; awk -v map="$DIAG_DIR/.btmap" '
	function tok(n,  s, r) {
		s = ""
		while (n > 0) { r = (n - 1) % 26; s = sprintf("%c", 65 + r) s; n = int((n - 1) / 26) }
		return "bt:" s
	}
	# before the match: a letter or digit, or the end of a longer chain of address groups (a group
	# "xx:" that does not belong to a word, as "mac:" does) is no start of an address; after it: a
	# letter or digit, or ":" and a hex digit. Such strings are left to the <addr> rule.
	function bad_before(o,  n, c) {
		n = length(o); if (n == 0) return 0
		c = substr(o, n, 1)
		if (c ~ /[0-9A-Za-z]/) return 1
		if (c == ":") {
			if (n >= 2 && substr(o, n - 1, 1) == ":") return 1
			if (n >= 3 && substr(o, n - 2, 2) ~ /^[0-9A-Fa-f][0-9A-Fa-f]$/ && (n == 3 || substr(o, n - 3, 1) !~ /[0-9A-Za-z]/)) return 1
		}
		return 0
	}
	function bad_after(p,  c) {
		c = substr(p, 1, 1)
		if (c ~ /[0-9A-Za-z]/) return 1
		return (c == ":" && substr(p, 2, 1) ~ /[0-9A-Fa-f]/)
	}
	# (no {5}: the awk of the unit or of the build image may lack interval expressions)
	BEGIN { hx = "[0-9A-Fa-f][0-9A-Fa-f]"; while ((getline l < map) > 0) seen[l] = ++cnt; close(map) }
	{
		out = ""; line = $0
		while (match(line, hx "[:_]" hx "[:_]" hx "[:_]" hx "[:_]" hx "[:_]" hx)) {
			pre = substr(line, 1, RSTART - 1); m = substr(line, RSTART, RLENGTH); post = substr(line, RSTART + RLENGTH)
			out = out pre
			if (bad_before(out) || bad_after(post)) {
				out = out substr(m, 1, 1); line = substr(m, 2) post; continue
			}
			key = toupper(m); gsub(/_/, ":", key)
			if (!(key in seen)) { seen[key] = ++cnt; print key >> map; close(map) }
			out = out tok(seen[key]); line = post
		}
		print out line
	}')
}

# diag_mask [livi] [bt]: stdin to stdout, secrets dropped, addresses masked (with bt: Bluetooth
# addresses are pseudonyms first, diag_btmask). Device names are masked in every file
# (diag_namemask: name:A, name:B ...).
diag_mask() {
	dg_re=$DIAG_DROP_KV_RE
	[ "${1:-}" = livi ] && dg_re=$DIAG_DROP_RE
	dg_bt=diag_namemask; [ "${2:-}" = bt ] && dg_bt=diag_btmask_all
	dg_sec=$DIAG_DIR/.secrets
	dg_ss=; [ -s "$DIAG_DIR/.ssid" ] && read -r dg_ss < "$DIAG_DIR/.ssid"
	if [ -s "$dg_sec" ]; then grep -a -v -F -f "$dg_sec"; else cat; fi |
		grep -a -v -i -E "$dg_re" | $dg_bt | sed -E "$DIAG_ID_RE; ${dg_ss:+s/$dg_ss/<ssid>/g; }$DIAG_ADDR_RE"
}

# diag_btmask_all: Bluetooth addresses, then device names.
diag_btmask_all() { diag_btmask | diag_namemask; }

# diag_namemask: stdin to stdout, the name of a remote device replaced by a stand-in (name:A for the
# first name seen in this dump, name:B for the next, ...; the same name is the same stand-in in every
# file, $DIAG_DIR/.namemap, RAM, 0600, removed with the secrets; nothing of the name is kept).
# Two ways, both by structure and not by a list of words:
#   1. the names the dump itself found ($DIAG_DIR/.names, from bluetoothctl in diag_btstate) are
#      replaced wherever they stand, longest first (a plain text search, no pattern);
#   2. lines whose format carries a name: BlueZ's "... uinput for NAME", the kernel's "input: NAME as
#      /devices/virtual/input/...", and "Name: NAME", "Name (complete): NAME", "Alias: NAME" (btmon,
#      bluetoothctl; the colon is followed by a space, so a stand-in is never taken for a label): what follows the label to the end of the line, or up to " as /devices".
# No {n} interval expressions: BusyBox awk and mawk may lack them.
diag_namemask() {
	[ -d "$DIAG_DIR" ] || diag_init
	(umask 077; awk -v map="$DIAG_DIR/.namemap" -v known="$DIAG_DIR/.names" '
	function tok(n,  s, r) {
		s = ""
		while (n > 0) { r = (n - 1) % 26; s = sprintf("%c", 65 + r) s; n = int((n - 1) / 26) }
		return "name:" s
	}
	function nid(nm) {
		if (!(nm in seen)) { seen[nm] = ++cnt; print nm >> map; close(map) }
		return tok(seen[nm])
	}
	function repl(line, nm,  out, p) {
		out = ""
		while ((p = index(line, nm)) > 0) { out = out substr(line, 1, p - 1) nid(nm); line = substr(line, p + length(nm)) }
		return out line
	}
	function done_already(nm) { return (nm == "" || index(nm, "name:") > 0 || index(nm, "<name>") > 0) }
	function after(line, re,  pre, nm) {
		if (!match(line, re)) return line
		pre = substr(line, 1, RSTART + RLENGTH - 1); nm = substr(line, RSTART + RLENGTH)
		sub(/[ \t\r]+$/, "", nm)
		if (done_already(nm)) return line
		return pre nid(nm)
	}
	BEGIN {
		while ((getline l < map) > 0) seen[l] = ++cnt; close(map)
		while ((getline l < known) > 0) if (length(l) >= 3) kn[++nk] = l; close(known)
		for (i = 1; i <= nk; i++) for (j = i + 1; j <= nk; j++) if (length(kn[j]) > length(kn[i])) { t = kn[i]; kn[i] = kn[j]; kn[j] = t }
	}
	{
		line = $0
		for (i = 1; i <= nk; i++) line = repl(line, kn[i])
		line = after(line, "uinput for ")
		line = after(line, "(^|[^A-Za-z0-9_])(Name|name|Alias)([ ][(](complete|short)[)])?: +")
		if (index(line, "/devices/virtual/input/") > 0 && match(line, "input: ")) {
			pre = substr(line, 1, RSTART + RLENGTH - 1); rest = substr(line, RSTART + RLENGTH)
			q = index(rest, " as /devices/")
			if (q > 0) { nm = substr(rest, 1, q - 1); if (!done_already(nm)) line = pre nid(nm) substr(rest, q) }
		}
		print line
	}')
}

# diag_btstate: the adapter state and the devices BlueZ knows, asked of bluetoothd once in the root
# (bluetoothctl one-shot commands, each bounded by DIAG_BTCTL's timeout; a daemon that does not
# answer ends the questions at the first one). Raw text into $DIAG_DIR/.btstate (names only in the
# last field, "Alias: NAME", which diag_put masks), the names into $DIAG_DIR/.names for diag_namemask.
diag_btstate() {
	dg_bs=$DIAG_DIR/.btstate
	(umask 077; : > "$dg_bs"; : > "$DIAG_DIR/.names")
	{
		echo "== bluetooth at uptime $(diag_up) s (adapter, then the devices BlueZ knows; paired=yes is a bond)"
		dg_sh=$($DIAG_BTCTL show 2>&1 < /dev/null); dg_rc=$?
		if [ "$dg_rc" != 0 ] || [ -z "$dg_sh" ]; then
			echo "bluetoothctl show: no answer (exit $dg_rc); the devices were not asked"
		else
			while IFS= read -r dg_l; do
				dg_l=${dg_l# }; dg_l=${dg_l#	}
				case $dg_l in
				Controller*) echo "controller ${dg_l#Controller }" ;;
				Powered:* | Discoverable:* | Pairable:* | Discovering:* | Connectable:*) echo "adapter $dg_l" ;;
				*"No default controller"*) echo "adapter: no default controller" ;;
				esac
			done <<DIAG_BT_EOF
$dg_sh
DIAG_BT_EOF
			dg_dv=$($DIAG_BTCTL devices 2>&1 < /dev/null); dg_rc=$?
			if [ "$dg_rc" != 0 ]; then echo "bluetoothctl devices: no answer (exit $dg_rc)"; dg_dv=; fi
			dg_c=0
			while read -r dg_k dg_a dg_nm; do
				[ "$dg_k" = Device ] && [ -n "$dg_a" ] || continue
				dg_c=$((dg_c + 1)); [ "$dg_c" -le "$DIAG_BTDEV_MAX" ] || { echo "(more devices not listed)"; break; }
				[ -z "$dg_nm" ] || printf '%s\n' "$dg_nm" >> "$DIAG_DIR/.names"
				dg_in=$($DIAG_BTCTL info "$dg_a" 2>&1 < /dev/null); dg_rc=$?
				if [ "$dg_rc" != 0 ]; then echo "device $dg_a: info gave no answer (exit $dg_rc)"; break; fi
				dg_p=? dg_b=? dg_t=? dg_cn=? dg_bl=? dg_al=
				while IFS= read -r dg_l; do
					dg_l=${dg_l# }; dg_l=${dg_l#	}
					case $dg_l in
					Paired:*) dg_p=${dg_l#*: } ;; Bonded:*) dg_b=${dg_l#*: } ;; Trusted:*) dg_t=${dg_l#*: } ;;
					Connected:*) dg_cn=${dg_l#*: } ;; Blocked:*) dg_bl=${dg_l#*: } ;;
					Alias:*) dg_al=${dg_l#*: } ;; Name:*) printf '%s\n' "${dg_l#*: }" >> "$DIAG_DIR/.names" ;;
					esac
				done <<DIAG_BT_EOF
$dg_in
DIAG_BT_EOF
				[ -z "$dg_al" ] || printf '%s\n' "$dg_al" >> "$DIAG_DIR/.names"
				echo "device $dg_a paired=$dg_p bonded=$dg_b trusted=$dg_t connected=$dg_cn blocked=$dg_bl Alias: ${dg_al:-$dg_nm}"
			done <<DIAG_BT_EOF
$dg_dv
DIAG_BT_EOF
			[ "$dg_c" != 0 ] || echo "no devices known to BlueZ"
		fi
	} >> "$dg_bs" 2>&1
	return 0
}

# diag_btmon_filter: btmon's text (btmon -r) on stdin, an ALLOW-LIST of it on stdout. Kept: the
# header line of each packet (direction, command or event name, handle numbers, length, time; no
# payload is on it), and a few indented status fields (Status, Reason, Handle, Role, Link type,
# Encryption, Capability, OOB data, Authentication, Address type, PSM, CID, Result, L2CAP, Channel
# and the opcode), each cut to its first words; Address keeps the address only. Everything else is
# dropped, whatever it says: link keys, long term keys, IRKs, PIN codes, passkeys, confirmation
# values, hashes and randomizers, names, advertising data, every payload and hex dump. A field not
# on the list is gone, so a label btmon words differently loses information but cannot leak.
# A kept value that holds 12 hex digits in a row is dropped as well. Addresses are masked
# afterwards by diag_put (bt:A ...).
diag_btmon_filter() {
	awk '
	BEGIN {
		hx = "[0-9A-Fa-f]"; hex12 = hx hx hx hx hx hx hx hx hx hx hx hx
		n = split("Status|Reason|Handle|Role|Link type|Encryption|Capability|OOB data|Authentication|Address type|PSM|Source CID|Destination CID|Result|L2CAP|Channel|Command opcode|Opcode|Num HCI command packets|Scan enable|Page timeout|Mode|Class", f, "|")
		for (i = 1; i <= n; i++) ok[f[i]] = 1
	}
	/^[<>@*] [A-Z]/ { print substr($0, 1, 160); next }
	/^= (New Index|Open Index|Close Index|Delete Index|Index Info|Note):/ { print substr($0, 1, 160); next }
	/^[ \t]+[A-Za-z][A-Za-z0-9 ]*: / {
		l = $0; sub(/^[ \t]+/, "", l)
		q = index(l, ": "); fld = substr(l, 1, q - 1); val = substr(l, q + 2)
		if (fld == "Address") { split(val, a, " "); if (a[1] ~ /^[0-9A-Fa-f:]+$/) print "        Address: " a[1]; next }
		if (!(fld in ok)) next
		if (val ~ hex12) next
		print "        " fld ": " substr(val, 1, 80)
	}'
}

# diag_btmon_text: the HCI trace rings of the root (/tmp/btmon-a.snoop, -b.snoop, oldest first) as
# filtered text. The raw files hold key material and never leave the unit.
diag_btmon_text() {
	for dg_f in $(ls -tr "$DIAG_ROOT"/tmp/btmon-?.snoop 2>/dev/null); do
		[ -s "$dg_f" ] || continue
		echo "# ${dg_f##*/}, oldest file first; allow-list filter (headers and status fields only)"
		$DIAG_BTMON -r "/tmp/${dg_f##*/}" 2>&1 < /dev/null | diag_btmon_filter
	done
}

# ---- the dump -------------------------------------------------------------------------
# diag_put NAME [livi] [bt] < text: one masked file in the RAM staging directory.
diag_put() { diag_mask "${2:-}" "${3:-}" > "$DIAG_DIR/out/$1"; }
diag_tail() { [ -f "$1" ] && tail -n "$2" "$1" 2>/dev/null; }
diag_tailc() { [ -f "$1" ] && tail -c "$2" "$1" 2>/dev/null; }
# diag_times: the start's timing record (in the root's /run; /run/p2000-boot-times links it)
diag_times() { diag_tail "$DIAG_ROOT/run/p2000-boot-times" 400 || diag_tail "$DIAG_RUN/p2000-boot-times" 400; }

# diag_cpu: where the CPU and the cold-start faults went since the boot (the
# CPU budget the summary lacked; one pass at dump time, nothing runs between).
# Clock ticks are 10 ms. Thread names (the kernel's 15-character comm) and
# numbers only; never a command line. majflt = a page read from storage (code
# of a binary or library not yet in the page cache).
diag_cpu() {
	dc_up=$(diag_up); dc_up=${dc_up%%.*}
	echo "== cpu since boot (/proc/stat: user nice system idle iowait irq softirq, ticks; uptime ${dc_up} s)"
	sed -n 's/^cpu  *//p' "$DIAG_PROC/stat" 2>/dev/null
	echo "== vmstat"
	grep -E '^(pgfault|pgmajfault|pgpgin|pgpgout|pswpin|pswpout|workingset_refault_file|pgsteal_kswapd|pgsteal_direct|allocstall_normal|compact_stall) ' "$DIAG_PROC/vmstat" 2>/dev/null
	for dc_p in cpu io memory; do
		[ -r "$DIAG_PROC/pressure/$dc_p" ] && { echo "== pressure $dc_p"; cat "$DIAG_PROC/pressure/$dc_p"; }
	done
	[ -d "$DIAG_DIR" ] || diag_init
	# per thread (task/*/stat), and per process (*/stat: its own time with its ended threads,
	# and its reaped children's, which is where the CPU of every program that has exited is)
	for dc_f in "$DIAG_PROC"/[0-9]*/stat "$DIAG_PROC"/[0-9]*/task/[0-9]*/stat; do
		read -r dc_l 2>/dev/null < "$dc_f" || continue
		echo "$dc_f $dc_l"
	done | awk -v up="$dc_up" '
	{
		n = split($1, a, "/"); tid = a[n - 1]; tgid = a[n - 3]
		line = $0; sub(/^[^ ]* /, "", line)
		q = index(line, " ("); s = substr(line, q + 2)
		if (!match(s, /\) [A-Za-z] /)) next
		comm = substr(s, 1, RSTART - 1)
		nf = split(substr(s, RSTART + RLENGTH), r, " ")
		if (nf < 12) next
		t = r[11] + r[12]
		if (a[n - 2] != "task") { if (nf >= 14) { own[tid] = t; kids[tid] = r[13] + r[14]; oname[tid] = comm }; next }
		if (tid == tgid) pname[tgid] = comm
		pt[tgid] += t; pmj[tgid] += r[9]; pmn[tgid] += r[7]
		tt[tid] = t; tmj[tid] = r[9]; tcomm[tid] = comm; tpid[tid] = tgid
	}
	END {
		d = up * 100; if (d < 1) d = 1
		for (g in pt) printf "P %09d %5.1f%% %d %d %d %s\n", pt[g], pt[g] * 100 / d, pt[g], pmj[g], pmn[g], (g in pname ? pname[g] : "?")
		for (i in tt) printf "T %09d %5.1f%% %d %d %s %s (%s)\n", tt[i], tt[i] * 100 / d, tt[i], tmj[i], i, tcomm[i], (tpid[i] in pname ? pname[tpid[i]] : "?")
		for (g in own) {
			e = own[g] - pt[g]; if (e < 0) e = 0
			live += pt[g]; ended += e; reaped += kids[g]
			if (e + kids[g] > 0) printf "C %09d %d %d %s %s\n", e + kids[g], kids[g], e, g, oname[g]
		}
		printf "S live threads %d, ended threads of live processes %d, reaped children %d\n", live, ended, reaped
	}' > "$DIAG_DIR/.cpu" 2>/dev/null
	echo "== processes by CPU (pct of the boot so far, ticks, major faults, minor faults, name)"
	grep '^P ' "$DIAG_DIR/.cpu" | sort -r | sed -n "1,${DIAG_TOP}s/^P [0-9]* //p"
	echo "== threads by CPU (pct, ticks, major faults, tid, name (process))"
	grep '^T ' "$DIAG_DIR/.cpu" | sort -r | sed -n "1,${DIAG_TOP}s/^T [0-9]* //p"
	# what no live thread shows: programs that have exited (in their parent's reaped children;
	# orphans in init's) and threads that have ended (ticks)
	echo "== cpu not in a live thread ($(sed -n 's/^S //p' "$DIAG_DIR/.cpu")); by process: reaped children, ended threads, pid, name"
	grep '^C ' "$DIAG_DIR/.cpu" | sort -r | sed -n "1,${DIAG_TOP}s/^C [0-9]* //p"
	rm -f "$DIAG_DIR/.cpu"
}

# diag_state: the state now (summary.txt). Names and states only.
diag_state() {
	echo "== uptime $(diag_up) s; $(uname -r 2>/dev/null)"
	echo "== root: $(cat "$DIAG_RUN/p2000-root.src" 2>/dev/null || echo none)"
	echo "== carry: $([ -d "$DIAG_CARRY" ] && echo present || echo absent); started: $([ -e "$DIAG_RUN/p2000-carry.started" ] && echo yes || echo no); net status: $(cat "$DIAG_RUN/p2000-net.status" 2>/dev/null || echo 'not finished'); flash carry: $(cat "$DIAG_RUN/p2000-carry.why" 2>/dev/null || echo ok)"
	# SSH (/bin/p2000-ssh's status: names and states only, no secret in it)
	echo "== ssh: $(grep -E '^(enabled|running|reason|saved|password|hostkey|available)=' "$DIAG_RUN/p2000-ssh/status" 2>/dev/null | tr '\n' ' ')"
	echo "== Wi-Fi watcher: $(cat "$DIAG_RUN/p2000-wifi.status" 2>/dev/null || echo 'no status')"
	echo "== update: $(cat "$DIAG_RUN/p2000-update.status" 2>/dev/null || echo none)"
	echo "== autostart status"; cat "$DIAG_RUN/p2000-autostart.status" 2>/dev/null
	echo "== boot times (uptime, who, step)"; diag_times
	echo "== wlan0"
	for dg_a in operstate carrier flags; do echo "$dg_a $(cat "$DIAG_SYS/class/net/wlan0/$dg_a" 2>/dev/null || echo -)"; done
	ifconfig wlan0 2>&1
	echo "== wireless"; cat /proc/net/wireless 2>/dev/null
	for dg_p in "$DIAG_SYS"/class/ieee80211/*; do [ -e "$dg_p" ] && echo "${dg_p##*/} -> $(readlink "$dg_p/device" 2>/dev/null)"; done
	echo "== usb devices (bus-port vendor:product driver)"
	for dg_d in "$DIAG_SYS"/bus/usb/devices/*; do
		[ -f "$dg_d/idVendor" ] || continue
		echo "${dg_d##*/} $(cat "$dg_d/idVendor"):$(cat "$dg_d/idProduct") $(cat "$dg_d/product" 2>/dev/null) -> $(readlink -f "$dg_d" 2>/dev/null | sed 's#.*/platform/##')"
	done
	for dg_i in "$DIAG_SYS"/bus/usb/devices/*:*; do
		[ -e "$dg_i" ] || continue
		dg_dr=$(readlink "$dg_i/driver" 2>/dev/null); echo "${dg_i##*/} class $(cat "$dg_i/bInterfaceClass" 2>/dev/null) driver ${dg_dr##*/}"
	done
	echo "== musb"; for dg_d in "$DIAG_SYS"/bus/platform/devices/musb-hdrc.*; do [ -e "$dg_d" ] && echo "${dg_d##*/} -> $(readlink -f "$dg_d" | sed 's#.*/platform/##') driver $(readlink "$dg_d/driver" 2>/dev/null | sed 's#.*/##')"; done
	echo "== processes"; ps 2>/dev/null
	echo "== sockets"; netstat -ln 2>/dev/null
	echo "== memory"; grep -E '^(MemTotal|MemFree|MemAvailable|Cached|Slab):' /proc/meminfo 2>/dev/null
	diag_cpu
	echo "== mounts"; cat /proc/mounts 2>/dev/null
	echo "== interrupts"; cat /proc/interrupts 2>/dev/null
}

# diag_flash: what was read from flash since the boot, in flash-reads.txt (one pass at dump time).
# The unit's reads of NAND: the disk counters of the mtd, ubi and ubiblock devices (sectors of
# 512 bytes), the paging counters (pgpgin is in KiB read from block devices), the MTD and UBI
# statistics the kernel offers, and the processes with the most major faults (a major fault is a
# page read from storage), and the NAND driver's own line (ark_nand_ro's stats parameter: ECC page
# reads, time spent, fast-timing pages, corrected bits, fallbacks). Device names, counters and
# process names only; no addresses or secrets.
# Every read is guarded: what the kernel lacks is left out.
diag_flash() {
	echo "== uptime $(diag_up) s"
	echo "== diskstats (major minor name reads merged sectors ms writes merged sectors ms ...)"
	grep -E ' (mtd|ubi|ubiblock)[0-9a-z_]*( |$)' "$DIAG_PROC/diskstats" 2>/dev/null
	read -r df_v 2>/dev/null < "$DIAG_SYS/module/ark_nand_ro/parameters/stats" && echo "== ark_nand_ro $df_v"
	echo "== vmstat"
	grep -E '^(pgpgin|pgpgout|pgfault|pgmajfault) ' "$DIAG_PROC/vmstat" 2>/dev/null
	for df_d in "$DIAG_SYS"/class/mtd/mtd6 "$DIAG_SYS"/class/ubi/ubi[0-9]* "$DIAG_SYS"/class/ubi/ubi[0-9]*_[0-9]*; do
		[ -d "$df_d" ] || continue
		echo "== ${df_d#$DIAG_SYS/}"
		for df_f in "$df_d"/*; do
			[ -f "$df_f" ] && [ -r "$df_f" ] || continue
			case ${df_f##*/} in uevent|dev|subsystem) continue;; esac
			read -r df_v 2>/dev/null < "$df_f" && echo "${df_f##*/} $df_v"
		done
	done
	diag_flash_summary
	echo "== processes by major faults (pid, name, majflt, utime, stime in ticks of 10 ms), top 25"
	for df_f in "$DIAG_PROC"/[0-9]*/stat; do
		read -r df_l 2>/dev/null < "$df_f" || continue
		echo "$df_l"
	done | awk '
	{
		q = index($0, " ("); if (!q) next
		pid = substr($0, 1, q - 1); s = substr($0, q + 2)
		if (!match(s, /\) [A-Za-z] /)) next
		comm = substr(s, 1, RSTART - 1)
		nf = split(substr(s, RSTART + RLENGTH), r, " ")
		if (nf < 12) next
		printf "%09d %s %s %d %d %d\n", r[9], pid, comm, r[9], r[11], r[12]
	}' 2>/dev/null | sort -r | sed -n '1,25s/^[0-9]* //p'
}

# diag_flash_summary: the re-read evidence in flash-reads.txt (research/flash-census-20261220.md): how
# much the NAND block device delivered, how much page cache there is, and whether pages were dropped and
# read again (workingset_refault_file counts a file page read back that had been evicted: the squashfs
# blocks are the same ones read twice), then the tunables of squashfs, the block device and the VM.
# Counters and sizes only; every read is guarded.
diag_flash_summary() {
	fs_sec=0 fs_ms=0 fs_rq=0
	if [ -r "$DIAG_PROC/diskstats" ]; then
		while read -r _ _ fs_n fs_r _ fs_s fs_m _; do
			case $fs_n in ubiblock*) fs_rq=$((fs_rq + fs_r)); fs_sec=$((fs_sec + fs_s)); fs_ms=$((fs_ms + fs_m)) ;; esac
		done < "$DIAG_PROC/diskstats"
	fi
	echo "== summary (computed at dump time, uptime $(diag_up) s)"
	echo "ubiblock read: $fs_rq requests, $fs_sec sectors of 512 bytes = $((fs_sec / 2048)).$((fs_sec % 2048 * 10 / 2048)) MiB, $fs_ms ms in the driver"
	fs_in=
	if [ -r "$DIAG_PROC/vmstat" ]; then
		while read -r fs_k fs_v; do
			case $fs_k in pgpgin) fs_in=$fs_v ;; esac
		done < "$DIAG_PROC/vmstat"
		[ -z "$fs_in" ] || echo "pgpgin: $fs_in KiB = $((fs_in / 1024)).$((fs_in % 1024 * 10 / 1024)) MiB read from all block devices since the boot"
		echo "== reclaim and re-read (vmstat: pgsteal and pgscan = pages taken back and looked at by reclaim; workingset_refault_file = file pages read again after they were evicted)"
		grep -E '^(pgsteal_[a-z]+|pgscan_[a-z]+|workingset_(refault|activate|restore)_file|workingset_nodereclaim|allocstall_[a-z]+|pgpgin|pgmajfault|pgrotated|pgactivate|pgdeactivate|pgrefill) ' "$DIAG_PROC/vmstat" 2>/dev/null
	fi
	echo "== page cache (meminfo, kB)"
	grep -E '^(MemTotal|MemFree|MemAvailable|Buffers|Cached|Mapped|Shmem|Active\(file\)|Inactive\(file\)|Active\(anon\)|Inactive\(anon\)):' "$DIAG_PROC/meminfo" 2>/dev/null
	echo "== tunables (read only)"
	for fs_f in "$DIAG_SYS"/module/squashfs/parameters/*; do
		[ -f "$fs_f" ] && [ -r "$fs_f" ] && { read -r fs_v < "$fs_f"; echo "squashfs ${fs_f##*/} ${fs_v:-}"; }
	done 2>/dev/null
	for fs_d in "$DIAG_SYS"/block/ubiblock*; do
		[ -d "$fs_d" ] || continue
		for fs_q in read_ahead_kb max_sectors_kb max_hw_sectors_kb nr_requests scheduler rotational logical_block_size physical_block_size; do
			[ -r "$fs_d/queue/$fs_q" ] && { read -r fs_v < "$fs_d/queue/$fs_q"; echo "${fs_d##*/} queue/$fs_q ${fs_v:-}"; }
		done
	done 2>/dev/null
	for fs_d in "$DIAG_SYS"/class/bdi/*; do
		[ -r "$fs_d/read_ahead_kb" ] && { read -r fs_v < "$fs_d/read_ahead_kb"; echo "bdi ${fs_d##*/} read_ahead_kb ${fs_v:-}"; }
	done 2>/dev/null
	for fs_q in vfs_cache_pressure swappiness page-cluster min_free_kbytes; do
		[ -r "$DIAG_PROC/sys/vm/$fs_q" ] && { read -r fs_v < "$DIAG_PROC/sys/vm/$fs_q"; echo "vm.$fs_q ${fs_v:-}"; }
	done 2>/dev/null
	grep -E ' squashfs ' "$DIAG_PROC/mounts" 2>/dev/null | sed 's/^/mount: /'
	return 0
}

# diag_revcam: the reverse camera driver (src/revcam, research/revcam-build-20261222.md): its
# status file (decoder, capture and display counters), the module's parameters, the autostart's
# revcam line and the driver's kernel log lines with their times (also in kmsg-now.txt, which the
# 128 KiB ring may have cut). Register values, counters and states only.
diag_revcam() {
	dg_r=$DIAG_SYS/devices/platform/p2000-revcam
	echo "== autostart: $(grep -E ' revcam(-stick)? ' "$DIAG_RUN/p2000-autostart.status" 2>/dev/null || echo 'no revcam line')"
	grep -E '^p2000-autostart: revcam' "$DIAG_LOGS/p2000-autostart.log" 2>/dev/null | tail -n 20
	echo "== parameters given: $(cat "$DIAG_RUN/p2000-revcam.args" 2>/dev/null || echo none)"
	for dg_c in "$DIAG_ROOT/var/lib/openp2000/revcam.conf" "$DIAG_ROOT/etc/openp2000/revcam.conf"; do
		[ -f "$dg_c" ] || continue
		echo "== ${dg_c#"$DIAG_ROOT"} (settings lines)"; grep -E '^[[:space:]]*REVCAM[A-Z0-9_]*=' "$dg_c" 2>/dev/null | head -n 20
	done
	if [ -r "$dg_r/status" ]; then
		echo "== showing $(cat "$dg_r/showing" 2>/dev/null)"
		echo "== status"; cat "$dg_r/status" 2>/dev/null
	else
		echo "== no p2000-revcam device"
	fi
	echo "== parameters"
	for dg_p in "$DIAG_SYS"/module/ark_revcam/parameters/*; do [ -r "$dg_p" ] && echo "${dg_p##*/}=$(cat "$dg_p" 2>/dev/null)"; done
	echo "== kernel log"; dmesg 2>/dev/null | grep -E 'revcam|i2c-gpio|i2c i2c-1'
}

# diag_taskdump: the CPU line, the CPU count and every thread's stat line ("PATH LINE"), for diag_audio.
diag_taskdump() {
	echo "STAT $(sed -n 's/^cpu  *//p' "$DIAG_PROC/stat" 2>/dev/null)"
	echo "NCPU $(grep -c '^cpu[0-9]' "$DIAG_PROC/stat" 2>/dev/null)"
	for dt_f in "$DIAG_PROC"/[0-9]*/task/[0-9]*/stat; do
		read -r dt_l 2>/dev/null < "$dt_f" || continue
		echo "$dt_f $dt_l"
	done
}

# diag_audio: what a choppy call or navigation prompt needs afterwards (audio.txt). Bounded: log tails of
# a few KiB, pw-top 3 passes (timeout 10 s, run beside the CPU sample), a CPU sample of DIAG_AUDIO_SLEEP
# (5 s), nothing else waits. Every part is guarded: a missing tool or file is left out. Thread names (the
# kernel's 15-character comm) and numbers only, never a command line. The caller masks the text.
diag_audio() {
	[ -d "$DIAG_DIR" ] || diag_init
	da_w1=$DIAG_DIR/.aw1; da_w2=$DIAG_DIR/.aw2; da_pw=$DIAG_DIR/.awpw; da_core=$DIAG_DIR/.awcore
	echo "== audio section at $(diag_up) s; sample window: $DIAG_AUDIO_SLEEP"
	# pw-top starts now and runs beside the CPU window
	: > "$da_pw"
	case $DIAG_PWTOP in *p2000-root*) command -v p2000-root > /dev/null 2>&1; da_ok=$? ;; *) da_ok=0 ;; esac
	if [ "$da_ok" = 0 ]; then
		$DIAG_PWTOP > "$da_pw" 2>&1 < /dev/null &
		da_pid=$!
	else
		echo "pw-top: p2000-root not available" > "$da_pw"; da_pid=
	fi
	for da_f in pipewire.log wireplumber.log pipewire-pulse.log; do
		echo "== /tmp/$da_f (last 60 lines)"; diag_tail "$DIAG_ROOT/tmp/$da_f" 60 | cut -c1-300
	done
	echo "== /run/user/0/openp2000-call-aec.log (last 60 lines)"
	diag_tail "$DIAG_ROOT/run/user/0/openp2000-call-aec.log" 60 | cut -c1-300
	# ALSA PCM state: the driver's xrun/underrun view of every open stream
	echo "== alsa pcm status, hw_params, sw_params"
	for da_d in "$DIAG_PROC"/asound/card*/pcm*/sub*; do
		[ -d "$da_d" ] || continue
		for da_f in status hw_params sw_params; do
			[ -r "$da_d/$da_f" ] && { echo "-- ${da_d#"$DIAG_PROC"/asound/}/$da_f"; head -c 2048 "$da_d/$da_f" 2>/dev/null; }
		done
	done
	# the first read of the window sample, then the scheduling table from it
	diag_taskdump > "$da_w1" 2>/dev/null
	echo "== scheduling of the audio threads (tid comm policy rtprio nice cpu-ticks (process)); policy 0 other 1 fifo 2 rr 3 batch 5 idle 6 deadline"
	awk -v re="$DIAG_AUDIO_RE" '
	/^(STAT|NCPU) / { next }
	{
		n = split($1, a, "/"); tid = a[n - 1]; tgid = a[n - 3]
		line = $0; sub(/^[^ ]* /, "", line)
		q = index(line, " ("); s = substr(line, q + 2)
		if (!match(s, /\) [A-Za-z] /)) next
		comm = substr(s, 1, RSTART - 1)
		nf = split(substr(s, RSTART + RLENGTH), r, " ")
		if (nf < 12) next
		if (tid == tgid) pn[tgid] = comm
		cm[tid] = comm; tp[tid] = tgid; tk[tid] = r[11] + r[12]
		ni[tid] = (nf >= 16 ? r[16] : "-"); rp[tid] = (nf >= 37 ? r[37] : "-"); po[tid] = (nf >= 38 ? r[38] : "-")
	}
	END {
		for (i in cm) {
			p = (tp[i] in pn ? pn[tp[i]] : "?")
			if (cm[i] ~ re || p ~ re) printf "%09d %s %s policy=%s rt_priority=%s nice=%s ticks=%d (%s)\n", tk[i], i, cm[i], po[i], rp[i], ni[i], tk[i], p
		}
	}' "$da_w1" 2>/dev/null | sort -r | head -n 80 | sed 's/^[0-9]* //'
	# the window: wait, read again, difference
	$DIAG_AUDIO_SLEEP > /dev/null 2>&1
	diag_taskdump > "$da_w2" 2>/dev/null
	echo "== cpu over the window (ticks of 10 ms; pct of one CPU; top $DIAG_AUDIO_TOP threads)"
	awk -v top="$DIAG_AUDIO_TOP" '
	FNR == 1 { pass++ }
	/^STAT / { for (i = 2; i <= NF; i++) { if (pass == 1) s1[i] = $i; else s2[i] = $i }; nst = NF; next }
	/^NCPU / { nc = $2; next }
	{
		n = split($1, a, "/"); tid = a[n - 1]; tgid = a[n - 3]
		line = $0; sub(/^[^ ]* /, "", line)
		q = index(line, " ("); s = substr(line, q + 2)
		if (!match(s, /\) [A-Za-z] /)) next
		comm = substr(s, 1, RSTART - 1)
		nf = split(substr(s, RSTART + RLENGTH), r, " ")
		if (nf < 12) next
		if (tid == tgid) pn[tgid] = comm
		if (pass == 1) t1[tid] = r[11] + r[12]; else { t2[tid] = r[11] + r[12]; cm[tid] = comm; tp[tid] = tgid }
	}
	END {
		tot = 0; m = (nst < 9 ? nst : 9)
		for (i = 2; i <= m; i++) { d[i] = s2[i] - s1[i]; tot += d[i] }
		if (tot < 1) tot = 1; if (nc < 1) nc = 1; wall = tot / nc
		printf "== total over %.0f ticks x %d cpu: user %.1f%% nice %.1f%% system %.1f%% idle %.1f%% iowait %.1f%% irq %.1f%% softirq %.1f%% steal %.1f%%\n", wall, nc, d[2] * 100 / tot, d[3] * 100 / tot, d[4] * 100 / tot, d[5] * 100 / tot, d[6] * 100 / tot, d[7] * 100 / tot, d[8] * 100 / tot, d[9] * 100 / tot
		for (i in t2) {
			dt = t2[i] - (i in t1 ? t1[i] : 0)
			if (dt > 0) printf "%09d %5.1f%% %d %s %s (%s)\n", dt, dt * 100 / wall, dt, i, cm[i], (tp[i] in pn ? pn[tp[i]] : "?")
		}
	}' "$da_w1" "$da_w2" 2>/dev/null | { read -r da_t; echo "$da_t" | sed 's/^== //'; sort -r | head -n "$DIAG_AUDIO_TOP" | sed 's/^[0-9]* //'; }
	rm -f "$da_w1" "$da_w2"
	echo "== pw-top (3 passes)"
	[ -n "$da_pid" ] && wait "$da_pid" 2>/dev/null
	tr -d '\033' < "$da_pw" 2>/dev/null | head -n 120 | cut -c1-200
	rm -f "$da_pw"
	echo "== softirqs"; head -n 20 "$DIAG_PROC/softirqs" 2>/dev/null
	echo "== udp counters (/proc/net/snmp)"; grep '^Udp:' "$DIAG_PROC/net/snmp" 2>/dev/null
	echo "== udp sockets: count, total drops, sockets with drops (local port hex, rx queue hex, drops)"
	awk 'NR > 1 { n++; dr += $NF; if ($NF > 0) { split($2, l, ":"); split($5, q, ":"); lst = lst "port " l[2] " rxq " q[2] " drops " $NF "\n" } }
		END { printf "sockets %d, drops %d\n%s", n, dr, lst }' "$DIAG_PROC/net/udp" 2>/dev/null
	# Wi-Fi stations: the signal, retries, failures and rates only; addresses become sta1, sta2
	echo "== wifi stations"
	da_iw=${DIAG_IW#timeout * }; da_iw=${da_iw%% *}
	if command -v "$da_iw" > /dev/null 2>&1; then
		$DIAG_IW dev 2>/dev/null | awk '$1 == "Interface" { print $2 }' | while read -r da_i; do
			echo "-- interface $da_i"
			$DIAG_IW dev "$da_i" station dump 2>/dev/null | awk '
				$1 == "Station" { k++; print "sta" k; next }
				/^[ \t]*(signal|signal avg|tx retries|tx failed|tx bitrate|rx bitrate|inactive time|tx packets|rx packets|rx drop misc|beacon signal avg):/ { sub(/^[ \t]+/, ""); print "  " $0 }'
		done
	else
		echo "iw not available"
	fi
	# LIVI's core log: the late/dropped/lost lines of the call path, counted over what the dump keeps
	{ diag_tailc "$DIAG_ROOT/tmp/livi-core.log.1" 524288; diag_tailc "$DIAG_ROOT/tmp/livi-core.log" 1048576; } > "$da_core" 2>/dev/null
	echo "== livi-core.log counts (previous generation and current, as dumped)"
	for da_p in 'late, dropped' 'capture lost' 'audioType=telephony'; do
		echo "$da_p: $(grep -a -c -F -- "$da_p" "$da_core" 2>/dev/null)"
	done
	echo "xrun/underrun: $(grep -a -c -i -E 'xrun|underrun' "$da_core" 2>/dev/null)"
	echo "== livi-core.log: last 20 matching lines"
	grep -a -i -E 'late, dropped|capture lost|audioType=telephony|xrun|underrun' "$da_core" 2>/dev/null | tail -n 20 | cut -c1-300
	rm -f "$da_core"
	return 0
}

# diag_save DIR: everything into DIR (made here), done.txt last. Sets diag_files.
diag_save() {
	dg_d=$1
	[ -d "$DIAG_DIR" ] || diag_init
	rm -rf "$DIAG_DIR/out"; mkdir -m 700 "$DIAG_DIR/out" || return 1
	diag_secrets
	: > "$DIAG_DIR/.btmap"	# a new dump numbers the Bluetooth addresses and device names afresh
	: > "$DIAG_DIR/.namemap"
	diag_btstate
	dg_o=$DIAG_DIR/out
	diag_state 2>&1 | diag_put summary.txt
	{ cat "$DIAG_DIR/events.log.1" "$DIAG_DIR/events.log"; } 2>/dev/null | diag_put events.log
	for dg_s in "$DIAG_DIR"/kmsg-*.txt; do [ -f "$dg_s" ] && diag_put "${dg_s##*/}" < "$dg_s"; done
	dmesg 2>/dev/null | diag_put kmsg-now.txt
	dmesg 2>/dev/null | grep 'p2000-coldboot' | diag_put coldboot.txt
	diag_revcam 2>&1 | diag_put revcam.txt
	# a call's audio path; a Bluetooth address in a PipeWire node name (aa_bb_cc_dd_ee_ff) is masked first
	diag_audio 2>&1 | sed -E 's/[0-9A-Fa-f]{2}(_[0-9A-Fa-f]{2}){5}/<btaddr>/g' | diag_put audio.txt livi bt
	diag_tail "$DIAG_LOGS/net.log" 300 | diag_put net.log
	diag_tail "$DIAG_LOGS/hostapd.log" 400 | diag_put hostapd.log
	diag_tail "$DIAG_LOGS/dropbear.log" 200 | diag_put dropbear.log
	diag_tail "$DIAG_LOGS/p2000-autostart.log" 400 | diag_put autostart.log
	diag_times | diag_put boot-times.txt
	diag_flash 2>&1 | diag_put flash-reads.txt
	diag_tail "$DIAG_LOGS/mcu.log" 200 | diag_put mcu.log
	diag_tail "$DIAG_TMPROOT/openp2000-ui/log" 400 | diag_put ui.log livi
	# only after a crash: the log of the first one (the keeper, p2000-autostart-nand)
	[ ! -f "$DIAG_TMPROOT/openp2000-ui/log.crash" ] || diag_tail "$DIAG_TMPROOT/openp2000-ui/log.crash" 400 | diag_put ui-crash.log livi
	[ ! -f "$DIAG_ROOT/tmp/livi-core.log.crash" ] || diag_tail "$DIAG_ROOT/tmp/livi-core.log.crash" 400 | diag_put livi-core-crash.log livi bt
	# the whole core log and the previous generation (up to 1.5 MiB): the helper's [bt] lines are in it
	{ diag_tailc "$DIAG_ROOT/tmp/livi-core.log.1" 524288; diag_tailc "$DIAG_ROOT/tmp/livi-core.log" 1048576; } | diag_put livi-core.log livi bt
	# bluetoothd's own output (openp2000-services start bt: bluetoothd -n, stdout and stderr into
	# /tmp/bluetoothd.log in the root's RAM; without a debug flag it holds its start line and its
	# warnings and errors). Addresses are pseudonyms (bt:A ...), the same as in livi-core.log.
	# Each line has its uptime in front (openp2000-services btstamp). The log is kept in three chunks
	# of at most 256 KiB: the head (.0), the previous one (.1) and the current one; all are dumped.
	# Device names are masked (name:A), see diag_namemask.
	{ diag_tailc "$DIAG_ROOT/tmp/bluetoothd.log.0" 262144; diag_tailc "$DIAG_ROOT/tmp/bluetoothd.log.1" 262144; diag_tailc "$DIAG_ROOT/tmp/bluetoothd.log" 262144; } | diag_put bluetoothd.log "" bt
	# adapter state and the known devices (stand-ins only), and the HCI trace as filtered text
	diag_put bluetooth.txt "" bt < "$DIAG_DIR/.btstate"
	diag_btmon_text | tail -c "$DIAG_BTMON_TEXT" | diag_put btmon.txt "" bt
	diag_tail "$DIAG_ROOT/tmp/openp2000-keys.log" 200 | diag_put openp2000-keys.log livi
	# the media host's own log (livi-gst-host; LIVI makes it new at each host start): [arkfb] lines, and
	# the [vstats] video smoothness lines (a first-picture line per start with the uptime, a summary
	# at most every 10 s while pictures flow, 600 per host process at most) in video-stats.txt whole,
	# so that a long drive's summaries do not push the first-picture line out of the tail
	dg_h=$DIAG_ROOT/root/.config/LIVI/log/output.log
	diag_tail "$dg_h" 300 | diag_put output.log livi
	{ [ -f "$dg_h" ] && grep -a -h '\[vstats\]' "$dg_h" 2>/dev/null | tail -n 700; true; } | diag_put video-stats.txt livi
	# the boot history and the records of earlier failed boots (bootlog.sh;
	# masked when they were written, and once more here)
	diag_tail "$DIAG_LOGS/hostapd-watch.log" 100 | diag_put hostapd-watch.log
	if type bl_show > /dev/null 2>&1; then bl_show 2>/dev/null | diag_put bootlog.txt; fi
	diag_secrets_drop
	echo "P2000 diagnostic record (RAM, masked: no addresses, no secrets). research/wifi-recovery-and-diag.md" > "$dg_o/README.txt"
	# the media host's GStreamer plugin registry, as the unit made it (HOME=/root, no GST_REGISTRY: the
	# RAM overlay's root/.cache/gstreamer-1.0/registry.<cpu>.bin, ~170 KB), byte for byte and NOT masked:
	# it is a binary of plugin file names, sizes, times and feature names (research/hostready-20261218.md,
	# the unit-made registry build mode); it holds no address, name or serial. Only if there is one, and
	# at most 1 MiB. The README gets its size and SHA-256.
	dg_r=
	for dg_f in "$DIAG_ROOT"/root/.cache/gstreamer-1.0/registry.*.bin; do [ -f "$dg_f" ] && { dg_r=$dg_f; break; }; done
	if [ -n "$dg_r" ]; then
		dg_n=$(wc -c < "$dg_r" 2>/dev/null); dg_n=$((dg_n + 0))
		if [ "$dg_n" -gt 0 ] && [ "$dg_n" -le 1048576 ] && cp "$dg_r" "$dg_o/gst-registry.bin"; then
			dg_x=$(sha256sum < "$dg_o/gst-registry.bin" 2>/dev/null | cut -c1-64)
			echo "gst-registry.bin: GStreamer plugin registry (${dg_r##*/}), $dg_n bytes, sha256 ${dg_x:-n/a}; binary copy, not masked" >> "$dg_o/README.txt"
		fi
	fi
	mkdir -p "$dg_d" || { rm -rf "$dg_o"; return 1; }
	diag_files=0
	for dg_f in "$dg_o"/*; do
		cp "$dg_f" "$dg_d/${dg_f##*/}" && diag_files=$((diag_files + 1))
	done
	sync
	echo "saved at $(diag_up) s, $diag_files files" > "$dg_d/done.txt"
	sync
	rm -rf "$dg_o"
	return 0
}

# ---- hot plug (init's main loop) ------------------------------------------------------
# diag_quiet_sleep S: init's quiet pause, polled every DIAG_POLL_S for a stick
# plugged in (none mounted, a USB disk appeared) or the mounted one pulled
# (diag_gone). Returns early on either.
diag_blk() { [ -b "$1" ]; }
# (usb-media.sh, sourced later, replaces both: drives init leaves alone; a drive's key)
stick_is_passed() { return 1; }
stick_key() { sk=; }
diag_quiet_sleep() {
	dg_t=0
	while [ "$dg_t" -lt "$1" ]; do
		sleep "$DIAG_POLL_S"
		dg_t=$((dg_t + DIAG_POLL_S))
		if [ -z "$dir" ]; then
			for dg_b in "$DIAG_DEV"/sd[a-z]*; do diag_blk "$dg_b" && ! stick_is_passed "$dg_b" && return 0; done
		elif diag_gone; then
			return 0
		fi
	done
	return 0
}

# diag_gone: the stick mounted at /mnt is not in the unit any more and the
# root does not come from it: unmount (lazily: the device is gone) and forget
# it, so the next stick is mounted and gets a dump. Returns 0 if it did.
diag_gone() {
	[ -n "$dir" ] && [ "${root_src:-}" = nand ] || return 1
	# (the key: another stick, or the same one again, may have the name already)
	stick_key "${dev:-}"
	[ -e "$DIAG_SYS/block/$disk" ] && [ "$sk" = "${dev_key:-$sk}" ] && return 1
	umount -l "$DIAG_MNT" 2>/dev/null
	say "stick ${dev:-?} removed; the next stick gets the diagnostic record"
	diag_note "init: stick ${dev:-?} removed"
	dir= dev= hot= logs_pending=
	return 0
}

# diag_revcam_stick: a p2000-revcam.conf on a stick plugged in while the unit runs (the
# start reads only a stick that was in at power-on): copied to RAM first (the stick may be
# pulled), then "p2000-autostart revcam-stick FILE" in the background keeps it for the next
# starts and loads the camera driver again with it once reverse is off.
DIAG_REVCAM_COPY=${DIAG_REVCAM_COPY:-$DIAG_RUN/p2000-revcam.stick}
DIAG_AUTOSTART=${DIAG_AUTOSTART:-p2000-autostart}
diag_revcam_stick() {
	[ -f "$DIAG_MNT/p2000-revcam.conf" ] || return 0
	if ! cp "$DIAG_MNT/p2000-revcam.conf" "$DIAG_REVCAM_COPY" 2>/dev/null; then
		diag_note "init: p2000-revcam.conf on the stick could not be read"; return 0
	fi
	diag_note "init: p2000-revcam.conf on the stick: kept and applied (status line revcam-stick)"
	("$DIAG_AUTOSTART" revcam-stick "$DIAG_REVCAM_COPY" >> "$DIAG_LOGS/p2000-autostart.log" 2>&1 < /dev/null &)
	return 0
}

# diag_hot_save: the dump for a stick plugged in after the root is in use;
# then the stick is remounted read-only (safe to pull) and stays mounted
# until it is pulled (p2000-state save still finds it). With p2000-diag.on
# on that stick it stays writable for the kernel log follower.
diag_hot_save() {
	diag_note "init: stick $dev plugged in; saving the record to p2000-diag/${dir##*/}"
	diag_revcam_stick
	if [ "$(stick_state)" != running ]; then
		say "diag: stick not running, record not saved"; return 0
	fi
	# without -o sync for the copy (about 1 MB; sync and done.txt end it), unless
	# p2000-diag.on's kernel log follower writes to this stick too
	# A stick that was in the unit at power-on is found about 21 s after it, while the phone
	# sets its CarPlay session up: the save then took the CPU from that (2026-12-18: an
	# audio stream got no answer in time) and the record ended before the first picture.
	# So not before DIAG_HOT_MIN_S of uptime; a stick pulled meanwhile ends the wait.
	while dg_w=$(diag_up) && [ "${dg_w%%.*}" -lt "${DIAG_HOT_MIN_S:-45}" ] 2>/dev/null; do
		[ -e "$DIAG_SYS/block/$disk" ] || break
		sleep 1
	done
	[ "${diag:-0}" = 1 ] || mount -o remount,async "$dev" "$DIAG_MNT" 2>/dev/null
	if diag_save "$dir"; then
		dg_msg="record saved to $dev p2000-diag/${dir##*/} ($diag_files files) at $(diag_up) s"
	else
		dg_msg="saving the record to $dev FAILED at $(diag_up) s"
	fi
	if [ "${diag:-0}" = 1 ]; then dg_msg="$dg_msg; stick kept writable (p2000-diag.on: kernel log follows)"
	elif mount -o remount,ro "$dev" "$DIAG_MNT" 2>/dev/null; then dg_msg="$dg_msg; stick read-only now, safe to remove"
	else dg_msg="$dg_msg; stick still writable (remount refused)"; fi
	echo "$dg_msg" > "$DIAG_STATUS"
	diag_note "init: $dg_msg"
	say "diag: $dg_msg"
	echo "p2000 diag: $dg_msg"
	return 0
}
