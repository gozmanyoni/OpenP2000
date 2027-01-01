# NAND read speed and the controller's read timing (2026-12-17)

**The test ran on the unit on 2026-12-17: reads are clean down to 4,3 and twice as fast**
(results below). Nothing was flashed and no installed system uses the new timing yet.
Labels: **[H]** measured on the unit or read from its logs, **[V]** verified in a file or an offline test, **[I]** inference, **[U]** unknown.

## Why

- Flash reads are slow: UBI attaches mtd7 (48 blocks, two page reads each) in 68 ms and mtd6
  (688 blocks) in 936 ms [H]. Both give about 0.7 ms per 2 KiB page, **about 3 MB/s** [I].
  The driver busy-waits, so this is CPU time on the single core [V `nand/ark_nand_ro.c`].
- The programs and libraries started before CarPlay come to about 28 MB compressed (zlib, 64 KiB
  blocks; an upper bound, pages are read on demand) [V 0.4.0-alpha rc2 root].
- `NAND_CR` is `0x006fffff` at every start [H], stock's value [V]. The chip maker's U-Boot header
  names bits 19:16 `RD_TRP` and 15:12 `RD_TREH`: both are 15, the maximum. Its loader uses 4,3 and
  its U-Boot 2,1 for the ARK1668 [V SDK source]. The clock behind the counts is [U].

## The test: `nand/nand-timing.c`

A static program that runs on the live system. It flashes nothing. `check` writes no register.
`sweep` shortens only the two read fields, from 12,12 down to 4,3 (`--floor 2,1` goes further), for
bursts of 8 pages, and puts the stock value back after each burst, before anything else runs.
Every page is compared with its content at the stock timing. It stops at the first wrong or
uncorrectable page, failed read, or more than 2 corrected bits above the stock total.

Remaining risks: under memory pressure a burst's own allocation can sleep and let another reader
in at the test timing (still ECC checked); a SIGKILL inside a burst leaves the timing set
(`nand-timing restore`, or a power cycle). It also takes the CPU for a few ms at a time, so run it
parked and without CarPlay.

Offline checks, `sh kernel-boot/k612/nand/nand-timing-test.sh` [V]: 26 tests against a simulated
controller and 4 runs of the ARM binary without the hardware, 0 failed. The simulator's speeds are
made up.

## Result on the unit (2026-12-17, one run, one temperature) [H]

mtd5, 512 pages, 4 passes per step; stock value confirmed back afterwards.

| RD_TRP, RD_TREH | us/page | MB/s |
| --- | ---: | ---: |
| 15, 15 (stock) | 597 (586 in `check`) | 3.43 |
| 12, 12 | 535 | 3.83 |
| 10, 10 | 475 | 4.32 |
| 8, 8 | 412 | 4.97 |
| 6, 6 | 347 | 5.90 |
| 5, 4 | 311 | 6.58 |
| 4, 3 | 293 | 7.00 |

At every step: 0 corrected bits, 0 uncorrectable, 0 different pages, 0 timeouts. 3,2 and 2,1 were
not tried, so the margin below 4,3 is [U].

- 4,3 saves about 0.30 ms per page, 0.15 s per MB read. For the at most 28 MB read before CarPlay
  that is **at most about 4 s**, plus about 0.4 s of UBI scans; a realistic total is 2-4 s [I].
- About 230 us of a page does not depend on the timing [I, extrapolated]: the fixed 65 us wait, the
  byte-wise copy, column changes and a second OOB read. That is the next thing to shorten.

## Procedure (ask the owner first)

`nand/nand-timing-run.sh KNOWN_HOSTS` does steps 1-4 over one login.

With the SSH options of [docs/SSH.md](../../../docs/SSH.md), car parked, phone not connected:

1. Copy `kernel-boot/build/k612/nand-timing/nand-timing` to `/tmp` (RAM) and compare its SHA-256.
2. `/tmp/nand-timing check`. Expect `NAND_CR 0x006fffff` and about 700 us/page. Anything else: stop.
3. `/tmp/nand-timing sweep`. Exit 0: clean down to 4,3. Exit 3: it stopped at a bad step; the
   last clean one is printed.
4. `cat /sys/kernel/debug/ark_nand_ro/status`: `now_regs` shows `NAND_CR 0x006fffff`, `timeouts=0`.
5. Only if 4,3 is clean: `/tmp/nand-timing sweep --floor 2,1 --pages 1024 --passes 10`, to see how
   much margin 4,3 has.

## After it

