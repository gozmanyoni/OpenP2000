#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
# Copyright (C) 2026 Yoni Gozman
"""Write a mock unit tree (the files openp2000-webui reads) into DIR.
Values are invented but shaped like the unit's (6.12 kernel, ~174 MiB RAM,
UBI p2000-state, MCU listener log). usage: mktree.py DIR [--drives]"""
import math
import os
import struct
import sys
import time

d = sys.argv[1]


def w(path, text, mode=0o644):
    p = os.path.join(d, path.lstrip("/"))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(text)
    os.chmod(p, mode)


def mkdir(path):
    os.makedirs(os.path.join(d, path.lstrip("/")), exist_ok=True)


w("/proc/uptime", "4321.56 3900.12\n")
w("/proc/loadavg", "0.62 0.48 0.40 2/71 1234\n")
w("/proc/stat", "cpu  52000 120 9000 300000 400 0 800 0 0 0\ncpu0 52000 120 9000 300000 400 0 800 0 0 0\n")
w("/proc/version", "Linux version 6.12.21-p2000 (builder@k612) (gcc 12) #1 PREEMPT Sat Dec 6 12:00:00 UTC 2026\n")
w("/proc/meminfo", "MemTotal:         178304 kB\nMemFree:           31220 kB\nMemAvailable:      88412 kB\n"
  "Buffers:               0 kB\nCached:            61200 kB\nShmem:             14100 kB\nSwapTotal:             0 kB\n")
w("/proc/mounts", "/dev/root / rootfs rw 0 0\n/dev/ubiblock0_0 /newroot squashfs ro,relatime 0 0\n"
  "ubi1:p2000-state /r/state ubifs rw,sync,relatime 0 0\ntmpfs /tmp tmpfs rw 0 0\ntmpfs /run tmpfs rw 0 0\n")
w("/proc/net/arp", "IP address       HW type     Flags       HW address            Mask     Device\n"
  "192.168.43.20    0x1         0x2         a4:83:e7:12:34:56     *        wlan0\n"
  "192.168.43.21    0x1         0x2         3c:22:fb:ab:cd:ef     *        wlan0\n"
  "192.168.43.22    0x1         0x0         00:00:00:00:00:00     *        wlan0\n")
procs = [(1, "init", 120), (212, "dropbear", 180), (230, "hostapd", 610), (301, "openp2000-ui", 9200),
         (402, "livi-core", 21500), (410, "livi-gst-host", 17800), (415, "pipewire", 3100),
         (416, "wireplumber", 6100), (420, "bluetoothd", 1400), (430, "avahi-daemon", 700), (2, "kthreadd", 0)]
for pid, comm, rss_kib in procs:
    w(f"/proc/{pid}/stat", f"{pid} ({comm}) S 1 {pid} {pid} 0 -1 4194560 100 0 0 0 {pid * 3} {pid} 0 0 20 0 1 0 100 "
      f"{rss_kib * 1024 * 4} {rss_kib * 1024 // os.sysconf('SC_PAGE_SIZE')} 4294967295 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n")
mkdir("/sys/class/thermal")
w("/sys/class/ubi/ubi0/mtd_num", "6\n")
w("/sys/class/ubi/ubi0/total_eraseblocks", "180\n")
w("/sys/class/ubi/ubi0/avail_eraseblocks", "0\n")
w("/sys/class/ubi/ubi0/bad_peb_count", "1\n")
w("/sys/class/ubi/ubi0/reserved_for_bad", "19\n")
w("/sys/class/ubi/ubi0/max_ec", "3\n")
w("/sys/class/ubi/ubi0/eraseblock_size", "131072\n")
w("/sys/class/ubi/ubi0_0/name", "openp2000-root\n")
w("/sys/class/ubi/ubi0_0/data_bytes", "19660800\n")
w("/sys/class/ubi/ubi0_0/corrupted", "0\n")
w("/sys/class/ubi/ubi1/mtd_num", "12\n")
w("/sys/class/ubi/ubi1/total_eraseblocks", "25\n")
w("/sys/class/ubi/ubi1/avail_eraseblocks", "0\n")
w("/sys/class/ubi/ubi1/bad_peb_count", "0\n")
w("/sys/class/ubi/ubi1/reserved_for_bad", "2\n")
w("/sys/class/ubi/ubi1/max_ec", "41\n")
w("/sys/class/ubi/ubi1/eraseblock_size", "131072\n")
w("/sys/class/ubi/ubi1_0/name", "p2000-state\n")
w("/sys/class/ubi/ubi1_0/data_bytes", "2396160\n")
w("/sys/class/ubi/ubi1_0/corrupted", "0\n")
mkdir("/sys/class/bluetooth/hci0")
mkdir("/sys/class/bluetooth/hci0:11")
mkdir("/r/state/root")
mkdir("/tmp/openp2000-ui")
mkdir("/newroot/etc")
mkdir("/newroot/tmp")
w("/etc/p2000-kernel-id", "58b5e468c0ffee1234567890abcdef0123456789abcdef0123456789abcdef01\n")
w("/newroot/etc/p2000-root", "rootfs-nand-trim c234faf7\n")
w("/run/p2000-root.src", "NAND (ubi0:openp2000-root)\n")
w("/run/p2000-net.status", "0\n")
w("/run/p2000-autostart.status", "3.10 start 6.12.21-p2000\n3.11 root NAND (ubi0:openp2000-root)\n3.20 modules from the root image\n"
  "3.21 mcu-ready sent (enabled by /etc/openp2000/mcu-ready.enable in the root)\n3.60 lcd started\n3.90 ui started\n"
  "5.20 bt loaded\n6.80 services ok\n7.40 media loaded\n9.10 config written\n9.30 keys ok\n9.80 livi started\n9.81 done 0\n")
