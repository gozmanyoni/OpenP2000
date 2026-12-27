# Car data between the MCU and Linux: format 2

The MCU is a plain relay. Linux tells it which messages of the car it wants, and
it passes those on as they are. It knows nothing of their meaning: that is the
app's matter, with one decoder for each family of cars. So a new car, another
value or a wrong scale needs an app update and no MCU flash.

The format is the same for every platform. This is an experiment, and the format
has not run in a car yet; see [README.md](README.md).

## Rules that stay whatever the version

- The MCU sends nothing of this until Linux asks, and stops by itself when the
  time it was given is over.
- It never waits for the serial line; the vendor's own messages go first.
- It never sends anything on, or changes anything on, the car's bus. No frame
  here can make it.
- Positions and the chassis number are never written to a log.

## Frames

They travel on the serial link the unit already has (115200 baud), in the
vendor's framing: `FA`, sequence, group, command, length, payload, XOR of all
before it, `AF`. All of ours are in group `16`, with commands the vendor's
firmware does not use. Numbers of several bytes are big-endian. The first byte of
each payload is the format, `02`.

A whole frame has **at most 64 bytes**, so a payload at most 57: the send buffer
of the CIC's MCU application and the check in our Linux kernel allow no more.

| Direction | Frame | Payload after the format |
| --- | --- | --- |
| MCU to Linux | `16/41` what I can do | minor number, build (2), slots, buses, flags (2, now 0), platform as text |
| Linux to MCU | `16/C1` the list | slots in the whole list, first slot in this frame, then up to 7 entries |
| Linux to MCU | `16/C0` go on | for how many seconds, 1 to 255; 0 stops at once |
| MCU to Linux | `16/42` messages | up to 4 messages |

**`16/41`** comes once after each `13/59` (Linux is ready). Slots is how many
messages the MCU can pass on (CIC: 32). The platform is the maker, `-` and the
head unit, in small letters: `bmw-cic`. The app picks its decoder by the maker.

**A key** names a message: 4 bytes, bits 0-28 the CAN id, bits 29-30 the bus,
bit 31 set for a 29 bit id. Bus 0 is the car's, bus 1 the head unit's side.

**`16/C1`**: an entry is 7 bytes:

| Bytes | |
| --- | --- |
| 4 | key |
| 1 | the shortest time between two of them, in 0.1 s. 0 is as 1 |
| 1, 1 | mask and value: only messages whose first byte, masked, is the value. Mask 0: all |

The list takes the place of the one before, slot by slot. An entry that is the
same in the same slot keeps what it has heard, so the list can be sent again at
any time. A list of 0 slots is an empty one.

**`16/C0`** starts the passing on, or prolongs it. The app sends list and request
every 10 s, for 30 s.

**`16/42`**: a message is its key (4), its age in seconds (1; 255 is that or
more), its length (1) and that many bytes. A slot is sent when it has heard
something new and its time has passed, always the latest. If nothing new comes it
is told again every 5 s with its age, for a reader that starts late.

Example: "the car's `31D`, once a second at most", for 30 s, and an answer:

```text
FA 00 16 C1 0A 02 01 00  00 00 03 1D 0A 00 00  xor AF
FA 00 16 C0 02 02 1E 32 AF
FA .. 16 42 09 02  00 00 03 1D 00 02 00 FE  xor AF
```

A frame of ours that is not right (another format, a wrong length, more slots
than there are) is dropped, and what was asked for before stays.

## Versions

- **The format** changes only when an older reader would misunderstand it. The app
  speaks one format. With an MCU of another one it shows one row, Settings > Car >
  Telemetry, that says "Update the MCU" or "Update OpenP2000", has no gauges and
  asks for nothing. All else works as before. There is no promise to support old
  formats.
- **The minor number** goes up when something is added that an older reader can
  leave alone, such as a flag or bytes behind the platform's name.
- **The build** is the MCU application's own number and decides nothing.
- An MCU without `16/41` is the maker's own: no row, and it is sent none of this.

Format 1 was that of the test builds up to 03. There the MCU decoded eight BMW
values itself (`16/40`, no longer used). It is not supported.

## The Linux side

`kernel-boot/k612/tools/p2000-mcu-ready.c` writes the two requests. The listener,
`kernel-boot/k419/tools/mculisten.c`, turns the answers into lines and does not
know their meaning either:

```text
{"signal":"mcu","format":2,"minor":0,"build":4,"slots":32,"platform":"bmw-cic"}
{"signal":"can","bus":0,"id":797,"age":0,"d":[0,254]}
```

In the UI (patch `openp2000-0549`), `cardata.rs` has the interface of a decoder
and the values it gives, in fixed units and each with its own lifetime;
`bmw.rs` is the one for BMW. For another car, write a file like it and add its
maker to `decoder`.

## Asking the car something

Not part of this. The boost of a turbo engine or stored fault codes are not
broadcast; the car would have to be asked. If that ever comes, the MCU would hold
a short fixed list of read-only requests, with a flag in `16/41`. Linux could
still not send messages of its choice.

## Open

- Units with more than two buses: the key has room for four. A third needs a
  name first.
- CAN FD and messages longer than 8 bytes are not provided for.
