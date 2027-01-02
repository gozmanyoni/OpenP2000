# Changelog

What changed in each OpenP2000 release. All releases are alpha, tested in one
car (P2000, right-hand-drive BMW with CIC). **P2000 only: never install
on a P3000 (green case).** Read [docs/SAFETY.md](docs/SAFETY.md) first.

Status labels: *on the car* means confirmed on the car; *offline* means built
and tested, but not yet confirmed on the car.

To release, add bullets under "Unreleased" and run
`python3 release/bump-version.py patch|minor|major`; see
[docs/BUILDING.md](docs/BUILDING.md).

## Unreleased

- The interface has themes. Settings > Screen > Theme chooses one, and it changes at once. Amber and Flat are the looks the BMW and the PCM 3.0 had; each car keeps its own until you choose. *Offline, not confirmed on the car.*
- New theme Arc, for 1280x480, by [Rob (rlcodi)](https://github.com/rlcodi): menus as a list beside an arc with a knob, and a line from the knob to the row it is on. *Offline, not confirmed on the car.*
- New theme Arc Modern, for 1280x480: Arc's menus in black and graphite, with a band of light for the row the knob is on, and pictures of its own. *Offline, not confirmed on the car.*

## 0.16.0 (2027-01-02)

- If the interface or the phone connection crashes, it starts again by itself, at most three times with growing pauses. After a kernel crash the unit restarts after 10 seconds instead of standing still until the power is cut; in the first minute after a start the crash stays on the screen. *Offline, not confirmed on the car.*
- The Wi-Fi watcher reads only what is new in the phone connection's log and runs below music and video, and that log no longer grows without a limit. *Offline, not confirmed on the car.*
- Reversing camera: if the picture processing once gives no answer, it starts again and the picture goes on. Before, the picture stayed away until the next time in reverse. *Offline, never seen on a unit.*
- Settings and pairings: a few weak bits in the unit's memory no longer stop saving until the next start, and the kernel log says when something could not be saved. *Offline, never seen on a unit.*
- Media: turning the knob on the seek bar jumps once, when the knob rests, instead of at every click. With two USB drives of similar names, only the one that plays says "Playing". *Offline, not confirmed on the car.*
- PCM 3.0: without a phone the unit's clock takes the car's date and time, once a start and only if nothing has set it. An iPhone that connects sets it again. The date has to be right in the car; the PCM has no setting for it. Needs the PCM 3.0's [MCU application](https://github.com/ygoz88/openp2000-mcu). The time is right *on the car* (2027-01-01); a right date is not confirmed yet.
- PCM 3.0: the wheel's two phone buttons do what they say. Accept answers a call and starts the phone's assistant when there is none. End ends or rejects a call, or ends the assistant. They cannot be set to anything else any more, so a call can always be ended; Settings > Car > Wheel buttons sets what the programmable button (marked with a diamond) does. Needs build 6 of the PCM 3.0's [MCU application](https://github.com/ygoz88/openp2000-mcu). *On the car* (2027-01-01); the assistant with CarPlay is not confirmed.
- BMW CIC with a front and a rear camera: OpenP2000 can switch between them. Needs build 08 of [the MCU extension](https://github.com/ygoz88/openp2000-mcu); with any other MCU nothing changes and nothing of this is offered. Switch on Settings > Car > Front camera fitted first: it is off at first, and while it is off nothing else of this is there. *On the car (test image, MCU build 08, 2027-01-02): the cameras switch, by the owner's report. Each rule below was not reported on separately, and the picture of a front camera is not confirmed: as far as known that car has none.*
  - In the camera view, turn the knob to change between rear and front. Reverse always starts with the rear camera. Setting the picture is as before: push the knob first. While the front camera shows, the top line says so.
  - Settings > Car > Wheel and controller buttons: a button can have the new action "Front camera". It opens the front camera when you are not in reverse, and closes it again.
  - Settings > Car > Front camera after reverse (off at first): shows the front camera when you go from reverse to Drive.
  - Outside reverse the front camera closes above 15 km/h, with Back, when you shift to Park, and after 20 seconds if the car's speed is not known.
- Settings > Car > Wheel buttons: four new actions. CarPlay home opens CarPlay's own home screen; Maps app, Phone app and Music app open those in CarPlay (Music is Apple Music). They bring the phone's picture to the front first. With Android Auto they open its home screen, navigation, phone and media. Without a phone, while a call rings and in reverse they do nothing. Idea from a user in [issue 42](https://github.com/ygoz88/OpenP2000/issues/42). *On the car (test image, BMW with a CIC): NAV and TEL set to CarPlay actions worked, by the owner's report. CarPlay home, Music app and Android Auto are not confirmed.*
- Settings > Car > Wheel buttons: up to eight buttons, not four, so that NAV, TEL and RADIO beside the iDrive knob fit too. Those need build 07 of the [MCU extension](https://github.com/ygoz88/openp2000-mcu). The buttons you have set stay. *NAV and TEL work on the car (test image, MCU build 07); more than four buttons at once were not tried.*

## 0.15.0 (2027-01-01)

One interface for every screen. A test image with it *worked well on the car* in a BMW with a CIC (2027-01-01, owner's report; not each point was tried). On a PCM 3.0 it is *offline*: simulator only. The design of Home is Thomas Hack's ([@ThomasHack](https://github.com/ThomasHack)), from the PCM 3.0.

- Home is the same on the BMW and the Porsche: a car, and a bar at the bottom with Phone, Media, Vehicle and Settings. On the BMW's wide screen it also shows what is playing, or the gauges when they are on.
- The phone has one entry. It is called Phone, and CarPlay or Android Auto while one of them runs. On the PCM 3.0 these were two entries.
- Settings > Car > Home picture chooses the car: Sedan (the BMW's default), Sports car (the PCM 3.0's default, with the Tyres choice) or No car. The car pictures are new and generated, of no real make.
- Web interface > Car > Car on Home: your own pictures of the car, one for summer and one for winter tyres, without a new image. They take the place of the sports car's. The page makes any picture fit: the unit keeps at most 48 KB of each, so a very detailed one gets fewer colours. *Offline, not confirmed on the car.*
- The gauges, the drive recorder, the timers and the fault codes now have a layout for every screen. Where the gauges do not fit beside the phone they are pages under Home > Vehicle > Gauges. They need an MCU application that passes on the car's data, such as [the MCU extension](https://github.com/ygoz88/openp2000-mcu) for the BMW CIC; without one there is no Vehicle.
- Drive recorder: with a touch panel, New lap and Stop have a button each while it records.
- All pages have the same top row: Back and the title, the clock, and Home.
- Media: with the knob on shuffle or repeat, the icon now shows whether it is on.
- Media shows how far the phone's song is and how long it is, for CarPlay and Android Auto. *Offline, not confirmed on the car.*
- For builders: the simulator also runs its checks at 800x480, 640x240 and 480x240. Your own sedan is `home-sedan.png` in `ASSETS`.
- PCM 3.0 screen: the knob goes through a page in the order of the screen: Back, Home, then the page's items. A page opens on its first item, and the knob now also reaches Home. Going back in Settings leads to the row and scroll position you left. Back and Home turn red under the knob. *Offline, not confirmed on the car.*
- PCM 3.0 screen: the equalizer clearly shows which band the knob is setting, and its value. *Offline, not confirmed on the car.*
- Vehicle on the PCM 3.0, only with an MCU application that passes on the car's messages: three pages with oil temperature, oil pressure, coolant, gear, engine speed, battery, fuel, consumption, outside temperature and the kilometres since the start, and the clock is the car's own, without a phone. Nothing of it goes to the phone. The values were read from a recorded drive with a 997.2 and fit its instruments. *The pages: offline, not confirmed on the car.*
- PCM 3.0: Settings > Car > Wheel buttons, with a row for each: the programmable button (marked with a diamond), Accept call and End call. The actions are the BMW's; with "Original function" a button works as with the original firmware. The PCM hears every press as well. Needs build 4 of the PCM 3.0's [MCU application](https://github.com/ygoz88/openp2000-mcu). *Offline, neither has been on a unit.*
- Settings > Car > Reverse camera: "After loading Track", a wrong translation in the original firmware, is now "Aftermarket camera".
- For developers: the interface is a crate of its own (`openp2000-ui`, no longer an example of `livi-ui`), and what differs between the cars is in `openp2000-cars`, a folder for each brand.
- Front and side camera: when the MCU switches to one of them, OpenP2000 now shows its picture, without the guide lines and parking sensors, which are for the rear camera. Before, the view closed when you left reverse. With Settings > Car > Front camera time out, the MCU shows the front camera for that long after a shift into Drive (an added camera, reverse by the gear). Found through a question by [@legomanx51v](https://github.com/legomanx51v) ([issue 52](https://github.com/ygoz88/OpenP2000/issues/52)). *Offline, not confirmed on the car.*
- Reverse camera: a phone that connects while you are in reverse no longer puts CarPlay over the camera. The camera driver now looks for the phone's picture with every camera frame, not only at the start of reverse. *Worked on the car* (2027-01-01, owner's report).
- Reverse camera: less of a black moment before the picture. What was on the screen stays until the camera has a picture, for 0.8 s at most, and the camera driver notices the picture sooner. The camera itself still needs a moment, as it gets power only in reverse. *Worked on the car* (2027-01-01, owner's report).
- Setting the camera's picture with the knob: one more push after Saturation closes the bar. It still closes by itself after 4 seconds. In a test image that *worked well on the car* (2027-01-01); this was not reported on separately.

## 0.14.3 (2026-12-31)

- Settings > Car > Reverse Guidelines and Reverse radar now do what they say on OpenP2000's reverse view: Off hides the guide lines, or the parking sensors and obstacles. Before, the choice went only to the MCU and both were drawn anyway (reported by [@legomanx51v](https://github.com/legomanx51v), [issue 52](https://github.com/ygoz88/OpenP2000/issues/52)). With the radar off beside the camera picture, the display's place stays black; Settings > Car > Camera size makes the picture full screen. Both switched off *on the car* (2026-12-31, owner's report).
- Settings > Car > Wheel buttons: setting a button takes fewer steps. Opening an empty button waits for your press at once, and the choice of its action opens by itself. The first press now counts; before, it could be missed. If none is heard for 15 seconds, the page says so and what to check. While these pages are open, the wheel's buttons are kept from the original radio (needs an MCU that can hold them back), and the page asks for the press only once they are. A button was learned this way *on the car* (2026-12-31, owner's report); the 15-second message is *offline* only.
- Reverse camera: the knob sets the picture while you reverse. Push it for brightness, push again for contrast, then saturation, and turn it to change the live picture. The bar closes after 4 seconds, with Back, or when you leave reverse, and the choice is kept. Idea from [@legomanx51v](https://github.com/legomanx51v) ([issue 52](https://github.com/ygoz88/OpenP2000/issues/52)). *Worked on the car* (2026-12-31, owner's report).
- While the reverse view is up, the knob no longer reaches CarPlay or Android Auto below it. In a test image that *worked well on the car* (2026-12-31); this was not reported on separately.

## 0.14.2 (2026-12-31)

- For builders: the OpenP2000 fork of LIVI is now a folder, `livi/`, instead of 205 patch files. Its source is byte for byte the same. See [livi/OPENP2000.md](livi/OPENP2000.md).

By Thomas Hack ([@ThomasHack](https://github.com/ThomasHack)):

- PCM 3.0: the camera settings are sent to the MCU at every start. Before, their file was refused, so the camera could stay black in reverse after the unit had been without power. *Offline, not confirmed on the car.*
- PCM 3.0 screen: Media on Home opens what is playing; Back leads to the sources, then Home. The sources begin with "Now playing", a red dot marks the one that plays, and a USB drive or the radio always opens on its list. Opening the radio's list no longer starts it. *Offline, not confirmed on the car.*
- PCM 3.0 screen: a touched Back button lights up with its title, and the red line on Home is thicker. *Offline, not confirmed on the car.*
- For builders: `ASSETS` takes five more icons: `folder`, `video`, `radio`, `airplay` and `usb-status`. *Offline, not confirmed on the car.*
- When the phone starts to play, it also replaces a USB song or a station that is only paused. Before, Media kept showing the paused song. *Offline, not confirmed on the car.*
- PCM 3.0: Settings > About shows the MCU's whole version. *Offline, not confirmed on the car.*

## 0.14.1 (2026-12-30)

- A CarPlay call that starts soon after power-on now gives the audio server its full priority at once. Before, that came only about 40 seconds after power-on. This is the likely cause of a first call that sounded sluggish to the other person; it is not proven. *Offline, not confirmed on the car.*
- A button you gave a purpose in OpenP2000 no longer reaches the original radio while OpenP2000's picture is on the screen, also when the button has nothing to do at that moment. Before, a button for the next telemetry page went to the radio while the gauges were not up, and the radio could switch to its own picture. This was seen once on the car; with the fix the buttons *worked well on the car* (2026-12-30, owner's report).
- Answer or end call, new in 0.14.0, has now answered and ended a real call *on the car* (2026-12-30, owner's report).

## 0.14.0 (2026-12-30)

Everything here needs the separate [openp2000-mcu](https://github.com/ygoz88/openp2000-mcu) extension. A test image with all of it ran *on the car* (BMW M3 with CIC, 30 December 2026). Parts marked *not tried on the car* passed offline tests only.

- **Drive recorder:** Home > Vehicle > Record. A live view of speed, engine, estimated power, acceleration and temperatures. Nothing is recorded until you start it; turn the knob to go to CarPlay and back while it goes on. *On the car: one drive recorded and stopped.*
- **Laps and timers:** laps, 0-100, 100-200 and 80-120 km/h, 0-60 mph and the quarter mile. Laps by position need the car to send where it is. *Not tried on the car.*
- **Drives on your phone:** a new page in the web interface with the way you took, graphs, Save to phone, and a file for lap timer apps. A recording has the car's position in it and is gone when the unit switches off; only a summary is kept. *Not tried on the car.*
- **Answer or end call:** a new action for a button of your choice (Settings > Car > Wheel buttons). Without a call it does nothing. Asked for in [issue 42](https://github.com/ygoz88/OpenP2000/issues/42). *Not tried with a real call.*
- **Buttons beside the iDrive knob** (Radio, CD, Tel, Option and the like; not Menu or Back) can be chosen like the wheel's. This needs build 07 of openp2000-mcu, which runs on the car. *Such a button has not been tried on the car.*

## 0.13.1 (2026-12-30)

A test image with the first four changes worked *on the car* (BMW M3 with CIC, 30 December 2026) and felt faster, by my own report. No log was read and no times were measured there, and not every change was noted on its own.

- The telemetry panel shows its glass as soon as it is wanted at start; the gauges follow when they are read.
- Settings menus do less work for each step of the knob. In the Settings menu the large picture on the right follows when the knob rests.
- Lists scroll with 43 % fewer pixels written to memory for each step (counted in the simulator).
- The highlighted row is painted once instead of twice. Its colours differ by at most 3 of 255 levels on the wide screen.

By Thomas Hack ([@ThomasHack](https://github.com/ThomasHack)):

- The Wi-Fi watcher takes about a seventh of the processor time for its look at the logs, which it does every 10 seconds. With Android Auto running that filled the processor for about 2 seconds each time on a PCM 3.0 (*offline*: same results, not yet run on a unit).
- Your car's make and model for the phones: web interface, CarPlay tab, **Your car**. CarPlay, Android Auto and the phones' Bluetooth lists then show it instead of "OpenP2000", from the next start of the unit. The web interface also names the CarPlay button's real default on a PCM 3.0, "Porsche PCM" (*offline*).
- For builders: `ASSETS=DIR sh release/build-release.sh` puts your own start picture, icons, font and pictures into an image for your own unit ([docs/BUILDING.md](docs/BUILDING.md#your-own-pictures)). Such an image is marked and is not for publishing. Without it nothing changes (*offline*).

## 0.13.0 (2026-12-29)

- New on Home: Vehicle > Fault codes. It reads the car's fault codes and clears them if you choose to, and says for each unit what clearing did. 458 codes have a text, from the Klemme15 project, not each checked on a car. *On the car,* one car on one day, in a test image without 0.12.1's change to the warnings.
- It needs build 06 of the separate [openp2000-mcu](https://github.com/ygoz88/openp2000-mcu), which sends on the car's bus. Without it Home is as before.
- Not from here: engine, gearbox and stability control, and clearing airbag codes.
- Use it parked, and note the codes first: clearing erases what a workshop would look for.
- With a modified MCU, the notice about it has to be accepted again after this update.

## 0.12.1 (2026-12-29)

- Warnings of the car, only with the modified MCU, show on every page. Before, they showed over the phone's picture only, and going to Home or Settings took them down. While reversing there are none; they come up afterwards. *Offline.*

## 0.12.0 (2026-12-29)

A test image with these changes worked well *on the car* (BMW M3 with CIC, 29 December 2026, by my own report).

- First-start setup follows the vehicle. With a modified MCU it shows a notice to accept, and on the BMW it then asks for the engine and a supercharger. Nothing is asked of such an MCU before that. Another build of the MCU has to be accepted again; the engine stays as chosen (this part *offline*). A unit that is already set up shows only these steps, once. With the original MCU firmware nothing changes. *On the car.* If you have the gauges now, they stay off after the update until you accept.
- Settings > Screen > Camera > Sharpness: how much the reverse camera's picture is sharpened by the camera decoder. 0 %, the default, is as before. It is meant to make edges crisper, at the price of more visible noise; it adds no detail. *On the car.*

Known issues:

- An install can write the kernel but not the system: CarPlay then does not connect and the screen can freeze. Seen once, cause not known; installing again with the same stick fixed it. If the stick still has a file named `update` after the unit has started, the install is not complete.
- With an old `p2000-revcam.conf` on a stick that is plugged in at the start, that file replaces the camera choices made on the screen. Take the stick out.
- USB drives formatted as NTFS do not work.
- One user reports a very low volume on 0.8.0, cause not known. Settings > Audio > Overall volume may help: move it down a step, then up to 30.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

## 0.11.0 (2026-12-29)

A test image with these changes worked well *on the car* (BMW M3 with CIC, 29 December 2026, by my own report). Not every setting below was noted there.

The telemetry pages and the wheel buttons need a vehicle MCU with a separate extension, [openp2000-mcu](https://github.com/ygoz88/openp2000-mcu), as in 0.10.0. With the original MCU firmware those settings do not show; the rest works without it. [Pictures](docs/SCREENSHOTS.md).

- Settings > Car > Telemetry in three pages with larger numbers and metal icons: Engine, Performance and Trip. The pages and their change by a button of the steering wheel worked on the car.
- Settings > Car > Wheel buttons: up to four buttons of the steering wheel, chosen by pressing them, each with an action: next or previous telemetry page, next or previous track, play or pause, or the Home screen. Needed to change the telemetry page: no button is set at first. Each can be cleared, or all at once. *On the car.* An MCU that can hold buttons back keeps such a button from the original radio, and all of them while you choose one (*on the car*, with build 05 of the extension); with any other the radio gets the press too.
- Settings > Screen: brightness, contrast and saturation of the whole screen, and separately of the reverse camera, on top of the screen's. In the test image; each step was not noted.
- Reverse view: the camera picture covered the guide lines and the parking sensors. They now stay on top of it. *On the car.*
- Settings > Car > Music in reverse: not changed, lower, much lower or off. In the test image; not noted on its own.
- Microphone boost is now called Call microphone boost, because only phone calls go through it.
- For builders: what differs between cars is in one directory per car, `kernel-boot/k612/cars/`, and `CAR` names it for the build. The BMW image does the same as before (*offline*).
- For builders: `CAR=pcm30 sh release/build-release.sh` makes an image for the Porsche PCM 3.0 (400x240, touch). The releases stay for the BMW CIC only (*offline*).
- For testers: the untested `main-latest` also has `openp2000-<version>-pcm30.zip`, the files for the Porsche PCM 3.0. `zImage` and `rootfs.img` beside it are for the BMW CIC only (*offline*).
- PCM 3.0 profile: Settings > Car > Camera shape now uses that car's own screen, 400x240. Before, it asked the camera driver for 848x480, which the driver refuses there, so a choice counted only from the next start (*offline*). Nothing changes for the CIC.

Known issues:

- An install can write the kernel but not the system: CarPlay then does not connect and the screen can freeze. Seen once, cause not known; installing again with the same stick fixed it. If the stick still has a file named `update` after the unit has started, the install is not complete.
- With an old `p2000-revcam.conf` on a stick that is plugged in at the start, that file replaces the camera choices made on the screen. Take the stick out.
- USB drives formatted as NTFS do not work.
- One user reports a very low volume on 0.8.0, cause not known. Settings > Audio > Overall volume may help: move it down a step, then up to 30.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

## 0.10.0 (2026-12-28)

**With the original MCU firmware nothing changes in this release.** The new parts are an experiment and need a vehicle MCU with a separate extension, [openp2000-mcu](https://github.com/ygoz88/openp2000-mcu), which is not part of OpenP2000. [Pictures with and without it](https://github.com/ygoz88/OpenP2000/blob/v0.10.0-alpha/docs/SCREENSHOTS.md).

- Settings > Car > Telemetry: gauges beside CarPlay and Android Auto and on Home. Live values ran *on the car* (BMW M3 with CIC, 28 December 2026), but were not each compared with the car's own displays; beside Android Auto is *offline*.
- Warnings of the car over the phone's picture. Seen *on the car* with an earlier test build.
- A choice of engine and supercharger (*offline*). Boost is an estimate for a supercharger that was added, not a measurement.
- An MCU of an earlier test build needs an update, and the row says so.

The car's own instruments always count.

Known issues:

- An install can write the kernel but not the system: CarPlay then does not connect and the screen can freeze. Seen once, cause not known; installing again with the same stick fixed it. If the stick still has a file named `update` after the unit has started, the install is not complete.
- With an old `p2000-revcam.conf` on a stick that is plugged in at the start, that file replaces the camera choices made on the screen. Take the stick out.
- USB drives formatted as NTFS do not work.
- One user reports a very low volume on 0.8.0, cause not known. Settings > Audio > Overall volume may help: move it down a step, then up to 30.
- After pairing again, CarPlay can show the connecting spinner with no picture until Bluetooth or Wi-Fi is switched off and on at the phone. Cause not known yet.
- Music starts a few seconds after the picture, by design.
- The connecting spinner is not perfectly steady.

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
