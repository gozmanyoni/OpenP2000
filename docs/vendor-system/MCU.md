# MCU, CAN and MOST findings

This describes the unit's original MCU firmware, as examined on one unit. It is
kept as research for reference. OpenP2000 talks to the same original MCU
firmware, so the protocol facts here still apply. OpenP2000 itself contains no
vendor software.

These findings concern the vehicle-interface MCU and its update package. Nothing
here shows that a modified MCU package is safe to flash.

## What is established

| Finding | Evidence and limit |
| --- | --- |
| Vehicle-interface MCU is identified as GD32F105RBT6 | Board inspection recorded this marking; decoded code independently matches the GD32/STM32F1-compatible peripheral map. This is separate from the ARK Linux SoC. |
| Linux uses the `ark169` serial adapter | Product configuration and Linux adapter analysis identify `/dev/ttyS2`, 115200 baud, 8N1, `McuType=16`, `CanType=0`, `SoundType=0`, and update name `NSX2000App.bin` for the examined P260 configuration. Other product variants can differ. |
| The updater sends the packaged MCU file unchanged | `MCUAdapter_BoxP200` in `libMcuCenter.so` reads the file directly and wraps its bytes in YMODEM. There is no Linux-side payload decryption in this path. |
| BMW CIC v3.8 can be decoded offline | A fixed repeating 128-byte XOR mask after the 16-byte routing header exposes coherent Thumb code and peripheral references. The unchanged package round-trips byte-for-byte. |
| The decoded application includes dual-CAN and an external-controller message stack | Driver references, queues and dispatch code are visible. Exact vehicle meanings and all MOST operation fields are not fully mapped. |
| MOST microphone capture is unproven | Neither an electrical path from the MOST controller into Linux nor the required receive socket configuration has been verified. |

## Package decoding and compatibility

The analysis example was the official BMW CIC v3.8 package (84,340 bytes; the
decoded payload is 84,324 bytes). It is no longer in the repository.

Package bytes `0x00..0x0f` contain the printable routing/version header
`2021_bmwCIC_v3.8`. For payload index `i`, decoding is
`decoded[i] = package[0x10 + i] XOR mask[i % 128]`. The exact mask and explicit
analysis-only patch options are maintained in
[`mcu_xor_decode.py`](../../scripts/mcu_xor_decode.py).

The first 13 blocks of 128 bytes carry a second fixed mask, found on 2026-12-27.
Block `n` has ten letters XORed in, each at `n * 128 + (base XOR n)`:

| Letter | `R` | `u` | `i` | `f` | `d` | `k` | `j` | `W` | `H` | `Q` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Base | `00` | `03` | `1c` | `23` | `34` | `4e` | `52` | `68` | `75` | `7a` |

With both masks removed, all 20 packages examined have a valid stack pointer
(`0x20003ff8` for v3.8), a reset vector and handlers inside the image, and they
encode back byte for byte. The start block was therefore never damaged, and
the older `--initial-sp` and `--repair-v38-vectors` options of the script are
workarounds that are no longer needed. Import the payload into Ghidra as Raw
Binary, `ARM:LE:32:Cortex:default`, at `0x08004000`.

The v3.8 application starts from its own reset vector in a simulated board
(QEMU, 2026-12-27) and sends the version, status and announcement frames known
from the car, with the status frame every 8.1 s as measured there. This is
simulator only. The boot loader is not in the package. A search of the decoded
v3.8 application found no SPI or SDIO base address, FAT text or flash unlock
key, so reading the SD card and writing the flash appear to be the boot
loader's work. Whether it checks an update, and whether it looks at the card at
every power-up or only when the application asks, is still unknown.

The extraction tool's legacy `platform code` label for payload-prefix bytes
is not a confirmed semantic interpretation; only the byte values are observed.

The examined corpus included eleven BMW CIC releases, v1.5 through v3.8, plus
other platform packages. Identical decoding behavior across every historical
and platform package has not been established. A printable header accepted by
the decoder is a syntax check, not compatibility validation.

