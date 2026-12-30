# Building and installing

Read the whole of
[kernel-boot/k612/install/README-stick.md](../kernel-boot/k612/install/README-stick.md)
and [SAFETY.md](SAFETY.md) before you touch a unit.

In short:

1. **Build.** The kernel, the initramfs, the root images and the tools are
   built in Docker from [kernel-boot/](../kernel-boot/README.md). The kernel
   is Linux 6.12 from kernel.org plus the patches and drivers in
   `kernel-boot/k612/`. The UI and the CarPlay stack are built from LIVI plus
   the patch series in `kernel-boot/k612/research/patches-proposed/`.
   See [kernel-boot/k612/README.md](../kernel-boot/k612/README.md).
2. **Make the installer stick.** `kernel-boot/k612/install/make-stick.sh`
   writes the kernel, the root image and an `update` file to a FAT32 USB
   stick.
3. **Install.** At a cold start the unit's own U-Boot reads `update` and
   writes the kernel partition (mtd5) and, if asked, the root partition
   (mtd6). The boot loaders, the U-Boot environment and the user data
   partition are never written.
4. **Go back.** A recovery stick made from the vendor's update package puts
   the original kernel, or kernel and root, back. You supply that package.
   See [RECOVERY.md](RECOVERY.md).

The history of the port, with dated results from the unit, is in
[KERNEL_612.md](KERNEL_612.md). The earlier Linux 4.19 stage is in
[KERNEL_419.md](KERNEL_419.md).

If you pass a built image on to anyone, [SOURCE.md](../SOURCE.md) says what
source and records you have to keep with it.

## Release build

One command builds a release from a clean checkout, with Docker (with ARM
emulation for armhf containers: Docker Desktop has it; on Linux install
`qemu-user-static`/binfmt), `git`, `curl`, `make` and `python3`, and the
public internet:

```sh
sh release/build-release.sh
```

That is the image for the BMW CIC. `CAR` names another car, a directory of
[kernel-boot/k612/cars](../kernel-boot/k612/cars/README.md):

```sh
CAR=pcm30 RELEASE_OUT=$PWD/release/out-pcm30 sh release/build-release.sh   # Porsche PCM 3.0
```

**The files of both cars have the same names, and the unit does not check them.**
Keep them in separate folders and sticks. `BUILDINFO` names the car.

It builds the committed `HEAD` (uncommitted changes are not built) in a fresh
clone under `release/work/` and writes `release/out/`:

| File | What it is |
| --- | --- |
| `zImage` | The NAND install kernel with the MCU port gated (`zImage-install-nand-mcutx`) |
| `rootfs.img` | The NAND root, a UBI image for mtd6 |
| `update` | Exactly `kernel\r\nfilesystem\r\n`, the tokens the unit's updater reads |
| `openp2000-<version>-src.tar.gz` | `git archive` of this repository at the built commit |
| `openp2000-livi-<version>-src.tar.gz` | The patched LIVI tree the UI and CarPlay binaries come from |
| `packages.txt`, `packages-source.txt` | The Debian packages in the root, binary and source versions |
| `BUILDINFO` | Version, commits, every pinned input, build image ids, output hashes, gate results |
| `SHA256SUMS` | Of all the files above |

The version is `VERSION`, plus `-<stage>` while `release/STAGE` is not empty
(for example `0.3.0-alpha`). It goes into the About page and into the root's
`/etc/p2000-root-nand`.

