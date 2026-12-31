# OpenP2000 build and simulator tools

This repository is an exploratory source fork, based on native Rust/Slint LIVI under
`<workspace>/PiMost/LIVI`. Use the pinned
`beta-2026-10-18` toolchain. Keep generated data in `.local/mrlivi-build` and
`validation/mrlivi`; no physical flash or deployment is part of these tools.

All implementation, tooling, tests and reports live on this exploratory branch.
Nothing is merged into the P2000 main branch. The earlier native-only patch is
retained as a local build artifact, while Git history is the source authority.

## Environment

```sh
rtk proxy docker build -t mrlivi-builder:0.1 -f platform/p2000/Dockerfile platform/p2000
```

The base `opennbt-ui-verify:local` container is a documented retained local input.
Use isolated Cargo/Rustup homes under `.local/mrlivi-build/{cargo,rustup}`, with
the compiler components and ARM targets installed. Required Rust targets are
`armv7-unknown-linux-musleabihf` and `armv7-unknown-linux-gnueabihf`.
Builds run offline after restoring the fork's existing locked dependencies.
They never replace the firmware's libc, libstdc++ or kernel.

`build.sh ui` creates a static musl UI, with embedded Slint assets and optional
runtime system-font discovery. It links the code the UI runs up to its first
frame first, in the order it runs (`ui-link-order.ld`, written by `build.sh
order` with `ui_order.py` from a qemu-arm trace), so that the P2000 reads far
fewer squashfs blocks from NAND before the first frame. Only the layout
changes. `ui` prints how many of the listed sections it found and warns when
the file no longer fits the toolchain or dependencies; run `build.sh order`
then. `build.sh video` links a separate GNU ARM32
executable to original glibc through app-local `stat64`/`fstat64` and Cortex-A5
TLS compatibility functions. Dynamic vendor libraries cannot be loaded from
the static musl process; these executables deliberately have separate roles.

## Replay fixtures

Build the host-side CLI using the same container/cache with
`cargo build --manifest-path native/Cargo.toml -p openp2000-ark-video`.
Then mount this repository at `/repo`, the Rust source at `/src`, its target
directory at `/target` and a fresh writable output directory at `/output`:

```sh
python3 /port/verify_video.py \
  --binary /target/debug/openp2000-h264 --output /output/replay
```

This generates a synthetic twelve-frame H.264 stream, constructs CarPlay AVCC,
passes both CP and AA forms through the Rust ingress, and compares their actual
software-decoded pixels to the baseline. Copy the resulting directory beside
the packaged UI as `artifacts/replay`. It must contain `source.h264`,
`carplay.avcc`, `config.avcc`, `cp-replay.png` and `aa-replay.png`.

## Simulator

Run `simulator.py` from the exploratory fork as shown in [the build report](../../docs/P2000_SIMULATOR.md).
It uses the existing rootfs/UBIFS emulator, validates an actual ARM32 executable,
and leaves prior viewers and firmware images untouched. The guest first checks
the ARM32 video CLI and refuses the absent ARK driver, then starts the actual
Slint framebuffer application. The browser captures that virtual framebuffer.

Only localhost is exposed. POST requests require the matching origin and bounded
commands. D-pad and replay actions affect only the simulator. The viewer's output
directory records executable/rootfs identities, QEMU invocation and serial output.

## Checks

`build.sh tests` covers framing, buffer lifetimes, failure cleanup and framebuffer
conversion. Additional checks include strict Clippy on the two new targets,
native UI-model/protocol tests, `openp2000-preview check`, the ARM32 D-pad scenario
runner, original-loader execution and the app-local compatibility probe.
`platform/p2000/tests/test_tools.py` rejects wrong-architecture evidence and checks control
timeouts/readiness without starting QEMU.

These checks do not establish actual phone/vehicle connections or hardware
decoding. See [qualification limits](../../docs/P2000_SIMULATOR.md).

Set `OPENP2000_P2000_REPO` to the separate P2000 Research checkout when the fork
is located elsewhere. The current `.local/mrlivi` layout discovers it automatically.
Mount this tool directory at `/port` for container-side commands.

## Default configuration

`livi-core` built with `--features p2000` starts from a P2000 default set when
`config.json` has no value for a key. The stock build keeps its defaults. Every
value is overridable in `config.json`.

| Key                                              | P2000 default | Stock default            |
| ------------------------------------------------ | ------------- | ------------------------ |
| `dashboard.{main,cluster,aux}`                   | `false`       | main `true`              |
| `projectionWidth` x `projectionHeight`           | 1280 x 480    | 1280 x 720               |
| `projectionFps`                                  | `30`          | `60`                     |
| `carPlayHlsVideo`                                | `false`       | `true`                   |
| `projectionVideoCodec`                           | `"h264"`      | `"auto"`                 |
| `carPlayPrimaryInput`                            | `"knob"`      | `"touch"`                |

A car with a touchscreen sets `"carPlayPrimaryInput": "touch"` in `config.json`;
nothing needs rebuilding. The P2000 profile also skips the panel-size default.
