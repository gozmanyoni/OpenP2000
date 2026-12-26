# Reverse camera in a test build: 0.7.0-alpha.revcam1 (2026-12-22)

Local test build for the owner, branch `test/revcam1` (never pushed), on top of `117bcb8`. It puts
the reverse camera driver (`src/revcam/ark-revcam.c`, `reverse-camera.md`) into the image and loads
it at boot. Nothing in this note has run on the car. Before this build no release carried the
driver: the owner's reverse view (`reverse-camera.md` section 10) showed the UI's guide lines over an
opaque black camera area.

Legend as in `reverse-camera.md`: **[V]** verified (code, log or the unit), **[I]** inferred,
**[U]** unknown, needs the car.

## 1. Which layer, in which order

The LCD controller has five layers: 0–2 OSD1–3, 3 VIDEO1, 4 VIDEO2. The UI draws on OSD1 (fb0),
CarPlay's decoder on VIDEO2. Priorities: LCDC 0x60 holds VIDEO1 [2:0], OSD1 [10:8], OSD2 [18:16],
OSD3 [26:24]; 0x64 [2:0] VIDEO2; the values are a permutation of 0..4.

- Live values `03000204` / `00033001` (stick dump `coldboot.txt`, speedtest13): VIDEO1 4, OSD1 2,
  OSD2 0, OSD3 3, VIDEO2 1 [V]. Nothing in our LCD driver writes 0x60/0x64 [V].
- CarPlay (VIDEO2, 1) shows only through OSD1 (2) pixels with alpha 0 [V]: a higher number is
  higher up [I].
- 4.19 test of 2026-11-18 (`kernel-boot/README.md`, "Video layer test results"): VIDEO1 (`fb3`),
  set up as stock's library does, never appeared, even with OSD1 transparent; VIDEO2 did [V]. Why is
  [U]: VIDEO1 may need something we do not set, or the order works the other way for it.
- Stock put the camera on VIDEO2, hid OSD1 and drew its guide lines on OSD3 [V].

**Default chosen: VIDEO1 under the UI** (`layer=3 prio=1 hide_video2=1`). While the picture shows,
the driver swaps the VIDEO1 and OSD1 fields of 0x60 (`03000204` → `03000402`), so bottom to top:
OSD2, VIDEO2, VIDEO1, OSD3, OSD1. The UI's guide lines and sensor panel stay on top; the camera is
seen only through the UI's see-through camera area. CarPlay's layer (VIDEO2) is hidden from the
first picture until reverse ends and shown again after, so a camera area without a picture is black,
never the phone. Picture size 848x480 at 0,0: the UI's camera area (1280 minus the 432 px panel).

Why this one: it needs no UI layer of its own, keeps the guide lines, and CarPlay's decoder can keep
writing VIDEO2 during reverse. Risk: if VIDEO1 does not composite at all (the 4.19 result), the
camera area stays black with `showing` = 1. Fallbacks, all without a rebuild (section 3):

- `REVCAM_PRIO=0`: firmware order, VIDEO1 on top of everything [I]; picture without guide lines.
- `REVCAM_LAYER=4`: stock's VIDEO2, the layer proven to composite under OSD1. The driver refuses it
  while VIDEO2 is enabled (CarPlay owns it: log "VIDEO2 is in use"), so test it with the phone
  unplugged.

## 2. What changed

- Driver (`src/revcam/ark-revcam.c`), mode 2:
  - priority swap and VIDEO2 hide as above, both undone when the picture is hidden, when reverse
    ends, at a capture restart and at unload (`display_restore`);
  - never a frozen frame: hidden while the decoder's status has bit 4 (no video; polled every
    `status_ms`=200 and read before the capture starts) and when no new frame came for
    `frame_timeout_ms`=250 (50 ms watchdog timer); shown again with fresh frames (2 discarded first);
  - the LCD driver's exports dereference its register base without a check: the driver calls
    `ark_disp_set_layer_en(3, 0)` first (returns -1 before the LCD driver started) and shows nothing
    if it fails;
  - a decoder that did not answer at load is tried again at the next reverse;
  - `layer_setup` (which prints KERN_DEBUG lines in the LCD driver) only at the first picture of a
    reverse, the frame address per frame;
  - sysfs `showing` ("1" while the picture is up), more fields in `status`.
- Build (`install/inner.sh`): a fifth module group `revcam` (i2c-algo-bit, i2c-gpio of this build,
  ark-revcam built with W=1 `-Werror`). It is in the kernel id, `p2000-modules*.sqsh` and the NAND
  root's `usr/lib/p2000-kmod/<id>/revcam/`. No device tree change: with `board=1` (default) the
  driver creates `i2c-gpio.1` and `p2000-revcam` itself. `install/verify.sh` expects five groups.
