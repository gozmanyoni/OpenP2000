# OpenP2000's interface

`openp2000-ui` is the program that draws the unit's screens, with Slint and without winit or Wayland.
What differs between the cars is not here but in `../openp2000-cars`, a folder for each brand.

## Where things are

| Folder | What is in it |
| --- | --- |
| `src/run.rs` | the main loop: what comes in from core, the MCU and the panel |
| `src/controller.rs`, `navigation.rs` | the state shared by the pages; pages, knob, Back |
| `src/features/` | a folder for each feature: `phone`, `media`, `vehicle`, `settings`, `setup`, `reverse` |
| `src/services/` | the unit around it: core's connection, the MCU, clock, night, logs |
| `src/display/` | framebuffer, touch, input, pictures |
| `src/checks/` | what `--check` goes through, by feature |
| `../livi-ui/ui/openp2000/` | the screens (Slint) |
| `../livi-ui-model/src/settings/openp2000/` | the rows of the settings and their files |
| `../openp2000-cars/` | the cars: messages, what a car offers, engines, look |

The gauges' page (`features/vehicle`) has the form the other features are to get, one at a time:

1. `state.rs`: the state, what can happen (`Event`), what follows (`Effect`). Only `reduce` changes it.
2. `view_model.rs`: what the page shows, made of the state and `services/env.rs`.
3. `bind.rs`: gives that to Slint, and only what is new.
4. `control.rs`: turns input into events and carries out the effects.

For another car: `../openp2000-cars/src/lib.rs` says what it needs. Code here never asks which car it is, but
what the car's decoder offers (`Offers`) and what its profile says.

## Running it

The default target is the BMW CIC's 1280x480; `--car`, `--width` and `--height` select another.

```sh
cargo build --offline --manifest-path native/Cargo.toml -p openp2000-ui
./openp2000-ui --width 1280 --height 480 --output /tmp/openp2000 --check
./openp2000-ui --width 1280 --height 480 --output /tmp/openp2000 --interactive
```

Use the repository's pinned Rust toolchain. The root build harness supplies the
Slint resource-embedding setting and compatible runtime. Settings/tab icons use
the existing generated embedded SVG table, so the guest needs no source checkout
or staged icon directory.

The default launcher uses amber focus and a 96 ms highlight. Set
`OPENP2000_ACCENT` to `ice`, `red`, `white`, `amber` or six RGB hex digits
to change the UI accent. The landscape and emblem retain their original
colours. Set `OPENP2000_MOTION=0` to disable menu motion. The `--check`
path disables it for repeatable frame comparisons. In interactive mode,
advance the clock explicitly. The core loop wakes only during active menu
motion or the existing connecting overlay.

Each stdin line is a JSON command. Stdout returns one JSON result per command:

```json
{"key":"Right","pressed":true}
{"key":"Right","pressed":false}
{"snapshot":"home-right"}
{"advance_ms":160}
{"replay_frame":"/tmp/decoded-frame.png","protocol":"CarPlay"}
{"replay_frame":"/tmp/decoded-frame.png","protocol":"Android Auto"}
{"action":"home"}
{"action":"quit"}
```

Keys are Left, Right, Up, Down, Enter/Return/Select, Escape/Back and Home.
They become real Slint `WindowEvent::KeyPressed`/`KeyReleased` events, routed
through the platform FocusScope and LIVI's existing `keys::decide` model.
Repeated directions move focus, held Enter cannot repeatedly activate a page,
and key release does not duplicate navigation.

## Touch

The MCU listener's touch lines work in `--interactive` and `--core`
(`src/display/touch.rs`):

```json
{"signal":"touch","pressed":true,"x":32512,"y":32512}
{"signal":"touch","pressed":false}
```

Raw values run from 0 to 65025 (an 8-bit panel value times 255). A press line
while the finger is down moves it. `--touch-matrix A,B,C,D,E,F` maps raw
fractions to screen fractions, in the form LIVI's touch calibration computes;
the default leaves them as they are. The line format comes from static analysis
of the PCM 3.x MCU firmware and has not been seen on a unit. Touches are not
passed to a phone session yet.