w("/var/log/net.log", "net: start at 2.1 s\nnet: entropy_avail 256\np2000: wlan0 up as 192.168.43.1 after 4.0 s\n"
  "p2000: access point started (same network name and passphrase as the stock system)\n"
  "wpa_passphrase=hunter2-should-never-show\np2000: SSH ready on 192.168.43.1:22 at 4.6 s\n")
w("/var/log/mcu.log", "listening on /dev/ttyS2 (receive only), GPIO 5 reverse input watched\n"
  "    0.512 rx 13/30 seq 01: 4e 42 54 33  version \"NBT3.21\"\n"
  "    1.020 rx 13/13 seq 02: 09  status acc=1 bit2=0 reverse=0 headlight=1\n"
  "   12.400 gpio5 reverse=off\n"
  "   60.000 stats bytes=18230 frames=1290 bad=0 skipped=2\n"
  "   61.020 rx 13/13 seq 7f: 0b  status acc=1 bit2=0 reverse=1 headlight=1\n")
w("/var/log/dropbear.log", "[212] Dec 07 10:00:01 Not backgrounding\n[300] Dec 07 10:02:11 Child connection from 192.168.43.20:52144\n")
w("/var/log/hostapd.log", "1765100000.1: wlan0: AP-ENABLED\n1765100100.2: wlan0: STA a4:83:e7:12:34:56 IEEE 802.11: associated\n")
w("/tmp/openp2000-ui/log", "[ui] first frame at 4.21 s\n[ui] core connected (livi-core 0.9.3-openp2000)\n")
w("/newroot/tmp/livi-core.log", "[core] listening\n[core] openp2000-ui connected\n[cp] access point up\n")
w("/dev/kmsg", "6,1,0,-;Booting Linux on physical CPU 0x0\n6,2,1520,-;Linux version 6.12.21-p2000\n"
  "4,300,4021000,-;rtw88: wlan0 ready\n")
# the Wi-Fi country (research/wifi-country-20261212.md): the initramfs's in-car table (the
# repository's own file), what the access point runs (no country chosen), no saved choice
with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../install/wifi-country.tab")) as f:
    w("/lib/p2000/wifi-country.tab", f.read())
