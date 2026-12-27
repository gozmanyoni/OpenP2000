# Changelog

What changed in each OpenP2000 release. All releases are alpha, tested on one
unit (grey P2000, right-hand-drive BMW with CIC). **P2000 only: never install
on a P3000 (green case).** Read [docs/SAFETY.md](docs/SAFETY.md) first.

Status labels: *on the car* means confirmed on the car; *offline* means built
and tested, but not yet confirmed on the car.

To release, add bullets under "Unreleased" and run
`python3 release/bump-version.py patch|minor|major`; see
[docs/BUILDING.md](docs/BUILDING.md).

## Unreleased

- Experimental, for units whose vehicle MCU has been patched by its owner ([mcu/](mcu/README.md)): Settings > Car > Telemetry shows gauges beside CarPlay or Android Auto and on Home, and warnings of the car over the phone's picture. Boost is an estimate for a supercharger that was added, not a measurement; with an engine that comes with a turbo or a supercharger chosen, it is not offered. With the MCU firmware as it comes, the row is not there and nothing changes. The MCU passes on the car's messages as they are and the UI decodes them ([format](mcu/PROTOCOL.md)); an MCU of an earlier test build needs the new patch, and the row says so. This format is *offline*. An earlier test build with gauges beside CarPlay and the warnings ran on one car (BMW M3 with CIC, 27 December 2026); the gauges on Home and beside Android Auto and the engine and supercharger choices are *offline*.

## 0.9.2 (2026-12-26)

A test image with these changes worked well *on the car* (BMW with CIC, 26 December 2026), the live reverse camera picture included. Not every choice below was noted there.

- Settings > Car > Camera size: beside the parking display as before, full screen, or full screen with the parking display on top.
- Settings > Car > Camera shape: stretched as before, original, or cropped to fill.
- Settings > Audio > Microphone boost: how loud the other side of a call hears you, +6, +12 (as before), +18 or +24 dB, from the next call. More boost also makes road noise and leftover echo louder.

Known issues:

- An install can write the kernel but not the system: CarPlay then does not connect and the screen can freeze. Seen once, cause not known; installing again with the same stick fixed it. If the stick still has a file named `update` after the unit has started, the install is not complete.
- With an old `p2000-revcam.conf` on a stick that is plugged in at the start, that file replaces the camera choices made on the screen. Take the stick out.
- USB drives formatted as NTFS do not work.
- One user reports a very low volume on 0.8.0, cause not known. Settings > Audio > Overall volume may help: move it down a step, then up to 30.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

## 0.9.1 (2026-12-25)

- CarPlay and the interface now build on LIVI 11.0.0, by Lasse Heitgres. A test image with it worked well *on the car* (BMW with CIC, 25 December 2026); the points below were not each tried there.
  - CarPlay starts on iPhones with iOS 18 (*offline*).
  - CarPlay comes back when the phone returns to the unit's Wi-Fi, and a Bluetooth pairing the phone has dropped is noticed and removed (*offline*).
  - The chosen radio band and the position in a USB music drive are forgotten once, at the update.
- Settings > Audio > Overall volume: pushing the knob on the back arrow goes back. In 0.9.0 it started adjusting the volume instead (*offline*).

Known issues:

- An install can write the kernel but not the system: CarPlay then does not connect and the screen can freeze. Seen once, cause not known; installing again with the same stick fixed it. If the stick still has a file named `update` after the unit has started, the install is not complete.
- USB drives formatted as NTFS do not work.
- The live reverse camera picture has not been seen on my car yet. One user reports it working on 0.8.0.
- One user reports a very low volume on 0.8.0, cause not known. Settings > Audio > Overall volume may help: move it down a step, then up to 30.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

## 0.9.0 (2026-12-25)