One user-reported test successfully flashed a BMW CIC payload on a
Mercedes-labeled unit after changing its filename and 16-byte target header.
This demonstrates acceptance for that particular pair. It does not establish
vehicle compatibility, equivalent firmware, or universal absence of integrity
checks. Payload differences remain after the routing header; changing the tag
does not convert platform-specific application code.

## Linux-to-MCU transport

The updater lives in `libMcuCenter.so` (`sendYModemDatas`, `checkMCUUpdateFile`, `sendUpdateFileInfo`, `sendUpdateFileData`).

The metadata frame contains filename and decimal file size in 128 bytes.
YMODEM frames carry block number/complement and CRC16; data uses 128- or
1024-byte frames with final zero padding. A capture recovers the packaged
update, rather than an installed flash image.
[`mcu_firmware_extract.py`](../../scripts/mcu_firmware_extract.py) validates frame
complements/CRC, removes retransmitted blocks and trims declared-size padding:

```sh
python3 scripts/mcu_firmware_extract.py extract-ymodem tx_capture.bin \
  --output /tmp/recovered-mcu-update.bin
```

The input must contain the separated SoC-to-MCU byte stream. Do not read the
live `/dev/ttyS2` from a competing process to sniff traffic: that can consume
bytes intended for the native adapter. The normal command protocol's complete
wire framing and checksum are not documented as verified here.

## SoC–MCU link (static analysis, 2026-11-19)

Offline analysis of three sides, for running a replacement kernel (Linux 4.19)
alongside the MCU: the vendor `libMcuCenter.so`/`libMsnCommons.so`, the
decoded v3.8 MCU application (linked base `0x08004000`), and the stock 3.4
kernel `Image`. "Code" means read from
clean code; "inferred" means reasoning or code in the damaged span of the
decoded image (`0x08004000`..about `0x08004700`, scattered bytes XOR'd with
printable letters, covering reset/`main` init and ACC power handling).

**Port.** `/dev/ttyS2` is uart2, PL011-compatible at `0xE8000000` (stock IRQ 44 =
4.19 `vich` 12), from the stock kernel's own resource table (ttyS0..3 =
`0xE4200000`, `0xE4E00000`, `0xE8000000`, `0xE8100000`). Limcet's P305 tree
puts its MCU on uart3; ours is uart2. Userspace opens it
`O_RDWR|O_NOCTTY|O_NONBLOCK`, `cfmakeraw`, 115200 8N1, no flow control, and
spaces queued sends 30 ms apart (code). The stock kernel contains MCU-UART
helpers (`uartx_init_for_mcu` on ttyS2, an animation handshake on ttyS3),
but nothing calls them, so the kernel itself sends nothing to the MCU (code).
The encrypted `fa 00 ff ff…` heartbeat every 3 s goes to a separate encryption
adapter on ttyS1 at 4800 baud, not to the MCU.

**What the stock SoC sends** (`MCUAdapter_MsnDecoder` → `CarA300` → `MCUAdapter`):

| When | Frames (group/cmd payload) |
| --- | --- |
| 50 ms after the port opens (code) | **13/59 `02 00`** (`sendReadyData`; `fa 00 13 59 02 02 00 b0 af`), retried at 300 ms up to 3 times in all; 16/A0 `00`; settings 16/83, 8A, 84, 87, 93, 94 (one byte each); 16/70 (empty) twice; 16/9B `00 00 00 00`; 16/A1 `00`. About 110 bytes. |
| Runtime (code) | Event-driven 16/xx notifications only: 16/98 app mode, 16/72 audio channel, 16/9A phone-link state, 16/99 call state, 16/97 or 16/71 when an app is shown; settings again on user changes or on MCU 16/17. |
| Never (code) | No heartbeat, no ACK of received frames, nothing at ACC-off. The SoC never sends 13/54. |

