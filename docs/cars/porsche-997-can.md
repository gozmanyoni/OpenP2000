# Porsche 997: messages on the CAN bus

What is known of the messages that OpenP2000 can get in a Porsche 997 with PCM 3.0. The decoder that
uses them is `livi/native/crates/openp2000-cars/src/porsche/`.

The original MCU firmware does not pass these messages on. They need the one from
[openp2000-mcu](https://github.com/ygoz88/openp2000-mcu), which only listens in this car.

**The unit is on the display bus,** 500 kbit/s: `503` is on it and `441` is not. The forums mostly write
about the **drive bus**, which the unit does not see. The two tables must not be mixed up.

| Label | Meaning |
| --- | --- |
| **measured** | Recorded on one car, a 997.2 with PDK, on 2026-12-30, on a drive of half an hour on 2026-12-31 and parked, one action at a time, on 2027-01-01, and it fits what the car showed or what was done. |
| **likely** | Recorded on that car, but the meaning or the scale was not checked against the car. |
| **forum** | From owners' posts (sources below), not checked by us. |

Ids are hexadecimal, bytes count from 0. Numbers of two bytes have the low one first.

## Display bus: what the unit receives

| Id | Bytes | Meaning | Label |
| --- | --- | --- | --- |
| `512` | 0 | steering wheel: `01` the programmable button (marked with a diamond), `02` accept a call, `04` Back, `08` end a call, `00` none | measured |
| `512` | 1 | volume knob: `01` pressed, `04` a step up | measured |
| `512` | 1 | `06` and `0e`: probably steps down | likely |
| `512` | 2 | right knob: `01` pressed, `04` a step up | measured |
| `512` | 2 | right knob: `06` a step down | measured |
| `301` | 4, 5, 6 | the car's clock: hours, minutes, seconds | measured |
| `211` | 0, 1 | engine speed, / 4; 0 when it stands still | measured |
| `211` | 2, upper half | selector lever: `5` D, `6` N, `7` R, `8` P, `E` manual, `D` a shift by hand for a short time; the codes of `440` on the drive bus | measured |
| `211` | 2, lower half | gear: 1 to 5, `8` sixth, `9` seventh | measured: the lever; likely: the gears |
| `211` | 4, and the upper half of 5 | coolant: byte 4 x 0.75 - 48 °C, the half byte its sixteenths | measured, at 45, 63 and 84 °C |
| `211` | 6 | the lever again: `70` P, `80` R, `90` N, `A0` D, `10` or `20` manual | measured |
| `240` | 6 | the lever once more: `00` P, `02` N, `03` D and manual; `01` on the way back to P, probably R | measured; `01` likely |
| `110` | 1, bits 3 and 4 | brake pedal pressed, as in `14A` byte 1: 14 readings, only at a standstill, at the lever or while slowing down | measured |
| `110` | 1, bit 5 | PSM is switched off | measured |
| `110` | 1, bit 7 | handbrake on | measured |
| `110` | 3 | acceleration to the side, `80` is none, about 0.01 g a step, as `14A` byte 7 | measured: fits speed x yaw rate (correlation 0.94) |
| `110` | 4, 5 | yaw rate: byte 4 and bit 0 of byte 5 x 0.0021326 rad/s, bit 1 of byte 5 the side, as `44B` bytes 2, 3 | measured, the same way |
| `212` | 0 to 7 | speed of the four wheels, two bytes each, / 100 km/h | measured; the order is probably that of `24A`: front left, front right, rear left, rear right; the first two and the last two go together in bends |
| `212` | 4, bit 0 | parked, this bit was set whenever Sport or Sport Plus was on, 6 changes of 6: a flag in a number that is a speed? | likely |
| `240` | 2 | fuel in the tank, / 2 l | measured, against the gauge |
| `240` | 3 | outside temperature, / 2 - 50 °C; also `304` byte 0 | measured |
| `270` | 0, 1, 2 | the clock again | measured |
| `270` | 3, 4, 5 | the date: year, month, day. It was set wrong in this car, 2007-05-16, and went on by one day on each of the next two. The PCM has no setting for it, a tester does | likely |
| `300` | 6 | battery, / 10 V: 9.3 while starting, 14.8 with the engine running | measured, and forum |
| `301` | 0, 1 | trip counter, / 10 km | measured |
| `311` | 6 | oil pressure, x 0.04 bar: 0 with the engine off, 1.6 to 2.2 bar just after a cold start | measured |
| `311` | 5 | oil temperature, x - 60 °C on a 997.2 | measured, at 13 and 79 °C |
| `311` | 0 | warnings, as `441` byte 0. Bits: 0 and 1 check engine (flashing, steady), 2 fuel reserve, 3 reduced power, 4 engine compartment fan, 5 oil temperature sensor, 6 oil pressure, 7 battery or generator | likely: bit 1 came on while starting, the lamps' test; else all 0 |
| `311` | 1, bit 7 | the engine runs | measured |
| `311` | 2, 3 | two counters of the fuel used | likely |
| `311` | 7 | engine compartment, see `441` below; read `28` cold | likely |
| `503` | 0, 1 | window of the driver, of the passenger: `00` closed, `C5` open. The glass drops a little when the door opens: `0D` with the closed one | measured |
| `503` | 2, upper half | `9` Sport or Sport Plus is on, `0` off | measured, and forum |
| `503` | 3 | `32` Sport Plus is on, `02` off. So Sport alone is byte 2 `9x` with byte 3 `02` | measured |
| `503` | 2, bits 0 and 2 | driver's door, passenger's door open | measured, and forum |
| `503` | 2, bits 1 and 3 | came on together when the car drove off: doors locked? | likely, seen once |
| `240` | 4 | lights, side lights too: `00` off; on `B0` to `C6` here, `8C` on a 997.1 | measured, and forum |
| `66c` | 0 to 7 | the same as `66d` over the long term | measured: consumption |
| `66d` | 0, 1 | since the start, consumption: the lower 14 bits / 100 l/100 km; all set: none yet | likely |
| `66d` | 1, 2 | since the start, minutes: byte 2 x 4 + the upper two bits of byte 1 | likely |
| `66d` | 4, 5 | since the start, way, / 80 km | measured: 32.3 km, as by the trip counter |
| `66d` | 6, 7 | since the start, average speed, / 20 km/h | likely |
| `372` | 0, 1 | speed, / 50 km/h; 1 to 2 % below the wheels' in `212` from 97 to 132 km/h | measured |
| `371` | 4 to 6 | odometer in km, low byte first | measured, against the instruments |
| `370` | 2 | steering angle | from the original MCU firmware |
| `370` | 6, bit 3 | PASM: `58` on (Sport), `50` off | measured |
| `370` | 3, bits 3 to 5 | gear of a Tiptronic; always 0 with PDK | forum |
| `310` | 0 to 7 | four numbers that count on while the car drives, one a wheel?, with a message counter in the upper bits. The forum also names it for the PASM, which is in `370` here | likely |
| `304` | 3, bits 3 to 6 | lights: `48` side lights, `78` low beam, `00` off | measured |
| `304` | 3, bit 0 | turn signal left, flashes with the lamp | measured |
| `304` | 3, bit 1 | turn signal right | likely: seen, but not with the action noted |
| `304` | 3, bit 7 | set while parked with the engine off, not on the drive | unknown |
| `304` | 4, bit 0 | side lights or low beam on | measured |
| `503` | 4 | light sensor on the dashboard, 0 to 188; it is on the bus | forum |

`311` has the same layout as `441` on the drive bus, which is how its fields were found.

**How Sport and PASM go together** (997.2, seen in the messages too): Sport and Sport Plus end each other, and Sport Plus off ends Sport as well.
Both switch the PASM on. Switched off by hand, it stays off when changing between them.

**Not found yet:** the range that is left; the spoiler button, although it was held while the spoiler moved (32 of the 38 ids were recorded then). `603` byte 0 rose from 27 to 53 in half an hour's drive and never fell; it was 50 the day
before with a cold engine, so it is no temperature.

The gateway builds many of these messages from pieces of the drive bus: where a layout there is known, look for it here.

**Corrected on 2026-12-31:** `211` bytes 4 and 5 were taken for the battery and `372` byte 2 for the coolant. Both were wrong.

**All 38 ids heard** with the ignition on: `100 101 103 110 111 211 212 240 270 290 300 301 304 305 310 311 361
370 371 372 461 503 512 541 542 603 60f 622 62b 62f 66a 66c 66d 681 682 700 70b 715`.

## Drive bus: for comparison only

The unit does not receive these. They help to recognise the same fields on the display bus.

| Id | Bytes | Meaning | For |
| --- | --- | --- | --- |
| `0C2` | 0, 1 and 2, 3 | steering angle and its rate, low byte first, signed, x 0.045 (scale not tested) | 987.2, 997.2 |
| `14A` | 2, 3 | speed, low byte first, / 100 km/h | 987.2, 997.1 |
| `242` | 2, 3 | engine speed, low byte first, / 4 | 987.2, 997.1 |
| `242` | 5 | throttle, / 255 | 987.2 |
| `245` | 1 | coolant, (x - 64) x 0.75 °C | 997.1; same place on 997.2 |
| `246` | 0, bit 4 | air conditioning compressor on | 997 |
| `246` | 3 | accelerator, / 255 | 987.2, 997.1 |
| `24A` | 0 to 7 | speed of the wheels: front left, front right, rear left, rear right, each low byte first, / 100 km/h | 987.2, 997.1 |
| `308` | 0 | `80` or `90` normal, `A0` or `B0` Sport | 997.1, 997.2 |
| `308` | 1 | bit 7 Sport Plus, bit 3 lights on | 997.2 |
| `440` | 1, bits 0 to 3 | PDK gear: 0 P or N, 1 to 5, 7 R, 8 sixth, 9 seventh. Jumps to the next gear before the shift is done | 997.2 |
| `440` | 1, bits 4 to 7 | selector lever: 5 D, 6 N, 7 R, 8 P, 13 manual for a short time, 14 manual, 15 fault | 997.2 |
| `441` | 5 | oil temperature: x - 60 °C on a .2, x 0.75 - 48 °C on a .1 | 997.1, 997.2 |
| `441` | 6 | oil pressure, x 0.04 bar | 997.1, 997.2 |
| `441` | 7, bits 1 to 6 | engine compartment: 4x - 50 °C on a .2, 3x - 48 °C on a .1 | 997.1, 997.2 |
| `442` | 0 | PASM: `A2` soft, `B3` Sport | 997.1, 997.2 |
| `44C` | 1, 2 | speed, low byte first, / 100: one owner reports that it does not work | 997.1, 987.2 |
| `502` | 3 | light sensor in the instruments, 0 to 250 | 997.2 |

- The lever and the gear in `440` byte 1 have the codes of `211` byte 2 on the display bus: the gateway copies the byte (forum, from its firmware).
- `311` byte 7 read `28`, so x is 20: 12 °C by the .1's formula and 30 °C by the .2's, in a garage at about
  13 °C. Which one holds for this car is open.
- The OBD socket carries no broadcasts, only answers to requests.
- Wheel buttons in `510`, as found in some posts, are a 996's.

## Sources

- Rennlist, [CAN PIDs for 997.2](https://rennlist.com/forums/997-forum/1206692-can-pids-for-997-2-a-5.html), all five pages
- Planet-9, [Oil pressure sensor and data on can bus?](https://www.planet-9.com/threads/oil-pressure-sensor-and-data-on-can-bus.254248/)
- Autosport Labs, [Porsche 987.2 / 997.2 CAN bus data](https://forum.autosportlabs.com/viewtopic.php?t=5616)
- 911uk, [997 CAN BUS wizards wanted](https://911uk.com/porsche/997-can-bus-wizards-wanted.97739/), pages 9 to 12 for the display bus
- GitHub, [DBC files of the drive bus, 987.1, 997.1, 986, 996](https://github.com/Goingnowherefast/Porsche-987.1-997.1-986-996-CANBUS)

A recording that settles a "likely" is welcome: the car, model year and gearbox, the bytes, and what the car's own
instruments showed at that moment. Leave out the chassis number and the odometer.