- Autostart (`install/p2000-autostart`): reads the settings, loads the group in the background right
  after the UI's start (the LCD driver runs then), status line `revcam ...` before `done`. The MCU
  ready frame and car settings go out earlier (start hook); the driver does not depend on them.
- UI: fork patch 0117 (`--reverse-camera FILE`): while reversing the camera area is see-through
  only while FILE reads 1; read every 100 ms while reversing, a frame drawn only on a change.
  Outside reverse it is not read.
- Stick dump (`install/diag.sh`): `revcam.txt` with the driver's status and parameters, the
  autostart line and the driver's kernel log lines (kernel time stamps).

## 3. Switches (no rebuild)

A file `p2000-revcam.conf` in the stick's top directory, else `/etc/openp2000/revcam.conf` in the
root (the image ships none), else the defaults. Never merged. (Since 0.7.1-rc1, section 6: the
stick's file, else the copy kept from the last stick, else the root's; a stick plugged in while
the unit runs applies too.) `KEY=value`, `#` comments; a bad value
keeps the default, an unknown key is ignored (both logged). Defaults and checks:
`install/p2000-autostart` lines 224–262.

| Key | Default | Meaning |
|---|---|---|
| `REVCAM` | 1 | **0 = off**: nothing is loaded, the reverse view is as in 0.7.0 |
| `REVCAM_MODE` | 2 | 0 read-only probe, 1 capture to RAM only, 2 display |
| `REVCAM_LAYER` | 3 | 3 VIDEO1, 4 VIDEO2 (refused while CarPlay shows on it) |
| `REVCAM_PRIO` | 1 | layer 3: 1 under the UI, 0 firmware order (on top) |
| `REVCAM_HIDE_VIDEO2` | 1 | layer 3: hide CarPlay's layer during the picture |
| `REVCAM_TIMEOUT_MS` | 250 | no new frame for this long hides the picture (60..5000) |
| `REVCAM_STATUS_MS` | 200 | decoder status poll (0 off, 20..5000) |
| `REVCAM_OUT` | 848,480,0,0 | width,height,x,y on the panel |
| `REVCAM_FIT` | stretch | the picture in that area: `stretch`, `shape` (its own shape, black beside it), `crop` (its own shape, cut at the top and bottom). Analogue counts as 4:3, 720p as 16:9 |
| `REVCAM_PANEL` | 1 | UI only: with an area wider than 848 pixels, 1 draws the parking display on top of the picture, 0 leaves it out |
| `REVCAM_CAMERA` | ntsc | decoder start format: ntsc, pal, 720p25, 720p30 |
| `REVCAM_AHD` | 1 | 1 room for 720p cameras (9 MB), 0 PAL and NTSC only (5 MB) |
| `REVCAM_DETECT` | 1 | 1 the format the decoder sees wins, 0 `REVCAM_CAMERA` does (720p: 25 or 30 pictures/s still told apart). `REVCAM`, `_CAMERA`, `_AHD` and `_DETECT` are what Settings > Car > Camera format writes into the kept `revcam.conf` |
| `REVCAM_UI` | 1 | the UI opens its camera area while `showing` = 1 |

Since 2026-12-25 `REVCAM_OUT`, `_PANEL`, `_PRIO` and `_FIT` are what Settings > Car > Camera size and
Camera shape write (fork patch 0545). The UI also writes the choice to the driver's `view` file
(`width height x y fit`), so it counts without a restart, and reads `picture` (`x y width height` of the
whole picture) to place the guide lines. On top of the picture only the car and its bands are drawn, in
solid colours: the UI writes holes or opaque pixels, and half-transparent ones are untested on this
display. Checked offline: driver compiled, sizes
calculated for NTSC, PAL and 720p. On the car (2026-12-26, test image 0.9.1-alpha.cammic1) the owner
reports that the camera worked well; which sizes and shapes were tried is not recorded.

Examples: off — `REVCAM=0`; stock layer — `REVCAM_LAYER=4`; picture on top without guides —
`REVCAM_PRIO=0`; capture only, nothing on screen — `REVCAM_MODE=1`.

## 4. Behaviour (designed; offline only)

- **No video** (decoder status bit 4, as on the unit on 2026-12-07, `90`): nothing is shown, the UI's
  camera area stays black, guide lines as before. Log: `decoder: no video (status 90)`.
- **Video**: after 2 discarded frames the picture shows on VIDEO1 under the UI, VIDEO2 is hidden,
  `showing` = 1, the UI opens its camera area within 100 ms. Log: `picture shown on layer 3 ...`.
- **Video lost mid-reverse**: hidden at the next status poll (≤ 200 ms) or after 250 ms without a
  frame; `showing` = 0, the UI closes the area; VIDEO2 stays hidden until reverse ends. Shown again
  when frames come back.