**What the MCU accepts** (code, clean span): RX is interrupt-driven into a
128-byte ring; bad checksums are dropped silently and nothing is
acknowledged. Notable commands:

| From SoC | MCU effect |
| --- | --- |
| **13/59** | **ready = 1**; replies 13/32 (version `bmwCIC_250707` + strap characters); if ready was 0, restarts its announcement sequence |
| 16/70 | ready = 1; replies 16/12 `01 04 00 10` |
| 13/50 | replies 13/13 status |
| 13/54 | resets the SoC heartbeat counter |
| 16/83, 84, 87, 8A, 93, 94, A0 | car-setting bytes, saved to backup registers (survive an MCU reset) |
| 11/50, 11/51, 11/58, 11/70, 11/71 | 11/10 reply, display text and label buffers |

Key events (13/21) and the other event reports are sent only while the RAM
ready flag `0x20000010` is 1. Only 13/59, 16/70 (or 11/58 during a strap-change
window) set it, and only MCU initialisation clears it; SoC silence never does.
A Linux replacement therefore needs to send 13/59 once after the MCU starts.
After a kboot jump the MCU has not restarted, so the flag is still 1 from the
stock session.

**Liveness and power** (code unless noted): after about 20 s without 13/54 the
MCU re-sends 13/13 and re-applies its video-switch outputs, then repeats about
every 8 s. Because stock never sends 13/54, this is the recurring 13/13 seen in
the live capture. There is no other reaction to SoC silence: no RX timeout,
no SoC reset line, no input from the SoC. The MCU drives PC0 and PC11 low at
init and raises them about 200 ms later (probably SoC power enables,
inferred), so an MCU reset briefly power-cycles the SoC. At ACC-off (PA0 low
and no CAN 0x130/0x1D2/0x3F9 for about 5 s, inferred) it sends 13/13 with the
on bit cleared at 0.4 s and drops PC0/PC11 at 5 s, then enters STOP mode; it
waits for no SoC reply.

**Watchdog.** The stock kernel's `ark_wdt` (`0xE4B00000`) arms only on open,
ioctl or `/proc/wdt`; no stock rootfs file references it, and it is also the
stock kernel's restart path, so a replacement kernel needs its own restart
handler. The reset about 25 s after all stock userspace was killed during the
kboot trials is therefore **not explained** by either the MCU or the stock
watchdog code; it remains open.

**Reverse gear: several indicators.** Static code on all three sides:

| Layer | Source or signal | Evidence |
| --- | --- | --- |
| MCU input | Chosen by car setting 0x8A "Reverse condition" (sent as 16/8A): 0 Parking Key = park-key CAN 0x24A/0x3AF; 1 Reverse State = a dedicated reverse wire, PC3 (variant 2/3) or PC5 (variant 0/1), active low; 2 Gear Position = gear CAN 0x1D2 / 0x3F9 (R). The camera is used only if 0x83 "Reverse camera" is not None. | code (CAN ID meanings inferred) |
| MCU outputs | PC10 high at once (probably camera power, off 10 s after); PB0/PB1 video-mux select; PA1 and PC7 high about 500 ms after a camera view starts. | code; what each pin is wired to is inferred |
| MCU → SoC UART | **13/13 bit1** = reverse/camera state, sent within 100 ms of a change; 16/16 `{01}` about 500 ms later; while reversing 16/10 radar and 16/11 steering on change. All need ready = 1; a change while not ready is lost. | code |
| SoC kernel | `/dev/carback`: GPIO 5, active low, both edges, 30 ms debounce; the kernel starts RN6752 capture to the video layer and hides fb0 if the app does not answer within 500 ms. U-Boot has its own early path (`reversingtrack` partition, GPIO 5 handler). | code |
| SoC app | `libCarReversing` reads `/dev/carback` only (ioctl 0x9a00 ready, 0x80049a03 status, then one-byte reads) and sets app-state 4. MCU 16/10, 16/11, 16/12, 16/16 feed only the guideline/radar overlay. For McuType 16 the app ignores 13/13 bit1. | code |