w("/run/p2000-ap.info", "country=00\nband=2.4\nchannel=6\n")
mkdir("/newroot/var/lib")
# --drives: the drive recorder (research/drive-recorder-20261229.md): three drives with their logs, one of which
# goes on and one is some laps of a made-up track, and two of which only the summary is kept
def drives():
    w("/newroot/var/lib/openp2000/telemetry.conf", "beside=on\ntelemetry=on\n")
    NONE = 0xffffffff


    def summary(id_, start, seconds, metres, fuel, first=0, oil=101, power=212, peak=38, laps=0, best=0):
        return struct.pack("<6IhHHHH", id_, start, seconds, metres, fuel, first, oil, power, peak, laps, best).ljust(128, b"\0")


    def second(s, of):
        out = b""
        for i in range(10):
            t = (s + i / 10) / of
            hump = abs(math.sin(9 * t)) * (0.45 + 0.55 * math.sin(math.pi * t))
            speed = 132 * hump if 0.03 < t < 0.98 else 0
            rpm = int(800 + 5200 * abs(math.sin(31 * t)) * (0.4 + 0.6 * hump))
            torque = 380 * max(0, math.sin(47 * t)) * hump
            along, across = 0.42 * math.cos(47 * t) * hump, 0.6 * math.sin(23 * t) * hump
            out += struct.pack("<HhhHhBB", int(speed * 10), int(along / 0.0025493), int(across / 0.0025493), rpm, int(torque * 2), int(torque / 4), 9)
        warm = 1 - math.exp(-6 * s / of)
        return out + slow(warm) + struct.pack("<4i", *4 * [-2**31])

    def slow(warm):
        return struct.pack("<BBBBHH", int(48 + 30 + 62 * warm), int(48 + 22 + 80 * warm), int((12.5 + 40) * 2), 41, 1385, 0)

    # three laps of a track that is nowhere: as fast as 1 g sideways, 0.35 g forward and 0.9 g braking let it be
    def track(id_, start):
        N, G = 3000, 9.80665
        def at(i):
            a = 2 * math.pi * i / N
            far = 420 + 130 * math.cos(2 * a + 0.4) + 75 * math.sin(3 * a) + 28 * math.cos(7 * a)
            return 1.5 * far * math.cos(a), far * math.sin(a)
        dot = [at(i) for i in range(N)]
        step = [math.dist(dot[i], dot[(i + 1) % N]) for i in range(N)]
        head = [math.atan2(dot[(i + 1) % N][1] - dot[i][1], dot[(i + 1) % N][0] - dot[i][0]) for i in range(N)]
        turn = [((head[i] - head[i - 1] + math.pi) % (2 * math.pi) - math.pi) / step[i] for i in range(N)]
        fast = [min(62, math.sqrt(0.95 * G / max(abs(k), 1e-5))) for k in turn]
        for i in range(2 * N):
            fast[(i + 1) % N] = min(fast[(i + 1) % N], math.sqrt(fast[i % N] ** 2 + 2 * 0.35 * G * step[i % N]))
        for i in range(2 * N, 0, -1):
            fast[i % N - 1] = min(fast[i % N - 1], math.sqrt(fast[i % N] ** 2 + 2 * 0.9 * G * step[i % N - 1]))
        out, marks, n, i, on, v, way = [], [], 0, N - 400, 0.0, 0.0, 0.0
        raw32 = lambda x: int(x / 180 * 2**31)
        while len(marks) < 4 or n < marks[3] + 60 or n % 10:
            most = fast[i % N] * (0.93 + 0.02 * (i // N)) if len(marks) < 4 else 0
            new = max(0, min(v + 0.35 * G / 10, max(most, v - 0.9 * G / 10)))
            along, v = (new - v) * 10, new
            on, way = on + v / 10, way + v / 10
            while on >= step[i % N]:
                on -= step[i % N]
                i += 1
                if i % N == 0:
                    marks.append(n)
            fix = n % 5 == 3
            rpm = 2500 + v % 13 / 13 * 5300 if v > 3 else 900
            out.append([struct.pack("<HhhHhBB", int(v * 36), int(along / 0.025), int(-v * v * turn[i % N] / 0.025), int(rpm),
                                    int(700 * max(0, along) / (0.35 * G)), 100 if along > 0.5 else 0, 9 | (16 if fix else 0) | (32 if marks and marks[-1] == n else 0)),
                        (raw32(-25 + dot[i % N][1] / 111195), raw32(135 + dot[i % N][0] / 111195 / math.cos(math.radians(25))))])
            n += 1
        log = b"".join(b"".join(o[0] for o in out[s:s + 10]) + slow(0.9) + struct.pack("<4i", *out[s + 3][1], *out[s + 8][1]) for s in range(0, n, 10))
        times = [b - a for a, b in zip(marks, marks[1:])]
        head = summary(id_, start, n // 10, int(way), 2900, oil=112, power=388, peak=99, laps=len(times), best=min(times))
        raw(f"/run/openp2000-drives/{id_}.log", head.ljust(144, b"\0") + log)
        return head


    def raw(path, data):
        p = os.path.join(d, path.lstrip("/"))
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as f:
            f.write(data)


    today = int(time.time()) // 86400 * 86400
    old = [summary(3, NONE, 300, 2100, NONE, oil=-32768, power=65535), summary(4, today - 2 * 86400 + 36300, 5460, 142300, 13200)]
    new = [(5, today - 86400 + 77400, 1100, 14800, 1900), (6, today + 64680, 2640, 31400, 4100)]
    raw("/newroot/var/lib/openp2000/drives.dat", b"OPDRIVE1" + bytes(240) + b"".join(old) + summary(*new[0]))
    for one in new:
        raw(f"/run/openp2000-drives/{one[0]}.log", summary(*one).ljust(144, b"\0") + b"".join(second(s, one[2]) for s in range(one[2])))
    track(7, today + 72000)


if "--drives" in sys.argv[2:]:
    drives()
print(d)
