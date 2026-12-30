> Exploratory branch only. This prototype is separate from the P2000 main branch and firmware builds.

# OpenP2000 first simulator build

OpenP2000 now has an actual ARM32 Rust/Slint UI running in the disposable P2000
firmware simulator at **1280×480**, the requested wide BMW CIC target. Its
shared H.264 ingress accepts CarPlay AVCC and Android Auto Annex-B. The
original-kernel decoder adapter is implemented and compiled against the retained
ARM libraries; actual ARK decoding and connected-phone operation remain untested.

## Source and outputs

The isolated local fork is `.local/mrlivi`, branch `codex/mrlivi-p2000`, based on
the native Rust/Slint OpenP2000/LIVI source at
`1041ca40a7297ec76c5510e022dd09302db5b4a1` from
`<workspace>/PiMost/LIVI`. The original working fork and Pi
installation were not changed. Notices and upstream attribution remain intact.

| Output | Role |
| --- | --- |
| `.local/mrlivi-build/artifacts/openp2000-ui-armv7` | Optimized static ARM32 Slint UI, using embedded artwork/fonts and Linux framebuffer input/rendering glue. |
| `.local/mrlivi-build/artifacts/openp2000-h264-armv7` | GNU ARM32 video ingress and legacy decoder adapter, linked against the original glibc interface. |
| `platform/p2000/` | Reproducible build, old-runtime compatibility, H.264 replay and disposable VM/viewer tooling. |
| `validation/mrlivi/` | Ignored screenshots, encoded fixtures and detailed simulator/test artifacts. |
| [Compact evidence](evidence/openp2000.json) | Source/binary identities, passing checks and qualification limits. |

The default firmware, vendor kernel, SSH provisioning and physical unit have
not been modified. The simulator uses its existing generic ARM64 kernel with
ARM32 compatibility; it does not boot or replace the physical Linux 3.4 kernel.

## What works in this build

The UI uses the real inherited Slint screens and native key-decision/settings
models, without the desktop windowing backend. D-pad press and release events
pass through Slint into focus, paging, menus, nested settings and Back/Home.
Checks cover held Select, repeated enter/back cycles and rendered focus changes.
The native Linux framebuffer backend honors channel layout, row stride and
visible offsets for 16/24/32-bit packed truecolor modes.

Settings in this standalone simulator use local transient state. Backend actions
are recorded as unavailable rather than commanding the vehicle or networking.
The UI keeps the phone disconnected. Replay controls display a labelled frame
decoded from the synthetic H.264 fixture; they do not represent a phone session.

The video crate handles AVCC length widths, SPS/PPS setup, Annex-B validation,
IDR recovery and bounded ownership/backpressure. Presentation/reference holds
are tracked independently. CarPlay and AA fixture paths decode to identical
pixels for twelve 1280×480 frames using FFmpeg software replay.

The real legacy adapter pins `libmfc.so`, uses the recovered 12-byte DWL input
and 92-byte output ABI, and submits physical YUV addresses using the original
framebuffer command. It requires GNU ARM32, the actual ARK driver/devices and
explicit exclusive ownership. Its presentation API requires an already configured
video layer and a valid scanout lifetime. It is not an asynchronous zero-copy
pipeline qualified on hardware: one compressed-input copy remains, and actual
display completion must be established before pipelining buffers.

## Build and preview

Use the already prepared `mrlivi-builder:0.1` container and isolated pinned Rust
cache. The base container is the existing `opennbt-ui-verify:local` environment;
the extra tools are an ARM32 compiler, QEMU and FFmpeg. No new upstream Rust
package was added: existing Slint/font/image package features were selected.

```sh
export OPENP2000_P2000_REPO="<P2000 repository>"
rtk proxy sh platform/p2000/build.sh ui
rtk proxy sh platform/p2000/build.sh video
rtk proxy sh platform/p2000/build.sh tests
rtk proxy python3 platform/p2000/simulator.py \
  --binary "$OPENP2000_P2000_REPO/.local/mrlivi-build/artifacts/openp2000-ui-armv7" \
  --output "$OPENP2000_P2000_REPO/validation/mrlivi/new-viewer" --port 8770
```

The viewer requires the generated replay fixture directory beside its executable.
See [tool instructions](../platform/p2000/README.md) for fixture generation and cache
setup. Select a fresh VM output directory; do not overwrite retained runs.

The viewer is localhost-only and exposes D-pad/keyboard controls plus clearly
labelled replay buttons. It validates the UI's actual ARM32 ELF header and input
hashes. The QEMU-only display initializer refuses physical ARK framebuffers.
Source rootfs is a read-only UBI lower layer with a disposable RAM overlay.

## Remaining implementation and hardware work

The complete LIVI phone/core runtime is not yet wired into this standalone UI
executable. Connect native CarPlay/AA lifecycle, authentication, transport and
audio to the ARK media backend, then integrate the real MCU/controller adapter
and vehicle/reversing handoffs. No live phone session was established by these
tests. Source feasibility is separate from delivered behavior.

The VM cannot emulate the Hantro ASIC, ARK scanout or physical RAM/CPU limits.
Actual decoder output, buffer/cache/latch behavior, audio coexistence, wireless
connections and cold boot need the unit. No 60 FPS, zero-copy end-to-end,
performance improvement or hardware-ready firmware release is claimed.