13/13 **bit0 is headlights**, not reverse: the MCU sets it from CAN 0x21A lamp
status and the app's only consumer of the resulting app-state 8 is
`switchHeadLightState()` (code; "headlight" from that consumer). The
`CarSignalsWatch` sysfs GPIO 30/31 watcher (handbrake, headlight) is off on
P260 (`EnableWatchIOStatus` defaults to ProductType 1; P260 is 2).
Confirmed on the unit under 6.12 (2026-11-23): the status frame arrives about
every 8 s and on a change, bit0 follows the headlight switch, and CarPlay's
day/night look follows it through the listener's
`{"signal":"headlight","on":...}` line and `openp2000-keys --headlight-night`
(user report). Receive only: nothing is sent to the MCU for it.

**Screen switching (OEM CIC vs unit).** The user reports that Menu returns
the car screen to the original CIC, and that selecting the emulated CD
changer in CIC switches back to the unit; neither produced a UART frame under
4.19. The MCU code agrees (static analysis):

| Item | Finding | Evidence |
| --- | --- | --- |
| Output | PC7 selects the screen: 1 = unit, 0 = OEM CIC (init 0). State `0x20000011`, written only by `FUN_0800f3d6`, copied to PC7 about 500 ms later while no camera is active. | code; polarity inferred |
| To OEM | On the unit screen, a short press of any controller button except BACK (CAN 0x267); MOST AudioDiskPlayer Stop/Pause. | code; button layout and DeckStatus mapping inferred |
| To unit | On the OEM screen, CD while MOST and the emulated-CD source are active; MOST DeckStatus Play. | code; mapping inferred |
| Input gating | While the unit is shown, the MCU hides controller presses and rotation from the CIC (zeroes Data[3] of 0x264/0x267, drops 0x1B8). | code |
| SoC visibility | No SoC command changes it (16/97 no-op, 16/71 unhandled) and no frame reports it; only emulated-source changes send 13/21 keys `0a` (unit) / `0b` (OEM), when ready. | code |
| Cameras | An active camera overrides PC7 (1, or 0 for an OE camera via 16/83); afterwards the previous choice returns. A short controller press cancels the camera and selects OEM. | code |

So a replacement kernel and userspace need nothing for screen switching; the
MCU owns it.

**Hardware check of GPIO 5.** The stock app's only reverse input is GPIO 5, so
something must drive it, most likely an MCU output (PA1 or PC7, possibly
inverted), but no wiring is proven. On the generic ARK1668 pin map pad 5 is
LCD R3 in RGB888 mode (pinctrl register `0xE49001C0` bits 12–15, value 1),
and Limcet's P305 notes conclude their GPIO 5 is not real and reverse comes
only over the MCU link. Reading that mux field and the GPIO 5 level on the
unit, and checking `/proc/interrupts` for `carback` on the stock system, would
settle which applies here. For a replacement kernel, 13/13 bit1 is an
alternative reverse source that needs no extra wiring.

Read-only check on the unit (stock 3.4, 2026-11-19, parked, not in reverse):

| Read | Value | Meaning |
| --- | --- | --- |
| pinctrl `0xE49001C0` | `0x11111111` | pad 5 (bits 12–15) = function 1, LCD R3 on the generic map |
| GPIO bank 0 `0xE4600000` MOD / RDATA / INTEN / debounce | `0xFFFFFEF8` / `0x0000012D` / `0x20` / `0x20` | line 5 is an input with interrupt and debounce enabled, as the kernel set it; level high (not reversing) |
| GPIO 5 level, 200 samples | 200 high, 0 low | steady, so the input does not see changing LCD pixel data |
| `/proc/interrupts` | `69: 0 GPIO carback` | the reverse interrupt is registered and has not fired since boot |