- **Leaving reverse** (and unload): picture hidden, 0x60 restored, VIDEO2 shown again if it was
  hidden, capture stopped; the UI closes its area. If the CarPlay session ended during reverse,
  VIDEO2 came back with its last (released) buffer; since 0.7.1-rc1 it stays hidden then
  (section 6).
- **Driver or decoder failure**: logged, nothing on screen; CarPlay and the UI untouched.

## 5. Checks

See ARTIFACTS.md for the build's hashes. Run offline:

- `ark-revcam.c` with W=1 and `-Werror` against the install-nand and spike trees: clean; built
  again inside the release build (`w1-revcam.log`).
- `install/autostart-test.sh`: 0 failures (7 new revcam checks). `install/wifi-test.sh` (diag):
  0 failures. `install/init-test.sh`: 0 failures. `install/nand-test.sh`: 4 failures on macOS,
  the same 4 at `117bcb8` (unrelated).
- UI: `cargo test -p livi-ui --example openp2000_simulator`: 101 passed, among them the new camera
  test. Patches 0001–0116 regenerated from the fork and identical to the committed ones.
- The release build (`release/build-release.sh`, 1,429 s, exit 0): patch 0117 applied (117
  patches); the install kernels' `verify.sh` (five groups, `revcam` 3 modules in the modules image,
  vermagic and load order, the autostart tests), zImage-install-nand 3,671,373 bytes (391,859 to
  spare), NAND root checks 0 failed, `check-ubi.py` 50 ok, 412 of 688 PEBs, `make-stick.sh`
  install-root gates ok; the UI binary carries `--reverse-camera`; the NAND root carries
  `usr/lib/p2000-kmod/486d24ff…/revcam/`. Hashes in `../install/ARTIFACTS.md`.

Not run: anything on the car; the simulator `--check` snapshots for the reverse view with the flag
(the flag changes nothing outside reverse); clippy (fails in `livi-ui-model`, untouched).

## 6. 0.7.1-rc1 (2026-12-22): fixes after the car test of revcam1

The owner drove revcam1 (stick dump `run33`, kept outside the repository). The branch became the
local release candidate `release/0.7.1` (VERSION 0.7.1, `release/STAGE` `rc1`, not pushed).

**Start or restart in reverse: no reverse view [V log].** `mcu.log`: GPIO 5 low from the listener's
start, the MCU's one status frame `13/13 0e` (reverse=1) at 1.73 s, then nothing about reverse
until 20.40 s: the MCU sends 13/13 once at its start and then only on a change (no 8 s repeat in
this run). The UI started at 4.11 s (`ui started`); `ui.log` `"reverse":false`. The listener
(`k419/tools/mculisten.c` `forward_reverse`) wrote the line at 1.73 s to a FIFO with no reader
(dropped) and remembered it as sent, so it never came again. The kernel driver follows GPIO 5
itself and was capturing from 4.88 s. Steering and radar had the same filter.
Fix (`afb81f0`, test fix `e9b6b32`): the listener keeps the last headlight, steering, radar and
reverse state and writes all of it whenever a reader appears (non-blocking open every 0.1 s
without a reader, 0.25 s with one; a failed write marks it gone), steering and radar before
reverse; before the first 13/13 the reverse state is GPIO 5's level. The UI acts on changes only
(`reverse.rs` `Reverse::changes`, `night.rs`), so a repeated state draws nothing. No UI change.
Host test: a late reader and a reader that comes again get the state; the old listener fails both.
This also fixes released 0.7.0.

