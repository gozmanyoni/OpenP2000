# Drive recorder: design spec for a graphics agent

You are designing the look of a drive recorder in an open source car head unit. **The five mockups fix what is on
each screen, the layout and the words. Make them beautiful.** Values in them are made up. Nothing has been built yet.

Send this file with the folder `mockups/` (five PNG at real size, and `mockups.html` that draws them) and, for the
look of the rest of the system, `ui-pages-performance.png`, `ui-pages-home.png` and `ui-settings.png` (in the pack under
`existing/`, in the repository under `docs/images/`).

## The product

The unit times a car's acceleration, logs each drive and replays it on a phone. It should feel like a fine
instrument: dark, precise, calm. Not a racing game. The driver glances at it for under a second, so the one
number that matters comes first.

## What to deliver

| | Files | Size |
| --- | --- | --- |
| A | Gauge panel "Timers", four states | 384 x 480 PNG each |
| B | Drives, One drive, Timers | 1280 x 480 PNG each |
| C | The phone's page | 390 x 844 PNG |
| D | Icon set, see below | transparent PNG, 512 x 512, and the size used |
| E | Empty and special states of B and C, see below | as B and C |
| F | One sheet with colours, type sizes and spacings you changed or added | any |

In the repository all of it goes to `design/drive-recorder/`, beside `design/telemetry/`, which holds the artwork of the
panel's present pages.

First send **two directions for the panel's "Best" state and for One drive**. Do the rest after one is chosen.

## The screens

### A. Gauge panel, 384 x 480 ([mockup](mockups/panels.png))

A fourth page beside three that exist (Engine, Performance, Trip). It sits at the edge of the phone's CarPlay picture,
left or right, so it must work on both sides. It must look like a sibling of the Performance page.

| State | When | Shows |
| --- | --- | --- |
| Ready | standing, engine on | `--`, "Ready", best time |
| Timing | moving | the word "Timing" and nothing that changes: no running clock, no countdown |
| Result | standing again | the time; "Best" and the time before, if it is a new best |
| Not counted | run broken off | `--`, "Not counted" |

- The bar of 36 segments fills only with a result: full is as fast as the best or faster.
- The three marks at the top right become four.
- Place for a 96 px icon at the right of the big number, centre x 312, y 148 (missing in the mockup).

### B. Full screens, 1280 x 480

| Screen | Holds |
| --- | --- |
| [Drives](mockups/drives.png) | list of drives; the focused one's speed curve and six figures |
| [One drive](mockups/drive.png) | speed over the whole drive with a cursor, six figures |
| [Timers](mockups/timers.png) | five timers; best and last five of the focused one. A longer bar is a faster run |

- Operated by a **rotary knob**: turn moves the focus or the cursor, press opens, Back leaves. No touch, no hover. The
  focus must be unmistakable from 80 cm away.
- Lists show six rows of 58 px. More rows scroll.

### C. The phone's page, 390 wide ([mockup](mockups/phone.png))

A web page, in the hand after the drive. Touch. Graphs share one cursor that follows the finger. Under them a circle
shows acceleration, and "Save to phone". It scrolls, and has to work from 360 to 430 px wide.

### E. Further states

| Screen | State | Words |
| --- | --- | --- |
| Drives | none yet | No drives yet |
| Drives, One drive | older drive, its curve is gone | Only the summary was kept |
| Timers | none for this one | Not timed yet |
| Panel | no data from the car | No car data |
| Phone | loading | Fetching the drive |
| Phone | unit switched off too early | The unit is off. Only part of this drive was fetched. |
| Phone | delete | Delete all drives? This cannot be undone. |

### D. Icons

Timer or stopwatch (panel, 96 px); standing start, rolling start, quarter mile, best run (46 px); drive or road, G-force
(46 px). In the style of the panel's present icons: brushed metal with one amber part, seen slightly from above, readable at
46 px. No text in them.

## Look

| | Dark (main) |
| --- | --- |
| Background | `#000000`; panel `#080A0E` at 93 % over the phone's picture |
| Text; second; units | `#F3F1ED`; `#A8A8AA`; `#C5C4C3` |
| Accent | `#FF922F`; on the panel `#FF9A3C` |
| Focus | `#5E3511` fading to nothing, with a 5 px accent edge at the left |
| Unlit; lines | `#535457`; `#A7ABB2` at 29 % |
| Warning only | `#EC3A2E` |

- **Amber means live, focused or best.** Not decoration. Red is only for warnings, never for a slow time.
- One more data colour is allowed on the phone, `#4DA3FF`.
- B also needs a day version: background `#ECEBEA`, text `#111111`, accent `#AE441D`. The panel stays dark by day.
- Type: **Roboto** 400, 500 and 700 only. Smallest on the car's screen 18 px, on the phone 13 px. Digits must not
  move when they change. Panel digits are 96 px and 41 px, weight 700.
- Margins: 24 px on the panel, 19 px at the left of B. Keep the top 50 px of B for the status bar.
- **The car's warning banner** can lie over any page for 5 to 15 s: 60 px high, from y 12 to 72, in the middle, as wide
  as its text. It exists already; do not redraw it. Put no figure, and no focused row, only there.

## Limits of the hardware

One slow processor core and no 3D graphics. Everything is drawn by software while it also decodes video.

- **Panel**: a still picture per state, on which only digits, the bar and short ready-made words change. Nothing
  else may move.
- **B**: flat fills, straight gradients and thin lines are cheap. **No** live blur, glow, shadow or transparency over
  moving things. Paint such effects into a still PNG.
- **Motion**: a focus change of 96 ms at most, over a small area. No looping animation, no animated background.
- On the panel, no pixel may be pure black `#000000`: the display would show the layer below. Use 5 or more in each
  colour channel.
- PNG, 8 bit, straight alpha, sRGB. Still artwork up to 100 KB a picture, 400 KB in all.
- The phone's page is one HTML file with canvas graphs, no libraries, no web fonts and no internet. Its own artwork:
  20 KB, as SVG.
- The car's display is not a good one: check small grey text and dark gradients for banding.

## Rules

- Original artwork only, which can be published under GPL-3.0-or-later. State how each picture was made.
- No logo, badge, car model or copied look of a car maker, Apple or Google. No recognisable car.
- Nothing that urges the driver on: no "go", flames, medals, ranking or map.
- Times have one decimal. Power is always an estimate; say "est." where there is room.
- Use the words given here. Ask before adding a feature or a figure: the data may not exist. Available are speed, engine speed,
  pedal, torque, power, acceleration both ways, coolant, oil, outside temperature, battery and fuel.

## It is good when

1. At arm's length, 40 cm wide on a laptop, the panel's time reads in one glance.
2. Beside `ui-pages-performance.png` the new panel page looks like the same hand made it.
3. The focus is found at once in a grey-scale copy.
4. Every state in A and E exists, at exact pixel size.
5. Nothing in it needs an effect from the "No" list.
