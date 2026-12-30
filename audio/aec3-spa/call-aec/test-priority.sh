#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# Offline test: `openp2000-call-aec start` raises the main threads of pipewire and pipewire-pulse
# (kernel-boot/k612/research/call-audio-choppy-20261222.md). No PipeWire: the daemons are
# stand-ins with the daemons' names and a second, real-time thread; pactl and the canceller are
# stand-ins too; renice is the real one. Needs Linux, python3, util-linux and CAP_SYS_NICE:
#   sudo sh audio/aec3-spa/call-aec/test-priority.sh
#   HELPER=FILE: test that helper instead (e.g. an older one)
set -u
here=$(cd "$(dirname "$0")" && pwd)
H=${HELPER:-$here/openp2000-call-aec}
SVC=$here/../../../kernel-boot/k612/rootfs/files/usr/local/sbin/openp2000-services
[ -r /proc/self/stat ] || { echo "needs Linux (/proc)" >&2; exit 2; }
renice -1 -p $$ > /dev/null 2>&1 && renice 0 -p $$ > /dev/null 2>&1 && chrt -f 1 true 2>/dev/null ||
    { echo "needs CAP_SYS_NICE (root; docker: --cap-add SYS_NICE)" >&2; exit 2; }
t=$(mktemp -d)
pids=""
trap 'sh "$H" stop; kill $pids 2>/dev/null; rm -rf "$t"' EXIT
fails=0
check() {  # what, got, want
    if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAIL: $1"; echo "   got:  $2"; echo "   want: $3"; fails=$((fails + 1)); fi
}
mkdir -p "$t/bin" "$t/rt" "$t/svc"
export PATH="$t/bin:$PATH" XDG_RUNTIME_DIR=$t/rt OPENP2000_SERVICES_RUN=$t/svc OPENP2000_BOOT_TIMES=$t/times
export OPENP2000_CALL_AEC_CONF=$here/call-aec.conf OPENP2000_CALL_AUDIO_DEFAULT=$t/none OPENP2000_MIC_BOOST_FILE=$t/none
unset OPENP2000_NICE_PW_RUN OPENP2000_CALL_AEC_GAIN_DB OPENP2000_CALL_AEC_SOURCE OPENP2000_CALL_AEC_WAIT_DS
# A process named $1 whose data thread is SCHED_FIFO $2; run with -c it is the canceller.
cat > "$t/daemon.py" <<'PY'
import ctypes, os, sys, threading, time
def loop():
    ctypes.CDLL(None).prctl(15, b"Thread-1 (loop)", 0, 0, 0)   # as newer Pythons name it: a space
    if sys.argv[2] != "0":
        os.sched_setscheduler(0, os.SCHED_FIFO, os.sched_param(int(sys.argv[2])))
    time.sleep(120)
threading.Thread(target=loop, daemon=True).start()
ctypes.CDLL(None).prctl(15, sys.argv[1].encode(), 0, 0, 0)
time.sleep(120)
PY
cat > "$t/bin/pipewire" <<EOF
#!/bin/sh
cat "$t/svc/pipewire.pid" 2>/dev/null | { read -r p; awk '{ print \$19 }' "/proc/\$p/stat"; } > "$t/nice-at-launch" 2>/dev/null
exec python3 "$t/daemon.py" pipewire 60 "\$@"
EOF
cat > "$t/bin/pactl" <<EOF
#!/bin/sh
[ -e "$t/rt/openp2000-call-aec.pid" ] && echo "1 p2000_mic x"
EOF
chmod +x "$t/bin/pipewire" "$t/bin/pactl"
daemon() {  # name, FIFO priority of the data thread, nice; sets $new
    nice -n "$3" python3 "$t/daemon.py" "$1" "$2" & new=$!; pids="$pids $new"
}
ni() { awk '{ print $19 }' "/proc/$1/stat"; }
threads() {  # tid-less list of the other threads: policy/rtprio/nice (the name may hold spaces: cut it off)
    for d in /proc/"$1"/task/*; do [ "${d##*/}" = "$1" ] || awk '{ sub(/^.*\) /, ""); print $39 "/" $38 "/" $17 }' "$d/stat"; done
}
start() { sh "$H" start 2> "$t/err"; rc=$?; aec=$(cat "$t/rt/openp2000-call-aec.pid" 2>/dev/null); }
low() { renice 5 -p "$pw" "$pp" > /dev/null; rm -f "$t/times"; }

daemon pipewire 88 5; pw=$new
daemon pipewire-pulse 83 5; pp=$new
daemon wireplumber 0 10; wp=$new
daemon pipewire 0 5; other=$new          # a pipewire that no pid file names
sleep 1
echo "$pw" > "$t/svc/pipewire.pid"; echo "$pp" > "$t/svc/pipewire-pulse.pid"; echo "$wp" > "$t/svc/wireplumber.pid"
check "stand-ins: main threads at nice 5, data threads FIFO 88 and 83" "$(ni "$pw") $(ni "$pp") $(threads "$pw") $(threads "$pp")" "5 5 1/88/5 1/83/5"