### Calibration (small panel only)

Four crosses, then a fifth to prove the result (`src/features/setup/calibrate.rs`,
`ui/touch_calibration.slint`). They read the raw values, so it does not matter
how wrong the matrix in use is; that one stays until the fifth cross is hit
with the new one. Refused, from the first cross again: touches that do not lie
as the crosses do. Closed without a change: 15 s without a hit on the fifth
cross, 30 s without a touch, Back or Home.

It opens

- at the start (`--core`) while none is saved, over the first-start setup,
- with a finger resting anywhere for 10 s (not under the reverse view),
- with Settings > System > Touchscreen > Calibrate,
- at the start with `OPENP2000_TOUCH_CALIBRATE=1`, which the unit's autostart
  sets for a file `touch-calibrate` on the stick; `0` never opens it at the
  start.

The matrix is kept in `/var/lib/openp2000/touch.conf` (`OPENP2000_TOUCH_FILE`,
`livi-ui-model/src/settings/touch_panel.rs`) and goes before `--touch-matrix`.
Reset on the same page saves `matrix=default`.

## In a window

`openp2000-window` runs this program as the unit does, shows its framebuffer
in a desktop window and sends the mouse as touch lines:

```sh
cargo build --manifest-path native/Cargo.toml -p openp2000-ui
cargo run --manifest-path native/Cargo.toml -p openp2000-ui \
  --bin openp2000-window --features simulator-window
```

It opens at 400x240 (PCM 3.0), drawn twice as large; `--width`, `--height` and
`--scale` change that, `--setup` shows the first-start setup.
`--demo` makes up a phone, a track and a USB stick.
`--panel shifted,mirrored,swapped` (one or more) makes the touch panel wrong,
`--state DIR` keeps the settings and the calibration for the next start; with
one of these the calibration opens at the start as on the unit. Settings > Car
shows the unit's six rows; changes go nowhere. Keys: arrows,
Enter, Escape (Back), H (Home), R (reverse gear on and off); with `--demo` also
P (a phone asks to pair) and C (the "Connecting" card).

`--mcu DIR`, with a checkout of OpenP2000, puts its simulated MCU
(`kernel-boot/k612/tools/p2000-mcu-sim.py`) and the real MCU listener between
the window and the UI: mouse and keys become MCU frames on a simulated serial
port. It needs `python3` and `cc`. Only the keys a PCM 3.0 has then work: Left
and Right turn the knob, Enter pushes it, Escape is Back.

## Home screen