**Reverse test (same boot, user shifted in and out of reverse six times in
about 23 s, read-only sampling every 0.5 s):** GPIO 5 went low on every
engagement and high on every release, with no flicker; the `carback` IRQ
counted all 12 edges (0 before the test). The stock kernel logged
`dvr_enter_carback` / `dvr_exit_carback` and `ARKFB_HIDE_WINDOW when carback`
each time, and detected the camera as 720P25 then `CVBS_NTST` (an analogue
NTSC camera via the RN6752). So **GPIO 5 is the real reverse input on this
unit**; Limcet's P305 conclusion does not apply. The GPIO 5 input evidently
does not follow pinctrl pad 5 (LCD R3); which physical pin it reads, and which
signal (an MCU output or the reverse wire) drives it, are not established.
For a replacement kernel, reverse can come from GPIO 5 (what stock uses) or
from MCU 13/13 bit1 on the UART.

**Live MCU traffic under Linux 4.19 (2026-11-19, receive-only listener, see
[`kernel-boot/README.md`](../../kernel-boot/README.md)):** 13/13 every 8.1 s with no 13/54 from the SoC;
controller rotation as keys 03 and 04 (press/release pairs); Menu and CD
presses produced no UART frame. In reverse the order was 13/13 bit1, then
16/16 `01` after 400 ms, then GPIO 5 low after about 450 ms (446–452 ms over
four transitions, the same lag on release); 16/11 and 16/10 followed while
reversing. The fixed lag matches the MCU outputs that change about 500 ms
after a camera view starts, so GPIO 5 is very likely an MCU output (inferred
from timing, not traced).

**iDrive controller key codes (13/21), read on the unit under Linux 6.12 on
2026-11-22 with the receive-only listener:** rotate left `03`, rotate right
`04`, tilt up `01`, tilt down `02`, tilt left `0c` (sent twice within about
4 ms), tilt right `0d`, push `05`, Back `06`. Each is a press (state 1) and a
release (state 3) a few milliseconds apart. `0a` and `0b` report the screen
switching to the unit and to the OEM system.

**Steering-wheel buttons (13/21), same unit and day, during a CarPlay session:**
next track `09`, previous track `08`, voice `17`, each as a press and a
release 4 ms apart. The phone button produced no frame. Volume buttons were
not tested.

**Limits.** No frame of this was sent or captured on hardware for this
section. The MCU findings come from the v3.8 package, whose
version string can be constructed to match the unit (`bmwCIC_250707B000`) but
which is not a dump of the installed flash. Per-unit `carsetting.ini` values were not read.

## Touch and panel profile (PCM 3.x, static analysis, 2026-12-21)

From the vendor's PCM 3.x MCU package v3.3 and its Porsche/XF system package
of 2025-11-21. Offline only: neither frame has been captured on a unit.

**Touch, 13/20.** Five bytes: state, X and Y as big-endian 16-bit values. For
states below 3 the MCU sends coordinates; from 3 (released) on it sends zeros.
An all-zero frame with state 0 exists as an announcement. Like the keys, touch
is sent only while the ready flag is 1. The car delivers 8 bits per axis; the
MCU multiplies by 255 (0..65025) and inverts one axis. X and Y come from
swapped source bytes on PCM 3.0 and 3.1, so the frame is the same for both. A
reader has to calibrate. That state 1 is a press and 2 a move is inferred from
the key states. `p2000-mculisten` forwards 13/20 as a `touch` signal line,
which the UI's small-panel layout reads and calibrates.

**Buttons, 13/21, PCM 3.0 PDK.** Found by running the firmware in an emulator.
The numbers are the panel's; which printed button has which is not known. The
key codes are those of the iDrive controller above, so the default key map
fits. Press and release are sent together.

