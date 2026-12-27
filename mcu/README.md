# Car data from the vehicle MCU (experiment)

The P2000 has a second processor, the vehicle MCU, that is wired to the car's
data bus. Its own firmware already receives messages such as engine speed and
oil temperature but does not hand them to the screen. This directory adds that
to the vendor's firmware: `patch.py` takes **your copy** of the vendor's update
package and writes a patched one.

- **It only listens.** Our code sends nothing to the car and changes no message.
- **There is no vendor software here,** only our code and the places it goes to.
  The patched package does contain the vendor's code: keep it to yourself.
- **It is an experiment.** The patched application has run on **one car** (an
  E90 M3 with CIC). Going back to the vendor's own MCU firmware afterwards has
  not been tried.

| Directory | For | State |
| --- | --- | --- |
| `cic-v3.8` | BMW CIC, vendor package `LP2021_bmwCIC_App_v3.8.bin` | ran on one car |
| none yet | Porsche PCM 3.x | not started, see [below](#another-platform) |

The message format is in [PROTOCOL.md](PROTOCOL.md). It is a draft and will
change; patched MCUs may then need a newer patch.

## 1. Patch

You need Python 3.9 or later, a checkout of this repository, and the vendor's
package from the unit's seller or maker. Only the exact file the patch was made
for is accepted.

```sh
python3 mcu/patch.py --list
python3 mcu/patch.py cic-v3.8 LP2021_bmwCIC_App_v3.8.bin --output patched
```

The result has the same name and header as the original, which is why it goes
to another directory. Keep the original.

## 2. Test the file

You also need QEMU: `brew install qemu`, or `sudo apt install qemu-system-arm`.

```sh
python3 mcu/test_image.py cic-v3.8 LP2021_bmwCIC_App_v3.8.bin patched/LP2021_bmwCIC_App_v3.8.bin
```

It takes a few seconds and has to end with `all passed`. Do not flash anything
else. It checks that:

- the two packages differ only in five calls, the version text and our code
  behind the end;
- our code, run out of the patched package, passes every car message and every
  command of the original system on to the vendor's code unchanged;
- it stays silent until asked, stops by itself 30 s after the last request, and
  does not get in the way while the serial line is busy;
- the reports match the format, old values disappear, damaged commands are
  ignored, and random traffic neither crashes it nor writes to the vendor's
  memory.

**What it cannot tell you:** the vendor's own code does not run in this test. It
says nothing about timing on the real chip, the boot loader, flashing, or
whether your unit's MCU takes this package.

## 3. Before you flash

An MCU that does not start may leave the unit without power control, knob and
buttons, and I know of no tested way to recover it. Only go on if you accept
that. Read [SAFETY.md](../docs/SAFETY.md) and
[LEGAL.md](../docs/LEGAL.md) too.

- The unit must be a P2000 for BMW CIC. Do not use the package on another
  platform or another MCU.
- Note the MCU version the unit shows now (Settings > About).
- Keep the vendor's original package within reach.
- Install an OpenP2000 build from this branch
  ([BUILDING.md](../docs/BUILDING.md)); 0.9.2 and earlier do not have the
  gauges. The order of the two does not matter.

Flash the MCU the way the vendor describes for its own MCU updates, with the car
parked and a steady supply. On the unit it was tried on, the MCU read the file
from an SD card in the unit's own slot, with nothing else on the card. Do not cut
the power meanwhile.

The file `patch.py` writes has not itself been flashed: the application inside is
byte for byte the one that ran on the car, but the package was prepared
separately for that unit.

## 4. In the car

1. Settings > About: the MCU version starts with `bmwCIC_OP3803`.
2. Knob, buttons, reverse camera, sound and calls work as before. If not, stop
   here.
3. Settings > Car > Telemetry is there now; it is not with the original MCU
   firmware. Switch it on: CarPlay reconnects once and the gauges appear.
4. Choose your engine in Settings > Car. It sets the scale of the engine speed,
   and whether a supercharger can be chosen: engines that come with a turbo or a
   supercharger have no such rows. Boost is an **estimate** for a supercharger
   that was added, not a reading; there is none for turbo engines.
5. Compare the values with the car's own displays before you rely on them. The
   car's instruments always count.

A useful report has the car, year, engine and gearbox, the MCU version before
and after, which values are right, wrong or `--`, and anything that behaves
differently. Please leave out the chassis number, positions and full logs.

Known from the one car: it has no pressure sensors in the wheels, so no
pressures were shown. No diesel has been tried.

## Another platform

A platform is a directory with three files:

- `profile.json`: the exact package (size, SHA-256), the calls to redirect, the
  place for our code and the result's SHA-256;
- `hook.c`: our code, with that firmware's addresses;
- `hook.hex`: the same, built (`build.sh`).

`patch.py` and `test_image.py` take everything from there, and
`python3 mcu/test_image.py PLATFORM --without-vendor-code` runs the code during
development.

For the Porsche PCM 3.x this still needs: the places in its MCU firmware where
bus messages arrive and commands are handled, a listen-only recording of a car's
bus to learn which messages there are, and somebody with such a unit who accepts
the risk. The screen's side needs a decoder for that car and a place for the
gauges on the smaller panel.