**`p2000-revcam.conf` not read [V log].** Not a path or name problem: the stick was not in the unit
at the start. kmsg: no USB disk until `usb 1-1` at 53.44 s; `init quiet at 12.01 s (... stick not
mounted)`; the boot history shows `usb=0` for every start; the dump was the hot-plug record at
57.99 s. The start read only a stick present at power-on. Fix (`1cb9688`): init's hot plug
(`diag.sh` `diag_revcam_stick`) copies the stick's file to RAM and runs `p2000-autostart
revcam-stick FILE` in the background: the file is kept as `/var/lib/openp2000/revcam.conf` (added
to the flash state's copy list) and the driver is unloaded and loaded with the new parameters once
reverse is off (never while reversing, at most 600 s of waiting; unchanged parameters: nothing
reloaded; `REVCAM=0` unloads). The start reads the stick's file, then the kept copy, then the
root's; the defaults line names the three places. `revcam.txt` in the dump now shows the
`revcam`/`revcam-stick` lines, the parameters given and the kept settings. The UI's camera-area
flag is read at the UI's start and follows at the next start.

**CarPlay's layer after a session that ended during reverse [I code].** The driver hid VIDEO2 with
`ark168vin_set_display` (no buffer drop); the media host's `fd -1` or last close then released
the layer's last dmabuf (patch 0010), and at reverse's end the driver enabled VIDEO2 again on the
released buffer. Fix (`2a6d93c`): LCD patch 0021 exports `ark1668_lcdfb_video_held(layer)`
(a dmabuf queued or scanned out); VIDEO2 is shown again only then, else left hidden and counted
(`video2 left hidden N` in `status`). The spike pin `BASE` moved to `7a002ce0` (`be64ec2`).

**Decoder "no video" [V log, I meaning].** The RN6752 status register 0x00 read `10` at the start
and `10` or `90` at each later reverse; `decoder sees no signal` after the ~3 s detection; 0
lines measured, 0 fields. Bit 4 is "no video" (stock `rn6752v1_input_signal_check` waits for it to
be 0 on five reads); bits 7, 5 and 0 give the format only when bit 4 is 0, so the flicker of bit 7
(`10`/`90`, as on 2026-12-07: `90 90 10 10 10 10 10 90`) carries no information. The decoder
answers (ID 0401), was reset as stock does it (GPIO 0 low 30 ms, high, 60 ms), took the NTSC
table and reads channel 0 (the wrong input, see section 7). Our side does not power the camera (the MCU's PC10, at its reverse)
or select its video input (the MCU's PB0/PB1 mux, from car setting 0x83 "Reverse camera" = 1,
the owner's stock value, sent at every start). The start format (`cam_mode`) sets the decoder's
output decoding, not its input detection, so it cannot set bit 4. The same "no video" came at all
eight reverses of the run (six `10`, two `90` at the first read; the car settings went out
right after the MCU's announcements), and on 2026-12-07 with the stock
reset order, and the owner reports the camera failing on stock too. Nothing found on our side
then (section 7 has what was missed); no driver change. To narrow it down on the car: another camera or the camera's video line
measured at the unit, or "Reverse camera" set to another value on the Car Setting page.

**Known, not changed:** the MCU's 13/13 leads GPIO 5 by about 0.4 s when reverse ends (run33:
20.40 / 20.83, 24.60 / 25.00), so the UI leaves its reverse view about 0.4 s before the driver
hides the picture and shows VIDEO2 again; in that window a CarPlay page shows the camera
picture (or black) in its video area. Cosmetic.

Checks (offline): `install/autostart-test.sh` 0 failures (10 new: kept copy, defaults line, the
run33 hot-plug case, unchanged, while reversing, `REVCAM=0`, an empty file, the diag hook, the
dispatch); `install/wifi-test.sh` 0; `install/init-test.sh` 0; `install/nand-test.sh` the 4
failures also at `e4a3a43` (late stick, migration old-only, hot plug, hot plug diag.on; macOS
timing, a fifth, `quiet`, appears when the machine is loaded); listener host test 0 failures on
macOS and in the build container (3 runs), glibc/nolibc comparison "same". Patch 0021 applies
after 0010 on the pinned 4.19 files. UI unchanged: simulator tests not run. Release build: see
`../install/ARTIFACTS.md` (0.7.1-rc1).

## 7. The decoder's input (2026-12-23)

**Stock reads input 1, the driver read input 0 [V code].** Register 0xD3 selects the decoder's
video input. Stock's reset writes 0 there, which is what the driver copied. But on reverse
`dvr_enter_carback` stores channel 0 (0x8030d044) and calls `rn6752_select_channel` (0x8030e55c)
with it, and so does `dvr_start` (0x8030a90c) with the stored channel. That function writes the
number inverted (`clz`, `lsr #5`): channel 0 gives 0xD3 = 1. The driver now writes 1 after its
reset; the module parameter `input=0` brings the old value back.

**Seen on another unit [V log].** Blue P2000 in a Porsche 997.2 with PCM 3.0, MCU
`PCM3.0PDK241024B`, an aftermarket NTSC camera that works on the original firmware:

- Input 0 (a fork's image on 0.7.1): `no video`, status `90` or `10`, at every reverse.
- Input 1 (a fork's image on 0.7.3): status `01` and `81`, `decoder sees CVBS NTSC`, 252 and 521
  frames with 0 deinterlace errors, the picture on the layer 0.45 s and 0.26 s after `reverse on`,
  and seen on the screen.

Not a strict A/B: the two images differ in more than this, and before the second test the MCU was
sent its six car settings again.

**Not tested on the BMW with CIC.** Its camera may have a fault of its own (`reverse-camera.md`: no
signal for a while, on stock too), so "no video" there can have a second cause. On 2026-11-19 the
stock kernel did detect it as NTSC (`docs/vendor-system/MCU.md`).

Checks (offline): `ark-revcam.c` builds with W=1 and `-Werror` against the spike tree. No image was
built from this change alone.
