# Car data between the MCU and Linux

The frames travel on the serial link the unit already has (115200 baud), in the
vendor's framing: `FA`, sequence, group, command, length, payload, XOR of all
before it, `AF`. All of ours are in group `16`, with commands the vendor's
firmware does not use. Numbers of two bytes are big-endian unless noted.

Rules that stay whatever the version:

- The MCU sends nothing of this until Linux asks, and stops 30 s after the last
  request.
- It never waits for the serial line; the vendor's own messages go first.
- It never sends on, or changes anything on, the car's bus.
- Positions and the chassis number are never written to a log.

## What there is now (build 03)

| Direction | Frame | Payload |
| --- | --- | --- |
| MCU to Linux | `16/41` | 4 bytes, once after each `13/59` (Linux is ready): `01`, features, values, `00`. Features: bit 0 car data, bit 2 messages by id. Values: the bits of `16/40` it can report |
| Linux to MCU | `16/C0` | 1 byte `n`: report every `n` x 0.1 s (1 to 50), 0 stops |
| Linux to MCU | `16/C1` | up to 16 words, the CAN messages to pass on: bits 0-10 id; bit 15 set for one from the CIC's side; bit 14 set for only those whose first byte's low four bits equal bits 11-13. The list replaces the one before |
| MCU to Linux | `16/42` | 12 bytes, one such message: `02`, its word (2), its age in s (255 is that or more), its 8 bytes (`FF` where it has none). Sent soon after a change, and each again in turn |
| MCU to Linux | `16/40` | 20 bytes, below |

`16/40`: `01`, seen bits (2), engine speed x 4 (2), torque raw (2), pedal,
coolant + 48, oil + 48, speed x 10 (2), battery raw (2), fuel in l,
outside x 2 + 80, range x 16 (2), gear raw, `00`. Seen bits: 0 engine speed and
pedal, 1 torque, 2 coolant and oil, 3 speed, 4 battery, 5 fuel and range,
6 outside, 7 gear. A value not heard for 3 s (battery 12 s, fuel and range 25 s)
has its bit cleared and reads 0.

An MCU without `16/41` has no car data, is sent none of this, and the UI shows no
Telemetry row.

Behind the serial link there are two more steps, both on the Linux side: the
listener (`kernel-boot/k419/tools/mculisten.c`) turns `16/40` and `16/42` into
lines of JSON, and the UI decodes them.

## Where it should go (draft, for discussion)

`16/40` knows about BMW: the MCU decodes eight values, so another car needs
another MCU build. `16/42` does not: the MCU hands on bytes and the UI knows what
they mean. The proposal is to keep only the second kind.

1. **The MCU is a relay.** It passes on the messages it is asked for and knows
   nothing of their meaning. `16/40` goes.
2. **The app decodes.** One decoder for each family of cars (BMW E-series first)
   turns messages into the same values: engine speed, coolant, oil, torque, fuel
   and so on, in fixed units. The gauges see only those. A new car or a wrong
   scale is then an app update and no MCU flash.
3. **A version of the format, apart from the MCU's build number,** in `16/41`,
   with the number of messages the MCU can pass on and its platform.
4. **A rate for each message.** Now a message that changes all the time, such as
   `1D0` every 0.1 s, fills the link. The request should say the shortest time
   between two.
5. **Old formats may be dropped.** The app names the oldest format it supports and
   otherwise says that the MCU needs an update. All else keeps working.
6. **Asking the car is something else.** Boost of a turbo engine or stored fault
   codes are not broadcast. If that ever comes, the MCU would hold a short fixed
   list of read-only requests; Linux could not send messages of its choice.

Open questions: more than 16 messages; ids longer than 11 bits; the name of a bus
on units with more than two; whether messages of several parts belong in the
MCU's filter or in the app.