What the script does, in order: builds every build image from its committed
Dockerfile (bases pinned by digest, Debian packages by a snapshot.debian.org
time); the kernel (`kernel-boot/k612/build.sh`, whose `zImage-spike` must equal
the one pinned in `cars/cic/BASE`, then `MCU_TX=1 NAND=1
install/build.sh`); Dropbear, the web interface, the echo canceller (checked
against its pin) and the slim FFmpeg; a first Debian root; the LIVI fork
(upstream `f-io/LIVI` at the commit in
`kernel-boot/k612/research/patches-proposed/README.md` plus the
`openp2000-*.patch` series, applied with `git am`) against that root; the root
again with the LIVI binaries; the NAND root (`rootfs-nand/build.sh`) with
`MCU_READY=1 STATE_FLASH=1 DSP_EQ=1`, no access point passphrase, the root's own GStreamer
registry (`GST_REGISTRY=auto`: the unit-made file committed as `rootfs-nand/gst-registry-unit.dat` when the build's check
proves it matches the root, otherwise, with a warning, the one made in the build; `GST_REGISTRY=image` forces that one; BUILDINFO says which) and wired CarPlay on (`release/check-wired.sh`); then the install-root gates of `make-stick.sh`
(`release/check-payload.py`: kernel size and id, `check-ubi.py --max-pebs
688`, the `update` file). Any failed check stops the build; nothing is weakened
to get an image out. livi-core is built without the url-video feature (no OpenSSL) unless
`OPENP2000_CORE_URL_VIDEO=1` is set in the environment of `release/build-release.sh`; BUILDINFO says which. Per-step times are in `release/work/times.txt`, logs in
`release/work/logs/`.

The cache keeps downloads (source archives, the Rust toolchain and
crates, the LIVI upstream commit) and finished build outputs. It is
`.local/release-cache` in the main checkout, one for all worktrees of the
clone, so a new worktree does not start cold; `RELEASE_CACHE` names another
directory (CI uses `release/cache`). An output
is reused only when its key, a hash over everything its build can read, is the
same and each file still has the hash recorded when it was stored:

| Output | Built again when |
| --- | --- |
| Kernels and modules (`kernel-out`) | another car (`CAR`), or any file under `kernel-boot/k612/` or `kernel-boot/k419/` changed, except the notes and UI patches in `k612/research/` and Markdown files. That includes the root's scripts and the web interface: the kernel build's own checks read some of them, and three UI patches (`openp2000-0011-*`, `0527-*` and `0530-*`), which count too. |
| First Debian root (`root1-out`), only linked against and never shipped | `k612/rootfs/`, the k419 Dockerfile, the call helper, a licence notice, or a built file that goes into it changed |
| Slim FFmpeg (`ffslim-out`) | `ffmpeg-slim/build.sh` or the root's Debian snapshot changed |
| Dropbear and the echo canceller (`tools-out`) | the SHA-256 the repository pins for them changed |

So a change to UI patches alone reuses all of them. The `BASE` and `VERIFIED`
checks also run on a reused kernel, and `BUILDINFO` says what was reused and
which build made it. The kernel is built from a copy of the repository that
holds only the files in its key, so a file the key misses makes the build fail
instead of being ignored. LIVI, the shipped roots and the web
interface are built on every run. The four entries of each output used last
are kept (`RELEASE_CACHE_KEEP`); caches in `release/cache/` of older checkouts
are not touched and can be deleted by hand.

One build runs at a time, because builds share image tags, the cache and
Docker's memory. A second one stops and names the checkout of the first;
`RELEASE_WAIT=1` makes it wait instead. `RELEASE_REUSE=0 sh release/build-release.sh`
reuses none of these outputs and no saved build image; downloads (checked by
hash) and Docker's own layer cache are still used. The rules are in
`release/cache-keys.sh`, their test is `release/build-cache-test.sh`.

The build images are tagged with the names the scripts use
(`p2000-k419:0.3`, `mrlivi-builder:0.1`, ...), replacing local images of those
names. Nothing here touches a unit.

### Your own pictures

`ASSETS` names a directory with your own pictures, icons and font, for an image you build for your
own unit:

```sh
CAR=pcm30 ASSETS=$HOME/my-pictures sh release/build-release.sh
```

Every file is optional; what is missing stays OpenP2000's. A wrong name or size stops the build.

