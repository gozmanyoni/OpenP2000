# MCU, CAN and MOST findings

This page holds what OpenP2000 needs to know to work with the unit's vehicle
MCU: the serial link, the messages on it, the signals around it, and what was
seen on the unit. OpenP2000 is an independent system and contains no vendor
software, but it talks to the unit's original MCU firmware.

**How this was found.** Partly by watching the unit, partly by static analysis
of the original software, including its MCU firmware. This is not clean-room
work. The analysis itself (addresses, internal structure, package handling)
is not kept here, because OpenP2000 does not need it.

| Label | Meaning |
| --- | --- |
| **observed** | Seen or measured on the tested unit. |
| **static** | Read from the original software, not confirmed on a unit unless it says so. |
| **public** | From a published specification or data sheet. |
| **inferred** | A conclusion or hypothesis, not verified. |

The static findings are for the BMW CIC version of the MCU firmware (v3.8)
unless a section names another. Other cars have their own MCU firmware.

## Hardware and port

| Finding | Label |
| --- | --- |
| The vehicle MCU is marked GD32F105RBT6. It is separate from the ARK SoC that runs Linux. | observed (board inspection) |
| The SoC reaches it on `/dev/ttyS2` (uart2) at 115200 baud, 8N1. | observed |
| The examined unit's configuration has `McuType=16` and `CanType=0`. Other product variants can differ. | observed |
| The MCU has two CAN controllers. | public (GD32F105 data sheet) |

**Frame format** (observed: 38 frames captured, all checksums valid, see the
[capture](../evidence/mcu-uart-capture.json)):

```
FA  sequence  group  command  length  payload...  checksum  AF
```

The checksum is the XOR of every byte before it, `FA` included. A frame is
`length + 7` bytes. This page writes a message as group/command, for example
13/21.

Do not read the live port from a second process to watch the traffic: that
takes bytes away from the program that needs them.

The original system also updates the MCU firmware over this port. OpenP2000
does not, and this repository has no tool or instructions for it. MCU firmware
is specific to a car; nothing here shows that any other package is safe to
flash.

## SoC–MCU link (static analysis, 2026-11-19)

Offline analysis of the original Linux side, the stock 3.4 kernel and the MCU
firmware, for running a replacement kernel alongside the MCU. In this section
"code" means static, and "inferred" is marked as such. What was later confirmed
on the unit is in the dated parts below.

**Port.** `/dev/ttyS2` is uart2, PL011-compatible at `0xE8000000` (stock IRQ 44 =
4.19 `vich` 12). Limcet's P305 tree puts its MCU on uart3; ours is uart2. The
original system opens it raw at 115200 8N1, no flow control, and spaces queued
sends 30 ms apart (code). The stock kernel itself sends nothing to the MCU
(code). Another serial port, ttyS1 at 4800 baud, serves a separate encryption
adapter, not the MCU.

**What the stock SoC sends** (code):

| When | Frames (group/cmd payload) |
| --- | --- |
| 50 ms after the port opens (code) | **13/59 `02 00`** (the ready message; `fa 00 13 59 02 02 00 b0 af`), retried at 300 ms up to 3 times in all; 16/A0 `00`; settings 16/83, 8A, 84, 87, 93, 94 (one byte each); 16/70 (empty) twice; 16/9B `00 00 00 00`; 16/A1 `00`. About 110 bytes. |
| Runtime (code) | Event-driven 16/xx notifications only: 16/98 app mode, 16/72 audio channel, 16/9A phone-link state, 16/99 call state, 16/97 or 16/71 when an app is shown; settings again on user changes or on MCU 16/17. |
| Never (code) | No heartbeat, no ACK of received frames, nothing at ACC-off. The SoC never sends 13/54. |

**What the MCU accepts** (code): frames with bad checksums are dropped
silently and nothing is acknowledged. Notable commands:

| From SoC | MCU effect |
| --- | --- |
| **13/59** | **ready = 1**; replies 13/32 (version text); if ready was 0, restarts its announcement sequence |
| 16/70 | ready = 1; replies 16/12 `01 04 00 10` |
| 13/50 | replies 13/13 status |
| 13/54 | counts as a heartbeat |
| 16/83, 84, 87, 8A, 93, 94, A0 | car-setting bytes, kept over an MCU reset |
| 11/51, 11/70, 11/71 | equalizer gains, frequencies and Q; no reply. See the [equalizer note](../../kernel-boot/k612/research/dsp-eq/README.md) |

Key events (13/21) and the other event reports are sent only while the MCU's
ready flag is 1. Only 13/59 and 16/70 set it (11/58 can in one special case),
and only an MCU restart clears it; SoC silence never does.
A Linux replacement therefore needs to send 13/59 once after the MCU starts.
After a kboot jump the MCU has not restarted, so the flag is still 1 from the
stock session.

