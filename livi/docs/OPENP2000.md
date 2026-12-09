# OpenP2000 P2000 port

This branch starts a native Rust/Slint LIVI 10.2 port for the Mr12Volt
P2000/Box-P260. It retains the existing physical Linux 3.4 kernel and targets
1280×480 for the wide BMW CIC display.

## Implemented source

- `native/crates/livi-ui/examples/openp2000_simulator.rs`: actual inherited Slint
  screens, software framebuffer platform, real D-pad key press/release events,
  deterministic navigation checks and labelled simulator replay frames.
- `native/crates/openp2000-ark-video`: common CarPlay AVCC / Android Auto Annex-B
  ingress, bounded ownership, reference/display holds, legacy GNU ARM32 decoder
  adapter and encoded replay CLI.
- Desktop windowing features remain the default for the inherited LIVI binary;
  the new software target builds with `--no-default-features`.

Use the pinned `beta-2026-10-18` Rust toolchain. Existing upstream crates are
reused; optional image loading and system-font discovery are enabled without
adding a target desktop stack. Retain `NOTICE` and all upstream attribution.

```sh
cargo test --manifest-path native/Cargo.toml -p openp2000-ark-video
cargo test --manifest-path native/Cargo.toml -p livi-ui \
  --example openp2000_simulator --no-default-features
cargo build --manifest-path native/Cargo.toml -p livi-ui \
  --example openp2000_simulator --no-default-features
```

This exploratory fork supplies `platform/p2000/` for isolated cross
compilation, vendor-runtime compatibility and disposable UBIFS/QEMU simulation.
Firmware inputs and generated binaries remain local. The software-only UI is
static ARM32 musl; the separate legacy adapter is GNU ARM32 for loading the
original glibc vendor libraries.

## Qualification

The UI runs as an actual ARM32 executable inside the existing firmware VM.
D-pad/model/framebuffer tests, inherited native UI checks and synthetic CP/AA
H.264 software replay pass. The GNU adapter runs through the original loader.
The simulator does not emulate ARK hardware and correctly rejects ASIC use.

The full native phone/core lifecycle is not yet connected to this standalone
UI executable. Actual phone sessions, MCU/vehicle/audio handoffs, Hantro output,
cache/scanout lifetime and physical CPU/RAM limits require integration and
on-unit qualification. This branch has not changed or flashed the working Pi,
the P2000 unit or a distributed firmware image.

See [the complete simulator report](P2000_SIMULATOR.md). No exploratory change
is to be merged into the P2000 main branch or enabled in its firmware builds
unless the user explicitly requests that integration.

The separate P2000 repository is a read-only firmware/simulator input. Its
main branch is not an integration destination for this experiment.