| File | Size | What it replaces |
| --- | --- | --- |
| `splash.png` | the panel's: 1280x480 (CIC), 400x240 (PCM 3.0) | the kernel's start picture. Reduced to 256 colours; at most 32 KiB packed, so large plain areas help |
| `carplay-icon-120.png`, `-180`, `-256` | 120x120, 180x180, 256x256 | the picture of CarPlay's button back to the car. 8-bit RGBA, every pixel opaque, under 24 KB each |
| `icons/NAME.svg` | 24x24 | single icons, one colour. The names are in `release/own-pictures.py`. `mobile-status` and `usb-status` are shown at 18x18 |
| `home-summer.png`, `home-winter.png` | 400x186 | the car on Home, 400x240 screen only. Settings > Car > Tyres chooses; leave the top 36 pixels dark |
| `carplay.png`, `android-auto.png` | 60x60 | the phone symbols, 400x240 screen only |
| `*.ttf` | - | Roboto, 400x240 screen only: one family, a file for each weight |
| `theme.conf` | - | that font's weights: `font-weight-text`, `font-weight-strong`, `font-weight-bold`, 100 to 900 |

Files in one row go together, except single icons; the icons `logo-android-auto` and
`logo-apple-carplay` are a pair too. PNGs are 8-bit RGB or RGBA, not interlaced.

**Do not publish such an image or pass it on.** Logos, car makers' fonts and pictures made from other
people's work usually belong to someone. `BUILDINFO` says `OWN PICTURES, NOT A RELEASE`, CI does not
build or pack one, and the files are in neither source archive. Keep the directory outside the
repository.

### Which build for UI work

| You want | Run | What you get |
| --- | --- | --- |
| To see a screen | the UI on the computer, below | A picture of the screen, no image |
| To try UI work on a unit | `sh release/build-release.sh --dev-ui`, or with `--livi DIR` | A dev image in `release/out-dev/` |
| A release | commit, then `sh release/build-release.sh` | `release/out/` |

**The UI on the computer.** The LIVI fork's `openp2000_simulator` example runs
the real screens without a unit, takes key presses as JSON lines and writes
what the screen shows as PNG files. In a LIVI checkout, with the build image
and the crates a release build leaves behind (`C` is the cache directory, `OUT`
a directory for the pictures):

```sh
printf '%s\n' '{"snapshot":"home"}' '{"key":"Right","pressed":true}' \
  '{"key":"Right","pressed":false}' '{"advance_ms":160}' '{"snapshot":"home-right"}' '{"action":"quit"}' |
docker run --rm -i --network none -v "$PWD:/src:ro" -v "$C/livi-build/cargo:/cargo" \
  -v "$C/livi-build/rustup:/rustup" -v openp2000-ui-sim:/target -v "$OUT:/out" \
  -e CARGO_HOME=/cargo -e RUSTUP_HOME=/rustup -e CARGO_TARGET_DIR=/target \
  -e SLINT_EMBED_RESOURCES=true -e RUST_FONTCONFIG_DLOPEN=1 -w /src mrlivi-builder:0.1 \
  cargo +beta-2026-10-18 run --offline --locked --manifest-path native/Cargo.toml \
  -p livi-ui --example openp2000_simulator --no-default-features -- \
  --width 1280 --height 480 --output /out --interactive
```

The compiler output stays in the Docker volume `openp2000-ui-sim`. The commands
are listed in the fork's `openp2000_simulator.md`. There is no desktop window
for the UI in this patch series, and the `openp2000_preview` example does not
compile with it.

