# OpenP2000: project context for coding agents

Work each task through to completion. Do not stop to ask about obvious next
steps; ask only when a choice is truly ambiguous, destructive, or touches the
physical unit.

Read [README.md](README.md) and [docs/README.md](docs/README.md) first.

## What this repository is

OpenP2000 is an open source alternative OS for P2000 MMI head units. The
system lives in `kernel-boot/` (Linux 6.12 kernel, BusyBox initramfs, root
images for NAND, installer stick, OTA tool, web interface, branding). The UI
and CarPlay stack are a fork of LIVI by Lasse Heitgres, in `livi/`
([how it is kept](livi/OPENP2000.md)). `docs/vendor-system/` is
research on the unit's original firmware, kept for reference.

The repository contains no vendor software. The earlier work that modified
the vendor's firmware (repacked images, a custom launcher, SSH injected into
the stock root) is retired and deleted. Do not revive it, and do not add
vendor binaries, vendor-derived files or decompiler output.

## Working rules

- Locate the checkout with `git rev-parse --show-toplevel`. Do not assume or
  write workstation paths.
- Prefix shell commands with `rtk` (`rtk proxy` for unfiltered output).
- Current findings belong in `docs/` and in the dated notes under
  `kernel-boot/k612/research/`. Attempts belong in Git history. Build output
  is local and ignored.
- Change LIVI in `livi/` with normal commits, never as patch files, and by the
  rules in [Working in livi/](#working-in-livi).
- Some old names are kept on purpose because installed systems or signed
  files use them: `p2000-openmmi.conf`, the OTA product id `p2000-openmmi`,
  `/usr/share/p2000-stock`, and the build output at `.local/mrlivi-build`. See
  `kernel-boot/k612/research/openp2000-rename.md` before renaming anything.

## Working in livi/

`livi/` is a copy of [LIVI](https://github.com/f-io/LIVI) that is updated from
there regularly. Each line of LIVI's own files that differs here can become a
conflict in every later update. So OpenP2000's code lives beside LIVI's, not in
it.

**Where code goes**

| What | Where |
| --- | --- |
| Interface logic, pages, services | `livi/native/crates/openp2000-ui/` |
| Screens (Slint) | `livi/native/crates/livi-ui/ui/openp2000/` |
| Settings of ours | `livi/native/crates/livi-ui-model/src/settings/openp2000/` |
| What only one brand has: messages, engines, look | `livi/native/crates/openp2000-cars/src/BRAND/` |
| What only one head unit has: panel, touch, car settings | `kernel-boot/k612/cars/CAR/` |
| Building LIVI for the P2000 | `livi/platform/p2000/` |
| Anything else that is new | a crate `livi/native/crates/openp2000-NAME/` |

A brand is a folder, never a branch. Shared code does not ask which car it is;
it asks what the car offers (`Offers` of its decoder) or its profile.

**Before you change a file of LIVI's**, look for a way without it: a setting, an
environment variable, an existing trait or callback. If there is none:

- Add the smallest hook, a call or a parameter, and put the code behind it into
  a file of ours.
- LIVI's own behaviour stays the default. What only the P2000 needs is switched
  on by the feature `p2000`, a setting or a variable.
- Do not move, rename, delete, split, reformat or tidy LIVI's files, and do not
  reorder what is in them. LIVI's structure and naming win over ours there.
- Tests for our changes go into files of our own where the language allows it.
- Say in the commit message why it could not be done outside of LIVI's file.
- A fix that every LIVI user needs should also go to LIVI, so that the
  difference here ends with an update. That is a person's decision: LIVI wants
  an issue first, a signed CLA and an author who stands behind each line
  ([livi/CONTRIBUTING.md](livi/CONTRIBUTING.md)).

This lists every file of LIVI's that differs. A change should not make it longer
without need:

```sh
BASE=$(git log -1 --format=%H --grep='^git-subtree-dir: livi$')
git diff --diff-filter=MDR --stat "$BASE" HEAD:livi
```

**Updating LIVI**

- Only with `scripts/update-livi.sh`, in a pull request of its own with nothing
  else in it, merged with a merge commit. Small and often, best with each LIVI
  release.
- In a conflict start from LIVI's new version and put our change back into it.
  Drop ours if LIVI now does the same.
- A merge without conflicts can still be wrong: our crates use LIVI's types and
  functions. Build, and run the tests of LIVI and of our crates.

## Safety rules

- **Ask the owner before any action on the physical unit**: loading a module,
  uploading a file, sending anything to the MCU, a reboot, an install or a
  flash, even a dry run. Building and testing offline is separate from
  flashing and needs no such approval.
- **Never write the boot loader partitions, the U-Boot environment or the
  user data partition (mtd7).** The installer writes only the kernel (mtd5),
  the root (mtd6) and, in the logo modes, the boot logo (mtd8). Keep the
  guards in `make-stick.sh`, the NAND driver's write ranges and
  `rootfs-nand/check-ubi.py` as they are; never weaken a check to get an
  image out.
- **Never put private seeds, private keys, password hashes or passphrases in
  images, logs, commits or chat.** Images carry no Wi-Fi passphrase and no
  SSH credential; each unit makes its own. Private per-unit build inputs
  (for example `AP_PASSPHRASE_FILE`) stay outside the repository.
- Do not open or print `ssh/config/`, `.local/ssh/`, user data dumps or key
  files. Run `python3 ssh/setup.py` for a dedicated operator identity; never
  fall back to someone's personal key.
- Use the verified host pin in `ssh/config/known_hosts`. Never bypass
  host-key checking and never silently trust a new host key.
- Do not commit unit identifiers: serial numbers, MAC addresses, full SSIDs,
  host-key fingerprints.

## Reporting

- Keep three things apart: confirmed on the car, built but not confirmed on
  the car, and simulator or offline only. Do not turn an unknown into a
  feature by leaving its qualification out.
- Say which checks ran, their results, and what was not run.
- The project is not affiliated with BMW, Apple, the unit's vendor or LIVI
  upstream. Write "works with CarPlay", never "certified". Do not write
  "vendor free" without the qualification in the README: the system runs on
  the original boot loaders, uses the original updater and MCU firmware, and
  some drivers are ports of the chip maker's GPL source.

The owner's instructions in a session take precedence over this file.
