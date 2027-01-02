# Features and status

Everything here was developed and tested by me on **two units in one car**:

- Box-P2000 units (made by Mr12Volt, sold as Box-P260/P2000): my first one,
  where most results come from, and a spare, since 29 December 2026,
- in a right-hand-drive BMW with the CIC head unit and an iDrive knob (no
  touchscreen),
- with the original MCU firmware, which reports a BMW CIC version, or, where
  a row says so, with the MCU extension.

I believe two forum members have run OpenP2000 as well. I have no recorded
results from them, so nothing below counts on it.

I make no claim that it works on another unit, hardware revision, head unit
or car. Release images are built automatically from this repository; unless
a release's notes say otherwise, that exact image has not been run on a car
([INSTALL.md](INSTALL.md)). You can also build the system yourself
([BUILDING.md](BUILDING.md)).

## Status labels

| Label | Meaning |
| --- | --- |
| **Confirmed on the car** | Ran on my unit in my car, and I or the unit's log reported the result. |
| **Built, not yet confirmed on the car** | Part of a build, passes its offline tests, but not yet seen working on the unit. It may be in a build that ran on the car without having been tried there. |
| **Offline/simulator only** | Never on the unit. |
| **Partly working** | Runs on the car, but part of it does not work yet (see the notes). |
| **Not working** | Does not work, or is switched off and was never tried. |

## Features

