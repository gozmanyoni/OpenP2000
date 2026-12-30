# Drive recorder: live view, laps, timers and replay on the phone

2026-12-29, changed 2026-12-30. **Built, and run on the car once** (2026-12-30, a test image with MCU build 07): patch 0568 and
`webui/`. A drive was started, recorded and stopped (owner's report and log); the open points below were not noted. What was tested and
what differs from the design is [at the end](#built). It needs the
[MCU extension](https://github.com/ygoz88/openp2000-mcu), build 04 or later, as it is: no new MCU build,
and nothing is sent to the car.

Labels: **[M]** measured in the public recording of an E90 M3's K-CAN (veikkos/e90-can-cluster, 115 s, up to
15.9 km/h), **[C]** read in our code, **[P]** from the public message list
(superwofy/E9X-M-CAN-Integration-Module, MIT), **[S]** simulated, **[U]** unknown until a car shows it.

The screens: [mockups and design spec](drive-recorder/DESIGN-SPEC.md).

## What the driver gets

Home > Vehicle, shown only when the MCU says `Ready` and the notice about a modified MCU is accepted (patches 0556 and
0558): before that nothing is asked of the MCU.

1. **Record**: a full-screen live view (speed, engine speed, power, acceleration, temperatures, laps) with one button.
   **Nothing is recorded until it is pushed.** A push while recording offers Lap, Stop and Keep recording, for 8 s.
   Turning the knob goes to the phone, with a red dot on the gauges, and Home > Vehicle comes back.
   It stops by itself 10 s after the engine is off or the messages end, and then shows the drive.
2. **Laps**: the first push of Lap sets the line where the car is, each time over it is a lap. A steering wheel button
   can do it too (Settings > Car > Wheel buttons, "Lap, while recording"). Without a position each push is a lap.
3. **Timers**: 0-100, 100-200 and 80-120 km/h, 0-60 mph and the quarter mile. They start by themselves, while recording
   and while the Timers page is up.
4. **Drives** on the unit, and in the web interface with a map of the way, laps, graphs and one cursor through all of them.

The first version recorded every drive once a switch in Settings was on. The owner rejected that on 2026-12-29:
recording is something one starts, and in a race the numbers may matter more than the phone's picture.

## What the car says

| Message | Holds | Every | State |
| --- | --- | --- | --- |
| `1A0` | speed (0.1 km/h), acceleration along and across (0.025 m/s²), yaw, direction, a count | 0.1 s [M] | new |
| `0AA`, `0A8` | engine speed, pedal; torque | 0.1 s [M] | in use |
| `1D0` | coolant, oil, count of fuel injected | 0.1 s [M] | in use |
| `3B4`, `330`, `2CA` | battery; tank and mileage; outside | 1 to 10 s [M] | in use |
| `2F8` | date and time | 15 s [M] | new |
| `34A` | position from the car's own GPS: longitude, then latitude, 180/2^31 degrees each | **[U]**; asked for twice a second | new |

- **G-force is real.** In the recording, acceleration along the car follows the change of speed (540 samples over
  1 s each: correlation 0.98, slope 0.92) [M]. That is at walking to town speed only. The sideways value and its
  sign are not checked [U].
- **`2F8` gives the unit a clock.** It has none of its own and starts in 1970 until an iPhone connects. The
  recording's bytes read as a sensible date and advance by 15 s with each message [M]. It is local time as the driver
  set it. Use it for a drive's name, not to set the system clock.
- Whether the owner's car sends `1A0` and `2F8` the same way is not confirmed [U]; the other messages do match.

- **Fuel used** comes from `1D0`'s count of microlitres, not the tank, which has whole litres only. The count goes round
  after 65 ml, more than an engine like this burns in a second, so once a second is enough.

## The limit: 40 messages a second

The relay sends one frame every 0.1 s with at most four messages of 8 bytes [C, `hook.c`]. Over that, every
message arrives less often. With the recorder on:

| | Messages a second |
| --- | --- |
| `1A0`, `0AA`, `0A8` at 10 each | 30 |
| `1D0` and `2CA` at 1 each | 2 |
| `34A` (position for the phone, if the CIC sends it) | 2 |
| wheel buttons `1D6` | 1 |
| nine slow ones, repeated every 5 s: `3B4`, `330`, `31D`, `31C`, `2FC`, `2FA`, `388`, `2F8` and `336` (three slots) | 2 |
| **All** | **37 of 40** |

So `1D0` must stay at 1 a second: today `engine.rs` asks for it ten times a second at full throttle, for the boost
log. With the recorder on that has to be off. 18 of the 32 slots are used.

## Timers

**Accuracy** [S, [timer-sim.py](drive-recorder/timer-sim.py)], for a made-up 0-100 in 4.6 s, 95 % of runs:

| Method | 0-100 | 50-100 |
| --- | --- | --- |
| Time of arrival, start = last sample at rest | 0.01 s short to 0.11 s long | ±0.02 s |
| Time of arrival, start = line through the first two moving samples | ±0.03 s | ±0.02 s |
| The message's own count, same line | ±0.01 s | ±0.01 s |

- **Use the count.** On K-CAN it goes up by 5, modulo 15, every 0.1 s (1,149 of 1,154 steps) [M]: one for each 20 ms of the
  sender. The other steps were 4 or 6, 80 or 120 ms. It repeats after 0.3 s, so arrival says roughly how much time passed
  and the count says exactly. If they disagree by more than 0.15 s, or more than 0.25 s is missing, the run is void.
  Two short recordings of the same car count by 1 instead [M]; that is read as one a message.
- This is timing only. An error in the car's speed adds to it: 1 % is about 0.08 s on a quarter mile ending near
  180 km/h. **Show tenths, not hundredths**, until compared with a GPS timer.
- No rollout is taken off, and the result says "from standstill". US figures often leave out the first foot.

**States**

| State | Goes on when |
| --- | --- |
| Rest | speed 0 for 1 s, engine running: ready for standing starts |
| Running | first sample above 0, moving forward. Each mark is interpolated between two samples |
| Done | the mark is reached. The other timers go on |
| Void | speed falls 3 km/h below the highest of this run, samples missing, or reverse |

- 100-200 and 80-120 start as their lower speed is crossed upwards.
- The quarter mile (402.3 m) adds up speed over time (trapezoid) and keeps the speed at the end.
- **On the screen**: no countdown, no "go", no beaten-record message while moving. A result shows once the car stands.
  Best and last five are under Home > Vehicle > Drives.

## The log

**A drive** is what lies between Record and Stop, or the engine being off for 10 s.

One fixed record a second, 144 bytes, little-endian: ten samples of 12 bytes, 8 bytes of slow values, two positions.

| Bytes | |
| --- | --- |
| 10 × 2, 2, 2, 2, 2, 1, 1 | speed 0.1 km/h; along and across 0.025 m/s²; engine speed; torque 0.5 Nm; pedal; flags (valid, gap, direction, engine, position came, lap) |
| 8 | coolant, oil, outside, tank, battery (2), warning number (2) |
| 2 × 4, 4 | for each half of the second latitude and longitude, 180/2^31 degrees; -2^31: none |

That is 518 KB an hour. Power is worked out by the reader (torque × engine speed) and is an estimate.

| Where | What | Limit |
| --- | --- | --- |
| RAM, `/run/openp2000-drives/` | this start's drives in full | 2 MB, about 4 h; then the oldest goes |
| NAND, `var/lib/openp2000/drives.dat` | 128 byte summaries (with the number of laps and the best), and each timer's best and last five times | 100 drives: 13 KB |

- The state partition has about 250 KB free in all, shared with pairings and settings. **Full logs never go there**: looked at again on 2026-12-30, a
  recording of 20 minutes is 170 KB, and a full partition would endanger the pairings.
- **Save when the engine stops**, not when the power goes. The state saver looks every 5 s, and by the code the MCU
  cuts the power about 5 s after ACC goes off: too close. If the power goes with the engine running, that drive's
  summary is lost.
- `drives.dat` has to be added to `NAND_STATE_COPY`, which is in the kernel image. One write a drive.

**Privacy.** Since 2026-12-30 a log has the car's position; no chassis number, phone name or mileage. The position is only
in the log in RAM and in files saved from it: not in the summary, and no line that is printed has it. A log shows where and
how fast someone drove, and the page says so. "Delete all drives" clears RAM and NAND.

## Replay on the phone

**The catch: the full log is gone when the unit loses power.** The owner accepted this on 2026-12-29: phone only. So the page has to fetch the drive while the unit is
on. It then keeps working in the open tab without the unit.

- `GET /api/drives`: list and summaries. `GET /api/drives/<id>?from=<second>`: at most 512 records (64 KB) at a time,
  so the server never holds a whole drive. `POST /api/drives/delete`. All behind the pairing code that exists.
- The page has the list, graphs on a canvas (speed, engine speed, power, temperatures), a G-force circle and one cursor.
  With a position also the way it took, coloured by speed, without a map below it: the page loads nothing from elsewhere.
  With laps, a button for each limits graphs and way to that lap.
- **Save to phone**: one HTML file with the drive inside, which opens anywhere, and CSV. With a position
  also a VBO file, the text format of Racelogic's loggers. Whether iOS Safari saves both
  well from a plain http page is to be tried [U].
- With wireless CarPlay the phone is already on the unit's Wi-Fi. With a cable the driver has to join it.
- Old drives, only a summary in NAND, are listed without graphs.

**Lap timer apps.** RaceChrono's developers [recommend VBO](https://racechrono.com/forum/discussion/2408/custom-data-import)
for data from elsewhere. The file follows
[Racelogic's description](https://developers.racelogic.co.uk/Portal/Tutorials/tutorialVBOfilestructure.html): minutes, with
**longitude positive to the west**, which is read from its example in Texas, not from its text. A two-digit year
[made an import fail](https://racechrono.com/forum/discussion/2512/importing-vbo-files-from-solo-storm), so the year has four.
The unit does not know the number of satellites (4 is written) and the height (0). **No app has read one yet** [U].

**How good is it?** The speed is ten a second and good for comparing one's own laps. The position is at most twice a second
and may come smoothed or moved to the road by the car's navigation [U]. At 150 km/h that is 21 m from one to the next. Lap
times put the crossing on the line between two positions: about 0.1 to 0.3 s is expected, not measured. A GPS receiver of 10
to 25 a second is better at this, and this is no official timing.

## Where it goes


| Part | Change |
| --- | --- |
| `bmw.rs`, `cardata.rs` | `1A0` and `2F8`; ten a second while recording; no fast `1D0` |
| `timers.rs` (new) | pure: samples in, results out |
| `drives.rs` (new) | records, files, limits; one write a second to RAM |
| `laps.rs` (new) | pure: positions in, laps out |
| Home > Vehicle | Record, Timers, Drives, delete. Shows from MCU build 04 for the recorder, from build 06 also Fault codes |
| `webui/` | three routes (`src/drives.c`), one page (`ui/replay.js`, `ui/replay.css`) |
| `install/nand-root.sh` | one path in `NAND_STATE_COPY` |

The MCU's listener needs no change. Its log takes few of the fast messages by design.

**Cost** [U]: up to twice today's gauge messages, each a line of JSON read by the UI. Calls and Siri already fill the one core.
Measure first. If calls suffer, go down to 5 a second while a call is on and void any timer then.

**On the car, with the owner's yes for each:** a drive with `1A0`, `2F8` and `34A` logged; a few timers and laps against a GPS
timer, off public roads; CPU and sound in a call with a recording going on.

## Decided by the owner, 2026-12-29

- Full logs go to the phone only.
- Recording is started by hand, under Vehicle, with a live view; the position goes in, for a map and laps.
- The graphics: direction A, "Classic instrument" ([handoff](../../../design/drive-recorder/HANDOFF.md)).

## What the artwork left open, settled before building

The owner asked for these to be resolved first. They are the implementer's choices, made on 2026-12-29; the owner has
not looked at them yet.

**Bars.** Two rules, because the two places ask different questions.

- *Panel*: the share of the best, `36 x best / time`, rounded down. All 36 light only for a run as fast as the best or
  faster. 4.7 s against 4.5 s gives 34, as drawn. "As fast" is judged on the tenths that are shown, so the bar never
  contradicts the number.
- *Timers, last five*: magnified, or five similar runs would look the same. Full is 253 px;
  `253 x (1 - 4 x (time - best) / best)`, at least 12 px, so a run 25 % slower than the best is an empty bar. That gives the
  drawn widths (253, 230, 207, 184, 115) within 3 px. Amber for the best only.

**Acceleration circle.** The rim is 1.0 g and the inner ring 0.5 g, always, so two drives can be compared. Beyond 1.0 g
the point stays on the rim and the number goes on. Up is speeding up, right is turning right. Below 0.05 g it says
"steady". **The sign of the sideways value is an assumption**: in the recording it rises with the steering angle and the
yaw rate, whose own signs are not known. It is one constant, to be checked in one left turn.

**Deletion.** "Delete all drives?", "This cannot be undone.", and one line the artwork did not have, "Timer results are
deleted too.", because they are. Buttons: "Delete all" and "Cancel". On the phone at the end of the list of
drives; in the car under Home > Vehicle, on a page of its own, "Cancel" first.

## Built

**Files.** A log is `<number>.log`: record 0 is the summary, then one record a second; second `s` is at
`(1 + s - first) * 144` (record 0 is the 128 byte summary and zeros). A summary, little-endian: number, start (the car's local time), seconds, metres, fuel (ml), first
second still there (4 bytes each), highest oil (2, signed), peak power (2), peak 0.01 g (2), laps (2), best lap in 0.1 s (2; 0: none). All ones, or -32768 for the
oil: not known. In a record, sample flags are 1 valid, 2 after a gap, 4 backwards, 8 engine values known, 16 a position came here, 32 over the line; the 8 slow bytes are
coolant + 48, oil + 48, (outside + 40) x 2, tank (l), battery (0.01 V), first warning. `drives.dat` is `OPDRIVE1`, for each of
the five timers the best and the last five (start 4, time 0.01 s 2, two zeros), then the summaries, the oldest first.

**Different from the artwork**

- The live view, the map and the laps came after it and are drawn in its manner.
- The curves of the best runs are not kept.
- The tables (CSV, VBO) have small buttons below the approved page.
- It is written by the UI's own thread, not one of its own.
- With four marks at the top right, the heading of the other three pages says "No data" where it said "No car data".

**Tested, all offline** (2026-12-30)

- Unit tests: 195 of the UI, 316 of its settings. The simulator's checks at 1280x480 and, for the PCM 3.0, 400x240. All of
  it also on top of patches 0562 to 0564, and once more on top of 0567, with the buttons of the wheel and the controller
  asked for as well: about 37 of the 40 messages a second the MCU has room for.
- The program itself with a fake core and a made-up drive, its messages up to 40 ms late, worked by its knob: Record, a
  0-100 in 4.6 s, laps on a circle of 15.0 s, to the phone and back, the engine off. It said 4.60 s, laps of 15.0 and 15.1 s.
- The live view there drew about four times a second, 79,000 of the screen's 614,400 pixels in the mean. What that costs on
  the unit is not measured.
- The web interface: its tests, and the page in a browser against the mock unit. Opening a file on an iPhone was not tried.

**Not known until a car shows it**: whether `1A0`, `2F8` and above all `34A` come as described and how often, the
sideways sign, times and laps against a GPS timer, and the load on the one core with the live view, or in a call.