**The dev image.** `--dev-ui` builds `HEAD`'s patch series. `--dev-ui --livi
DIR` builds the LIVI checkout `DIR` as it is, uncommitted and new files
included (for example `--livi .local/mrlivi`); the checkout is only read. The
rest of the image always comes from this repository's `HEAD`. It is quicker
than a release build in two places. The compiler output of the last `--dev-ui`
run is kept, so only what changed is compiled. And the LIVI binaries go into
the first Debian root with the script the full build uses for it
(`rootfs/install-bins.sh`), instead of installing Debian a second time. Every check and gate
of a release build runs. The result is marked: the version ends in `-dev`
(About page, `/etc/p2000-root-nand`, archive names), the second line of
`BUILDINFO` says `DEV BUILD, NOT A RELEASE`, and with `--livi` it also says
that the UI is not this repository's. CI refuses to build or publish one.
Before you give an image to anyone, make a release build.

Apart from the version string, a dev root was compared file by file with a
normal build of the same source (2026-12-25). It lacks two empty leftovers of
the second install (`/p2000-bins`, `/p2000-ui`), and the password-change day
in `/etc/shadow` is that of the first root. Nothing else differs except
ldconfig's cache in the stick root and the source hash in `/etc/p2000-root-nand`.

Measured on an Apple silicon Mac with 14 cores for Docker, 2026-12-25:

| | Time |
| --- | --- |
| Screen pictures, first run / after a one-line UI change | 53 s / 18 s |
| `--dev-ui` after a UI change | 249 s; the first three runs took 492, 411 and 367 s |
| Release build, everything reused, with or without a UI change | about 725 s |
| Release build, `RELEASE_REUSE=0`, downloads present | 1882 s |

In the 249 s, the check of the finished root under emulation takes about 145 s
and the UI's own compile and link about 80 s. The first runs are slower because Docker's
file sharing on macOS stores some file times in whole seconds: Cargo then takes
its own output for outdated and compiles many crates again until the times
settle. That costs time, not correctness. Keeping `/target` in a Docker volume
would avoid it, which needs a change in the fork's `platform/p2000/build.sh`.

**Reproducibility (2026-12-12): partly checked.** Two builds of one commit gave the same `zImage`
(and the `zImage-spike` the install build pins), package lists, source archives and built programs
(kernel modules, LIVI and UI binaries, Dropbear, web interface, echo canceller). The root image
(`rootfs.img`) still differs between two builds: the build-time machine id, ldconfig's cache and
the FFmpeg archive times were found and fixed. Two builds compared on 2026-12-25 (one fresh, one with
reused outputs) had the same files in the root except `/var/cache/ldconfig/aux-cache`, which the
root build's last `ldconfig` writes again after it was removed, and the hash of that root in
`/etc/p2000-root-nand`. Not fixed yet. Compare a release's `BUILDINFO` with your own build; see
[kernel-boot/k612/install/ARTIFACTS.md](../kernel-boot/k612/install/ARTIFACTS.md).

To make a stick from a release, see [INSTALL.md](INSTALL.md).

### What CI does

`.github/workflows/release.yml` runs on every push to `main` and by hand.
A push that changes only documentation starts no run: `docs/**`,
`README.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `AGENTS.md` and the notes
in `kernel-boot/k612/research/*.md`. Markdown files that the build or the
tests read (`SOURCE.md`, `LICENSING.md`, `THIRD-PARTY-NOTICES.md`,
`kernel-boot/PROVENANCE.md`) still start one.

1. **tests** (`ubuntu-latest`): the Python unit tests, `make -C
   kernel-boot/k612/webui test`, and the offline shell suites that need no
   build image (install `init`, `bootlog`, `wifi`, `nand`, `wifi-country`, `autostart`; the
   initramfs `autostart`; the root's web service, web outside the root and
   CarPlay config tests; the call-audio settings test; the test of the build output cache). A shell suite that
   fails is run once more; passing on the second try counts, with a warning
   on the run's page that names the suite (a timing flake to fix). Left out: the QEMU
   NAND-simulator tests (`install/nandsim-test.sh`, `nand/state-nandsim-test.sh`,
   `ota/addon-nandsim-test.sh`, `rootfs-nand/nandsim-test.sh`; each builds a
   test kernel), `ota/ota-host-test.sh` and `install/ssh-access-test.sh`
   (need the `p2000-k419` image and a kernel source volume), `release/check-wired-test.sh`
   (needs the `p2000-k419` image), the call-aec
   PipeWire tests (armhf PipeWire under emulation), and
   `nand/write-path-test.sh` (needs flash dumps from a unit).
2. **build** (`ubuntu-24.04-arm`, the same architecture as an Apple Silicon
   Mac): `sh release/build-release.sh`, then uploads `release/out/` and the
   build records as workflow artifacts. Three GitHub Actions caches carry
   over between runs: the downloads, the finished outputs described above
   (kernel, first root, slim FFmpeg) and `release/image-cache` (`docker save`
   archives of the build images, keyed by their Dockerfiles, loaded instead
   of built). `release/ci-cache-keys.sh` makes their keys, so that a UI patch
   stores none of them again. Versioned releases reuse outputs like any other
   build. To build one without, start the workflow by hand with **fresh**
   ticked (or `gh workflow run release.yml -f fresh=true`). GitHub never
   overwrites a cache whose key exists: to replace a cached output there,
   delete its cache too (`gh cache delete`).
   Then `release/cars.py build` does the same for every other car in
   `release/CARS` and packs its files into `openp2000-<version>-<car>.zip`.
   It reuses the first root and the slim FFmpeg of the build before; the
   rest runs again (about 23 of 27 minutes on an Apple Silicon Mac). A car
   marked `latest` there cannot fail the run: its failed build is a warning.
3. **publish** (`main` only): if the tag `v<version>` does not exist, it tags
   the commit and publishes the release "OpenP2000 <version>" with the
   CHANGELOG section of `VERSION`, the checksums and the files above; a
   pre-release while `release/STAGE` is set. If the tag exists, it updates the
   rolling pre-release `main-latest` (tag moved to the commit, assets
   replaced, notes from the Unreleased section). A versioned release is never
   changed or deleted. The CIC's files keep the names the unit reads. The
   other cars' ZIPs go into `main-latest`, and into a versioned release once
   `release/CARS` says `all`: after the image CI built has run on such a unit.

### Release flow

- Work goes to `main` with a line under "Unreleased" in `CHANGELOG.md`. Each
  push refreshes `main-latest`: built, not run on a unit.
- A push that changes only documentation starts no run (see above). Any
  other push that should not rebuild `main-latest` (a typo in a script
  comment) puts `[skip release]` in the message of its last commit: the tests run, build
  and publish are skipped. Only the last commit of a push counts. GitHub's
  own `[skip ci]` (also `[ci skip]`, `[no ci]`, `[skip actions]`,
  `[actions skip]`) skips the whole run, tests included, and counts in the
  message of any commit of the push: do not quote those markers in a commit
  message by accident. A version bump pushed with `[skip release]` is not
  published until the next push without it.
- To release, run `python3 release/bump-version.py patch|minor|major|X.Y.Z` (it moves the
  Unreleased notes under the new version) and set `release/STAGE` (`alpha`,
  `beta`, or empty for a final release). The push publishes `vX.Y.Z[-stage]`.
- Releases carry "built, not confirmed on the car" in `BUILDINFO`. Which build
  ran on the car is recorded in the release notes and in
  [kernel-boot/k612/install/ARTIFACTS.md](../kernel-boot/k612/install/ARTIFACTS.md).

## Tests

```sh
python3 -m unittest discover -s tests -q
```

The operating system parts have their own shell test suites under
`kernel-boot/k612/` (for example `install/nand-test.sh` and
`install/autostart-test.sh`); most of them run in the project's Docker
images. The web interface can be run on a computer against a mock unit with
`kernel-boot/k612/webui/run-mock.sh`. See
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Repository layout

| Path | Contents |
| --- | --- |
| [`kernel-boot/`](../kernel-boot/README.md) | The operating system: Linux 6.12 kernel patches and drivers, BusyBox initramfs, root images, installer stick, OTA tool, web interface, branding, and the dated research notes. |
| `kernel-boot/k612/research/patches-proposed/` | The OpenP2000 fork of LIVI, kept as a patch series. |
| [`docs/`](README.md) | Status, safety, recovery, history of the port, SSH, and research on the original system. |
| [`audio/aec3-spa/`](../audio/aec3-spa/README.md) | Call echo cancellation as a PipeWire module. |
| [`ssh/`](../ssh/README.md) | Dropbear build and operator key setup. |
| `scripts/` | Kernel image inspection, for a file you supply, and the sign-off check. |
| `docker_build/` | Container definitions for the root file system tools, emulation and the LIVI build base. |
| `release/` | Version stage, the release build (`build-release.sh`), its payload check, version bump and changelog tools. |
| `tests/` | Python tests for the scripts. |

Build output, credentials and vendor firmware are ignored by Git and are
never committed.