start
check "start returns 0" "$rc" 0
check "both main threads raised to -11" "$(ni "$pw") $(ni "$pp")" "-11 -11"
check "  before the canceller was launched" "$(cat "$t/nice-at-launch")" -11
check "  the real-time threads are unchanged" "$(threads "$pw") $(threads "$pp")" "1/88/5 1/83/5"
check "  WirePlumber and a pipewire without a pid file are unchanged" "$(ni "$wp") $(ni "$other")" "10 5"
check "  one timing line each, with the value read back" "$(sed 's/^[0-9.]* //' "$t/times" 2>/dev/null)" \
"call-aec pipewire main thread at nice -11 for a call (was 5)
call-aec pipewire-pulse main thread at nice -11 for a call (was 5)"
sleep 0.5
check "  the canceller keeps its own priority" "$(ni "$aec") $(threads "$aec")" "0 1/60/0"
rm -f "$t/times"; start
check "a second call: nothing to do, no timing line" "$rc $(ni "$pw") $(ni "$pp") $(ls "$t/times" 2>/dev/null)" "0 -11 -11 "

renice -15 -p "$pw" > /dev/null; start
check "a thread that is already higher is not lowered" "$rc $(ni "$pw")" "0 -15"

low; OPENP2000_NICE_PW_RUN=-3; export OPENP2000_NICE_PW_RUN; start
check "OPENP2000_NICE_PW_RUN is used" "$rc $(ni "$pw") $(ni "$pp")" "0 -3 -3"
low; OPENP2000_NICE_PW_RUN=5; start
check "  equal to the start's nice: nothing raised" "$rc $(ni "$pw") $(ni "$pp")" "0 5 5"
OPENP2000_NICE_PW_RUN=fast; start
check "  not a number: nothing raised, start returns 0" "$rc $(ni "$pw") $(ni "$pp") $(cat "$t/err")" "0 5 5 "
unset OPENP2000_NICE_PW_RUN

# pid files that are missing, empty, garbage, of a dead process, of another process, of a canceller
low; rm "$t/svc/pipewire.pid"; start
check "no pipewire pid file: start returns 0, pipewire-pulse is raised" "$rc $(ni "$pw") $(ni "$pp") $(cat "$t/err")" "0 5 -11 "
sleep 0.5
daemon wireplumber 0 5; w5=$new; sleep 0.5
for v in "" "12x" "-1" 999999999 "$w5"; do
    low; echo "$v" > "$t/svc/pipewire.pid"; start
    check "stale pid file '$([ "$v" = "$w5" ] && echo "another process" || echo "$v")': nothing else touched, start returns 0" \
        "$rc $(ni "$w5") $(ni "$pw") $(ni "$pp") $(cat "$t/err")" "0 5 5 -11 "
done
# (the running canceller has the name pipewire; its own pid file is taken away, so that start's stop leaves it alive)
sleep 0.5; old=$aec; pids="$pids $old"; low; renice 5 -p "$old" > /dev/null
rm -f "$t/rt/openp2000-call-aec.pid"; echo "$old" > "$t/svc/pipewire.pid"; start
check "pid file naming a canceller (pipewire -c): not touched, start returns 0" "$rc $(cat "/proc/$old/comm") $(ni "$old") $(ni "$pp")" "0 pipewire 5 -11"
echo "$pw" > "$t/svc/pipewire.pid"

low; OPENP2000_SERVICES_RUN=$t/nodir; start
check "no pid directory (audio never started): start returns 0, no message" "$rc $(ni "$pw") $(cat "$t/err")" "0 5 "
OPENP2000_SERVICES_RUN=$t/svc
printf '#!/bin/sh\nexit 1\n' > "$t/bin/renice"; chmod +x "$t/bin/renice"; hash -r; rm -f "$t/times"; start
check "renice fails: start returns 0 and the timing line says nice 5" \
    "$rc $(cat "$t/err") $(sed -n 's/^[0-9.]* //;1p' "$t/times" 2>/dev/null)" "0  call-aec pipewire main thread at nice 5 for a call (was 5)"
printf '#!/nonexistent/interpreter\n' > "$t/bin/renice"; start
check "renice cannot run: start returns 0, no message" "$rc $(cat "$t/err")" "0 "
rm "$t/bin/renice"; hash -r
OPENP2000_BOOT_TIMES=$t/nodir/times; start
check "no timing record: raised, start returns 0, no message" "$rc $(ni "$pw") $(cat "$t/err")" "0 -11 "
OPENP2000_BOOT_TIMES=$t/times

# openp2000-services' late waiter afterwards: still works, changes nothing; and it shares nice_of
RUN=$t/svc TIMES=$t/times NICE_PW_RUN=-11
for fn in pidf nice_of stamp pw_renice; do eval "$(sed -n "/^$fn() {/,/^}/p" "$SVC")"; done
pw_renice; check "the late renice after a call: exit 0, still -11" "$? $(ni "$pw") $(ni "$pp")" "0 -11 -11"
check "nice_of is openp2000-services' own" "$(sed -n '/^nice_of() {/,/^}/p' "$H")" "$(sed -n '/^nice_of() {/,/^}/p' "$SVC")"
check "the default value is openp2000-services' own" "$(sed -n 's/^nice_pw=//p' "$H")" "$(sed -n 's/^NICE_PW_RUN=//p' "$SVC")"

if [ "$fails" -eq 0 ]; then echo "all priority checks passed"; else echo "$fails FAILED"; exit 1; fi