The result allowed the driver change below. Putting it on a unit needs its own approval. A warm unit in the sun and a cold morning should both be measured before a release.
U-Boot's own kernel read keeps the slow timing: the boot loader is never written.

## The driver change (2026-12-17): built and tested offline; run on the car since (see the end)

`nand/ark_nand_ro.c` now uses a shorter read timing for ECC page reads: parameter `read_timing`,
default **5,4** built in (the install-nand kernel), `stock` as a module; values below 4,3 are
refused (and mean stock). Details: [nand/README.md](../nand/README.md), "Read timing". Labels as
above; the section was written before the car run at the end of this note.

- Only `RD_TRP`/`RD_TREH` change, by read-modify-write, and only if `NAND_CR` was exactly
  `0x006fffff` at probe [V host test]. The fast value is `0x00654fff`.
- The fast timing is in force only inside an ECC page read; at rest `NAND_CR` is stock again
  [V]. OOB reads (bad-block scan), raw reads, status/ID/reset, program, erase and the read-back
  after a program stay at the stock timing [V]. Why: OOB has no ECC, so a misread bad-block
  marker could not be detected; the program/erase sequence and the read-back must not depend on
  a timing that has not been measured for them (the read-back allows only a few corrected
  bits, at first one, three per step since 2027-01-01, so a fast read could switch state writing off for a reason that is not the write path).
  The bad-block scan reads 64 bytes per block, so it would gain almost nothing anyway [I].
- Self-check at probe, after the core's scan and before the rootfs split decision (848 page
  reads) and UBI: 4 non-blank pages of mtd5 (kernel) and mtd1 (U-Boot) read at stock and at 5,4,
  equal data and OOB, no uncorrectable step, no timeout, no more corrected bits; otherwise stock
  for the boot. Expected cost about 4 ms [I: 4 x (0.6 + 0.3) ms].
- Run-time fallback: an uncorrectable step, a timeout or any error at the fast timing switches
  to stock for the rest of the boot; the page is read again at stock and only that result
  reaches UBI/squashfs and the counters [V]. Kernel log: one line at probe, one warning on a
  fallback; debugfs `status` has `read_timing*` lines. A page that looks erased is confirmed by a
  stock read, so a written page misread as all 0xff is caught as well [V].
- Also: word stores into aligned buffers, and no second OOB read when the core asks for none
  [V: 6.12 `nand_do_read_ops` passes `oob_required = 0` and never reads `oob_poi` then; the
  write path refills `oob_poi`]. The 65 us wait and `rb_poll` are unchanged.
- Expected gain [I]: the root's UBI attach (two page reads per block) and the split decision
  about 0.29 ms per page faster, and every squashfs page read before CarPlay; the measurement
  above puts the total at roughly 2-4 s.
- `nand-timing sweep` gives meaningless numbers with this driver at 5,4 (the driver sets the read
  fields around each read); it stays safe (nothing below 5,4 is used by the driver).

Offline checks [V]: `sh kernel-boot/k612/nand/read-timing-test.sh` compiles the driver's
`ARK-RTIMING` block unchanged against a simulated controller (normal enable, wrong start value,
self-check mismatch in data or OOB, extra corrected bits, uncorrectable or timeout in the
self-check, blank pages, bad blocks, run-time uncorrectable at fast only and at both timings,
timeouts, permanent fallback, the read-back during writing, other `NAND_CR` fields preserved,
parameter parsing, the word copy), also under ASan/UBSan; `install/inner.sh` runs it in every
NAND kernel build and `install/verify.sh` checks the result.

Before a release, on the unit (each with the owner's approval): boot it, read the probe line and
`read_timing*` in debugfs, compare the UBI attach and time-to-CarPlay with the previous kernel,
and check a warm and a cold start.

## On the car (2026-12-17, 0.5.0-alpha first candidate)

The kernel of the first 0.5.0 candidate (`zImage` `32a59159…`, the same in the release) ran two
cold starts whose stick dumps are kept outside the repository [V]:

- Probe line in both: `read timing: 5,4 for ECC page reads (self-check: 4 pages equal, 0 blank,
  1 skipped, 3902 us)`. No fallback warning in the kernel log.
- `autostart done` at 22.35 s and 20.68 s; a `c21f102` boot the same morning had 30.34 s.
  `carplay core start` at 13.54 s and 12.58 s against 15.27 s. Two boots against one, and the
  camera scan was also off in these two, so the share of the flash timing is not separated [I].
- Not done: the debugfs `read_timing*` counters, a warm start, a second temperature.
