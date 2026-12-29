# The telemetry panel at start, and the menus (2026-12-29)

**On the car as a whole (2026-12-30):** a test image with all four patches worked and felt faster,
by the owner's report. No log of that run was found, so there are no times from the unit.

Everything measured below is offline: patches 0562 to 0564 and 0566, built for ARM and run in the simulator and
under qemu-arm. The qemu times below compare two builds;
they are not times of the unit.

## The panel came after CarPlay

The panel's thread starts with the UI, about 9 s after power-on, but at the lowest
priority, and it decoded six PNGs before it drew anything. The phone's start has the
CPU then. In one car log the pictures were read only after the phone's first
picture (uptime about 22 s). The MCU's data was not what it waited for.

Patch 0562:

- When the panel is first wanted and its thread does not draw yet, the UI's thread
  writes plain glass and shows the layer. No picture is needed for that.
- The panel's thread runs at normal priority until its page is up, then at the
  lowest again. It needs the first page's picture only; the other four follow, one
  a step.
- Two log lines give the uptime of each: `[telemetry] glass first, at ...` and
  `[telemetry] ... is up, at ...`.

To look at on the car: whether the short time at normal priority delays the
phone's first picture. It is one picture's decoding instead of six.

## What a knob step costs

| Step | Pixels before | after | render, qemu | write, qemu |
|---|---|---|---|---|
| Settings, row to row | 359,790 | 68,904 | 5.0-6.0 -> 2.0 ms | 1.2-1.3 -> 0.2 ms |
| Settings, first row or a scroll | 359,790 | 332,313 | -> 4.0-4.2 ms | -> 1.0 ms |
| About, row to row | 143,910 | same | 4.4-4.6 -> 3.3 ms | same |
| About, list scrolls | 504,300 | same | 5.3-5.4 -> 4.4 ms | same |

Two runs of each build, medians. The render gain at equal pixels is not explained
(0563 does not change the renderer), so do not count on it.

Patch 0563:

- **The large picture waits.** Each row of the settings menu has its own picture,
  more than half of what a step drew. It now follows 120 ms after the last step.
  Opening or leaving a page shows its picture at once. With motion off nothing waits.
- **Seams.** After a partial repaint the UI looked for undrawn rows and columns in
  all that was drawn. They come from rounding a rectangle outwards, so now only a
  ring two pixels wide is read, and the full search runs if that finds something.
- **No fingerprint of the frame** in the unit's loop, where nothing uses it.
- **The framebuffer is mapped**, so a row is copied once and not by a system call.
  If mapping fails, it is written as before. The driver maps it write-combined, as
  the panel's layer already is.

In a profile on the build machine (before the waiting picture was added) a step took
22-29 % less in the Settings menu, on About and on Home, and 4 % less where the list
scrolls. **A long list that scrolls is still the slowest case**: all of it is drawn again.

## 2D hardware, versions, other renderers

- **GPU: not now.** It is a 2D engine without 3D (`gpu-etnaviv.md`), so Slint's GPU
  renderers cannot use it. A path of our own was put at 3-6 weeks. Text and small
  shapes, most of a list, gain least from it.
- **Slint** 1.19.1 is the newest release on crates.io (checked 2026-12-29). The compiler is
  the pinned `beta-2026-10-18`.
- **Other 2D crates:** the search found none that is a drop-in for Slint's renderer and shown to
  be faster on ARMv7. It was a search, not a benchmark of each.

## Scrolling

**Tried and dropped: copying the rows that stay** and drawing only the new one. It
worked (the pictures were right but for the smoothing of one icon), and it was not faster:
5.4-5.7 ms a step under qemu against 4.8-5.0. A list is mostly plain ground, which is cheap
to fill; copying reads and writes the same memory, and the page has to be walked twice.
It also needed care with everything that depends on the scroll position. Do not try it
again without a measurement on the unit that says drawing is the slow part.

**Patch 0564: each ground was filled up to three times** (the cleared window, the app's
black, the page's black). The renderer now holds an opaque fill back until something else is
drawn, and drops it if another opaque fill covers it. This helps every page.

| Step | Pixels written before | after |
|---|---|---|
| About, list scrolls | about 1,176,000 | about 672,000 |
| About, row to row | about 446,000 | about 300,000 |
| Settings, row to row | about 217,000 | about 147,000 |

These are counts, not times. Under qemu a scrolled step went from 4.8-5.0 to 4.5-4.7 ms,
which is near the noise; qemu does not show slow memory. On the unit the gain should be
larger, but that is an expectation. The frame log (`OPENP2000_FRAME_LOG=1`) on the car
would tell. Copying the frame to the display (504,300 pixels a step) is unchanged.

**Patch 0566 (2026-12-30): the highlighted row was blended twice**, a gradient and a flat
7 % tint over all of it. The tint is now mixed into the gradient's stops, which gives the
same colours by calculation and at most 3 of 255 levels of rounding in the picture. The
small panel's highlight was one flat colour already and does not change.

Medians of seven runs under qemu, one at a time, the two builds in turn:

| Step | Before | After |
|---|---|---|
| About, list scrolls | 5.2 ms | 4.6 ms |
| About, row to row | 3.8 ms | 3.6 ms |

Single runs spread by more than the gain (4.2-6.2 ms for a scrolled step). A round of three
with several pages timed at the same time did not show it clearly.

## Checks

- `cargo test` of the UI example: 179 passed (new ones for the glass, the reading order,
  the waiting picture, the mapped framebuffer and the ring). `livi-ui-model`: 315 passed.
  `platform/p2000/tests`: 15 run, 1 skipped.
- `--check` at 1280x480 (cic) and 400x240 (pcm30): passed.
- The framebuffer of the build before and after, compared after each of 780 knob steps
  over Home and the Settings pages, 400 ms after the step: no byte differs.
- 0564: 48 tests of the renderer passed, with a new one for the fills. The framebuffer before
  and after it compared on 1,487 knob steps, at 1280x480 and 400x240, right after the press
  and 400 ms later: no byte differs. `--check` again for both cars: passed.
- 0566: the UI's 179 and the settings model's 315 tests passed again, and `--check` for both
  cars. The framebuffer before and after it on 1,487 knob steps, right after the press and
  400 ms later: at 1280x480 (719 steps) no channel is off by more than 3 levels, at 400x240
  (768 steps) no byte differs. A row held down by touch: the same on the small panel; on the
  wide one the simulator took no touch, so its pressed colours are checked by calculation only.
- The patches apply on the series up to 0561; 0566 applies with and without 0565.

Not run: anything on a unit, a release image, the link order made again (`build.sh order`),
the tests of core and the video path (not changed).
