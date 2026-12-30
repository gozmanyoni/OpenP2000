# Roadmap

No dates and no promises. Roughly in order:

## Next

- Wired CarPlay (works since 2026-12-16): confirm calls over the cable, the
  fallback to wireless, and the kernel without debugging traces.
- Confirm on the car: Android Auto, the per-unit Wi-Fi passphrase and the
  Wi-Fi country setting (all in the releases).
- Faster start-up: done in 0.6.0 (first picture about 22-24 s on the
  owner's unit, against about 30 s for the original); further gains are
  small, see the [start-up notes](../kernel-boot/k612/research/boot-wave3-20261218.md).
- Make the Wi-Fi access point come up reliably after every cold start.

## After that

- Boot logo: flash OpenP2000's own logo so the unit shows it from power-on.
- Over-the-air updates with signed packages, first run on a unit.
- A wider Wi-Fi channel (802.11ac, 80 MHz).
- Run the full recovery of the original system on a unit.
- Confirm each new media source of 0.8.0 on the car: USB songs and videos,
  DAB+ with a Raontech stick, AirPlay. The build runs well there; the sources
  are tested offline only
  ([design](../kernel-boot/k612/research/media-sources-20261223.md)).
- Slim the root image: first round done in 0.7.0 (on the car). The image
  build leaves out what nothing uses, 79.8 to 52.0 MB, so 254 of the volume's
  664 blocks are free (32 MB, before 4.4 MB) for DAB radio and AirPlay audio.
  Next rounds, only when a feature needs the room: plain libopus and one
  kernel module tree (about 4 MB), then rebuilt parts down to about 32-33 MB.
  See the
  [measurements](../kernel-boot/k612/research/image-slimming-measured-20261221.md)
  and the earlier
  [plan](../kernel-boot/k612/research/image-slimming-plan-20261220.md).
- A reproducible root build: Debian packages pinned to a snapshot, base
  images pinned by digest ([SOURCE.md](../SOURCE.md) lists the gaps).
- Publish the UI fork as a source repository, next to the patch series kept
  here.

## Later

- Other vehicle platforms, as testers come forward.
- Touch input: built for the PCM 3.0 profile only, which is not in the
  releases. Confirm an image built here on a unit, then other touchscreen
  cars.
- Explore CarPlay Ultra. The phone offers it when it connects to the unit,
  but OpenP2000 runs standard CarPlay today. The useful part on a
  single-screen unit would be car information such as speed and fuel, if
  CarPlay can show it there; climate control is possible in principle but
  low value. Not started.
- Idea only: a Buildroot-based root file system in place of the Debian-based
  one. Size is no reason for it: the Debian root came down to 38 MB offline,
  within the plan's estimate for Buildroot.
