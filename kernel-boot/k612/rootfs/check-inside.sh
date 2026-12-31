#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# check-inside.sh - runs inside the armhf root (see check-image.sh).
# Exit status is the number of failed checks.
fail=0
ok() { echo "ok    $*"; }
bad() { echo "FAIL  $*"; fail=$((fail + 1)); }
export GST_REGISTRY=/tmp/gst-registry.bin HOME=/tmp
# What the NAND root leaves out on purpose (rootfs-nand/trim-nand.list): elements and tools the
# stick root has. In the NAND root they must be absent, in the stick root present.
NAND_OUT=
grep -qs '^variant=nand$' /etc/p2000-root-nand && NAND_OUT=" souphttpsrc hlsdemux2 tsdemux waylandsink kmssink udevadm "
nand_out() { case $NAND_OUT in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

echo "== scan time, empty registry (emulated: compare ratios only)"
rm -f "$GST_REGISTRY"
ms() { echo $(( $(date +%s%N) / 1000000 )); }
start=$(ms)
gst-inspect-1.0 --version | head -1
echo "first-run gst-inspect-1.0 --version: $(( $(ms) - start )) ms"
rm -f "$GST_REGISTRY"; start=$(ms)
gst-inspect-1.0 fakesink >/dev/null
echo "first-run gst-inspect-1.0 fakesink (forces the registry scan): $(( $(ms) - start )) ms"
start=$(ms); gst-inspect-1.0 fakesink >/dev/null; echo "second run (registry cached): $(( $(ms) - start )) ms"

echo "== allow-listed elements"
# element names LIVI instantiates or parses on Linux (see research/rootfs-gstreamer-trim.md)
for e in appsrc appsink fdsink fdsrc filesink filesrc queue queue2 capsfilter tee fakesink identity typefind \
	clocksync multiqueue h264parse videoconvert videoscale videorate videoflip jpegdec v4l2src \
	audioconvert audioresample audiorate volume audiomixer audiomixmatrix audiotestsrc videotestsrc \
	pulsesink pulsesrc alsasink alsasrc pipewiresrc pipewiresink opusdec opusenc opusparse \
	rtpopusdepay rtpopuspay rtpmp4gdepay rtpjitterbuffer aacparse faad \
	playbin3 playbin decodebin3 uridecodebin3 souphttpsrc hlsdemux2 qtdemux tsdemux id3demux \
	oggdemux vorbisdec wavparse aiffparse matroskademux avidemux apedemux flacparse mpegaudioparse \
	waylandsink kmssink autoaudiosink; do
	if nand_out "$e"; then
		gst-inspect-1.0 "$e" >/dev/null 2>&1 && bad "element $e in the NAND root (trim-nand.list leaves it out)" || ok "element $e left out of the NAND root"
	else
		gst-inspect-1.0 "$e" >/dev/null 2>&1 && ok "element $e" || bad "element $e missing"
	fi
done
gst-inspect-1.0 v4l2codecs | sed -n '1,12p;/features/p'
echo "(v4l2slh264dec registers only when a /dev/media* device exists: not checkable here)"

echo "== HEVC"
if gst-inspect-1.0 | grep -i -E '265|hevc'; then
	echo "(lines above: parsers/payloaders/typefinders only? decoders listed here would be a FAIL)"
	gst-inspect-1.0 | grep -i -E '265|hevc' | grep -i -E 'dec|decoder' && bad "an H.265 decoder is present" || ok "no H.265 decoder element"
else
	ok "no 265/hevc element at all"
fi
# the slim FFmpeg's (ffmpeg-slim/) audio decoders are allowed
gst-inspect-1.0 | grep -v '^typefindfunctions:' | grep -i -E 'avdec|libde265|openh264|x265|nvh26|vah26' | grep -v -E '^libav: +avdec_(aac|aac_fixed|alac|flac|mp3float):' \
	&& bad "software or other video decoder present" || ok "no avdec(video)/de265/openh264/x265/nv/va"
# whatever its name: an element that says it is a video decoder may only be jpegdec or the hardware's (v4l2...)
vdec=
for e in $(gst-inspect-1.0 | sed -n 's/^[a-z0-9]*:  *\([A-Za-z0-9_]*dec[A-Za-z0-9_]*\): .*/\1/p'); do
	case $e in jpegdec | v4l2*) continue ;; esac
	gst-inspect-1.0 "$e" 2>/dev/null | grep -q -E '^ +Klass +.*Decoder.*Video|^ +Klass +.*Video.*Decoder' && vdec="$vdec $e"
done
[ -z "$vdec" ] && ok "no software video decoder of any kind (H.264, VP9, MPEG-4, ...)" || bad "software video decoder:$vdec"

echo "== slim FFmpeg audio decoders (optional, ffmpeg-slim/)"
if [ -e /usr/lib/*-linux-gnu*/gstreamer-1.0/libgstlibav.so ]; then
	gst-inspect-1.0 avdec_aac >/dev/null 2>&1 && ok "element avdec_aac" || bad "element avdec_aac missing (libgstlibav.so present but the plugin does not load)"
	gst-inspect-1.0 avdec_aac_fixed >/dev/null 2>&1 && ok "element avdec_aac_fixed" || bad "element avdec_aac_fixed missing"
	for e in avdec_alac avdec_flac avdec_mp3float; do gst-inspect-1.0 $e >/dev/null 2>&1 && ok "element $e" || bad "element $e missing"; done
	# only these audio decoders may register, plus the two libavfilter-based video elements gst-libav always registers
	# (avdeinterlace, avvideocompare: harmless, unused; no codec, demuxer or muxer)
	extra=$(gst-inspect-1.0 libav 2>/dev/null | sed -n 's/^  \([a-z0-9_]*\): .*/\1/p' | grep -v -E '^(avdec_aac|avdec_aac_fixed|avdec_alac|avdec_flac|avdec_mp3float|avdeinterlace|avvideocompare)$' || true)
	[ -z "$extra" ] && ok "libav plugin registers only the five audio decoders (and avdeinterlace/avvideocompare)" || bad "libav plugin registers more: $(echo $extra)"
	# the libav* libraries must be the slim ones: no codec but those may be compiled in
	ls -l /usr/lib/*-linux-gnu*/libav*.so.* | sed 's/^/      /'
	n=$(cat /usr/lib/*-linux-gnu*/libavcodec.so.*.*.* | wc -c)
	[ "$n" -lt 2000000 ] && ok "libavcodec is slim ($n bytes)" || bad "libavcodec is $n bytes: not the slim build"
	# decode a 2 s sample (AAC-LC 48 kHz stereo, ADTS; made on the host with FFmpeg's encoder) with both decoders:
	# the PCM lengths must agree (faad and avdec_aac differ in priming by at most a few frames)
	SMP=/chk/ffmpeg-slim/aac-sample.aac
	if [ -f "$SMP" ]; then
		for d in faad avdec_aac avdec_aac_fixed; do
			n=$(gst-launch-1.0 -q filesrc location=$SMP ! aacparse ! $d ! audioconvert ! audio/x-raw,format=S16LE,rate=48000,channels=2 ! fdsink fd=1 2>/dev/null | wc -c)
			echo "      $d: $n bytes of S16LE 48 kHz stereo"
			eval "n_$d=$n"
		done
		[ "$n_avdec_aac" -gt 380000 ] && ok "aacparse ! avdec_aac ! audioconvert decodes the sample" || bad "avdec_aac decoded only $n_avdec_aac bytes"
		d=$((n_avdec_aac - n_faad)); [ "${d#-}" -le 16384 ] && ok "avdec_aac and faad agree on the length (difference $d bytes)" || bad "avdec_aac and faad lengths differ by $d bytes"
		[ "$n_avdec_aac_fixed" -gt 380000 ] && ok "avdec_aac_fixed decodes the sample" || bad "avdec_aac_fixed decoded only $n_avdec_aac_fixed bytes"
		# the same through the raw-AAC caps LIVI gets from rtpmp4gdepay (aacparse builds codec_data)
		n=$(gst-launch-1.0 -q filesrc location=$SMP ! aacparse ! audio/mpeg,stream-format=raw ! avdec_aac ! audioconvert ! audio/x-raw,format=S16LE,rate=48000,channels=2 ! fdsink fd=1 2>/dev/null | wc -c)
		[ "$n" -gt 380000 ] && ok "raw AAC with codec_data ! avdec_aac decodes the sample" || bad "raw AAC with codec_data through avdec_aac: $n bytes"
	else
		bad "sample $SMP missing"
	fi
else
	echo "(libgstlibav.so not in this image: AAC_FFMPEG was off; faad stays the only AAC decoder; no MP3, FLAC or ALAC)"
fi