**Liveness and power** (code unless noted): after about 20 s without 13/54 the
MCU re-sends 13/13, then repeats it about every 8 s. Because stock never sends 13/54, this is the recurring 13/13 seen in
the live capture. There is no other reaction to SoC silence: no RX timeout,
no SoC reset line, no input from the SoC. The MCU drives PC0 and PC11 low at
init and raises them about 200 ms later (probably SoC power enables,
inferred), so an MCU reset briefly power-cycles the SoC. At ACC-off (PA0 low
and no CAN 0x130/0x1D2/0x3F9 for about 5 s, inferred) it sends 13/13 with the
on bit cleared at 0.4 s and drops PC0/PC11 at 5 s, then enters STOP mode; it
waits for no SoC reply.

**Watchdog.** The stock kernel's `ark_wdt` (`0xE4B00000`) arms only when a
program opens it, and none does. It is also the stock kernel's restart path,
so a replacement kernel needs its own restart handler. A reset seen about 25 s
after all stock userspace was killed in the kboot trials is **not explained**
by either the MCU or the stock watchdog; it remains open.

**Reverse gear: several indicators** (static; GPIO 5 and 13/13 were later observed, see below):

| Layer | Source or signal | Evidence |
| --- | --- | --- |
| MCU input | Chosen by car setting 0x8A "Reverse condition" (sent as 16/8A): 0 Parking Key = park-key CAN 0x24A/0x3AF; 1 Reverse State = a dedicated reverse wire, PC3 (variant 2/3) or PC5 (variant 0/1), active low; 2 Gear Position = gear CAN 0x1D2 / 0x3F9 (R). The camera is used only if 0x83 "Reverse camera" is not None. | code (CAN ID meanings inferred) |
| MCU outputs | PC10 high at once (probably camera power, off 10 s after); PB0/PB1 video-mux select; PA1 and PC7 high about 500 ms after a camera view starts. | code; what each pin is wired to is inferred |
| MCU → SoC UART | **13/13 bit1** = reverse/camera state, sent within 100 ms of a change; 16/16 `{01}` about 500 ms later; while reversing 16/10 radar and 16/11 steering on change. All need ready = 1; a change while not ready is lost. | code |
| SoC kernel | `/dev/carback`: GPIO 5, active low, both edges, 30 ms debounce; the kernel shows the RN6752 camera picture itself if the app does not answer within 500 ms. U-Boot has its own early path on GPIO 5. | code |
| SoC app | Uses GPIO 5 (`/dev/carback`) only. 16/10, 16/11, 16/12 and 16/16 feed the guideline and radar overlay; 13/13 bit1 is ignored. | code |

13/13 **bit0 is headlights**, not reverse: the MCU sets it from the lamp
status, CAN 0x21A (code).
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
| Output | MCU pin PC7 selects the screen: 1 = unit, 0 = OEM CIC (0 at start). It follows a request about 500 ms later while no camera is active. | code; polarity inferred |
| To OEM | On the unit screen, a short press of any controller button except BACK (CAN 0x267); MOST AudioDiskPlayer Stop/Pause. | code; button layout and DeckStatus mapping inferred |
| Menu held | Held on (byte 3 = 2), Menu swaps the picture again, so a long press starts and ends on the same one. | simulator |
| To unit | On the OEM screen, CD while MOST and the emulated-CD source are active; MOST DeckStatus Play. | code; mapping inferred |
| Input gating | While the unit is shown, the MCU hides controller presses and rotation from the CIC (CAN 0x264, 0x267, 0x1B8). | code |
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
release (state 3) a few milliseconds apart. Back held down gives `07` as well,
after its `06` (from the MCU application in an emulator, not yet seen on the
unit). `0a` and `0b` report the screen
switching to the unit and to the OEM system.

**Steering-wheel buttons (13/21), same unit and day, during a CarPlay session:**
next track `09`, previous track `08`, voice `17`, each as a press and a
release 4 ms apart. The phone button produced no frame. Volume buttons were
not tested.

**Limits.** No frame was sent for this section. The static findings come from
an update package, not from a dump of the installed firmware. This unit's
`carsetting.ini` values were not read.

## Touch and panel profile (PCM 3.x, static analysis, 2026-12-21)

Static analysis of the vendor's PCM 3.x packages (MCU v3.3, system of
2025-11-21). What was later seen on one unit, a PCM 3.0 with PDK (Thomas Hack, 2026-12-23 to 30), is marked
**seen**.

