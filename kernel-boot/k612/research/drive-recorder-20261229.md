# Drive recorder: timers, trip log and replay on the phone (design)

2026-12-29. **Design only.** Nothing is built and nothing has run on a unit. It needs the
[MCU extension](https://github.com/ygoz88/openp2000-mcu), build 04 or later, as it is: no new MCU build,
and nothing is sent to the car.

Labels: **[M]** measured in the public recording of an E90 M3's K-CAN (veikkos/e90-can-cluster, 115 s, up to
15.9 km/h), **[C]** read in our code, **[P]** from the public message list
(superwofy/E9X-M-CAN-Integration-Module, MIT), **[S]** simulated, **[U]** unknown until a car shows it.

The screens: [mockups and design spec](drive-recorder/DESIGN-SPEC.md).

## What the driver gets

1. **Timers**: 0-100 km/h, 100-200 km/h, 80-120 km/h, 0-60 mph and the quarter mile. They start by themselves.
2. **A log of each drive**: speed, engine speed, pedal, torque, power, acceleration, temperatures, battery, fuel.
3. **Replay**: a page "Drives" in the web interface with graphs and one cursor through all of them.

Off by default. Settings > Car > Drive recorder, shown only when the MCU says `Ready` and the notice about a modified
MCU is accepted (patches 0556 and 0558): before that nothing is asked of the MCU.

## What the car says

| Message | Holds | Every | State |
| --- | --- | --- | --- |
| `1A0` | speed (0.1 km/h), acceleration along and across (0.025 m/s²), yaw, direction, a count | 0.1 s [M] | new |
| `0AA`, `0A8` | engine speed, pedal; torque | 0.1 s [M] | in use |
| `1D0` | coolant, oil, count of fuel injected | 0.1 s [M] | in use |
| `3B4`, `330`, `2CA` | battery; tank and mileage; outside | 1 to 10 s [M] | in use |
| `2F8` | date and time | 15 s [M] | new |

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

- **Use the count.** On K-CAN it goes up by 5, modulo 15, every 0.1 s (1,149 of 1,154 steps) [M], so it repeats after
  0.3 s. Arrival says roughly how many samples passed and the count says exactly. If they disagree, or more than
  0.25 s is missing, the run is void.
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

**A drive** starts with the engine running and speed above 0. It ends after the engine is off for 10 minutes, or
with the unit's power. A fuel stop therefore does not split it.

One fixed record a second, 128 bytes, little-endian: ten samples of 12 bytes and 8 bytes of slow values.

| Bytes | |
| --- | --- |
| 10 × 2, 2, 2, 2, 2, 1, 1 | speed 0.1 km/h; along and across 0.025 m/s²; engine speed; torque 0.5 Nm; pedal; flags (valid, gap, direction) |
| 8 | coolant, oil, outside, tank, battery (2), warning number (2) |

That is 461 KB an hour. Power is worked out by the reader (torque × engine speed) and is an estimate.

| Where | What | Limit |
| --- | --- | --- |
| RAM, `/run/openp2000-drives/` | this start's drives in full | 2 MB, about 4.3 h; then the oldest goes |
| NAND, `var/lib/openp2000/drives.dat` | 128 byte summaries, and the best run of each timer | 100 drives, 5 runs of up to 30 s: 32 KB |

- The state partition has about 250 KB free in all, shared with pairings and settings. **Full logs never go there.**
- **Save when the engine stops**, not when the power goes. The state saver looks every 5 s, and by the code the MCU
  cuts the power about 5 s after ACC goes off: too close. If the power goes with the engine running, that drive's
  summary is lost.
- `drives.dat` has to be added to `NAND_STATE_COPY`, which is in the kernel image. One write a drive.

**Privacy.** No position, chassis number or phone name, ever, so there is no map. The mileage is not stored, only the
distance. A log shows how fast someone drove: the setting says so, and "Delete all drives" clears RAM and NAND. The
diagnostic record must leave both paths out.

## Replay on the phone

**The catch: the full log is gone when the unit loses power.** The owner accepted this on 2026-12-29: phone only. So the page has to fetch the drive while the unit is
on. It then keeps working in the open tab without the unit.

- `GET /api/drives`: list and summaries. `GET /api/drives/<id>?from=<second>`: at most 512 records (64 KB) at a time,
  so the server never holds a whole drive. `POST /api/drives/delete`. All behind the pairing code that exists.
- The page has the list, graphs on a canvas (speed; engine speed and pedal; power; temperatures), a G-force circle,
  one cursor, and zoom to a timer run.
- **Save to phone**: one HTML file with the drive inside, which opens anywhere, and CSV. Whether iOS Safari saves both
  well from a plain http page is to be tried [U].
- With wireless CarPlay the phone is already on the unit's Wi-Fi. With a cable the driver has to join it.
- Old drives, only a summary in NAND, are listed without graphs. The best runs have theirs.

## Where it goes

| Part | Change |
| --- | --- |
| `bmw.rs`, `cardata.rs` | `1A0` and `2F8`; ten a second while recording; no fast `1D0` |
| `timers.rs` (new) | pure: samples in, results out |
| `drives.rs` (new) | records, files, limits; own thread at the lowest priority, one write a second to RAM |
| Settings, Home > Vehicle | the switch, results, delete. **Vehicle is on a branch that is not merged** (patch 0559), and it shows only with an MCU of minor number 2 (build 06). The recorder works from build 04, so Vehicle has to show for it too |
| `webui/` | three routes, one page |
| `install/nand-root.sh` | one path in `NAND_STATE_COPY` |

The MCU's listener needs no change. Its log takes few of the fast messages by design.

**Cost** [U]: up to twice today's gauge messages, each a line of JSON read by the UI. Calls and Siri already fill the one core.
Measure first. If calls suffer, go down to 5 a second while a call is on and void any timer then.

## Order

1. **Timers.** Decoder, `timers.rs`, results on the screen. Tested with the recording and made-up runs.
2. **Log and replay.** RAM, NAND summaries, the web page. Tested with the web interface's mock unit.

Saving to a USB stick is not planned: drives are mounted read-only today, and a wired iPhone needs the same port.

**On the car, with the owner's yes for each:** a drive with `1A0` and `2F8` logged; a few timers against a GPS timer,
off public roads; CPU and sound in a call with the recorder on.

## Decided by the owner, 2026-12-29

- Full logs go to the phone only.
- The graphics come from another agent, on the branch `design/drive-recorder`, before anything is built.

The 10 minute gap between two drives stands unless the owner says otherwise.