| Input | Key code |
| --- | --- |
| Knob turned, panel messages 46 and 45 | `03` and `04`, one to three times by speed |
| Knob pushed, button 23 | `05`, when let go |
| Button 1a | `06` (Back), when let go |
| Buttons 01 and 02 | `08` and `09` (previous, next) |
| Steering wheel, CAN 0x512 byte 0 = 02 | `17` (voice) |
| Buttons 09 and 0a | `0b`, and the PCM's own picture |
| Buttons 0b, 0c, 11 to 14, 19, 1b, 1c; CAN 0x512 byte 0 = 01 | none, and the PCM's own picture |
| Button 13 while the PCM's picture shows | `0a`, and the unit's picture |

There is no code for tilting or Home. `k612/tools/p2000-mcu-sim.py` plays this
MCU on a pty for the real listener.

**Panel profile, 16/04.** Two bytes, a big-endian number N. The original
system then applies its panel profile N through the `arkdata` partition. The
PCM firmware chooses between two, by input pins read at start:

| Reported version | Profile | Output |
| --- | --- | --- |
| `PCM3.1...` | 14 | 800x480 |
| `PCM3.0...`, `PCM3.0PDK...` | 15 | 400x240 |

The kernel in this package is byte-identical to the 2022-11-21 one the stick
tool knows. The device tree (`k612/ark1668-p2000-spike.dts`) has the 400x240
values; not yet seen on a unit.

## Decoded CAN and MOST implementation

The v3.8 decoded image contains CAN driver references at `0x40006400` and
`0x40006800`, controller initialization at `0x080092be` and `0x08009a12`, and
a 20-entry software frame queue at `0x0800a1b2`/`0x0800a264`. Dispatchers at
`0x08002b18` and `0x08002f7a` handle identifiers including `0x0c8`, `0x130`,
`0x1b8`, `0x1c2`, `0x1d2`, `0x1d6`, `0x1f6`, `0x1f7`, `0x264`, `0x267`,
`0x273`, `0x4e2` and `0x5e7`. Their vehicle-specific meanings require further
mapping; identifiers alone do not establish button or signal semantics.

The I2C/message cluster at `0x080087a0..0x08009207` writes variable-length
messages using address byte `0x40` and reads through `0x41`. These are the
write/read address bytes, equivalent to seven-bit address `0x20`. Message
builders, segmented-message parsing at `0x0800c40a`, and the dispatcher at
`0x0800f4c0` strongly support an external MOST INIC control stack. An
OS81050-family MOST25 controller is consistent with this behavior; the exact
fitted controller is not confirmed by a readable marking or schematic.

Value `0x31` in message construction at `0x0800eeb6` is consistent with MOST's
`AudioDiskPlayer` FBlock and CD-changer-style emulation. Complete field and
operation semantics have not been recovered. Linux's P200 adapter sends source
selection through command group `0x80`, command `0x0a`; this supports high-level
Linux control with MCU-managed MOST messaging. It does not show PCM traversing
the MCU, or prove the complete SoC/DSP/INIC sample path.

Useful exports can be regenerated with
[`ExportMcuAnalysis.java`](../../scripts/ghidra/ExportMcuAnalysis.java),
[`ExportAllMcuDecomp.java`](../../scripts/ghidra/ExportAllMcuDecomp.java),
[`ExportMatchedDecomp.java`](../../scripts/ghidra/ExportMatchedDecomp.java) and
[`DumpMcuReset.java`](../../scripts/ghidra/DumpMcuReset.java).
Function addresses refer to this decoded v3.8 import, not other releases.

## Car data (experiment, 2026-12-27; first build confirmed on one car)

A modified copy of the v3.8 application can report values it hears on the car
bus. It has run on one car (below) and no release contains it. Our code, the
tool that adds it to the vendor's package and the test are in
[`mcu/`](../../mcu/README.md); the format is in
[`mcu/PROTOCOL.md`](../../mcu/PROTOCOL.md). It only listens: nothing is added
to or changed on the bus.

