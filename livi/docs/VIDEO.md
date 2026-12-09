> Exploratory OpenP2000 branch only. No production P2000 integration is implied.

# OpenP2000 feasibility and P2000 video pipeline

A P2000-specific fork of the native Rust/Slint LIVI is a credible project.
The actual UI and CarPlay/Android Auto session implementations are available
as Rust source. They can be adapted above the existing ARK kernel and hardware
interfaces. This is stronger source coverage than an SDK integration around
prebuilt projection libraries, although no full P2000 build or hardware port
has been demonstrated.

## Correct source checkout

The intended source is `<workspace>/PiMost/LIVI`, commit
`1041ca40a7297ec76c5510e022dd09302db5b4a1`: OpenP2000, based on native LIVI 10.2.
Its workspace is under `native/` and its UI uses Rust/Slint. The separate
`<workspace>/LIVI` directory is an older Electron codebase.
Earlier Electron, React, Node and C++ receiver conclusions from that checkout
are superseded for this assessment. The UI does not need to be recreated merely
to remove Electron.

Source identities and limits are recorded in
[the evidence record](evidence/video-pipeline.json). The ARK SDK baseline remains
`6a717a73bec1f0f1134d7fcf443ba71f6706cdda`.

## Reusable code and required backends

| Component | Source available | P2000 adaptation |
| --- | --- | --- |
| Native interface | `livi-ui`, `livi-ui-model`, existing Slint screens | Reuse the screens/model. Add an ARK framebuffer/input platform or another compatible display backend. |
| CarPlay | `livi-cp`, iAP2/authentication crates, `livi-screen-stream` | Connect P2000 transports and authentication; feed H.264 into an ARK screen sink. |
| Android Auto | `livi-aa-stack`, `livi-aa-proto`, related session code | Adapt transport/control/audio; route the negotiated H.264 stream into the same accelerator backend. |
| Hardware decoding | SDK `hx170dec/software/src/` | Build Hantro parser, picture management and ASIC control with a DWL adapter compatible with the original 3.4 driver. |
| Display/audio/vehicle | ARK source plus examined P2000 libraries and firmware contracts | Preserve MCU, audio routing, reversing and input ownership while replacing visible UI and projection stages. |

The UI manifest enables both femtovg and the Slint software renderer. The
existing `livi-ui/examples/openp2000_preview.rs` renders the actual UI through
`MinimalSoftwareWindow`, so reusing the native screens without a browser is
already supported by source and development checks. That preview does not
provide a production ARK framebuffer/input backend. Production currently uses
winit/Wayland, and the compositor/media stack assumes interfaces different from
the P2000's vendor framebuffer.

A compact first target should use one main H.264 projection stream, the existing
kernel and native audio/vehicle services. Optional cluster streams, video effects
and desktop/platform services need separate resource and compatibility checks.
The ~172 MiB usable-memory baseline makes allocation, rendering and process
budgets significant, but no OpenP2000 memory or CPU use has been measured.

## Current copies and ownership

The previously traced P2000 path allocates an encoded payload, receives and
decrypts it in place, then copies NAL units into a reusable hardware-addressable
input buffer. Hantro returns decoded-plane bus addresses for
`ARKFB_SET_WINDOW_ADDR`. No decoded-pixel copy was found at this userspace
boundary. This is not an end-to-end zero-copy or scanout-lifetime qualification.

The correct Rust LIVI screen path has an explicit `ScreenSink` interface in
`livi-screen-stream/src/lib.rs`, with configuration, frame and start callbacks.
Its receiver appends TCP chunks to a Vec accumulator and drains processed bytes.
Crypto creates an owned Vec from ciphertext and decrypts in place; the frame
callback borrows that temporary plaintext. The GStreamer sink in
`livi-video-player/src/lib.rs` copies the data again into a Gst buffer.

An ARK sink can avoid the GStreamer copy and its framework, while using the
existing decoder/display APIs. An asynchronous sink cannot retain the borrowed
slice after the callback. Removing the earlier plaintext staging copy requires
an allocator/ownership extension that lets decryption target an acquired
physical input buffer and holds it until the ASIC has consumed it.

The proposed path is:

```text
Rust CarPlay or Android Auto session
    -> owned reusable decoder input buffer
    -> validated H.264 framing
    -> Hantro hardware decode through stock-compatible DWL
    -> decoded YUV bus addresses
    -> ARK display plane
    -> release after decoder and display consumers finish
```

The decoder accepts both a CPU pointer and a stream bus address, and returns
decoded pointers/bus addresses. Its picture-output API does not express a
general external display-release callback. Explicit display holds are therefore
needed before pipelining output: reference-frame use and active scanout must
both prevent premature reuse.

Preserve codec reference decoding while dropping stale decoded presentation
when appropriate. Bound queues, use actual completion/latch semantics, and
handle configuration changes and keyframe recovery. AVCC-to-Annex-B conversion
must honor the negotiated length size and SPS/PPS: four-byte lengths can
potentially be replaced in place after validation; shorter fields may need
headroom or a gather copy. These details remain implementation gates.

Do not substitute the SDK's generic `ark_video.c` unchanged. Its ARK1668 path
copies compressed input and uses a 2D conversion/rotation buffer for RGB565,
which could add work relative to the current direct-YUV CarPlay path.

## Compatibility and first proof

Cross-build the native UI and required Rust services for ARMv7 against an
isolated compatible runtime, without replacing system libraries. Audit actual
syscalls and linked dependencies on Linux 3.4. The repository's ARMv7 musl build
for `livid` is a radio-companion target, not evidence that the complete UI/core
already supports P2000.

The exact `getrandom` 0.4.3 dependency documents a Linux fallback that waits for
entropy and uses `/dev/urandom`; its default backend is not an automatic Linux
3.17 requirement. Preserve the P2000 entropy initialization and test startup
behavior. See the [dependency's primary documentation](https://docs.rs/getrandom/0.4.3/getrandom/#devurandom-fallback-on-linux-and-android).
This does not qualify the rest of the dependency tree.

A useful first proof is the real Slint UI on the P2000 display with native input,
followed by one hardware-decoded H.264 stream through an ARK sink. Measure frame
age, CPU, RAM, allocations, copies and tearing under the same phone workload.
Then integrate CarPlay/AA session lifecycle, audio, wireless and vehicle
handoffs. Existing driver compatibility and [recovery limits](../../../docs/KERNEL.md) apply.

No physical-device or performance qualification follows from this source
assessment. The earlier [stock video checks](../../../docs/evidence/carplay-video.json) remain
valid for their pinned binaries and execution scope.