The same on every screen (`ui/openp2000/home.slint`): the clock and the connections, a picture of a car, and
a bar with every destination in the order of `AppWindow.home-tiles`: **Phone** (named CarPlay or
Android Auto while one of them runs; opens the projection page), **Media**, **Vehicle** (only with an
MCU that passes on the car's data; "Recording" with a red dot while a drive is recorded) and
**Settings**. The knob (Left/Right, also Up/Down) moves along the bar and stops at either end; Enter opens
the item, which is routed by what it is (`tile_page`), not by its position. Back on Home does
nothing (there is no side menu); Back elsewhere and the Home key return Home with the focus on the first
item. On a wide screen (`Ui.wide`) what plays is beside the car, with buttons for a finger; on 1280x480
the gauges take that place when they are on.

Settings > Car > Home picture chooses the car: Sedan (the BMW's default), Sports car (the PCM 3.0's; with
it Tyres chooses its wheels) or No car, OpenP2000's ring (`settings::car_picture`).

## Sizes

Size and look are apart. The look is a theme: Amber, Flat or Arc, chosen on Settings > Screen > Theme and at
first the car's own ([themes](../livi-ui/ui/openp2000/themes/README.md)). `Ui` in `ui/theme.slint` has what follows from the screen:

| Screen | `compact` (small text, five rows) | `wide` (a list has its details beside it) | Gauges |
| --- | --- | --- | --- |
| 1280x480 | no | yes | a panel beside the phone and on Home |
| 800x480 | no | no | Home > Vehicle > Gauges, three pages |
| 640x240 | yes | yes | the same, two pages |
| 400x240, 480x240 | yes | no | the same, three pages |

Only 1280x480 and 400x240 have a car's profile. The others are for the simulator so far.

## Media page

With the phone as the only source the page is the phone's now playing. With a
USB drive, a USB DAB+ receiver or the AirPlay switch on (Settings > Media)
it is a list of the sources (`src/features/media/menu.rs`), and it opens on the one
that plays. A drive opens as folders, a radio as its stations, AirPlay as a
page that says how to connect. Back leads one step up and Home from the list.
A list holds only the rows on the screen, so a knob step repaints two rows
whatever the folder's length.

A film (a drive's, or AirPlay's picture) is a page of holes over the video
layer. The first turn, push or touch brings the controls up, they go again
after six seconds, and Back pauses. The first film after each start of the UI
asks "Video is for when the car is parked", with Cancel focused. A CarPlay
session and the reverse view always win over it. Core also holds the picture
back while it knows the gear and that is not P; where the car's gear is not
known, the question is all there is. The AirPlay switch takes effect
when core starts: Settings > Media offers "Restart now", but not during a
phone's session.

Core looks for drives and receivers some time after its start, or when asked:
opening the page asks once (`FilesOpen` of the open folder, which changes
nothing that plays). DAB+ needs a stick with its own decoder. An RTL-SDR is
told by `dab.receiver` and `fm.receiver` having one name; its row says that it
is too slow, and FM is not offered (`media::FM`).

On the small panel a list shows five rows, or four under a line that says what
went wrong, and what plays has the red line of a lit tile. Now playing has the
layout of the phone's page. The other pages are the same.

`openp2000-window --demo` has a phone that plays, a made-up stick and receiver
(`src/features/media/demo.rs`): folders open and songs seem to play.

`--check` drives these pages on made-up core states (`src/features/media/checks.rs`).
No drive, receiver, phone or video layer is involved.

## Settings pages

Every settings page has the back chevron in its header, as its first focus
stop (a page opens with the focus on it): pushed or touched, it leads one page
up, and from the main Settings page to Home, the same way as the Back key.

## Small panels (PCM 3.0, 400x240)

Below 320 pixels of height (`Ui.compact`) the text and the rows are smaller. The phone's entry has a plain
icon unless the build finds the logos in `ui/assets/local/` (not in the repository,
`ui/assets/README.md`); a font in place of Roboto comes from there too.

Home shows the clock and the connections over the picture (a phone in CarPlay or
Android Auto, a phone's hands-free link, a USB stick with music; dimmed while
there is none, as on the original system). Every other page has a top row
(`ui/openp2000/top_bar.slint`): Back and the title on the left, the clock in the middle and
a Home button on the right. Back stays white with the knob on it; no item of the
page is marked then. What is seen ends 12 pixels from the edges, as the content does (`Ui.margin`). A list longer
than the page has up and down buttons beside the clock, which move four rows; the row
itself does not scroll. Settings > Connections (LIVI's Devices) has a bin on each
phone, an open icon on the CarPlay row and one full-width "Forget all"; without
phones it shows the card the CarPlay and Android Auto pages have
(`ui/openp2000/notice.slint`). Buttons and switches are flat square tiles, lighter and
with a red line at the bottom while on, touched or under the knob
(`ui/openp2000/tile.slint`); page titles have no line under them.
The first-start setup is `ui/openp2000/setup_compact.slint`. The accent is red unless
`OPENP2000_ACCENT` says otherwise. `--check` at 400x240 also opens every item by
knob and touch and uses the top row's buttons (`compact-*.png`).

## Settings on the P2000

On the P2000 (`p2000-mcu-ready` installed, or `OPENP2000_PROFILE=p2000`) the
settings tree is LIVI's rewritten by `livi-ui-model/src/settings/profile.rs`
(fork only; LIVI's schema files are unchanged): rows for windows, screens,
the cluster, Wi-Fi, Android Auto, GPS, gauges, brightness and colour, audio
devices, software update and power off are hidden; developer rows (key
bindings, main video, MFi, camera mirror/rotation, sampling frequency, logs,
UI colours and icon, car maker theme, car data, UI name, ...) move to a
Developer page shown only when `/etc/openp2000/developer.enable` or
`/var/lib/openp2000/developer.enable` exists or `OPENP2000_DEVELOPER=1`; the
reverse camera's "Automatic on reverse gear" moves to Car. Hidden rows keep
their configuration keys. `OPENP2000_PROFILE=full` shows LIVI's whole tree.
`--check` (where it installs a test `p2000-mcu-ready`, so the P2000 tree is
the one shown) compares the full, P2000 and Developer trees and draws each
section (`settings-*.png`).

Diagnostic mode atomically exports `frame.png`, packed RGB24 `frame.rgb`,
BGRA32 `frame.bgra`, little-endian RGB565 `frame.rgb565`, and `state.json`.
Named snapshots add PNG and JSON pairs. `--check` captures native focus
across the three home tiles (stopping at the ends), Back on Home doing
nothing, each tile's page by knob and by touch, nested settings, the main
Settings page's back chevron (push, touch and the Back key lead Home),
disconnected projection/media, held-select behavior and repeated Home/Back
transitions into `dpad-checks.json`. It also verifies returning Home restores
the same rendered image.

`--framebuffer /dev/fb0` reads the current Linux framebuffer mode and writes
the rendered UI using its channel bitfields, stride and visible offsets. It
accepts packed truecolor 16/24/32bpp only and refuses a resolution mismatch.
It does not change mode, pan, blank or alter device configuration. In interactive
framebuffer mode, idle commands do not force redraw or dump frame files. An
explicit snapshot still captures diagnostics, and state is saved only when it
changes. The framebuffer layout and RGB565 offset/stride conversion have unit
checks in this example's test target.

`--interactive --partial-repaint` uses the same repaint path as interactive
framebuffer mode (persistent buffer, only changed regions rendered, no frame
dumps) without a device, so `frame_timing` (`render_us`, `changed_pixels`)
can be measured off the unit, natively or under `qemu-arm`. Such numbers are
relative indicators, not Cortex-A5 timings.

The home screen's SVG artwork (backdrop, tile glyphs, media note, emblem), and
the large emblem that Settings previews for pages without an illustration, is
drawn from bitmaps at its drawn size, passed through the `Art` global, because
Slint's software renderer would otherwise re-run resvg for it on every frame
(its SVG cache keeps only pictures up to 256x256 pixels).
For the P2000's 1280x480 these bitmaps are made at build time and embedded as
raw pixels (`art/*.omart`, drawn in place from the executable with no
decode or copy; see `baked_image` in the example): `sh platform/p2000/build.sh
art` re-rasterises the SVGs (pinned in `art/svg-sources.sha256`),
`art-check` verifies the committed files, and `art/prescale.py` does the
same for the globe and gear PNGs. The three tiles keep the earlier first page's positions and
sizes, so the baked sizes are unchanged. Any other `--width/--height` falls
back to rasterising at start-up. The desktop build keeps the vector sources, and
`Art`'s defaults are bindings, so a platform that replaces them never loads them.

`--startup-trace` (or the environment variable `OPENP2000_STARTUP_TRACE=1`) prints
monotonic phase timestamps to stderr, plus the process's age at `main`, its CPU
time and major page faults at each phase, the resident set after the first
frame and a second, warm full-frame render for comparison. It costs one atomic
load per phase when off.

`OPENP2000_FRAME_LOG=1` prints one stderr line per frame drawn or written,
for as long as the UI runs:
`frame up=12.345 reason=core-state render_us=1234 cpu_us=1100 majflt=2 write_us=210 px=60180 rects=3`
(uptime as in the boot logs; what the frame was drawn for; the render's wall
time, and the thread's CPU time and major page faults during it; the
framebuffer write; the pixels and rectangles written; `held` while start-up
holds the display). A render whose wall time is far above its CPU time waited
for the CPU or for the flash. Off, it costs one atomic load per frame.

Replay accepts an already decoded PNG and labels it as simulator replay. The
phone remains disconnected and hardware acceleration remains unqualified in
state. Home, Back or leaving projection clears the replay surface. This is a
rendering seam for the parent simulator's H.264 replay checks, not a simulated
successful phone session or an ARK accelerator result.

## As a client of livi-core (`--core`)

`--core` makes this the P2000's real UI: a client of a running `livi-core`
on its socket (`LIVI_CORE_SOCKET`, else `$XDG_RUNTIME_DIR/livi/core.sock`),
speaking the protocol LIVI's desktop UI speaks. It reconnects when core
restarts and runs as a stand-alone UI while there is no core.

```sh
./openp2000-ui --width 1280 --height 480 --output /tmp/openp2000 \
  --framebuffer /dev/fb0 --core <> /run/p2000-keys
```

- The page that shows the phone is left transparent and written to the
  framebuffer as zeros, so the video layer under the UI layer shows.
- The projection page follows core's `front.main`: a starting phone session
  and the home screen's CarPlay tile bring the phone's picture up; the phone's own
  "car" icon, the Home/Menu key and Back held for 0.7 s return to the UI.
  A starting session only asks core for the projection: the home page stays
  on the screen (phone shown as connected) until core puts the projection in
  front, which it does once the phone's video stream exists. Before, the
  transparent page went up at once and the screen showed the empty video
  layer (black) until the first picture.
- With no core running at start the UI draws its home page at once and
  connects whenever core's socket appears, so it can be started before the
  services and before core.
- stdin carries the MCU listener's key lines, as for `openp2000-keys`, which
  must not run beside it (a FIFO has one reader). With the phone in front the
  keys go to core under the user's bindings; otherwise they drive the UI,
  except next, previous and voice, which always go to core.
- Nothing is written to the framebuffer until core has sent its state (or
  the first connection attempt has failed, or `--core-wait` milliseconds,
  3000 by default, have passed), so the first frame is the right one when
  the UI starts beside a running phone session. A session that already runs
  behind the UI when it starts stays behind it.
- Only the page that shows the phone has holes for the video. Every other
  page is written opaque as a whole, and near-black pixels are kept off the
  UI layer's black colour key (every channel below 4 becomes 4);
  `--keep-black` writes them as rendered. Pixel rows the partial repaint
  leaves cleared (the top bar ends at 49.6 px) are drawn again in the same
  frame.
- The settings pages show core's state (`src/services/core_state.rs`): Settings >
  Connections lists the paired phones (see below), and what is changed on a page
  goes to core as `setConfig`. The home page's
  track title follows `nowPlaying`. Without a core the stand-alone state is
  shown.
- The listener's `{"signal":"headlight","on":bool}` lines are passed to core
  as `nightMode` (one POST to its telemetry port, `--telemetry HOST:PORT`,
  default `127.0.0.1:4000`; repeated when core has come back), as
  `openp2000-keys --headlight-night` did. `--no-headlight-night` turns it off.
- A key's release goes to the side its press went to, also when the page
  changed in between.
- The listener's reversing lines show the reverse view over everything,
  the phone's page included (`src/features/reverse/view.rs`, `ui/openp2000/reverse.slint`); see
  below. While it is shown, key presses for the UI are dropped. Only while
  "Automatic on reverse gear" (core's `autoSwitchOnReverse`, default on) is
  on: off, reverse gear leaves the page as it is, and turning it off while
  the view is up takes it down.

## Drive recorder

Home > Vehicle > Record, on every screen, with an MCU that passes on the car's messages
(`src/features/vehicle/drives.rs`, `drives_ui.rs`, `laps.rs`, `timers.rs`, `ui/openp2000/drives.slint`). Nothing is
recorded until Record is pushed there.

- The page shows speed, engine speed, estimated power, acceleration, temperatures and laps. A push
  starts; a push while recording offers Lap, Stop and Keep recording. With a touch panel New lap and Stop
  have a button each. On 400x240 the page has two halves. Turning the knob goes to the other half, then to the
  phone, with a red dot on the gauges, and Home > Vehicle comes back. It stops by itself when the
  engine is off or the messages end.
- A lap line is where Lap was pushed first (or a wheel button set to "Lap, while recording"); going
  over it again is a lap. Without a position each push is a lap.
- One 144 byte record a second goes to `/run/openp2000-drives/<number>.log`, ten samples and two
  positions in each; summaries and timer results are kept in `/newroot/var/lib/openp2000/drives.dat`
  (`OPENP2000_DRIVES_DIR` and `OPENP2000_DRIVES_FILE` move them). The position is only in the log and
  is never printed.
- The timers (0-100, 100-200, 80-120 km/h, 0-60 mph, the quarter mile) run while recording and while
  their page is up, there or as the gauges' fourth page.

`--check` goes through all of it. `OPENP2000_TIMERS_OUT=DIR` lets the unit test
`the_timers_page_as_pictures` write the panel page's states there.

## A phone asks to pair

When a phone pairs, BlueZ asks the helper's agent, the helper asks core, and
core publishes the request as `interaction` (`pairing`: the phone's name and
the six-digit code) until it gets `AnswerPairing` back. The UI shows LIVI's
own pairing page over the page in front (`src/features/phone/pairing.rs`, words and
choices from `livi_ui_model::interaction`): turning the knob moves between
Decline and Pair, pushing chooses, Back declines, touch takes the buttons. It
closes when it is answered or when core closes the request, and the page it
covered comes back. It is not shown over a phone's picture in projection
(CarPlay has the screen and keys then). The helper waits 25 s for the answer,
then declines; while a request is open the reconnect loop leaves that phone
alone. `--check` covers the knob, Back, a request core closes and the return to
Settings.

Before this the UI drew no prompt, so every request went unanswered and was
declined after 10 s: no phone could pair from the screen.

## Settings > Connections

LIVI's Devices page, named Connections on the P2000 (`profile::LABELS`), drawn by
`src/features/phone/phones.rs` from the same state publish as before:

- the list: each phone core knows, by name (with "· Connected" while it
  has a session) and a "Forget" button; then, while a phone has a session,
  "CarPlay on <name>" with "Show" (core's `selectDevice` and the phone's
  picture); then "Forget all phones". Without phones: "No phones yet. Pair
  from your phone's Bluetooth settings."
- a push (or touch) anywhere on a phone's row asks "Forget <name>?" at once.
  There is no page per phone any more: its rows looked like plain text and
  hid Forget one level down (2026-12-21), and Show was its only other row.
- Forget and Forget all ask first, on the page a pairing request uses:
  Cancel has the focus, Back or Home cancels, touch takes the buttons. When
  the phone is in a CarPlay session it says "CarPlay ends now."
- Forget sends core `forgetDevice` (the entry in `devices.json`, its
  session after a short grace, then the helper's `disconnect` and `remove`,
  which is BlueZ `RemoveDevice`; the phone leaves the paging list at the
  next publish). Forget all sends `forgetAllDevices` (OpenP2000): every
  entry as above, then every phone bond the helper lists, also one core's
  list never had. The adapter stays discoverable and pairable throughout.
- a pairing request that comes while a "Forget …?" is open replaces it
  (nothing is forgotten) and returns to the Connections page.

A touch on a settings row that opens a page (SettingsRow's `open`) now opens
it, as the knob's push does; before, only switches and buttons took touch.
`--check` draws `phones-*.png`.

## Reverse view

```json
{"signal":"reverse","on":true}
{"signal":"steering","side":0,"step":12}
{"signal":"radar","d":[0,0,0,0,6,6,0,0]}
```

`reverse` shows or hides the view, laid out like a parking display of the
2000s: the camera area on the left, the car from above (front up, an
original vector drawing of a generic mid-size sedan) on the
right with the parking-sensor zones as curved bands round both bumpers.

- `steering` (side 0|1, step 0..20 = full lock, scaled by the MCU) bends the
  two guidelines (red to 1 m, yellow to 2 m, green to 3.5 m behind the
  camera, from a bicycle model of the car and a pitched pinhole camera).
- `radar` is the raw 8 bytes of MCU frame 16/10: bytes 0..3 the front zones,
  4..7 the rear (seen on the unit, 2026-12-07). Each zone has four bands; it
  fills inwards from its outer band to the band of the obstacle's distance,
  all in that distance's colour (green, yellow, orange, red). Each rear zone
  that sees something also draws a bar on the ground of the camera area at
  the estimated distance (the guidelines' projection, along the zone's
  arc), so the obstacle shows against the lines; nothing is drawn over the
  camera area while the rear zones are all 0.

The sensors are drawn where the car's profile has them (`--car cic`, the default) or with
`--parking-sensors`. Otherwise (PCM 3.0, whose MCU reads none) `radar` lines are ignored, the car
and its zones are not shown and the camera area has the whole width.

The same lines work in `--interactive` mode (simulator injection) and in
`--core` mode (from the listener's FIFO).

The view costs nothing while reverse is off: it does not exist, and steering
or radar lines then draw nothing; they are applied when it comes on. On, a
frame is drawn only when the guidelines, a zone or an obstacle actually
change, and only those paths' boxes are redrawn: every computed path is
sent in a tight box (`PathBox` in `src/features/reverse/view.rs`), as the software
renderer rasterises a path over its whole box.

Radar values seen near a wall behind the car: bytes 4..7 `03 02 03 02`,
`04 03 04 03`, `00 06 00 06`, `00 05 00 05`, `00 02 03 02`, `05 04 00 04`;
front now and then `05 00 00 00`, `00 00 04 04`. Values 2..6, 0 nothing,
smaller closer. Bytes 1 and 3 of a group are equal and the closer: taken as
the inner zones (a flat wall is nearest the inner sensors), 0 and 2 as the
outer ones.

Flags (defaults in brackets); the unproven ones are marked:

- `--steering-left-side 0|1`: the MCU side that means the wheel is turned
  left [0, seen].
- `--car cic|pcm30`: the car's profile, in place of `OPENP2000_CAR` and
  `/etc/openp2000/car-profile` (`livi_core_proto::car`). `cic`, the default,
  has no touch panel and draws its parking sensors; `pcm30` has touch with a
  calibration and no sensors. Run `--check` at 1280x480, 800x480,
  640x240 and 480x240 with `cic` and at 400x240 with `pcm30`.
- `--parking-sensors`: draw the car with the sensor zones and the rear
  obstacles [off]; the `--radar-` flags matter only with it.
- `--radar-rear-first`: the first four radar bytes are the rear zones
  [front first, seen]; `--radar-front-first` states the default.
- `--radar-order A,B,C,D`: the zone of each byte of a group, 0 outer-left,
  1 inner-left, 2 inner-right, 3 outer-right [0,1,3,2; unproven: inner/outer
  from the wall patterns, left/right a guess]. One table for both groups.
- `--radar-larger-closer`: a larger nonzero byte is closer [smaller is
  closer, very likely]; 0 is always "nothing".
- `--radar-max N`: the far end of the scale [6]: steps 1..N split evenly
  into the four colours, nearest first; with 6: 1..2 red, 3 orange, 4..5
  yellow, 6 and more green.
- `--radar-step-cm N`: centimetres per step for the obstacles drawn on the
  ground [25: 2 = 0.5 m, 6 = 1.5 m; a guess].
- `--reverse-see-through`: the camera area is transparent (a hole to the
  video layer, for an analogue camera shown there later) [opaque black].

`--check` covers it. Without sensors: radar lines draw nothing, steering
still does (`reverse-no-sensors*.png`). With them: off, the lines draw nothing; on, the view covers the
page with no obstacle drawn; a close rear obstacle lights the inner rear
zones red and draws two bars; steering changes the path and the frame, a
repeat draws nothing; front values light only front zones and draw no
obstacle; the two patterns seen on the unit; cleared, the first frame
again; off again, the page is drawn exactly as before (`reverse-*.png`);
"Automatic on reverse gear" turned off with the knob keeps the view down in
reverse, turned on again in reverse brings it up (`reverse-auto-*.png`).

Test aids: `--raw-framebuffer FILE` writes a plain BGRA file exactly as the
device would be written; `--full-repaint` draws every frame as a whole, the
reference for what the partial repaint must leave on the display.