| Direction | Frame | Payload |
| --- | --- | --- |
| Linux to MCU | `16/C0` | `n`: report every `n` x 100 ms (1..50), 0 stops; ends by itself after 30 s |
| Linux to MCU | `16/C1` | up to 16 big-endian words, the CAN messages to pass on: bits 0-10 id, bit 15 from the CIC's side, bit 14 only those whose first byte ends in bits 11-13 |
| MCU to Linux | `16/42` | 12 bytes, one such message (version 2, its word, its age in s, its 8 bytes): soon after it changed, and each again in turn, while `16/40` is on |
| MCU to Linux | `16/41` | `01 f v 00`, once after each `13/59`: `f` bit 0 car data, bit 2 `16/C1`; `v` = which values (the "seen" bits of `16/40`) |
| MCU to Linux | `16/40` | 20 bytes, laid out in `forward_car` of `kernel-boot/k419/tools/mculisten.c` |

`p2000-mcu-ready --car-data N` builds the request, and `p2000-mculisten` turns
each report into a `{"signal":"car",...}` line that leaves out what the car did
not send. The stock v3.8 application ignored `16/C0` in the simulator. `16/41` is
how the UI knows: the listener passes it on as `{"signal":"mcu","car":255}`,
and without it the test build shows no Telemetry row, sends no request and
leaves CarPlay the whole screen. The modified copy reports the version
`bmwCIC_OP3801` (`OP3803` with `16/C1`) plus the strap characters, where v3.8 has `bmwCIC_250707`.
No released image has any of this.

With made-up bus traffic, a change on the bus reached the test build's gauges
after 182 ms on average and 304 ms at most, at five reports a second. The unit
is slower than the computer this ran on. The pedal byte's scale (254 = 100 %)
is an assumption.

A public K-CAN log of a 2008 E90 M3 (veikkos/e90-can-cluster, 115 s, up to
16 km/h) was then replayed whole. All values the gauges use are on that bus,
and each report matched the log. In the log, `1A0` speed fits the engine speed
at the published first and second gear ratios. That car sends battery voltage
(`3B4`) about every 5 s and fuel and range (`330`) every 10 s, so a listener
must keep them that long; torque (`0A8`) reads about -85 Nm with the engine
off, and is negative off the throttle; the test build shows no power or torque
below 0, and `--` for all engine values at 0 rpm. The pedal byte only reached 56, so its scale is still open, as are high
speed, high load and other cars.

Tyres: `31D` (flat tyre monitor, sent by the DSC every 5 s in that log, always
`00 FE` there) has byte 0 = 0 fine, 1 flat tyre, 3 being reset, as published by
superwofy/E9X-M-CAN-Integration-Module. It does not say which wheel. Cars with a
sensor in each wheel (RDC) also send `31C`; mr-perfekt/bmw-cic-tpms gives bytes
2 to 6 as front left, front right, rear left, rear right and spare, 25 mbar a
step, `FF` for none, seen on an E63. The recorded M3 sends no `31C`. Counting
those bytes from 0, and how often `31C` comes, are assumptions here, so the
listener logs the bytes as they are. Both only need listening. In the simulator
a flat tyre reached the test build's panel after 130 ms.