**Touch, 13/20.** Five bytes: state, X and Y as big-endian 16-bit values. For
states below 3 the MCU sends coordinates; from 3 (released) on it sends zeros.
An all-zero frame with state 0 exists as an announcement. Like the keys, touch
is sent only while the ready flag is 1. The values
run from 0 to 65025 in steps of 255, because the car delivers 8 bits per axis,
and one axis is inverted. The frame is the same on PCM 3.0 and 3.1. A reader
has to calibrate. That state 1 is a press and 2 a move is inferred from
the key states, and seen. Every value that came was a multiple of 255, and a release always carries
zeros, so the last position before it is the one to use (seen). `p2000-mculisten` forwards 13/20 as a `touch` signal line,
which the UI's small-panel layout reads and calibrates.

**Buttons, 13/21, PCM 3.0 PDK.** Found offline with the MCU firmware in an emulator.
Knob, Back, previous, next and voice work on the unit (seen).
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
| Buttons 0b, 0c, 11 to 14, 19, 1b, 1c | none, and the PCM's own picture |
| CAN 0x512 byte 0 = 01, the programmable button on the steering wheel | none; switches the screen between the PCM and the Mr12Volt box, but only after button 13 has chosen the box (seen) |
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
values and runs on that unit (seen).

**The rest of the PCM 3.0's MCU** (v3.3; found with the firmware in an emulator unless marked):

- **The car's bus is set to listen only,** in all three PCM variants, at 500 kbit/s. No message from Linux
  was found that makes it send. The filter lets in five ids: `111`, `211`, `304`, `370` and `512`. What the
  car's messages mean is in [porsche-997-can.md](../cars/porsche-997-can.md).
- **The MCU sits between the PCM's panel and the PCM,** so it can keep touch and keys from the PCM while our
  picture is shown. The steering wheel is on the bus, and the PCM hears it by itself.
- **Reverse:** 13/13 is `0c` normally and `0e` in reverse (seen). 16/8A = 1 (wire) and 2 (gear on the bus)
  work. 0 (park key) never reacts.
- **Parking sensors:** the firmware has no code that reads any. Its 16/10 is always eight zeros, which on a BMW
  means "nothing near". Here it is missing data, not a free path.
- **The car settings are kept only while the MCU has power.** Without power they fall back to no camera and
  park key, so Linux has to send them at every start.
- **Volume, 11/58:** 0 to 32, one step is 1 dB, 30 is 0 dB and the default.
- The PCM's MCU ignores 11/53, 11/55, 11/57 and 13/53, which the original system also sends.

## CAN messages

The MCU handles these CAN identifiers on a BMW with CIC (static). The meanings
given are the ones used elsewhere on this page; for the rest no meaning is
established, and an identifier alone does not prove one.

| CAN ID | Meaning |
| --- | --- |
| `0x130` | ignition/terminal status, one of the signs that the car is awake (inferred) |
| `0x1B8`, `0x264` | controller rotation (inferred) |
| `0x267` | controller buttons (inferred): byte 2 counts, byte 3 low half 1 pressed, 2 held, 0 let go, byte 4 `C0` for a button, byte 5 which (`01` Menu, `02` Back, `10` CD, others the sources) |
| `0x1D2`, `0x3F9` | gear, including R (inferred) |
| `0x24A`, `0x3AF` | parking sensor key (inferred) |
| `0x21A` | lamp status; the headlight bit in 13/13 follows the switch (observed on the serial side) |
| `0x0C8`, `0x1C2`, `0x1D6`, `0x1F6`, `0x1F7`, `0x273`, `0x4E2`, `0x5E7` | not established |

The SoC does not see raw CAN: only the serial messages above arrive (observed).

## MOST

The unit appears to the CIC as a CD changer on the MOST ring: choosing the CD
changer in the CIC switches to the unit (observed). That fits MOST's public
`AudioDiskPlayer` function block. The MCU handles the MOST messages through an
external network controller (static). A MOST25 INIC of the OS81050 family would
fit, but no marking or schematic confirms the part (inferred).

Linux chooses the source at a high level and does not need to handle MOST
messages. The audio path from the SoC through the DSP to MOST is not proven.

**Microphone over MOST: not established.** Nothing shows that the MOST
controller's audio output is wired to the SoC, or that the car's microphone
could be received. The SoC has a second I2S capture interface (`0xE8200000`),
which the stock kernel labels `cs4334`; that label does not identify a chip or
prove a connection. Before any work on this:

1. identify the controller and trace its serial audio, clock and frame sync
   lines to the SoC or DSP;
2. identify the car's microphone source and the connection it needs, from
   public MOST documentation or measurements;
3. capture samples.

Only then can conversion, latency and echo cancellation be looked at.

## Reading the MCU chip

No dump of the MCU's flash and no tested recovery procedure exist for this
unit. Lifting the readout protection of this chip family erases the flash
(public), so it is not a way to save the original firmware.