echo "== music and video files (media-samples/, played as LIVI plays them: playbin3)"
# media FILE SECONDS TITLE [COVER]: all of the file's sound comes out (S16LE 48 kHz stereo is 192000 B/s),
# the title is read as UTF-8, the cover picture is found
MS=/chk/media-samples
media() {
	n=$(timeout 120 gst-launch-1.0 -q playbin3 uri=file://$MS/$1 flags=0x2 audio-sink="audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=2 ! filesink location=/tmp/m.pcm" >/tmp/m.log 2>&1; wc -c < /tmp/m.pcm 2>/dev/null || echo 0)
	loud=$(tail -c 96000 /tmp/m.pcm 2>/dev/null | od -An -v -t u2 | tr -s ' ' '\n' | sort -u | wc -l)
	rm -f /tmp/m.pcm
	[ "$n" -gt $(($2 * 192000 - 40000)) ] && [ "$n" -lt $(($2 * 192000 + 40000)) ] && [ "$loud" -gt 100 ] &&
		ok "$1: $n bytes of sound" || bad "$1: $n bytes of sound ($loud values) for $2 s: $(tail -n 2 /tmp/m.log | tr '\n' ' ')"
	[ -n "${3:-}" ] || return 0
	CHARSET=UTF-8 LC_ALL=C.UTF-8 timeout 120 gst-launch-1.0 -t playbin3 uri=file://$MS/$1 flags=0x2 audio-sink=fakesink >/tmp/m.log 2>&1
	grep -q "title: $3\$" /tmp/m.log && ok "$1: title $3" || bad "$1: title: $(grep -i title /tmp/m.log | head -n 1)"
	[ -z "${4:-}" ] || { grep -q -E '^ *(image|preview image): ' /tmp/m.log && ok "$1: cover picture" || bad "$1: no cover picture"; }
}
if [ -d "$MS" ] && [ -e /usr/lib/*-linux-gnu*/gstreamer-1.0/libgstlibav.so ]; then
	media s.mp3 2 Tön cover; media s.flac 2 Tön cover; media s-aac.m4a 2 Tön cover; media s-alac.m4a 2 Tön cover
	media s.ogg 2 Tön; media s.opus 2 Tön; media s.wav 2; media s.aiff 2
	for f in v.mp4 v.mov v.mkv v.avi v.webm; do media $f 2; done
	# the picture up to the hardware decoder's door: H.264 in the form v4l2slh264dec takes
	for f in v.mp4:qtdemux v.mov:qtdemux v.mkv:matroskademux v.avi:avidemux; do
		n=$(timeout 60 gst-launch-1.0 -q filesrc location=$MS/${f%:*} ! ${f#*:} ! h264parse ! video/x-h264,stream-format=byte-stream,alignment=au ! fdsink fd=1 2>/dev/null | wc -c)
		[ "$n" -gt 2000 ] && ok "${f%:*}: H.264 picture data through h264parse ($n bytes)" || bad "${f%:*}: $n bytes of H.264"
	done
else
	bad "media samples or the slim FFmpeg missing: music files not checked"
fi

echo "== pipelines"
gst-launch-1.0 -q audiotestsrc num-buffers=50 ! audioconvert ! audioresample ! opusenc ! opusdec ! fakesink && ok "opus round trip" || bad "opus round trip"
gst-launch-1.0 -q audiotestsrc num-buffers=50 ! audioconvert ! audioresample ! opusenc ! rtpopuspay ! rtpjitterbuffer ! rtpopusdepay ! opusdec ! audioconvert ! clocksync sync=false ! volume ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=2 ! queue ! fakesink \
	&& ok "LIVI Opus downlink chain (rtp)" || bad "LIVI Opus downlink chain"
gst-launch-1.0 -q videotestsrc num-buffers=5 ! videoconvert ! videoscale ! video/x-raw,width=320,height=240 ! capsfilter caps=video/x-raw ! tee ! queue ! fakesink && ok "video raw path" || bad "video raw path"
# parse-only: the exact decode-test pipeline up to the decoder; the decoder itself needs the Hantro device
for d in "h264parse ! v4l2slh264dec ! videoconvert ! video/x-raw,format=NV12 ! fdsink fd=3"; do
	gst-launch-1.0 -q filesrc location=/dev/null ! $d 2>&1 | grep -q 'no element "v4l2slh264dec"' && ok "decode-test pipeline parses to the decoder (decoder absent without hardware, as expected)" || bad "unexpected result for decode-test pipeline"
done

echo "== tools"
for c in "bluetoothd --version" "bluetoothctl --version" "btmgmt -v" "pipewire --version" "pipewire-pulse --version" \
	"wireplumber --version" "pactl --version" "v4l2-ctl --version" "media-ctl --version" "i2cdetect -V" "dbus-daemon --version" \
	"aplay --version" "arecord --version" "amixer --version" "udevadm --version" "kmod --version" "ip -V" "ps --version" "strace -V"; do
	if nand_out "${c%% *}"; then
		command -v "${c%% *}" >/dev/null && bad "${c%% *} in the NAND root (trim-nand.list leaves it out)" || ok "${c%% *} left out of the NAND root"
	else
		$c >/dev/null 2>&1 && ok "$c" || bad "$c"
	fi
done

echo "== unresolved dependencies (ldd over every ELF file)"
# has_interp FILE: it names a program interpreter (PT_INTERP, 3). A static program has none and
# nothing to resolve; ldd's "ld.so --verify" crashes on openp2000-ui under qemu, or never returns.
has_interp() {
	set -- "$1" $(od -An -tu4 -j28 -N4 "$1") $(od -An -tu2 -j42 -N4 "$1")	# e_phoff, e_phentsize, e_phnum (ELF32)
	[ $# = 4 ] && od -An -v -tu4 -j"$2" -N$(($3 * $4)) "$1" |
		awk -v size=$(($3 / 4)) '{ for (i = 1; i <= NF; i++) if (n++ % size == 0 && $i == 3) found = 1 } END { exit !found }'
}
: > /tmp/ldd.static
find /usr /opt -type f \( -perm /111 -o -name '*.so*' \) 2>/dev/null | while read -r f; do
	[ "$(head -c4 "$f" 2>/dev/null | od -An -c | tr -d ' ')" = '177ELF' ] || continue
	# a library has no interpreter either, but may miss others: only programs are skipped
	case ${f##*/} in *.so | *.so.*) ;; *) has_interp "$f" || { echo "$f" >> /tmp/ldd.static; continue; } ;; esac
	ldd "$f" 2>&1 | grep -q 'not found' && echo "NOTFOUND $f: $(ldd "$f" 2>&1 | grep 'not found' | tr -d '\t' | tr '\n' ' ')"
done > /tmp/ldd.out
# ldd cannot see these two (private systemd lib via RUNPATH, libcaca's optional GL driver); identical in the untrimmed image
grep -v -E 'systemd/libsystemd-core-257.so|caca/libgl_plugin' /tmp/ldd.out > /tmp/ldd.real || true
if [ -s /tmp/ldd.real ]; then cat /tmp/ldd.real; bad "unresolved dependencies"; else ok "no 'not found' in ldd of any ELF"; fi
echo "static programs, nothing to resolve: $(tr '\n' ' ' < /tmp/ldd.static)"
echo "ELF files checked: $(find /usr /opt -type f \( -perm /111 -o -name '*.so*' \) 2>/dev/null | wc -l) candidates"

echo "== CarPlay services support (research/rootfs-carplay-deps.md)"
L=/usr/lib/arm-linux-gnueabihf
[ -e $L/libgstcontroller-1.0.so.0 ] && ok "libgstcontroller-1.0.so.0 kept" || bad "libgstcontroller-1.0.so.0 missing"
gst-inspect-1.0 fbdevsink >/dev/null 2>&1 && ok "element fbdevsink" || bad "element fbdevsink missing"
command -v gst-device-monitor-1.0 >/dev/null && ok "gst-device-monitor-1.0" || bad "gst-device-monitor-1.0 missing"
for c in "avahi-daemon -V" "avahi-publish-service --version" "avahi-browse --version" "rfkill --version" "dbus-uuidgen --version"; do
	$c >/dev/null 2>&1 && ok "$c" || bad "$c"
done
id avahi >/dev/null 2>&1 && ok "user avahi exists" || bad "no avahi user"
id messagebus >/dev/null 2>&1 && ok "user messagebus exists" || bad "no messagebus user"
for f in /usr/local/sbin/openp2000-services /usr/local/sbin/openp2000-carplay /usr/local/bin/sudo; do [ -x $f ] && ok "$f executable" || bad "$f missing or not executable"; done
[ ! -u /usr/local/bin/sudo ] && ok "sudo shim is not setuid" || bad "sudo shim is setuid"
for f in /etc/avahi/avahi-daemon.conf /etc/bluetooth/main.conf /etc/pipewire/pipewire.conf.d/50-p2000-ark.conf \
	/etc/wireplumber/wireplumber.conf.d/50-p2000.conf /usr/share/dbus-1/system.d/avahi-dbus.conf /usr/share/dbus-1/system.d/bluetooth.conf; do
	[ -s $f ] && ok "$f" || bad "$f missing"
done
grep -q '^allow-interfaces=wlan0$' /etc/avahi/avahi-daemon.conf && grep -q '^use-ipv6=yes$' /etc/avahi/avahi-daemon.conf && ok "avahi: wlan0 only, IPv4+IPv6" || bad "avahi.conf content"
grep -q '^Class = 0x200418$' /etc/bluetooth/main.conf && ok "bluetooth Class 0x200418" || bad "bluetooth class"
[ -s /lib/firmware/regulatory.db ] && ok "regulatory.db (/lib/firmware)" || bad "regulatory.db missing"
sh -n /usr/local/sbin/openp2000-services && ok "openp2000-services syntax" || bad "openp2000-services syntax"
sh -n /usr/local/sbin/openp2000-carplay && ok "openp2000-carplay syntax" || bad "openp2000-carplay syntax"
for c in setsid pgrep pkill timeout nohup sha256sum nice flock dbus-send; do command -v $c >/dev/null && ok "$c present" || bad "$c missing (openp2000-carplay/openp2000-services need it)"; done
# LIVI's WirePlumber roles, shipped in the system wireplumber.conf.d with livi-core's exact content
# (host_setup.rs); openp2000-carplay sets LIVI_WIREPLUMBER_ROLES_SHIPPED=1, so core neither writes the
# per-user copy nor asks systemctl to restart WirePlumber
W=/etc/wireplumber/wireplumber.conf.d/99-livi-hfp.conf
[ "$(cat $W 2>/dev/null)" = "$(printf 'monitor.bluez.properties = {\n  bluez5.roles = [ a2dp_sink a2dp_source ]\n}')" ] &&
	[ "$(tail -c 1 $W | od -An -c | tr -d ' ')" = '\n' ] && grep -q 'LIVI_WIREPLUMBER_ROLES_SHIPPED=1' /usr/local/sbin/openp2000-carplay &&
	ok "99-livi-hfp.conf shipped (system conf.d, livi-core's exact content), LIVI_WIREPLUMBER_ROLES_SHIPPED=1" || bad "99-livi-hfp.conf missing or different"
for f in /etc/pipewire/pipewire.conf.d/45-p2000-nice.conf /etc/pipewire/pipewire-pulse.conf.d/45-p2000-nice.conf; do
	grep -q '^module.rt.args = { nice.level = 5 }$' $f && ok "$f" || bad "$f missing"
done
case "$(cat /etc/openp2000/car-profile 2>/dev/null)" in cic | pcm30) ok "/etc/openp2000/car-profile: $(cat /etc/openp2000/car-profile)" ;; *) bad "/etc/openp2000/car-profile is not cic or pcm30" ;; esac
[ -s /etc/openp2000/carplay.env.example ] && ok "/etc/openp2000/carplay.env.example" || bad "carplay.env.example missing"
echo "-- call echo canceller files (inert unless carplay.env enables them)"
if [ -e /usr/lib/arm-linux-gnueabihf/spa-0.2/aec/libspa-aec-p2000.so ] || [ -e /usr/local/sbin/openp2000-call-aec ]; then
	P=/usr/lib/arm-linux-gnueabihf/spa-0.2/aec/libspa-aec-p2000.so
	[ -s $P ] && [ "$(head -c4 $P | od -An -c | tr -d ' ')" = '177ELF' ] && ok "$P" || bad "$P missing or not ELF"
	ldd $P 2>&1 | grep -q 'not found' && bad "$P has unresolved libraries" || ok "$P resolves its libraries ($(ldd $P | awk '/=>/ {print $1}' | tr '\n' ' '))"
	[ -x /usr/local/sbin/openp2000-call-aec ] && sh -n /usr/local/sbin/openp2000-call-aec && ok "openp2000-call-aec executable, syntax" || bad "openp2000-call-aec"
	[ -s /etc/openp2000/call-aec.conf ] && ok "/etc/openp2000/call-aec.conf" || bad "call-aec.conf missing"
	# the nodes the config names must be the ones the image's PipeWire file creates
	for n in ark_dac ark_adc; do
		grep -q "target.object = \"$n\"" /etc/openp2000/call-aec.conf && grep -q "node.name = $n" /etc/pipewire/pipewire.conf.d/50-p2000-ark.conf && ok "call-aec.conf targets $n, which 50-p2000-ark.conf creates" || bad "node $n: call-aec.conf and 50-p2000-ark.conf disagree"
	done
	grep -q 'p2000.profile = fast' /etc/openp2000/call-aec.conf && ok "template profile fast" || bad "template profile"
	grep -q '480/16000' /etc/openp2000/call-aec.conf && ok "template block 480/16000" || bad "template block"
	# the profile and gain come from the Call quality settings, not from the environment of openp2000-carplay
	grep -q 'LIVI_CALL_MIC_HELPER=/usr/local/sbin/openp2000-call-aec' /usr/local/sbin/openp2000-carplay && ! grep -q 'OPENP2000_CALL_AEC_\(PROFILE\|GAIN_DB\)=' /usr/local/sbin/openp2000-carplay \
		&& ok "openp2000-carplay enables the call canceller and leaves its settings to call-audio.conf" || bad "openp2000-carplay: call canceller helper missing, or it still pins the profile/gain over the settings"
	[ -s /etc/openp2000/call-audio.conf ] && grep -q '^ECHO_CANCELLER=aecm$' /etc/openp2000/call-audio.conf && grep -q '^MIC_BOOST_DB=12$' /etc/openp2000/call-audio.conf \
		&& ok "/etc/openp2000/call-audio.conf: defaults aecm, +12 dB" || bad "/etc/openp2000/call-audio.conf missing or not the aecm +12 dB defaults"
	[ "$(OPENP2000_CALL_AEC_CONF=/etc/openp2000/call-aec.conf XDG_RUNTIME_DIR=/tmp OPENP2000_CALL_AUDIO_FILE=/nonexistent /usr/local/sbin/openp2000-call-aec conf 2>&1)" = 'aec.args = { p2000.profile = aecm p2000.x.aecm_mode = 3 p2000.noise_level = 2 p2000.x.agc = fixed p2000.fixed_gain_db = 12 p2000.hpf = true }' ] \
		&& ok "the image's defaults give the shipped behaviour (aecm, +12 dB)" || bad "openp2000-call-aec conf with the image defaults"
	grep -rqs 'openp2000-call-aec\|call-aec' /usr/local/sbin/openp2000-services /etc/pipewire /etc/wireplumber && bad "something starts the canceller outside a call" || ok "openp2000-services and the PipeWire/WirePlumber configs do not start the canceller"
else
	echo "(no call echo canceller in this image: AEC_CALL=0)"
fi
echo "-- sudo shim"
[ "$(sudo -n -E echo hi)" = hi ] && ok "sudo -n -E runs the command" || bad "sudo -n -E"
sudo -n -E env | grep -q '^HOME=' && ok "sudo -E keeps the environment" || bad "sudo -E environment"
[ "$(sudo -n -u root echo hi)" = hi ] && ok "sudo -u root" || bad "sudo -u root"
sudo -u nobody true 2>/dev/null && bad "sudo -u nobody accepted" || ok "sudo -u nobody refused"
sudo -n 2>/dev/null && bad "sudo without command accepted" || ok "sudo without command refused"
su -s /bin/sh nobody -c 'sudo -n true' 2>/dev/null && bad "sudo shim ran for a non-root user" || ok "sudo shim refuses non-root"
echo "-- busctl stand-in (livi-core's hwaddr.rs makes this one call)"
[ "$(command -v busctl)" = /usr/local/bin/busctl ] && [ -x /usr/local/bin/busctl ] && ok "busctl is the stand-in" || bad "busctl is $(command -v busctl), not the stand-in"
busctl --system tree >/dev/null 2>&1 && bad "busctl stand-in accepted another call" || ok "busctl stand-in refuses other calls"
[ -z "$NAND_OUT" ] || { [ -s /etc/ssl/certs/ca-certificates.crt ] && ok "certificate bundle for livi-core's HTTPS" || bad "ca-certificates.crt missing"; }
echo "-- openp2000-services (container: no BT adapter, no wlan0, no sound card; so bluetoothd cannot run and"
echo "   the ARK ALSA nodes are moved aside to test the PipeWire trio on its own)"
S=/usr/local/sbin/openp2000-services
mv /etc/pipewire/pipewire.conf.d/50-p2000-ark.conf /tmp/50-p2000-ark.conf.aside
rm -f /run/p2000-boot-times
mid0=$(wc -c < /etc/machine-id 2>/dev/null || echo none)
$S start bt > /tmp/svc-bt.out 2>&1 && ok "openp2000-services start bt" || { cat /tmp/svc-bt.out; bad "openp2000-services start bt"; }
# the stamps read the uptime with the shell's own read (no cut): each line starts with it
grep -v -E '^[0-9]+\.[0-9]+ services ' /run/p2000-boot-times | grep -q . && bad "timing lines without an uptime: $(cat /run/p2000-boot-times)" ||
	ok "start bt: every timing line starts with the uptime"
# an empty /etc/machine-id (as the image ships it) stays as it is: dbus-uuidgen refuses an empty
# file, so openp2000-services runs it only when there is no file at all
if [ "$mid0" = 0 ]; then
	[ "$(wc -c < /etc/machine-id)" = 0 ] && ! grep -q 'should contain a hex string' /tmp/svc-bt.out && ok "empty machine-id left as shipped, dbus-uuidgen not run on it" ||
		bad "machine-id: $(wc -c < /etc/machine-id) bytes after start bt"
fi
kill -0 "$(cat /run/openp2000-services/avahi.pid 2>/dev/null)" 2>/dev/null && [ ! -e /run/openp2000-services/pipewire.pid ] && [ ! -S /run/user/0/bus ] &&
	ok "start bt: system bus and avahi, no session bus, no PipeWire" || bad "start bt started more or less: $(ls /run/openp2000-services)"
grep -q 'avahi started' /tmp/svc-bt.out && grep -q ' services avahi ready$' /run/p2000-boot-times && grep -q ' services bt up$' /run/p2000-boot-times &&
	ok "start bt: avahi ready by its D-Bus name, timing lines in /run/p2000-boot-times" || { cat /tmp/svc-bt.out /run/p2000-boot-times; bad "start bt readiness/timing"; }
# (the renice to module-rt's -11 after the start: 4 s here instead of 20, no autostart running)
OPENP2000_PW_RENICE_DELAY=4 $S start audio > /tmp/svc-audio.out 2>&1 && ok "openp2000-services start audio" || { cat /tmp/svc-audio.out; bad "openp2000-services start audio"; }
cat /tmp/svc-bt.out /tmp/svc-audio.out > /tmp/svc-start.out
grep -q ' services pipewire-pulse ready$' /run/p2000-boot-times && ok "start audio: pipewire-pulse ready by its socket" || bad "start audio timing: $(cat /run/p2000-boot-times)"
ni() { ps -o ni= -p "$(cat /run/openp2000-services/$1.pid 2>/dev/null)" 2>/dev/null | tr -d ' '; }
[ "$(ni pipewire)" = 5 ] && [ "$(ni pipewire-pulse)" = 5 ] && [ "$(ni wireplumber)" = 10 ] &&
	ok "PipeWire and pipewire-pulse at nice 5, wireplumber at 10 (main threads; module-rt keeps data threads real-time)" ||
	bad "nice levels: pipewire $(ni pipewire) pipewire-pulse $(ni pipewire-pulse) wireplumber $(ni wireplumber)"
i=0; while kill -0 "$(cat /run/openp2000-services/pw-renice.pid 2>/dev/null)" 2>/dev/null && [ "$i" -lt 300 ]; do sleep 0.1; i=$((i + 1)); done
# (data loops: PipeWire's FIFO 88, pipewire-pulse's 83; under qemu-user each process also has qemu's own thread)
dl() { ps -L -o cls=,rtprio=,comm= -p "$(cat /run/openp2000-services/$1.pid 2>/dev/null)" 2>/dev/null | grep -c "^ *FF  *$2 "; }
[ "$(ni pipewire)" = -11 ] && [ "$(ni pipewire-pulse)" = -11 ] && [ "$(ni wireplumber)" = 10 ] && [ "$(dl pipewire 88)" -ge 1 ] && [ "$(dl pipewire-pulse 83)" -ge 1 ] &&
	grep -q ' services pipewire-pulse main thread at nice -11$' /run/p2000-boot-times &&
	ok "after the start: PipeWire and pipewire-pulse main threads at module-rt's -11, wireplumber still 10, data loops still FIFO 88 and 83" ||
	bad "after the renice: pipewire $(ni pipewire) pipewire-pulse $(ni pipewire-pulse) wireplumber $(ni wireplumber), FIFO threads $(dl pipewire 88)/$(dl pipewire-pulse 83); $(grep 'nice\|renice' /run/p2000-boot-times | tr '\n' ' ')"
$S status 2>&1 | sed 's/^/   /'
for n in avahi dbus-session pipewire wireplumber pipewire-pulse; do
	kill -0 "$(cat /run/openp2000-services/$n.pid 2>/dev/null)" 2>/dev/null && ok "$n running after start" || { bad "$n not running"; tail -n 5 /tmp/$n.log /tmp/avahi-daemon.log 2>/dev/null; }
done
grep -q 'bluetoothd' /tmp/svc-start.out && echo "   (bluetoothd: $(grep -c 'Failed to access management interface' /tmp/bluetoothd.log) 'no management interface' line: expected without an adapter)"
$S start > /tmp/svc-start2.out 2>&1
for n in avahi "session dbus" pipewire wireplumber pipewire-pulse; do
	grep -q "$n already running" /tmp/svc-start2.out && ok "second start leaves $n alone" || { cat /tmp/svc-start2.out; bad "second start restarted $n"; }
done
grep -q 'system dbus already running' /tmp/svc-start2.out && ok "second start leaves the system bus alone" || bad "second start system bus"
[ "$(XDG_RUNTIME_DIR=/run/user/0 PULSE_SERVER=unix:/run/user/0/pulse/native pactl info 2>/dev/null | sed -n 's/^Server Name: //p')" != "" ] && ok "pactl info answers through pipewire-pulse" || bad "pactl info"
# the stand-in against the running system bus: a property every bus has, quoted as busctl quotes it
busctl --system get-property org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus Interfaces 2>/dev/null | grep -q '"org.freedesktop.DBus' && ok "busctl stand-in reads a property from the system bus" || bad "busctl stand-in: no answer from the system bus"
busctl --system get-property org.bluez /org/bluez/hci0 org.bluez.Adapter1 Address > /tmp/busctl.out 2>/dev/null && bad "busctl stand-in: exit 0 without an adapter" || { [ ! -s /tmp/busctl.out ] && ok "busctl stand-in: no output and a failure without an adapter" || bad "busctl stand-in printed something without an adapter"; }
$S pairable 2>&1 | grep -q usage && ok "pairable without argument is refused" || bad "pairable usage"
echo "-- openp2000-carplay (fake binaries in /tmp/fakeapp, test hooks OPENP2000_*; services from above are up)"
C=/usr/local/sbin/openp2000-carplay
$C > /dev/null 2>&1; [ $? = 2 ] && ok "openp2000-carplay without argument: usage, exit 2" || bad "openp2000-carplay usage exit status"
export OPENP2000_APP_DIR=/tmp/fakeapp OPENP2000_CARPLAY_CONFIG=/tmp/fakecfg/config.json OPENP2000_CARPLAY_ENVFILE=/tmp/fakecarplay.env \
	OPENP2000_KEYS_FIFO=/tmp/fakekeys OPENP2000_CORE_WAIT=1
mkdir -p /tmp/fakeapp /tmp/fakecfg
for b in livi-core livi-helperd livi-gst-host openp2000-keys; do
	printf '#!/bin/sh\nenv > /tmp/fake-%s.env\necho "args: $*" >> /tmp/fake-%s.env\nwhile :; do sleep 1; done\n' $b $b > /tmp/fakeapp/$b
	chmod 755 /tmp/fakeapp/$b
done
$C status > /tmp/cp-status0.out 2>&1 && grep -q 'livi-core: not running' /tmp/cp-status0.out && grep -q 'config: MISSING' /tmp/cp-status0.out && ok "status with nothing running (exit 0, config MISSING)" || { cat /tmp/cp-status0.out; bad "status with nothing running"; }
$C start > /tmp/cp-nocfg.out 2>&1 && bad "start without a config accepted" || { grep -q 'no /tmp/fakecfg/config.json' /tmp/cp-nocfg.out && ok "start refuses without the config" || { cat /tmp/cp-nocfg.out; bad "start without config: message"; }; }
pgrep -x livi-core > /dev/null && bad "livi-core started without a config" || ok "nothing started without a config"
echo '{"carName":"test","wifiPassword":"x"}' > /tmp/fakecfg/config.json
printf '# comment\nGST_DEBUG=2\nnot a pair\nLIVI_AUDIO_REALTIME_SINK_ARGS=buffer-time=200000\nLIVI_UPLINK_PREWARM=0\n' > /tmp/fakecarplay.env
mkfifo /tmp/fakekeys
$C start > /tmp/cp-start.out 2>&1 && ok "start with a config (fake binaries)" || { cat /tmp/cp-start.out; bad "start"; }
for b in livi-core openp2000-keys; do pgrep -x $b > /dev/null && ok "$b running after start" || { cat /tmp/cp-start.out; bad "$b not running"; }; done
sleep 1
for v in HOME=/root XDG_RUNTIME_DIR=/run/user/0 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/0/bus LIVI_HELPER_BIN=/tmp/fakeapp/livi-helperd \
	LIVI_GST_HOST_BIN=/tmp/fakeapp/livi-gst-host LIVI_NO_COMPOSITOR=1 LIVI_NO_UI=1 LIVI_GST_SINK=arkfb LIVI_ARKFB_DEVICE=/dev/fb4 \
	LIVI_CP_WIRED=1 LIVI_AA_USB=1 LIVI_BT_EXTERNAL=1 GST_DEBUG=2 LIVI_AUDIO_REALTIME_SINK_ARGS=buffer-time=200000; do
	grep -qx "$v" /tmp/fake-livi-core.env && ok "core environment $v" || bad "core environment lacks $v"
done
grep -q 'ignoring a line' /tmp/cp-start.out && ok "env file: malformed line ignored" || bad "env file: malformed line not reported"
grep -qx 'LIVI_UPLINK_PREWARM=0' /tmp/fake-livi-core.env && ! grep -qx 'LIVI_UPLINK_PREWARM=1' /tmp/fake-livi-core.env &&
	ok "env file: a line turns a launcher default off (LIVI_UPLINK_PREWARM=0)" || bad "env file: LIVI_UPLINK_PREWARM=0 did not override the default"
grep -qx 'LIVI_DONGLE=0' /tmp/fake-livi-core.env && ok "core environment LIVI_DONGLE=0 (no dongle watcher)" || bad "core environment lacks LIVI_DONGLE=0"
for v in LIVI_CAMERAS=0 LIVI_HELPER_FIRST=1 LIVI_WIFI_AP_EXTERNAL=1 LIVI_BT_PAGE_AT_ONCE=1 LIVI_LOG_UPTIME=1 LIVI_AUDIO_DEVICE_MONITOR_DELAY_S=60 LIVI_WIREPLUMBER_ROLES_SHIPPED=1 \
	TOKIO_WORKER_THREADS=2 LIVI_UPDATE=0 LIVI_AUDIO_REALTIME_MAX_DELAY_MS=250 LIVI_UPLINK_MAX_DELAY_MS=400 \
	LIVI_AUDIO_REALTIME_THREAD_PRIO=5 LIVI_UPLINK_THREAD_PRIO=5 LIVI_AUDIO_DEVICE_MONITOR=0 \
	LIVI_AUDIO_WARM_MAX=3 LIVI_AUDIO_WARM_ACROSS_TYPES=1 LIVI_AUDIO_WARM_PARK=paused \
	LIVI_AUDIO_PW_LOOP_PRIO=12 LIVI_AUDIO_MEDIA_AHEAD_MS=400 LIVI_AUDIO_MEDIA_THREAD_PRIO=4 \
	'LIVI_GST_CODECS={"h264":{"hw":true,"sw":true},"h265":{"hw":false,"sw":false},"vp9":{"hw":false,"sw":false},"av1":{"hw":false,"sw":false}}'; do
	grep -qxF "$v" /tmp/fake-livi-core.env && ok "core environment $v" || bad "core environment lacks $v"
done
grep -q '^LIVI_BT_POWER_FIRST=' /tmp/fake-livi-core.env && bad "LIVI_BT_POWER_FIRST set (not wanted yet)" || ok "LIVI_BT_POWER_FIRST not set"
grep -q ' carplay core start$' /run/p2000-boot-times && grep -q ' carplay core running' /run/p2000-boot-times && ok "openp2000-carplay timing lines" || bad "openp2000-carplay timing: $(grep carplay /run/p2000-boot-times)"
! grep -q 'start audio' /tmp/cp-start.out && ok "services up: openp2000-carplay starts no audio part" || { cat /tmp/cp-start.out; bad "openp2000-carplay started the audio part although it runs"; }
# (bluetoothd cannot stay up without an adapter here, so openp2000-carplay may ask for the bt part again: harmless, idempotent)
grep -qx 'args: --fifo /tmp/fakekeys --bind-rotation --headlight-night' /tmp/fake-openp2000-keys.env && ok "openp2000-keys gets --fifo, --bind-rotation and --headlight-night" || bad "openp2000-keys arguments"
grep -qx 'XDG_RUNTIME_DIR=/run/user/0' /tmp/fake-openp2000-keys.env && ok "openp2000-keys environment" || bad "openp2000-keys environment"
$C start > /tmp/cp-start2.out 2>&1
grep -q 'livi-core already running' /tmp/cp-start2.out && grep -q 'openp2000-keys already running' /tmp/cp-start2.out && ok "second start leaves both running" || { cat /tmp/cp-start2.out; bad "second start not idempotent"; }
[ "$(pgrep -x livi-core | wc -l)" = 1 ] && ok "exactly one livi-core" || bad "livi-core count"
echo 'ip 192.168.43.1 and fe80::1:2:3:4%wlan0 mac aa:bb:cc:dd:ee:ff [core] active session #1 wifiPassword secret' >> /tmp/livi-core.log
echo '[09:21:11.243] [helper] [cp] tunnel: MFi auth succeeded' >> /tmp/livi-core.log
$C status > /tmp/cp-status1.out 2>&1
grep -q 'livi-core: running' /tmp/cp-status1.out && grep -q 'openp2000-keys: running' /tmp/cp-status1.out && ok "status shows the running processes" || { cat /tmp/cp-status1.out; bad "status of running processes"; }
grep -q 'MFi auth succeeded' /tmp/cp-status1.out && ok "status shows the MFi line" || bad "status MFi line"
grep -E '192\.168|fe80|aa:bb|secret' /tmp/cp-status1.out && bad "status leaks an address or secret" || ok "status masks addresses and drops secret lines"
$C logs core 5 2>&1 | grep -E '192\.168|fe80|aa:bb|secret' && bad "logs leak an address or secret" || ok "logs mask addresses and drop secret lines"
$C stop > /tmp/cp-stop.out 2>&1 && ok "stop" || bad "stop"
pgrep -x livi-core > /dev/null || pgrep -x openp2000-keys > /dev/null && bad "processes left after stop" || ok "everything stopped"
echo "-- openp2000-carplay beside the OpenP2000 UI (p2000-autostart starts the UI first; it reads the key FIFO)"
mkdir -p /tmp/fakeui
printf '#!/bin/sh\nwhile :; do sleep 1; done\n' > /tmp/fakeui/openp2000-ui; chmod 755 /tmp/fakeui/openp2000-ui
/tmp/fakeui/openp2000-ui & fakeui=$!
sleep 1
$C start > /tmp/cp-ui.out 2>&1 && grep -q 'the OpenP2000 UI reads the keys' /tmp/cp-ui.out && pgrep -x livi-core > /dev/null && ! pgrep -x openp2000-keys > /dev/null &&
	ok "with the UI running: livi-core started, no key bridge (one FIFO reader)" || { cat /tmp/cp-ui.out; bad "start beside the UI"; }
$C stop > /dev/null 2>&1
kill $fakeui; wait $fakeui 2>/dev/null
$C start > /tmp/cp-noui.out 2>&1 && pgrep -x openp2000-keys > /dev/null && ok "UI gone: the key bridge starts again (headless)" || { cat /tmp/cp-noui.out; bad "key bridge without the UI"; }
$C stop > /dev/null 2>&1
unset OPENP2000_APP_DIR OPENP2000_CARPLAY_CONFIG OPENP2000_CARPLAY_ENVFILE OPENP2000_KEYS_FIFO OPENP2000_CORE_WAIT
$S stop > /tmp/svc-stop.out 2>&1 && ok "openp2000-services stop" || bad "openp2000-services stop"
$S status 2>&1 | grep -c 'not running' | grep -q '^7$' && ok "everything stopped" || bad "something still running after stop"
echo "-- openp2000-carplay with nothing running: only the bt part before core; audio later (or in the background when the card is there)"
export OPENP2000_APP_DIR=/tmp/fakeapp OPENP2000_CARPLAY_CONFIG=/tmp/fakecfg/config.json OPENP2000_CARPLAY_ENVFILE=/tmp/fakecarplay.env \
	OPENP2000_KEYS_FIFO=/tmp/fakekeys OPENP2000_CORE_WAIT=1 OPENP2000_ASOUND_CARDS=/tmp/fakecards
echo ' 0 [dummy          ]: none' > /tmp/fakecards
$C start > /tmp/cp-cold.out 2>&1 && grep -q 'openp2000-services start bt' /tmp/cp-cold.out && ! grep -q 'start audio' /tmp/cp-cold.out &&
	kill -0 "$(cat /run/openp2000-services/avahi.pid 2>/dev/null)" 2>/dev/null && [ ! -e /run/openp2000-services/pipewire.pid ] && pgrep -x livi-core > /dev/null &&
	ok "cold start without the sound card: bt part, then core; no PipeWire (p2000-autostart starts it after the card)" || { cat /tmp/cp-cold.out; bad "cold start bt-only"; }
grep -q 'livi-core started (pid [0-9][0-9]*,' /tmp/cp-cold.out && grep -qE '^[0-9]+\.[0-9]+ carplay core running' /run/p2000-boot-times &&
	ok "openp2000-carplay: core's pid (from /proc), timing lines with the uptime" || { cat /tmp/cp-cold.out /run/p2000-boot-times; bad "openp2000-carplay pid or timing line"; }
$C stop > /dev/null 2>&1
echo ' 0 [SDDAC          ]: ark - SDDAC' > /tmp/fakecards
printf '4.47 autostart start 6.12\n13.47 autostart audio built in\n' > /tmp/fake-times
OPENP2000_BOOT_TIMES=/tmp/fake-times $C start > /tmp/cp-cold1.out 2>&1 && ! grep -q 'start audio' /tmp/cp-cold1.out &&
	[ ! -e /run/openp2000-services/pipewire.pid ] && pgrep -x livi-core > /dev/null &&
	ok "card built in, p2000-autostart still running: no PipeWire here (autostart starts it after the helper)" || { cat /tmp/cp-cold1.out; bad "audio started while autostart runs"; }
$C stop > /dev/null 2>&1
echo '28.62 autostart done 0' >> /tmp/fake-times
OPENP2000_BOOT_TIMES=/tmp/fake-times $C start > /tmp/cp-cold2.out 2>&1 && grep -q 'start audio, in the background' /tmp/cp-cold2.out && ok "sound card there, autostart done (start by hand): audio part started in the background" || { cat /tmp/cp-cold2.out; bad "background audio start"; }
i=0; while [ $i -lt 30 ] && [ ! -S /run/user/0/pulse/native ]; do sleep 1; i=$((i + 1)); done
[ -S /run/user/0/pulse/native ] && ok "background audio part up (pulse socket after ${i} s)" || { cat /tmp/openp2000-services-audio.log; bad "background audio part"; }
$S start audio > /tmp/svc-audio2.out 2>&1; grep -q 'pipewire already running' /tmp/svc-audio2.out && ok "a second start audio waits for the first and finds it running" || { cat /tmp/svc-audio2.out; bad "second start audio"; }
rm -f /tmp/fake-times
$C stop > /dev/null 2>&1; $S stop > /dev/null 2>&1
unset OPENP2000_APP_DIR OPENP2000_CARPLAY_CONFIG OPENP2000_CARPLAY_ENVFILE OPENP2000_KEYS_FIFO OPENP2000_CORE_WAIT OPENP2000_ASOUND_CARDS
echo "-- LIVI's helper finds bluetoothd already set up (no restart, research/autostart.md section 7)"
# livi-runtime/src/bluetoothd.rs (setup): it restarts bluetoothd through systemctl and
# then sleeps 5 s unless this drop-in has exactly this content and main.conf's [General]
# Class line is exactly "Class = 0x200418"; in the chroot the restart does nothing.
D=/etc/systemd/system/bluetooth.service.d/livi-no-sap.conf
[ "$(cat $D 2>/dev/null)" = "$(printf '[Service]\nExecStart=\nExecStart=/usr/libexec/bluetooth/bluetoothd --noplugin=sap,midi')" ] && [ "$(tail -c 1 $D | od -An -c | tr -d ' ')" = '\n' ] &&
	[ -x /usr/libexec/bluetooth/bluetoothd ] && ok "bluetooth.service.d/livi-no-sap.conf as the helper writes it (wireless CarPlay and Android Auto)" || bad "livi-no-sap.conf content"
ls /etc/systemd/system/bluetooth.service.d | grep -v '^livi-no-sap.conf$' | grep -q '^livi-' && bad "other livi-* drop-ins (the helper deletes them and restarts)" || ok "no other livi-* drop-in"
[ "$(sed -n '/^\[General\]/,/^\[/p' /etc/bluetooth/main.conf | sed 's/^#*//' | sed 's/^[[:space:]]*//' | grep -c '^Class.*=')" = 1 ] &&
	grep -qx 'Class = 0x200418' /etc/bluetooth/main.conf && ok "main.conf: one Class line, exactly 'Class = 0x200418'" || bad "main.conf Class line"
echo "-- carplay-config.sh: the input type (outer script, run here with test hooks)"
CC=/chk/outer/carplay-config.sh
printf 'ssid=x\nwpa_passphrase=dummy-not-real\n' > /tmp/fake-hostapd.conf
HOSTAPD_CONFS=/tmp/fake-hostapd.conf OUT=/tmp/cfgtest/config.json CP_HAND=rhd CP_INPUT=touch sh $CC > /dev/null 2>&1 &&
	grep -q '"carPlayPrimaryInput": "touch",' /tmp/cfgtest/config.json && grep -q '"hand": 1,' /tmp/cfgtest/config.json &&
	ok "CP_INPUT=touch -> carPlayPrimaryInput touch, CP_HAND=rhd -> hand 1" || bad "carplay-config CP_INPUT"
HOSTAPD_CONFS=/tmp/fake-hostapd.conf OUT=/tmp/cfgtest/config.json sh $CC > /dev/null 2>&1 && grep -q '"carPlayPrimaryInput": "knob",' /tmp/cfgtest/config.json &&
	ok "default input knob" || bad "carplay-config default input"
HOSTAPD_CONFS=/tmp/fake-hostapd.conf OUT=/tmp/cfgtest/bad.json CP_INPUT=mouse sh $CC > /dev/null 2>&1; [ $? = 2 ] && [ ! -e /tmp/cfgtest/bad.json ] &&
	ok "CP_INPUT=mouse refused (exit 2, nothing written)" || bad "carplay-config accepted CP_INPUT=mouse"
printf 'ssid=x\nhw_mode=a\nchannel=44\nieee80211n=1\nht_capab=[HT40+][SHORT-GI-40]\ncountry_code=AU\nwpa_passphrase=dummy-not-real\n' > /tmp/fake-hostapd.conf
HOSTAPD_CONFS=/tmp/fake-hostapd.conf OUT=/tmp/cfgtest/config.json sh $CC > /tmp/cfgtest.out 2>&1 &&
	grep -q '^  "wifiType": "5ghz",$' /tmp/cfgtest/config.json && grep -q '^  "wifiChannel": 44,$' /tmp/cfgtest/config.json &&
	grep -q '^  "wifiChannelWidth": 40,$' /tmp/cfgtest/config.json && grep -q '^  "country": "AU",$' /tmp/cfgtest/config.json &&
	! grep -q dummy-not-real /tmp/cfgtest.out &&
	ok "carplay-config: wifiType/wifiChannel/wifiChannelWidth/country from the access point's file (5ghz, 44, 40, AU), passphrase not printed" || bad "carplay-config access point fields: $(cat /tmp/cfgtest.out)"
rm -rf /tmp/cfgtest /tmp/fake-hostapd.conf /tmp/cfgtest.out
echo "-- trimmed WirePlumber profile links streams (research/wireplumber-cpu.md): the image's own ARK"
echo "   node file with the ALSA PCMs replaced by a null sink / silent test source of the same names"
sed -e 's/api\.alsa\.pcm\.sink/support.null-audio-sink/' \
	-e 's/api\.alsa\.pcm\.source/audiotestsrc node.param.Props = { live = true volume = 0.0 }/' \
	-e 's/api\.alsa\.path *= *"[^"]*"//; s/api\.alsa\.period-size *= *[0-9]*//' \
	/tmp/50-p2000-ark.conf.aside > /etc/pipewire/pipewire.conf.d/50-p2000-ark.conf
echo 'context.spa-libs = { audiotestsrc = audiotestsrc/libspa-audiotestsrc }' > /etc/pipewire/pipewire.conf.d/00-check-spa.conf
# the profiler (off in the image) for this check only: pw-top reads the graph's cycle from it
echo 'context.properties = { module.profiler = true }' > /etc/pipewire/pipewire.conf.d/99-check-profiler.conf
rm -rf /root/.local/state/wireplumber
$S start > /tmp/svc-start3.out 2>&1 && ok "openp2000-services start with null ARK nodes" || { cat /tmp/svc-start3.out; bad "start with null ARK nodes"; }
export XDG_RUNTIME_DIR=/run/user/0 PULSE_SERVER=unix:/run/user/0/pulse/native
grep -E '^[EC]|Failed to load|failed to load|is disabled, required' /tmp/wireplumber.log && bad "wireplumber profile errors (above)" || ok "wireplumber loaded its profile without errors"
gst-launch-1.0 -q audiotestsrc is-live=true wave=silence ! audio/x-raw,rate=48000,channels=2 ! pulsesink client-name=chk-play > /dev/null 2>&1 &
cp_play=$!
gst-launch-1.0 -q pulsesrc client-name=chk-mic ! audio/x-raw,rate=16000,channels=1 ! fakesink sync=false > /dev/null 2>&1 &
cp_mic=$!
# links: "ark_dac:playback_FL" followed by "|<- chk-play:output_FL"; "ark_adc:capture_FL" (or output_FL) followed by "|-> chk-mic:input_FL"
linked() { pw-link -l 2>/dev/null | awk -v n="$1" -v p="$2" '/^[^ ]/ { cur = ($0 ~ "^" n ":") } cur && $0 ~ p { f = 1 } END { exit !f }'; }
i=0; while [ $i -lt 60 ] && ! { linked ark_dac '<- chk-play:' && linked ark_adc '-> chk-mic:'; }; do sleep 1; i=$((i + 1)); done
linked ark_dac '<- chk-play:' && ok "playback stream linked to ark_dac (after ${i} s)" || { pw-link -l 2>&1 | sed 's/^/      /'; bad "playback stream not linked to ark_dac"; }
linked ark_adc '-> chk-mic:' && ok "capture stream without a device linked to ark_adc (the default source)" || { pw-link -l 2>&1 | sed 's/^/      /'; bad "capture stream not linked to ark_adc"; }
[ "$(pactl info 2>/dev/null | sed -n 's/^Default Source: //p')" = ark_adc ] && ok "default source is ark_adc, not ark_dac.monitor" || bad "default source: $(pactl info 2>/dev/null | grep 'Default Source')"
TS=/usr/lib/openp2000/openp2000-testsignal
if [ -x $TS ]; then
	$TS --json pink --seconds 2 > /tmp/ts-mic.out 2>&1; [ $? = 6 ] && grep -q mic_in_use /tmp/ts-mic.out && ok "test signal refused while something records" || bad "test signal beside a recording: $(cat /tmp/ts-mic.out)"
fi
echo "-- call echo canceller (call-echo-cancel-ship.md): started per call by the helper, alone beside the services"
if [ -f /usr/local/sbin/openp2000-call-aec ]; then
	H=/usr/local/sbin/openp2000-call-aec
	pactl list short sources | awk '$2 == "p2000_mic"' | grep -q . && bad "p2000_mic exists before a call" || ok "no canceller source while idle"
	pgrep -f 'pipewire -c' > /dev/null && bad "a canceller runs while idle" || ok "no canceller process while idle"
	# a call before the late renice: `start` raises the main threads itself (here the waiter is ended
	# and the threads are put back to nice 5 first)
	kill "$(cat /run/openp2000-services/pw-renice.pid 2>/dev/null)" 2>/dev/null; rm -f /run/openp2000-services/pw-renice.pid
	renice 5 -p "$(cat /run/openp2000-services/pipewire.pid)" "$(cat /run/openp2000-services/pipewire-pulse.pid)" > /dev/null 2>&1
	ni5="$(ni pipewire) $(ni pipewire-pulse)"
	OPENP2000_CALL_AEC_WAIT_DS=300 $H start > /tmp/aec-start.out 2>&1 && ok "openp2000-call-aec start (default settings)" || { cat /tmp/aec-start.out; tail -n 5 /run/user/0/openp2000-call-aec.log; bad "openp2000-call-aec start"; }
	[ "$ni5" = "5 5" ] && [ "$(ni pipewire)" = -11 ] && [ "$(ni pipewire-pulse)" = -11 ] && [ "$(ni wireplumber)" = 10 ] && [ "$(dl pipewire 88)" -ge 1 ] && [ "$(dl pipewire-pulse 83)" -ge 1 ] &&
		grep -q ' call-aec pipewire-pulse main thread at nice -11 for a call (was 5)$' /run/p2000-boot-times &&
		ok "a call's start raises PipeWire's and pipewire-pulse's main threads from nice 5 to -11, data loops still FIFO 88 and 83" ||
		bad "nice at a call's start: before '$ni5', after $(ni pipewire) $(ni pipewire-pulse), wireplumber $(ni wireplumber), FIFO threads $(dl pipewire 88)/$(dl pipewire-pulse 83)"
	pactl list short sources | awk '$2 == "p2000_mic"' | grep -q . && ok "p2000_mic listed during the call" || bad "p2000_mic not listed"
	grep -q 'p2000.profile = aecm' /run/user/0/openp2000-call-aec.conf && ok "profile aecm by default (call-audio.conf)" || bad "default profile"
	if [ -x $TS ]; then
		$TS --json pink --seconds 2 > /tmp/ts-call.out 2>&1; [ $? = 6 ] && grep -q call_active /tmp/ts-call.out && ok "test signal refused during a call" || bad "test signal during a call: $(cat /tmp/ts-call.out)"
	fi
	$H stop; sleep 1
	pactl list short sources | awk '$2 == "p2000_mic"' | grep -q . && bad "p2000_mic survives stop" || ok "stop removes p2000_mic"
	OPENP2000_CALL_AEC_PROFILE=aecm OPENP2000_CALL_AEC_WAIT_DS=300 $H start > /tmp/aec-start2.out 2>&1 && grep -q 'p2000.profile = aecm' /run/user/0/openp2000-call-aec.conf && ok "profile aecm by OPENP2000_CALL_AEC_PROFILE, no rebuild" || { cat /tmp/aec-start2.out; bad "profile aecm"; }
	$H stop; sleep 1
	pgrep -f 'pipewire -c' > /dev/null && bad "a canceller is left after stop" || ok "no canceller process after stop"
fi
kill $cp_play $cp_mic 2>/dev/null; wait $cp_play $cp_mic 2>/dev/null
# the cycle stays at the ALSA period (max-quantum 1024): a pulsesink with GStreamer's default 200 ms
# buffer asks for 4320 frames, which with max-quantum 2048 (0.7.1) ran the graph at 2048
gst-launch-1.0 -q audiotestsrc is-live=true wave=silence ! audio/x-raw,rate=48000,channels=2 ! pulsesink client-name=chk-big > /dev/null 2>&1 &
cp_big=$!
i=0; while [ $i -lt 60 ] && ! linked ark_dac '<- chk-big:'; do sleep 1; i=$((i + 1)); done
q=$(pw-top -b -n 3 2>/dev/null | awk '$NF == "ark_dac" { q = $3 } END { print q }')
[ "$q" = 1024 ] && ok "a pulsesink asking for 4320 frames alone: ark_dac's cycle stays 1024 frames" || bad "ark_dac quantum with a 200 ms pulsesink: '$q' (expected 1024)"
kill $cp_big 2>/dev/null; wait $cp_big 2>/dev/null
if [ -x $TS ]; then
	echo "-- web page test signal through the real PipeWire (pacat, to the null ark_dac)"
	i=0; while [ $i -lt 30 ] && pactl list short source-outputs | grep -q .; do sleep 1; i=$((i + 1)); done
	$TS --json pink --seconds 30 > /tmp/ts.out 2>&1 && grep -q '"level_dbfs":-20' /tmp/ts.out && ok "test signal starts: $(cat /tmp/ts.out)" || bad "test signal does not start: $(cat /tmp/ts.out)"
	i=0; while [ $i -lt 30 ] && ! linked ark_dac '<- openp2000-testsignal:'; do sleep 1; i=$((i + 1)); done
	linked ark_dac '<- openp2000-testsignal:' && ok "its stream is linked to ark_dac" || { pw-link -l 2>&1 | sed 's/^/      /'; bad "test signal not linked to ark_dac"; }
	$TS --json stop > /tmp/ts-stop.out 2>&1; sleep 1
	! pgrep -x pacat > /dev/null && ! pgrep -f 'openp2000-testsignal --json' > /dev/null && ok "stop leaves no process" || bad "test signal processes left after stop"
	$TS --json sweep --seconds 2 > /tmp/ts2.out 2>&1; sleep 8
	grep -q '"ok":true' /tmp/ts2.out && ! pgrep -x pacat > /dev/null && [ ! -e /run/openp2000-testsignal.pid ] && ok "a 2 s sweep ends by itself" || bad "sweep did not end: $(cat /tmp/ts2.out)"
fi
sleep 2
[ -z "$(ls -A /root/.local/state/wireplumber 2>/dev/null)" ] && ok "wireplumber wrote no state files" || bad "wireplumber state files: $(ls /root/.local/state/wireplumber)"
$S stop > /dev/null 2>&1
mv /tmp/50-p2000-ark.conf.aside /etc/pipewire/pipewire.conf.d/50-p2000-ark.conf; rm -f /etc/pipewire/pipewire.conf.d/00-check-spa.conf /etc/pipewire/pipewire.conf.d/99-check-profiler.conf
if [ -f /needed.txt ]; then
	echo "-- NEEDED libraries of the LIVI binaries (readelf -d, host side) exist in the image"
	: > /tmp/needed.missing
	while read -r b lib; do
		[ -e "/usr/lib/arm-linux-gnueabihf/$lib" ] || [ -e "/lib/$lib" ] || [ -e "/usr/lib/$lib" ] || echo "$b $lib" >> /tmp/needed.missing
	done < /needed.txt
	echo "NEEDED entries checked: $(wc -l < /needed.txt)"
	for b in livi-core livi-helperd livi-gst-host; do
		grep -q "^$b " /needed.txt || { bad "$b: no NEEDED data"; continue; }
		if grep "^$b " /tmp/needed.missing; then bad "$b: NEEDED libraries missing from the image"; else ok "$b: every NEEDED library present"; fi
	done
fi

echo "== LIVI binaries in the image (/opt/openp2000)"
if [ -d /opt/openp2000 ]; then
	(cd /opt/openp2000 && sha256sum -c MANIFEST.sha256 > /tmp/manifest.out 2>&1) && ok "MANIFEST.sha256 matches the installed binaries ($(grep -c . /opt/openp2000/MANIFEST.sha256) files)" || { cat /tmp/manifest.out; bad "MANIFEST.sha256 mismatch"; }
	for b in livi-core livi-helperd livi-gst-host openp2000-keys; do [ -x /opt/openp2000/$b ] && ok "/opt/openp2000/$b executable" || bad "/opt/openp2000/$b missing"; done
	if [ -d /bins ]; then
		for b in livi-core livi-helperd livi-gst-host openp2000-keys; do
			[ -f /bins/$b ] || continue
			[ "$(sha256sum < /bins/$b)" = "$(sha256sum < /opt/openp2000/$b)" ] && ok "$b equals the local build" || echo "WARN  $b differs from the local build in /bins: rebuild the image (kernel-boot/k612/rootfs/build.sh)"
		done
	fi
else
	echo "(no /opt/openp2000: this image was built without the LIVI binaries; unit.sh carplay-612 uploads them)"
fi

echo "== licence notices (SOURCE.md, THIRD-PARTY-NOTICES.md)"
# A warning, not a failure: images built before the notices were kept have none.
n=$(find /usr/share/doc -mindepth 2 -maxdepth 2 -name copyright 2>/dev/null | wc -l)
[ "$n" -ge 50 ] && [ -f /usr/share/doc/libc6/copyright ] && [ -d /usr/share/common-licenses ] && ok "Debian copyright files kept ($n packages) with /usr/share/common-licenses" ||
	echo "WARN  only $n Debian copyright files under /usr/share/doc: rebuild the image (kernel-boot/k612/rootfs/build.sh) before giving it to anyone"
[ -s /usr/share/doc/openp2000/debian-packages.txt ] && [ -s /usr/share/doc/openp2000/THIRD-PARTY-NOTICES.md ] && ok "package list and third-party notices in /usr/share/doc/openp2000" ||
	echo "WARN  /usr/share/doc/openp2000 lacks debian-packages.txt or THIRD-PARTY-NOTICES.md: rebuild the image before giving it to anyone"

echo "== web page (research/webui-integration.md): in the image, off by default, never started by a plain start"
if [ -x /usr/lib/openp2000/openp2000-webui ]; then
	ok "/usr/lib/openp2000/openp2000-webui present ($(wc -c < /usr/lib/openp2000/openp2000-webui) bytes)"
	# the image has no readelf: read the ELF header with od (little-endian, 32-bit)
	elf_u() { od -An -t"u$2" -j"$1" -N"$2" "$w" | tr -d ' '; }
	# static_arm FILE: it runs outside the root, by path
	static_arm() {
		w=$1; n=${w##*/}
		elf_id=$(od -An -tx1 -N5 "$w" | tr -d ' ')
		[ "$elf_id" = 7f454c4601 ] && [ "$(elf_u 18 2)" = 40 ] && ok "$n: an ARM binary (ELF32, e_machine 40)" || bad "$n is not an ARM binary: ident $elf_id machine $(elf_u 18 2)"
		# static: no PT_INTERP (3) and no PT_DYNAMIC (2) program header
		phoff=$(elf_u 28 4) phsz=$(elf_u 42 2) phnum=$(elf_u 44 2) i=0 dyn=
		while [ "$i" -lt "${phnum:-0}" ]; do
			t=$(elf_u $((phoff + i * phsz)) 4); case $t in 2 | 3) dyn="$dyn $t" ;; esac; i=$((i + 1))
		done
		[ -n "$phnum" ] && [ "$phnum" -gt 0 ] && [ -z "$dyn" ] && ok "$n: static (no PT_INTERP/PT_DYNAMIC in $phnum program headers: runs outside the root, by path)" || bad "$n is not static (program header types:$dyn)"
	}
	static_arm /usr/lib/openp2000/openp2000-webui
	if [ -x /usr/lib/openp2000/openp2000-testsignal ]; then
		static_arm /usr/lib/openp2000/openp2000-testsignal
		[ "$(stat -c '%a %U:%G' /usr/lib/openp2000/openp2000-testsignal)" = "755 root:root" ] && ok "openp2000-testsignal is 0755 root:root" || bad "openp2000-testsignal mode/owner"
		[ "$(/usr/lib/openp2000/openp2000-testsignal --pcm pink --seconds 1 | wc -c)" = 192000 ] && ok "openp2000-testsignal makes 1 s of 48 kHz S16 stereo" || bad "openp2000-testsignal --pcm"
		[ -x /usr/bin/pacat ] && [ -x /usr/bin/pactl ] && ok "its player: /usr/bin/pacat and pactl" || bad "pacat or pactl missing: no test signal"
		grep -q -- '--tone "$WEB_ROOT$WEB_TONE"' $S && ok "openp2000-services passes it to the server" || bad "openp2000-services does not pass --tone"
	else
		bad "openp2000-webui is shipped without its test signal (/usr/lib/openp2000/openp2000-testsignal)"
	fi
else
	echo "(no /usr/lib/openp2000/openp2000-webui: image built without the web page; the setting is hidden on screen)"
fi
if [ -x /usr/lib/openp2000/openp2000-webui ]; then
	[ "$(stat -c '%a %U:%G' /usr/lib/openp2000/openp2000-webui)" = "755 root:root" ] && ok "openp2000-webui is 0755 root:root" || bad "openp2000-webui mode/owner: $(stat -c '%a %U:%G' /usr/lib/openp2000/openp2000-webui)"
	# no --help/--version: an unknown option prints the usage line and exits non-zero
	webui_out=$(/usr/lib/openp2000/openp2000-webui --help 2>&1 || true)
	echo "$webui_out" | grep -q 'usage: openp2000-webui' && ok "openp2000-webui runs (usage line printed)" || bad "openp2000-webui does not run: $webui_out"
	# here the image root is the outside (it has /etc/p2000-root); on the unit it is /newroot
	st=$(OPENP2000_WEB_ROOT=/ $S status web 2>&1) && echo "$st" | grep -q 'web: not running' && ok "openp2000-services status web works: not running" || bad "openp2000-services status web: $st"
else
	bad "no /usr/lib/openp2000/openp2000-webui: the on-screen Web interface switch would be hidden"
fi
[ ! -e /var/lib/openp2000/webui.conf ] && ok "no webui.conf in the image: web page off" || bad "webui.conf shipped in the image"
# dsp-eq.enable is in a NAND root exactly when built with DSP_EQ=1 (rootfs-nand/build.sh checks it both ways)
if [ -e /etc/openp2000/dsp-eq.enable ]; then echo "(dsp-eq.enable present: a DSP_EQ=1 NAND root, checked by rootfs-nand/build.sh)"; else ok "no dsp-eq.enable: DSP writes off"; fi
sh -n /usr/local/sbin/openp2000-services && grep -q 'start web' /usr/local/sbin/openp2000-services && ok "openp2000-services has the web part" || bad "openp2000-services web part"
OPENP2000_WEB_ROOT=/nonexistent OPENP2000_WEB_ENTER=false $S start web --if-enabled > /tmp/web-nowhere.out 2>&1 && bad "web start worked with no outside" || ok "web start without the outside namespace fails cleanly"
grep -q 'enabled' /tmp/web-nowhere.out || true
# the web part runs outside the root, under the initramfs BusyBox (initramfs/busybox-applets.txt): the full
# check is rootfs/test-webui-outside.sh; here only that none of the commands it lacks came back
sed -n '/^# ---- web part/,/^start() {/p' /usr/local/sbin/openp2000-services | grep -v '^[[:space:]]*#' | grep -qw 'nice\|nohup\|pkill\|pgrep\|flock\|dbus-send' &&
	bad "the web part of openp2000-services calls a command the initramfs BusyBox lacks (nice, nohup, pkill, pgrep, flock, dbus-send)" ||
	ok "the web part of openp2000-services calls no nice, nohup, pkill, pgrep or flock (it runs outside the root)"

echo "== counts"
echo "plugin files: $(ls /usr/lib/arm-linux-gnueabihf/gstreamer-1.0/libgst*.so | wc -l)"
echo "top-level libs (*.so*): $(find /usr/lib/arm-linux-gnueabihf -maxdepth 1 -name '*.so*' | wc -l)"
echo "FAILED CHECKS: $fail"
exit $fail