On the car (owner's E90 M3 with CIC, 2026-12-27): the first build
(`bmwCIC_OP3801`, without the tyres) was flashed from the SD card and reported
live values; music and video played as before. The log's last report, engine off,
has all eight "seen" bits: 0 rpm, 81 °C coolant, 89 °C oil, 12.6 V, 47 l, 307 km,
26 °C outside. So the car goes on sending after the engine stops, and the age
limits do not clear the gauges; 0 rpm has to be read as "engine off". Each value
was not compared with the car's own display, and flashing back to stock was not
tried.

With `16/C1` the MCU knows nothing of what it passes on: ids are asked for and
bytes decoded in the UI (`relay.rs` of the test build), so another message needs
neither a new MCU application nor a new kernel image. The test build asks for
`31D`, `31C`, the first three frames of `336`, `2FC` (doors, bonnet, boot),
`2FA` (front passenger's seat) and, from the CIC's side, `34A`. It shows `336`
as a banner over CarPlay and tells CarPlay the rest. The position is never
logged or saved. Whether an iPhone shows any of it is not known.

On the car (2026-12-27): the owner reported that the unit image of that day and
`bmwCIC_OP3803` work well together. No tyre pressures arrived, so that car
probably has no wheel sensors; single messages were not checked in a log.

Boost, manifold pressure, air mass and cylinder fill are in neither of two public
message lists (superwofy's DBC, opendbc's `bmw_e9x_e8x.dbc`). `1D0`, every
100 ms, has a count of the fuel injected (bytes 4-5, microlitres, wraps) and the
air pressure outside (byte 3, x 2 + 598 hPa), by superwofy's DBC. In the
recorded M3 these give 1016 to 1022 hPa and, with 0.5 l a cylinder and 14.7 : 1,
a fill of about 22 % at a warm idle. Full throttle is not in that log, so whether
it can give boost is open. The next test build shows an estimate from engine
speed, pedal and torque, and logs `1D0` at full throttle (simulator only).

Messages for the above and candidates (names from the DBC of
superwofy/E9X-M-CAN-Integration-Module unless said otherwise):

| ID | Content | State |
| --- | --- | --- |
| `336` | the instrument cluster's list of active check control messages, up to three numbers a frame | in the recorded M3 (number 164, washer fluid low). Texts: 396 numbers for E8x/E9x/E6x/E7x in their own words in Expos-AI/Klemme15 (GPL-3.0, `check-control.json`), not checked on a car here |
| `388` | the car's type, from the CAS: model, body, cylinders, gears, fuel, steering side, gearbox, power class, country, engine size | not in the recorded M3; asked for by the next test build, to tell cars apart |
| `338`, `592`, `5C0` | check control: dialog, and messages of single units | `592` and `5C0` in the recorded M3, `338` not |
| `34A` | position from the CIC's navigation, longitude and latitude, 180/2^31 degrees a step | not in the recorded M3; needs a CIC with navigation |

`34A` comes from the CIC's side, which the application receives in another
place than the car's side (calls at `0x08005250` and `0x0800521A`); since build
03 the car data patch can pass on messages of both. A position must stay out of the logs.
Stored fault codes are not broadcast: reading them means sending requests.

## MOST microphone capture: remaining gates

Current code evidence is insufficient to promise a firmware-only microphone
feature. The MCU emits `0x4002` with `03 00 03 00`, `0x4032` with
`03 00 00 00 04 00` and `02 01 00 00 04 00`, and `0x4052` with state-derived
bytes. Their shape resembles port/socket/connection setup, but exact numeric
API mappings and socket directions remain unverified. They must not be labeled
as confirmed receive or transmit configuration.

The original Linux 3.4 kernel independently contains real ARK audio
capture and device-to-memory DMA support. Its second DAI link uses
`ark_i2s_dev.1` and the vendor label `ark_cs4334_dev`/`cs4334`, with MMIO base
`0xe8200000` and FIFO `0xe8200080`. Those driver labels do not identify a
physical CS4334 chip or prove that the input is connected to the INIC. This
known capture interface is not evidence of a spare receive input, arbitrary
MOST frame access or MediaLB support.

Before implementing MOST microphone input, establish the exact controller and
trace its serial-audio output, clocks and frame sync to the SoC or DSP; identify
the BMW microphone source and required connection; verify matching controller
API definitions and capture samples. Only then can Linux format conversion,
latency/AEC work and CarPlay/Android Auto integration be evaluated. No custom MCU
functionality or MOST microphone capture has been confirmed.

For a future physical dump, preserve the original bytes and hash before
analysis. An SWD readout-protection unlock commonly entails mass erase; it is
not a way to recover protected firmware. No direct physical MCU flash dump or
validated recovery procedure is currently recorded.