| Feature | Status | Notes |
| --- | --- | --- |
| Linux 6.12 kernel and OpenP2000 root installed in the unit's NAND | Confirmed on the car | Boots without a USB stick since 2026-12-06. The original boot loaders, U-Boot environment and user data partition are not written. |
| Wireless CarPlay | Confirmed on the car | H.264 video decoded by the SoC's hardware decoder (mainline `hantro` driver with an ARK1668 variant) and shown on the 1280x480 panel without a copy. |
| Cold start to the first CarPlay picture | Confirmed on the car | About 22-24 s after power-on in 0.6.0 (best runs about 22 s; a second or two of variation with the phone's Bluetooth and Wi-Fi timing), measured on test builds of this code and on the 0.6.0 release candidate. Earlier releases: 29.7 s (0.3.0, kernel time, one measurement), about 28 s (0.5.0). The original firmware takes about 30 s in my car, timed by eye, not on the same scale. |
| iDrive knob and keys | Confirmed on the car | Turn, tilt, push, Back and the steering wheel buttons drive the UI and CarPlay. The knob reaches CarPlay's on-screen buttons. |
| Music, Siri and phone calls | Confirmed on the car | Through the car's audio and microphone. Calls and Siri keep the single CPU core close to full load. |
| Call echo cancellation | Confirmed on the car | The `aecm` profile of [audio/aec3-spa](../audio/aec3-spa/README.md): on a test call the far end heard no echo. |
| Reverse view | Confirmed on the car | Appears in reverse gear, guide lines follow the steering wheel, parking sensors are drawn. With a live camera picture they were covered by it (seen on the car, 24 and 29 December 2026); since 0.11.0 they stay on top of it (confirmed on the car, 29 December 2026). Since 0.7.1 it also appears when the unit starts while in reverse (confirmed on the car on 22 December 2026); a restart in reverse takes the same path but was not logged separately. Built, not confirmed on the car (2026-12-31): Reverse Guidelines and Reverse radar in Settings > Car switch the lines and the sensors off. |
| Live reverse camera picture | Confirmed on the car as a whole (2026-12-26) | Since 0.7.1 the camera driver (`kernel-boot/k612/src/revcam/`) is in the image and loaded at every start; `REVCAM=0` in `p2000-revcam.conf` switches it off. It never shows a frozen frame: no video or no new frame hides the picture. Earlier on the car (7 and 22 December 2026) the MCU reported reverse and the camera decoder answered and took its settings, but my car's camera gave no video (decoder status "no video"). With the test image 0.9.1-alpha.cammic1 the owner reports that the camera worked well; the camera's format and which sizes and shapes were tried are not recorded. |
| Camera picture set with the knob in reverse (0.14.3) | Confirmed on the car (2026-12-31, test image `knob1`) | Push for brightness, contrast, saturation; turn to change the live picture. By my report; the log of that drive does not reach back to the knob's input in reverse. That the knob no longer reaches CarPlay below the reverse view was not reported on separately. |
| Start of the reverse camera (0.15.0) | Confirmed on the car (2027-01-01, test image `frontcam4`) | The page before stays until the camera has a picture, 0.8 s at most, and a phone that connects during reverse stays hidden. By the owner's report; no times were measured. |
| Front and side camera, when the MCU switches to them (0.15.0) | Offline only | From the original MCU application in the simulator. No unit with such a camera on its own input has tried it. |
| Front and rear camera switching (0.16.0) | Confirmed on the car in part (2027-01-02, test image `buttons2`, MCU build 08) | The cameras switch, by the owner's report; no log of it. Needs build 08 of the MCU extension and Settings > Car > Front camera fitted. Not confirmed: the picture of a front camera (as far as known that car has none), and each of the rules for closing it. See [the note](../kernel-boot/k612/research/reverse-camera.md#12-front-or-rear-camera-on-request-2027-01-01). |
| Camera size and shape (Settings > Car, 0.9.2) | Test image worked well on the car (2026-12-26), each choice not recorded | Full screen, with or without the parking display on top; stretched, original or cropped. |
| Microphone boost (Settings > Audio, 0.9.2) | Test image worked well on the car (2026-12-26), each step not recorded | How loud the other side hears you on a phone call (Siri, dictation and voice messages do not go through it; the row is called Call microphone boost since patch 0552): +6, +12 (as before), +18 or +24 dB, from the next call. |
| Screen (Settings > Screen, 0.11.0) | Test image worked well on the car (2026-12-29), each setting not recorded | Brightness, contrast and saturation, 50 % either way, of everything on the screen: menus, gauges, phone and camera. The page Camera has the same for the reverse camera, on top of the screen's. Written to the LCD controller's colour registers, one for each layer. What a step looks like on each layer was not noted. Films and AirPlay video share the phone's layer. |
| Camera sharpness (Settings > Screen > Camera, 0.12.0) | Test image worked well on the car (2026-12-29) | The camera decoder's own sharpening, 0 % (default, as the original firmware) to 100 %. By the owner's report; what each step looks like was not noted. |
| Music in reverse (Settings > Car, 0.11.0) | Test image worked well on the car (2026-12-29), this setting not recorded | Music at its usual level (default), half, a quarter or off while the car is in reverse; calls, Siri and prompts stay. No saved volume and nothing in the MCU changes. |
| Telemetry (Settings > Car, 0.10.0, experiment) | Confirmed on the car in part (2026-12-28) | Only with a vehicle MCU that reports car data, [a separate project](https://github.com/ygoz88/openp2000-mcu). Live gauges by the owner's report, warnings with an earlier test build. Each value was not compared with the car's displays. Offline only: warnings on pages other than the phone's picture, beside Android Auto, the engine and supercharger choices, the boost estimate. With the original MCU firmware nothing of it shows (simulator). |
| Telemetry in three pages (0.11.0) | Confirmed on the car in part (2026-12-29) | Engine, Performance and Trip. By the owner's report and the log, a test image with one built-in wheel button showed them and changed the page. The values were not compared with the car's displays. See [the note](../kernel-boot/k612/research/telemetry-pages-20261228.md). |
| Wheel buttons (Settings > Car, 0.11.0) | Confirmed on the car (2026-12-29) | Up to four, chosen by pressing them, each with an action, cleared one by one or all at once. A button with an action is taken from the original radio if the MCU can hold it back; otherwise the radio gets the press as well. Up to 0.14.0 a button for a telemetry page went to the radio while the gauges were not up (seen once on the car); with the fix of 0.14.1, in a test image, the buttons worked well on the car (2026-12-30, owner's report, no log). While one is being chosen, such an MCU keeps all of them from the radio. By the owner's report, no log read, with the MCU extension's build 04 and, holding back, build 05. Other parts of the car always hear the wheel. Built, not confirmed on the car (2026-12-31): an empty button waits for its press as its page opens, the first press counts, and the choice of its action follows. |
| Answer or end call, on a button of your choice (0.14.0) | Confirmed on the car (2026-12-30), owner's report | An action for Settings > Car > Wheel buttons: a call that rings is answered, one that goes on is ended, without a call nothing happens. For CarPlay and Android Auto. A real call was answered and ended with MCU build 07; not tried with an older build, and which phone link it was is not noted. The wheel's phone button needs the MCU extension; the original MCU firmware does not report it. |
| Buttons of the iDrive controller (0.14.0) | In a test image that ran on the car (2026-12-30); such a button works by a user's report | Those beside the knob, except Menu and Back, can be chosen like the wheel's. Needs build 07 of the MCU extension, which runs on the car (from the log). A user wrote in issue 42 that two buttons next to the knob work for him with 0.14.3 (Home and Next telemetry page); his MCU build and which buttons are not known. |
| CarPlay home, Maps, Phone and Music app on a button (0.16.0) | Confirmed on the car in part (2027-01-01 and 2027-01-02) | NAV and TEL set to CarPlay actions worked, by the owner's report. Four actions for Settings > Car > Wheel buttons, and up to eight buttons. CarPlay home, Music app, Android Auto and the PCM 3.0 are not confirmed. See [the note](../kernel-boot/k612/research/controller-buttons-20261230.md#carplays-home-screen-and-its-apps-2027-01-01). |
| Steering wheel buttons of the PCM 3.0 | Built, not yet confirmed on the car | The programmable button gets an action in Settings > Car > Wheel buttons. The two phone buttons are fixed: one answers a call or starts the phone's assistant, the other ends or rejects a call or ends the assistant. Whether each phone ends its assistant this way is not known. Needs build 6 of the PCM 3.0's MCU application, which has not run on a unit. |
| One interface for every screen: Home with a bar at the bottom, the car picture (Settings > Car > Home picture), gauges and drive recorder at every size | Simulator only (2026-12-31) | Checked at 1280x480, 800x480, 640x240, 480x240 and 400x240. Not measured on a unit: the start time with the new Home, and the load. |
| Drive recorder (Home > Vehicle > Record, 0.14.0, experiment) | Confirmed on the car in part (2026-12-30) | By the owner's report and the log a drive was started, recorded and stopped, and its route showed on the phone's map, so the car sends its position. Not noted: how often and how exactly it does, laps, timers, the files on the phone, and the load during a call. See [the note](../kernel-boot/k612/research/drive-recorder-20261229.md). |
| Fault codes (Home > Vehicle, 0.13.0, experiment) | Confirmed on the car once (2026-12-29) | Reads the fault codes of the car's units and clears them when the driver chooses it. From the log: airbags, car access, junction box, cluster, footwell module and climate answer; the junction box had two codes, said yes to clearing and had none afterwards. Parking sensors and tyre pressure do not answer on this car. Engine, gearbox and stability control did not answer and are not asked any more. A refusal, a busy unit and a lost request ran in the simulator only. Only with build 06 of the separate MCU extension, which sends on the car's bus. 458 codes have a text, from the Klemme15 project and not checked on a car; the others show as a number. See [the note](../kernel-boot/k612/research/fault-codes-20261229.md). |
| Telemetry panel sooner at start, faster menus (0.13.1) | Test image worked on the car (2026-12-30), not measured there | By the owner's report it worked and felt faster; no log was read. The gains in the notes are from the simulator. See [the note](../kernel-boot/k612/research/panel-and-menu-speed-20261229.md). |
| Pairing a phone from the screen | Confirmed on the car (0.5.0-alpha); not working in 0.4.0-alpha | The Amber interface of 0.4.0-alpha showed no pairing prompt, so the unit declined every pairing request after 10 s (seen on 17 December 2026 with a phone that had to pair again). Builds from main show the phone's name and code with Decline and Pair (knob and touch) and keep the phone's link up while it pairs: pairing from the prompt worked on the car on 17 December 2026. In that build the prompt appeared only once Settings was opened; 0.5.0-alpha shows it over any page (confirmed on the car, 17 December 2026). See [the note](../kernel-boot/k612/research/stock-round-trip-20261217.md). |
| Car settings kept across power-offs | Confirmed on the car | Saved in a small guarded state partition in NAND, together with the phone pairing: CarPlay reconnects after a cold start without pairing again. On in every release image. |
| Night mode | Confirmed on the car | The UI follows the car's headlights. |
| Kernel boot splash | Confirmed on the car | OpenP2000's own picture instead of kernel text. |
| Recovery of the original kernel from a USB stick | Confirmed on the car | Run once on the unit. |
| Graphic equalizer | Confirmed on the car | 16 bands, sent to the original MCU, which drives the unit's audio DSP. Depends on the DSP option being fitted. On in every release image. |
| Ready signal and car settings sent to the MCU at start | Confirmed on the car | At each start the unit sends the MCU the original firmware's ready command (13/59) and the saved car settings. On in every release image. |
| SSH access page | Confirmed on the car | Off by default. Switch on or off and generate a password on the unit's screen. See [SSH.md](SSH.md). In 0.4.0-alpha switching it on can leave the page on "working" for good, although SSH is on (seen on 17 December 2026); fixed in builds from main (confirmed on the car with c21f102). |
| Web interface | Confirmed on the car | A switch in Settings starts a small web server on the unit's own Wi-Fi, with a pairing code. The address is `http://openp2000.local` or `http://192.168.43.1`: plain http only, `https://` does not connect. Its test signal (pink noise) and its equalizer (Apply, Undo, Reset, shared with the screen) are confirmed on the car. Measuring with the phone's microphone needs https and does not work. Per-band editing and the left/right sweep auto-tune (measured through the unit) are confirmed on build r5; the result is saved and shared with the screen. |
| Call echo cancellation fixed at Low | Confirmed on the car (build r6) | On build r5 the Call quality page's every profile above Low overloaded the CPU and delayed the call audio, while Low worked well. Build r6 runs only the `aecm` (Low) profile and removes the page; a call on r6 with it worked on the car. Call settings saved by r5 (noise suppression, voice level, microphone boost) are now ignored. |
| UI and CarPlay on upstream LIVI 10.7.0 (OpenP2000 0.2.0) | Confirmed on the car | Build r5: boot, About, CarPlay after a cold start, music, Siri, calls, knob, night mode, reverse view, kept settings and pairing, equalizer and SSH all checked again after the rebase. |
| UI and CarPlay on upstream LIVI 11.0.0 (OpenP2000 0.9.1) | Confirmed on the car as a whole | A test image (0.9.0-alpha.livi11) worked great by the owner's report (2026-12-25). The report does not say which parts were tried, so iOS 18, the return to Wi-Fi and wired CarPlay's new network path are offline only. |
| Media page | Confirmed on the car | Upstream LIVI's new layout. Build r6: the knob reaches Back, previous, play/pause and next, the buttons control the phone, and the page has a back chevron. On r5 only two buttons were reachable and they did nothing. |
| About page | Confirmed on the car | Build r6: the knob scrolls through every row. On r5 the rows below the first screen could not be reached. |
| Show Wi-Fi password | Confirmed on the car | Build r6: Settings > System > Web interface shows the unit's network name and access point passphrase, so a user can join the unit's Wi-Fi for the web interface. |
| Wired CarPlay | Confirmed on the car (2026-12-16) | The iPhone in the USB port: CarPlay over the cable with music and Siri (test build `wired-all-4a4bbbc`). The external port's USB driver gives each of the phone's streams its own hardware endpoint (`musb_hdrc.ark_bigfifo`, set when CarPlay starts) and the USB network reads the phone's notifications; Siri's uncompressed answers pass a jitter buffer. A cable whose network stays silent for 30 s is given up until the phone is unplugged, so wireless CarPlay can start: built, not yet needed on the car. Calls over the cable not checked separately. Details: [wired-carplay-r7-20261216.md](../kernel-boot/k612/research/wired-carplay-r7-20261216.md); earlier attempt: [wired-carplay-r6-20261211.md](../kernel-boot/k612/research/wired-carplay-r6-20261211.md). |
| Driving side (steering wheel position) | Confirmed on the car (2026-12-16) | Settings > CarPlay; CarPlay reconnects with its dock on that side; kept across power-offs, the stick's `CP_HAND` is only the default. The web interface's CarPlay page has the same setting (applied at the next start): built, not yet confirmed. See [the note](../kernel-boot/k612/research/carplay-hand-and-button-20261216.md). |
| CarPlay's button back to the car | Confirmed on the car (2026-12-16) | Shows the OpenP2000 ring instead of LIVI's logo. Your own label and picture from the web interface (shown from the next start): built, not yet confirmed. |
| Wi-Fi country setting and 2.4 GHz default | Built, not yet confirmed on the car | Without a country the access point runs on 2.4 GHz channel 6 in the worldwide domain; the web interface's Wi-Fi page saves the owner's country for the next start (AU, NZ, US: 5 GHz channel 36; every other country: 2.4 GHz channel 6). Offline tests only. Release 0.3.0's fixed Australia setting (5 GHz channel 36) is the only one that ran on the car. See [SAFETY.md](SAFETY.md#radio). |
| First-start setup on the screen | Partly confirmed on the car | Shown at the first start of a test build on the car (2026-12-16); with a phone already paired, CarPlay came up over it. The rest: Shown once at the first start (and on a unit updated from 0.3.0): welcome, Wi-Fi country, a note on the clock. Knob and touch. Settings > System > Setup runs it again. The country it saves is the web interface's; with no phone on the Wi-Fi the band changes at once, otherwise at the next start. Simulator and offline tests only. |
| First-start setup by vehicle: modified MCU notice, engine, supercharger (0.12.0) | Test image worked well on the car (2026-12-29) | Only with an MCU that announces itself as modified. Nothing is asked of it until the notice is accepted. By the owner's report. That the notice returns with another build of the MCU was tested in the simulator only. The PCM 3.0 profile has the notice, no engine. |
| Clock from the iPhone | Built, not yet confirmed on the car | The top bar shows the iPhone's local time after CarPlay has connected, blank before; it used to show a fixed 11:05. The unit has no clock that runs while the car is off. Simulator and offline tests only. |
| Amber interface | Confirmed on the car | New look for the whole car screen in release 0.4.0-alpha: vertical knob menu with a preview on the right, media with album art, settings with equalizer preset previews, reverse view overlays, short focus motion on the partial repaint path. The first 0.4.0-alpha candidate was flashed on 16 December 2026 and works well by my report on the car; About cut text short there. The third candidate, with the About, font and Settings emblem fixes, was flashed on 17 December 2026 and works well on the car. Its frame rate on the unit is not measured. See [the note](../kernel-boot/k612/research/amber-ui-20261216.md). |
| Steadier call audio (0.7.2) | Confirmed on the car (one call, 2026-12-23) | A call on 0.7.1 was choppy in both directions. Test build 0.7.1-alpha.calltest1 raises the priority of the call's audio path, keeps PipeWire's cycle at 1024 frames and widens the delay bounds to 250 ms (downlink) and 400 ms (microphone); the owner's test call on it was smooth. One call does not prove the cause. See [the notes](../kernel-boot/k612/research/call-audio-choppy-20261222.md). |
| Steadier music and video under load (0.7.3) | Confirmed on the car (owner's report, 2026-12-23) | On 0.7.2 music was a tiny bit choppy at times and the video fell behind during calls. Test build 0.7.2-alpha.calltest2 decodes music ahead, hands it over at real-time priority, gives raised threads their old priority back and lets the video catch up all session; the owner reports that it works perfectly. No dump was taken, so nothing is measured on the car. See [the notes](../kernel-boot/k612/research/music-video-under-load-20261223.md). |
| Bounded call delay and quicker first speech streams | Built, not yet confirmed on the car | Calls, Siri and navigation prompts: a bound on how late the car plays the downlink and sends the microphone audio, so a stall leaves a short gap instead of the 2 to 3 s lasting delay heard in both directions on build r6; one ready output serves Siri, calls and prompts of its rate; the microphone path is started once when music first plays. Reproducer and unit tests only. See [the notes](../kernel-boot/k612/research/audio-first-stream-and-call-delay-20261215.md). |
| Per-unit Wi-Fi passphrase | Built, not yet confirmed on the car | Each unit makes its own access point passphrase at first start. The images carry none. |
| Boot logo shown by U-Boot | Offline/simulator only | The tool and the picture exist. The logo partition (mtd8) has not been flashed; the unit still shows the original logo first. |
| Over-the-air updates | Offline/simulator only | A signed add-on package format (Ed25519, Monocypher) with an update tool, tested in QEMU with simulated NAND including power cuts. No signing key is deployed and nothing has run on the unit. |
| Going back to the original system with the vendor's full update package | Confirmed on the car | Run once after an OpenP2000 install, on 17 December 2026: the original system started. It is the vendor's procedure: it rewrites U-Boot and erases the original system's user data. See [RECOVERY.md](RECOVERY.md#c3-the-vendors-own-update-with-your-own-package). |
| Restoring the complete original system (kernel and root) with OpenP2000's own `recovery-root` stick | Offline/simulator only | The stick mode exists. It has never been run on the unit. |
| USB drive playback (songs and videos) (0.8.0) | Built, not yet confirmed on the car | In 0.7.3-alpha.media1, which works well on the car by the owner's report (2026-12-24); the report does not say whether this part was tried. Mounting (FAT, exFAT, read-only) tested in QEMU; audio formats decoded under emulation; video playback, seeking and the hand-over of the video layer tested with stand-ins for the hardware decoder, the display and the sound output. Not measured on the unit: decoder, scaler, processor load. NTFS does not work. See the [design](../kernel-boot/k612/research/media-sources-20261223.md) and the [drive notes](../kernel-boot/k612/research/usb-media-20261223.md). |
| DAB+ radio with a USB stick (0.8.0) | Built, not yet confirmed on the car | In 0.7.3-alpha.media1, which works well on the car by the owner's report (2026-12-24); the report does not say whether this part was tried. LIVI's driver for Raontech sticks (USB 16c0:05dc). Unit tests only; no stick is known to have been tried. RTL-SDR sticks are not offered: DAB+ in software needs an estimated 280 to 380 % of the processor. |
| AirPlay sound and mirroring (0.8.0) | Built, not yet confirmed on the car | In 0.7.3-alpha.media1, which works well on the car by the owner's report (2026-12-24); the report does not say whether this part was tried. LIVI's receiver, off by default (Settings > Media). Unit tests only; no phone is known to have been tried. |
| Android Auto | Built, not yet confirmed on the car | By cable and wireless, both on; Settings has a switch for wireless. By Thomas Hack. A 0.9.0 test image worked well on the car by the owner's report (2026-12-25); the report does not say whether this part was tried. On his PCM 3.0, Thomas reports wireless sessions with sound (one drop, reconnected), and cable sessions before 0.8.0. |
| Touch input | Works on one PCM 3.0 | Only with the car profile `pcm30`; the CIC has no touchscreen and its profile ignores touch. By Thomas Hack, on whose unit touch and calibration have worked since 2026-12-23. |

## Known gaps and risks

**Slower, heavier or unreliable today**

- **Start-up is only moderately faster than the original firmware.** In
  0.6.0 the first CarPlay picture comes about 22-24 s after power-on on my
  unit; the original firmware takes about 30 s in my car (timed by eye). The
  earlier 21 s figure was my optimised version of the original firmware, not
  the original itself. Music starts a few seconds after the picture.
- The web interface speaks plain http only: type `http://openp2000.local` or
  `http://192.168.43.1`; `https://` does not connect. The unit's equalizer
  screen shows frequencies set from the web page under its own fixed band
  names.
- The Wi-Fi access point has sometimes failed to come up after a cold start.
- On builds up to `c21f102`, the Wi-Fi sometimes stopped taking connections
  until a reset (no wireless CarPlay, no SSH; wired CarPlay still worked;
  seen on 17 December 2026, no logs). The likely cause in the code: the
  Wi-Fi driver gave up a receive request on each USB error, and the watcher
  could not see it. Kernel patch 0016 retries those requests, and the
  watcher now rebinds the driver when the radio looks deaf. Built and tested
  offline, not yet confirmed on the car. See
  [the note](../kernel-boot/k612/research/wifi-deaf-20261217.md).
- Starting to a CarPlay picture took about half a minute. In 0.5.0-alpha
  the kernel reads the flash about twice as fast (self-check passed, no
  fallback, on the car) and LIVI's camera scan is off. Start-up finished in
  about 21-22 s instead of about 30 s on two cold starts; that is not a
  controlled measurement, and the time to the CarPlay picture was not
  measured. See
  [the note](../kernel-boot/k612/research/nand-read-timing-20261217.md).
- The access point runs at 20 MHz; the wider 80 MHz channel is not set up
  in OpenP2000 yet.
- A Wi-Fi country saved in the web interface is applied at the next start.
  The screen's first-start setup applies it at once only when no phone is on
  the Wi-Fi; restarting the access point live has not been tried on the
  car. OpenP2000 sets no transmit power limit of its own: the Wi-Fi driver ignores it, so
  the countries that limit 5 GHz in a car to 40 mW stay on 2.4 GHz. The
  unit's radio output has not been measured.
- Bluetooth and the 2.4 GHz access point share the band. The UI keeps the
  unit discoverable during a CarPlay session; whether that disturbs CarPlay
  on 2.4 GHz has not been checked on the car.
- The CPU is close to full load during calls and Siri, and the Bluetooth
  serial link can lose bytes under load.

**Not working or not done**

- Android Auto: no session confirmed on the BMW with CIC.
- Wired CarPlay: calls over the cable and the fallback to wireless after a
  silent cable have not been checked on the car. The kernel without the
  debugging traces (since the wired change) is built, not yet confirmed on
  the car.
- With a phone already paired, CarPlay can come up over the first-start
  setup screen.
- 0.4.0-alpha cannot pair a phone from the screen (no pairing prompt). A
  pairing kept from before keeps working. After the original system has run,
  the kept pairing may no longer match the phone; pairing again then needs
  0.5.0-alpha, where the prompt shows over any page (confirmed on the car). After many refused attempts the Bluetooth controller once
  stopped taking connections until it was switched off and on over SSH;
  the cause is not known. See [the note](../kernel-boot/k612/research/stock-round-trip-20261217.md).
- After a phone has forgotten the car and pairs again, CarPlay can show the
  connecting spinner with no picture until Bluetooth or Wi-Fi is switched off
  and on at the phone (seen on test builds of 0.6.1, not diagnosed). Forgetting
  and pairing again, and "Forget all phones", worked on the car with a test
  build; forgetting one phone and the automatic radio reset are tested offline
  only.
- Touch input: not tried by me. The PCM 3.0 image (`CAR=pcm30`) runs on Thomas Hack's unit, built by him; it is not in the versioned releases.
- The live reverse camera picture is confirmed on one car only, and not for
  each camera format, size and shape.
- The U-Boot boot logo and over-the-air updates have never run on a unit.
- The clock is blank after each start until CarPlay connects: the unit
  keeps no time while the car is off.

**Not tested**

- Every platform other than BMW CIC (see [COMPATIBILITY.md](COMPATIBILITY.md)).
- Cars with touchscreens and other hardware revisions.
- The parts marked "Built, not yet confirmed on the car".
- The full recovery of the original system with OpenP2000's own
  `recovery-root` stick. On the unit, the kernel-only recovery was run once,
  and the vendor's full update brought the original system back once after an
  OpenP2000 install.
- A power loss during a flash.
- More than one car. All my tests were in mine, on two units. A result was
  usually seen on one of them, not checked again on the other.

**Risks of installing**

- A flash can leave the unit unusable. The unit has no accessible serial
  console. The only recovery I know of is the original U-Boot updater,
  which needs the boot loaders intact. OpenP2000 never writes them.
- Going back to the original system needs the vendor's own update package,
  which this repository does not contain. Get it and keep it before you
  install anything.
- A stick that still holds an `update` file flashes again at every cold
  start. Remove the stick after installing.

**Risks of using it in the car**

- The reverse view and its live camera picture are an aid only. The guide lines and the parking sensor display have not been
  measured against real distances.
- The Wi-Fi country is the owner's choice, in the first-start setup or the
  web interface; without one the access point stays on 2.4 GHz channel 6. A wrong country can break the
  local radio rules ([SAFETY.md](SAFETY.md#radio)).

See [SAFETY.md](SAFETY.md) and [RECOVERY.md](RECOVERY.md).
