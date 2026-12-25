# Android Auto by cable: the picture stops after 0.3 to 3 s (2026-12-23)

PCM 3.0 unit, image 5a2f924, Pixel 9 Pro on the external USB port. Read from the
diagnostic record of the unit; nothing below was measured on the bus itself.

## What happened, five of five sessions

- Accessory mode, TLS (protocol 6.2) and H.264 at 800x480 came up; in three
  sessions 24 to 62 pictures were decoded and shown without an error.
- Then the kernel logged `ep2 RX three-strikes error` and in the same
  millisecond the helper logged `[usb] read: device disconnected`. The kernel
  saw no disconnect: the phone stayed enumerated until it was unplugged.
- No more data came, and nothing ended the session. The last picture stayed.

Wireless CarPlay works on the same unit, so decoder and video layer are fine.

## Why

- `musb_host_rx()` in Linux 6.12 takes three missed IN tokens for a device
  that is gone: -ESHUTDOWN, which nusb reports as "disconnected". The 4.19 core
  ignores the error for a phone and retries (musb-storage-hang.md) [read].
- Why the phone misses tokens (its load, the cable, the port's signal) is not
  known.
- On the end of the stream LIVI's core stops its pings and waits [read].

## Changes

- Kernel patch 0022: on the external port a bulk IN three-strikes error is
  retried with the data toggle kept, unless the device is USB storage, the
  endpoint is shared, or the errors go on for 100 ms without a gap. When data
  comes again it logs `ep2 RX: <n> errors in <ms> ms, then data again`.
- LIVI patch 0518: the session ends 2 s after the phone's stream did and the
  phone connects again, at most four times in a row.

Compile-checked and unit-tested. **Not tested on a unit.**

## What the next record tells

- `then data again` and a running picture: solved.
- Still `three-strikes`, now after 100 ms: the phone really stops answering.
  Next: another cable, then a usbmon capture.