- **By Thomas Hack ([@ThomasHack](https://github.com/ThomasHack)), from [his fork](https://github.com/ThomasHack/OpenP2000) for the Porsche PCM 3.0. Thank you, Thomas!** He has run touch, calibration and Android Auto on his unit. A test image with this work ran well *on the car* (BMW with CIC, 25 December 2026), but each part is still *offline* there: none is confirmed on its own.
  - Android Auto, by cable and wireless, both on. Settings has a switch for wireless.
  - A fix in the USB driver that Android Auto by cable needs.
  - Settings > Audio > Overall volume, sent to the unit's MCU.
  - Settings > Car > Camera format, with 720p cameras; the reverse camera follows the format it sees.
  - Restart System really restarts the unit. Settings has a switch for wireless CarPlay, and lists phones known by Bluetooth alone.
  - Touch with a calibration, and layouts for a 400x240 screen.
  - A simulator of the unit's MCU, for testing without a unit.
- Car profiles, so that one source serves both cars (*offline*). `cic`, the default, keeps 1280x480, 60 pictures per second, the knob and the parking sensors, and has no touch. `pcm30` has Thomas's touch, 400x240 layouts and no parking sensors. The root image's `/etc/openp2000/car-profile` names the profile. There is no PCM 3.0 image yet: the kernel's screen settings are still the CIC's.
- Android Auto's picture fills the wide screen, without empty bands (*offline*).
- The first tile on Home is called "Phone", and changes to "CarPlay" or "Android Auto" when one runs. The page without a phone no longer asks for an iPhone (*offline*; not in the image tested on the car).
- Builds read ArkMicro's display driver from Wh1terat's SDK repository; the P305 project's copy was offline at the time (it is public again). Its changes are kept as a credited patch. The driver source is unchanged (*offline*).
- Release builds reuse the finished kernel, the first Debian root and the slim FFmpeg while nothing that goes into them has changed. `BUILDINFO` says when; `RELEASE_REUSE=0` builds everything fresh. All worktrees share one cache. `build-release.sh --dev-ui` makes a quick image for trying UI work, marked as not a release (*offline*).

Known issues:

- An install can write the kernel but not the system: CarPlay then does not connect and the screen can freeze. Seen once, cause not known; installing again with the same stick fixed it. If the stick still has a file named `update` after the unit has started, the install is not complete.
- USB drives formatted as NTFS do not work.
- The live reverse camera picture has not been seen on my car yet.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

## 0.8.0 (2026-12-24)

- Media sources beyond CarPlay, under Media. The build with them works well *on the car* (24 December 2026), but each source below is still *offline*: none is confirmed there on its own.
  - USB drive: songs (MP3, AAC, FLAC, ALAC, Ogg Vorbis, Opus, WAV, AIFF) and H.264 videos up to 1920x1080 from a FAT or exFAT drive, by folder. Other video formats are refused with the reason. The first video after each start asks whether the car is parked.
  - DAB+ radio with a USB stick that decodes by itself (Raontech, USB ID 16c0:05dc, sold as DTR-100 or C100). RTL-SDR sticks are not offered: they need more than this processor has.
  - AirPlay sound and screen mirroring from a phone on the unit's Wi-Fi. Off by default, Settings > Media.
- The unit no longer writes a diagnostic record to a USB drive that holds only files of your own, unless the root in flash fails to start. An empty stick, or one with OpenP2000 or update files, works as before. *Offline.*
- Reverse camera, a fix by Thomas Hack ([@ThomasHack](https://github.com/ThomasHack)): the decoder reads video input 1, as the original firmware does while reversing. Before, it read the other input and reported "no video". The live picture was seen on a P2000 in a Porsche with PCM 3.0 (a fork's image with this change, 23 December 2026). *Offline* for the BMW with CIC. It was not in the build tested on my car.

Known issues:

- An install can write the kernel but not the system: CarPlay then does not connect and the screen can freeze. Seen once, cause not known; installing again with the same stick fixed it. If the stick still has a file named `update` after the unit has started, the install is not complete.
- USB drives formatted as NTFS do not work.
- The live reverse camera picture has not been seen on my car yet.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

## 0.7.3 (2026-12-23)

- Steadier music: a busy moment, such as a lot of video, no longer cuts into it. In 0.7.2 music could be a tiny bit choppy at times. *On the car* (by ear, 23 December 2026).
- Video keeps up better during calls: when it falls behind it can catch up again throughout the drive, not only once. *On the car* (by eye, 23 December 2026).
- The outputs kept ready for Siri, calls and prompts no longer use CPU between uses. *Offline*: the CPU saving is not measured on the car.

Known issues:

- The live reverse camera picture has not been seen on a car yet.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

## 0.7.2 (2026-12-23)

- Steadier phone calls: call audio gets a higher priority, the audio cycle no longer changes size when a call starts or ends, and a short hiccup costs one short gap instead of repeated drops. *On the car* (one test call, smooth, 23 December 2026).
- Diagnostic dumps have an audio section for choppy calls: thread priorities, a 5-second CPU sample, sound card state and dropped-packet counts. *On the car.*

Known issues:

- The live reverse camera picture has not been seen on a car yet.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.
- Siri and navigation prompts can sound rough at first.

## 0.7.1 (2026-12-22)

- The reverse view now appears when the unit starts, or is restarted, while the car is already in reverse. Before, it showed only after reverse was left and engaged again. *On the car* (a start in reverse, 22 December 2026); a restart in reverse takes the same path but was not logged separately.
- Reverse camera driver included and on by default: the live camera picture under the guide lines, hidden whenever the camera gives no video or no new frame (never a frozen picture). `REVCAM=0` in `p2000-revcam.conf` on a stick switches it off. *Offline*: on the car the driver loads and follows reverse, but my car's camera gave no video, so the picture itself has not been seen.
- `p2000-revcam.conf` from a stick plugged in while the unit runs is applied (once reverse is off) and kept for later starts without the stick. Before, it was read only from a stick that was in at power-on. *On the car* (picked up and kept); a changed setting taking effect is tested offline only.
- After a CarPlay session that ends during reverse, CarPlay's video layer is no longer switched back on with a released picture. *Offline.*
- Diagnostic dumps show the camera driver's settings and its "revcam-stick" lines. *Offline.*

Known issues:

- The live reverse camera picture has not been seen on a car yet (see above).
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.
- Siri and navigation prompts can sound rough at first.

## 0.7.0 (2026-12-22)

- Smaller system image: 52 MB instead of 80 MB. Parts nothing uses are left out (systemd, udev, unused GStreamer and PipeWire parts, programs and data), which leaves 32 MB free on the root volume for later features. Same programs and settings as 0.6.1. *On the car.*

Known issues:

- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.
- Siri and navigation prompts can sound rough at first.

## 0.6.1 (2026-12-21)

- Pairing again after "Forget this car" on the phone: the unit no longer keeps calling a phone that has forgotten it, and resets its Bluetooth radio by itself if it is left busy. Recovering and pairing again worked on the car with a test build; the automatic radio reset is *offline*.
- Settings > Phones: forget one phone, or all of them. "Forget all phones" worked on the car with a test build; forgetting a single phone is *offline*.
- Fuller Bluetooth information in diagnostic dumps, with names and addresses masked. *Offline.*

Known issues:

- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.
- Siri and navigation prompts can sound rough at first.

## 0.6.0 (2026-12-21)

- Faster start: wireless CarPlay's first picture comes about 22-24 s after power-on, instead of about 28 s (best starts about 21-22 s; it varies by a second or two with the phone's own Bluetooth and Wi-Fi timing). *On the car.*
- The picture shows as soon as it is ready, and the first seconds of video are smoother. *On the car.*
- The unit stays responsive while the session starts: the phone's requests are answered promptly. *On the car.*
- Snappier list scrolling with the knob. *On the car.*
- The phone used last is called first; other phones are left alone during a session. *On the car.*
- Music plays through PipeWire directly. *On the car.*
- Wi-Fi access point lock-ups seen before 0.6.0 have not been seen since the driver fixes. *On the car.* The automatic recovery itself is unproven.

Known issues:

- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.
- Siri and navigation prompts can sound rough at first.

## 0.5.0 (2026-12-17)

- The pairing prompt shows over any page, so a new phone can pair from the screen. *On the car.*
- Switching SSH on no longer leaves the page stuck on "working". *On the car.*
- Faster start: the flash is read about twice as fast after a self-check, and the camera scan is off. Ready in about 21–22 s instead of about 30 s. *On the car (two cold starts).*
- Wireless CarPlay connects by itself after a cold start. *On the car.*
- Wi-Fi that stopped taking connections until a restart: the driver retries after USB errors, and a watchdog resets a deaf radio. *Offline.*
- Going back to stock worked once, with the vendor's full update package from a USB stick.

## 0.4.0 (2026-12-16)

- New Amber interface for the whole screen, made for the iDrive knob. *On the car.*
- Wired CarPlay over the unit's USB port. *On the car.*
- Driving side setting in Settings > CarPlay. *On the car.*
- OpenP2000 icon on CarPlay's button back to the car. *On the car.*
- Wi-Fi country setting in the web interface: 2.4 GHz by default; 5 GHz in Australia, New Zealand and the US. *Offline.*
- First-start setup on the screen. *Offline.*
- Clock from the iPhone in the top bar. *Offline.*
- Calls no longer stay delayed after a hiccup; quicker first Siri and navigation prompts. *Offline.*
- Known issue: a new phone cannot pair from the screen (fixed in 0.5.0).

## 0.3.0 (2026-12-12)

First public release.

- Linux 6.12 and the OpenP2000 system installed in the unit's flash. *On the car.*
- Wireless CarPlay with hardware H.264 decoding: music, Siri and calls. *On the car.*
- iDrive knob, keys and steering wheel buttons. *On the car.*
- Call echo cancellation. *On the car.*
- Reverse view with guide lines and parking sensors; the live camera picture is not confirmed. *On the car.*
- 16-band equalizer, on the screen and in a web interface. *On the car.*
- SSH access, off by default. *On the car.*
- Settings and the phone pairing kept across power-offs. *On the car.*
- Wi-Fi fixed to Australia (5 GHz, channel 36).
- Not working: Android Auto and wired CarPlay.

## Earlier releases (discontinued)

The earlier "P2000 Research" releases (up to 2026-11-19) modified the vendor's
firmware. They are discontinued and no longer part of this repository.
