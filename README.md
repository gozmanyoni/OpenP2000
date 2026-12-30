# OpenP2000

[![Build and tests](https://img.shields.io/github/actions/workflow/status/ygoz88/OpenP2000/release.yml?branch=main&label=build%20and%20tests)](https://github.com/ygoz88/OpenP2000/actions/workflows/release.yml?query=branch%3Amain)
[![Latest release](https://img.shields.io/github/v/release/ygoz88/OpenP2000?include_prereleases&filter=v*&label=release)](https://github.com/ygoz88/OpenP2000/releases)
[![Kernel: Linux 6.12](https://img.shields.io/badge/kernel-Linux%206.12-blue)](docs/BUILDING.md)
[![License: GPL-3.0](https://img.shields.io/github/license/ygoz88/OpenP2000)](LICENSING.md)
[![Chat on Discord](https://img.shields.io/badge/chat-Discord-5865F2?logo=discord&logoColor=white)](https://discord.gg/2DZj4ah2f)

**An open source alternative operating system for P2000 MMI head units.**

P2000 units are aftermarket CarPlay and Android Auto boxes that plug into a
car's original screen and controls, built around the ARK1668 SoC. OpenP2000
replaces the unit's Linux system with a Linux 6.12 kernel, a small
Debian-based root file system and a new user interface with CarPlay, and since
0.9.0 Android Auto (built, not confirmed on my car yet).
It contains none of the head unit vendor's software, though it still boots
through the unit's original boot loaders, installs through the original
updater, talks to the original MCU firmware, and some of its kernel drivers
are ports of the chip maker's GPL source ([details](docs/WHY.md#what-i-did)).

This is my project. It is experimental, and so far it has run on one unit in
one car: my right-hand-drive BMW with CIC.

Most of the kernel work is about the ARK1668 chip, not my car, and should be
reusable on other ARK1668 head units. [docs/PORTING.md](docs/PORTING.md) says
what carries over, what is specific to the P2000, and how to start safely.

| Home | With an Android phone | Waiting for a phone |
| --- | --- | --- |
| <img src="docs/images/ui-home-phone-none.png" width="270" alt="Home screen with no phone: Phone, Media and Settings, and a mountain landscape"> | <img src="docs/images/ui-home-phone-androidauto.png" width="270" alt="Home screen with an Android phone: the first entry is Android Auto"> | <img src="docs/images/ui-projection-disconnected.png" width="270" alt="Phone page waiting for a phone, with a glowing phone over the landscape"> |

| Settings | CarPlay and Android Auto | Overall volume |
| --- | --- | --- |
| <img src="docs/images/ui-settings.png" width="270" alt="Settings menu: Connections, Android Auto and Apple CarPlay, Car, Media, Audio, System"> | <img src="docs/images/ui-settings-carplay.png" width="270" alt="Phone settings with switches for wireless Android Auto and wireless CarPlay"> | <img src="docs/images/ui-overall-volume.png" width="270" alt="Overall volume slider at 20"> |

| Media | Equalizer | Reverse view |
| --- | --- | --- |
| <img src="kernel-boot/k612/research/screens-openp2000/8-amber/artwork-media.png" width="270" alt="Media player with album art, title, artist and controls"> | <img src="kernel-boot/k612/research/screens-openp2000/8-amber/dsp-eq-touch.png" width="270" alt="16-band graphic equalizer, 600 Hz band selected"> | <img src="kernel-boot/k612/research/screens-openp2000/8-amber/reverse-right-20-front-rear.png" width="270" alt="Reverse view turning right, with guide lines and front and rear parking sensors"> |

| Media sources | USB drive | DAB+ radio |
| --- | --- | --- |
| <img src="kernel-boot/k612/research/screens-openp2000/9-media/media-menu-sources-usb.png" width="270" alt="Media menu with the phone, DAB+ radio, two USB drives and AirPlay"> | <img src="kernel-boot/k612/research/screens-openp2000/9-media/media-usb-playing-plain.png" width="270" alt="A song from a USB drive playing, with shuffle, previous, pause, next, repeat and a seek bar"> | <img src="kernel-boot/k612/research/screens-openp2000/9-media/media-radio-stations.png" width="270" alt="DAB+ radio page with a scan button, a station list and favourite stars"> |

Telemetry and car warnings (0.10.0, experiment) need a vehicle MCU with
[a separate extension](https://github.com/ygoz88/openp2000-mcu). With the original MCU
firmware the screens stay as they are:

| Original MCU firmware | With the MCU extension | A warning of the car |
| --- | --- | --- |
| <img src="docs/images/ui-no-telemetry-carplay.png" width="270" alt="The phone's picture over the whole screen"> | <img src="docs/images/ui-telemetry-carplay.png" width="270" alt="Gauges at the right of the phone picture: engine speed, temperatures, power, torque, fuel, range, estimated boost, battery and throttle"> | <img src="docs/images/ui-telemetry-warning-red.png" width="270" alt="Red banner: Oil pressure low, stop carefully"> |

| Web interface: overview | Web interface: equalizer |
| --- | --- |
| <img src="docs/images/web-overview.png" width="250" alt="Web interface overview page on a phone: kernel, root, memory"> | <img src="docs/images/web-equalizer.png" width="250" alt="Web interface equalizer page on a phone, with the curve and band table"> |

The screens come from the UI simulator at the unit's 1280x480, and the web shots
from the web interface running against a mock unit on my Mac, not from the car.
Android Auto and the overall volume are not confirmed on my car yet
([what works](#what-works)). The album art is a test image; the drive, song and
station names are samples. More in [docs/SCREENSHOTS.md](docs/SCREENSHOTS.md).

> [!WARNING]
> **UNOFFICIAL EXPERIMENTAL SOFTWARE. INSTALL AND USE AT YOUR OWN RISK.**
>
> - Installing OpenP2000 rewrites the kernel and root file system partitions
>   of the unit's flash. It can erase settings and pairings, stop functions
>   the unit had, or leave the unit unable to start. Going back needs the
>   vendor's own update package, which I cannot give you. Mr12Volt publishes
>   P2000 packages per car brand on its
>   [iPhone 17 CarPlay fix page](https://www.mr12volt.com/pages/iphone-17-series-carplay-disconnection-fix)
>   (P2000 only, never a P3000). Its BMW package brought my unit back to the
>   original system once, after an OpenP2000 install.
> - It has run on one unit in one car. Nobody has tested it on yours.
> - It comes as is, with no warranty and no promise of support. As far as the
>   law allows, I accept no liability for damage or loss from installing or
>   using it. The full terms are in [LICENSE](LICENSE), sections 15 to 17.
>   Rights the law gives you that cannot be excluded are not affected.
> - In the car, you are responsible: for driving safely, and for the road,
>   radio and other rules where you live.
>
> Read [docs/SAFETY.md](docs/SAFETY.md) before you install. The notices are
> collected in [docs/LEGAL.md](docs/LEGAL.md).

## Install

Releases are on the [Releases page](https://github.com/ygoz88/OpenP2000/releases).
All of them are alpha. Follow [docs/INSTALL.md](docs/INSTALL.md): BMW CIC
only, and keep the original vendor update package before you start.

> [!CAUTION]
> **P2000 only. Never install OpenP2000 on a P3000 (green case).** It is
> different hardware and would very likely be left unable to start. Tested on
> the grey P2000 only; the older blue P2000 is untested. See
> [Which unit you have](docs/COMPATIBILITY.md#which-unit-you-have).

## Independent project

OpenP2000 is my own project. It is not affiliated with, sponsored by or
endorsed by BMW, Apple, Google, Mr12Volt (the unit's maker), any other
seller of the unit, ArkMicro, or the LIVI project. None of them supports
it, so do not ask them for help with a unit that runs it. I use their names
only to say what the software runs on and works with. "P2000" is Mr12Volt's
model name for the hardware; "OpenP2000" means an open system for that
hardware, not a product of Mr12Volt.

BMW and iDrive are trademarks of BMW AG. Apple, CarPlay, iPhone and Siri are
trademarks of Apple Inc., registered in the U.S. and other countries and
regions. Android Auto is a trademark of Google LLC. Other names belong to
their owners. OpenP2000 works with CarPlay; it is not certified by Apple, and
no certification is implied.

The project is free and non-commercial. More in
[docs/LEGAL.md](docs/LEGAL.md).

## Why

The hardware is capable, but the original software is old and closed: a
Linux 3.4 kernel that gets no security fixes, a closed Qt 4.7 interface,
CarPlay video at 30 fps, call audio I found poor, a 2.4 GHz access point
(on 5 GHz the vendor driver kept dropping my phone), and no way to log in,
read logs or fix anything. I wanted a current kernel, an open system I can
read, build and change, and better features.
[docs/WHY.md](docs/WHY.md) has the full comparison with the original
firmware and what I did to get here.

## What works

Status labels: **confirmed on the car** means it ran on my unit in my car;
**built** means it is in the current build ("r4") and passes its offline
tests but I have not yet seen it work on the unit; **offline** means it has
never run on a unit.

| | Status |
| --- | --- |
| Linux 6.12 and the OpenP2000 root installed in NAND, booting without a stick | Confirmed on the car |
| Wireless CarPlay with hardware H.264 decoding, music, Siri, calls | Confirmed on the car |
| Wired CarPlay (iPhone in the USB port), music and Siri | Confirmed on the car |
| iDrive knob, keys and steering wheel buttons | Confirmed on the car |
| Call echo cancellation (WebRTC, 2024) | Confirmed on the car |
| Reverse view with steering guide lines and parking sensors | Confirmed on the car, also when the unit starts in reverse (0.7.1) and over the live camera picture (0.11.0) |
| Live reverse camera picture | Worked well on the car with a 0.9.2 test image; on by default since 0.7.1. Size and shape are in Settings (0.9.2) |
| 16-band graphic equalizer, on the screen and in the web interface | Confirmed on the car |
| Settings and phone pairing kept across power-offs | Confirmed on the car |
| SSH, off by default, switched on from the screen | Confirmed on the car |
| USB songs and videos, DAB+ with a USB stick, AirPlay (0.8.0) | Built: the build that has them works well on the car, but no source is confirmed there on its own |
| Web interface at `http://openp2000.local` (plain http) | Confirmed on the car |
| 5 GHz Wi-Fi access point on the mainline `rtw88` driver | Confirmed on the car (20 MHz; 80 MHz not yet) |
| UI and CarPlay on upstream LIVI 11.0.0 (0.9.1) | A test image worked well on the car; its new parts were not each tried |
| Telemetry beside CarPlay and car warnings (0.10.0, experiment), only with [an extended MCU](https://github.com/ygoz88/openp2000-mcu) | Live gauges confirmed on my car; the warnings with an earlier test build |
| Telemetry in three pages and wheel buttons of your choice (0.11.0), only with the extended MCU | Confirmed on my car |
| Screen and camera brightness, contrast and saturation, music in reverse (0.11.0) | In a test image that worked well on the car; not each setting was noted |
| Setup by vehicle with a notice for a modified MCU, camera sharpness (0.12.0) | A test image worked well on my car |
| Car warnings on every page, not only over the phone's picture (0.12.1), only with the extended MCU | Offline |
| The car's fault codes, read and cleared (Home > Vehicle, 0.13.0), only with build 06 of the extended MCU; not engine, gearbox or stability control | Confirmed on my car |
| Telemetry panel sooner at start, faster menus (0.13.1) | A test image worked on my car and felt faster; not measured there |
| Drive recorder with live view (Home > Vehicle > Record, 0.14.0), only with the extended MCU | One drive recorded on my car; GPS position, laps, timers and the phone's map not tried there |
| A button to answer or end a call, and the buttons beside the iDrive knob (0.14.0), only with the extended MCU (build 07 for the knob's) | A real call answered and ended on my car; the knob's buttons not tried there yet |
| Per-unit Wi-Fi passphrase | Built |
| U-Boot boot logo, signed over-the-air updates | Offline |
| Android Auto; touch input (PCM 3.0 profile only) | Built, not confirmed on my car |

Start-up is faster than the original firmware: on my unit, wireless CarPlay's
first picture comes about 22-24 s after power-on (best runs about 22 s; it varies by
a second or two with the phone's own Bluetooth and Wi-Fi timing), against about
30 s for the original, timed by eye. Every feature, with notes, is in
[docs/STATUS.md](docs/STATUS.md), together with the known gaps and risks.

**Compatibility: BMW CIC only.** The vendor sells the same unit for BMW
CCC/NBT, Audi MMI, Mercedes-Benz NTG, Porsche PCM, Jaguar and Land Rover;
none of those has been tried. See [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md).

## Documentation

| Page | What it covers |
| --- | --- |
| [docs/WHY.md](docs/WHY.md) | Why I started, the comparison with the original firmware, what I did. |
| [docs/STATUS.md](docs/STATUS.md) | Every feature and its status, known gaps and risks. |
| [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) | Car platforms and what is known about each. |
| [docs/SAFETY.md](docs/SAFETY.md) | What is written to the unit and what never is, flashing, driving, radio, security and privacy. Read before installing. |
| [docs/LEGAL.md](docs/LEGAL.md) | The notices in one place: no warranty, your responsibility, names and trademarks, how the original system was studied. |
| [docs/INSTALL.md](docs/INSTALL.md) | Installing a release from a USB stick, first start, updating. |
| [docs/BUILDING.md](docs/BUILDING.md) | Building, installing, tests, repository layout. |
| [docs/RECOVERY.md](docs/RECOVERY.md) | What to do when the unit does not start; going back to the original system. |
| [docs/HARDWARE.md](docs/HARDWARE.md) | What is inside the unit. |
| [docs/PORTING.md](docs/PORTING.md) | Reusing the kernel work on other ARK1668 units. |
| [docs/ROADMAP.md](docs/ROADMAP.md) | What comes next. |
| [docs/TESTERS.md](docs/TESTERS.md) | Testing on your own unit and writing a useful report. |
| [docs/SCREENSHOTS.md](docs/SCREENSHOTS.md) | All screens of the UI and the web interface. |
| [docs/README.md](docs/README.md) | Index of everything else: kernel port history, SSH, research on the original firmware. |

## Testers and contributions

OpenP2000 is one unit's worth of evidence. I am looking for testers,
especially owners of units for other car platforms or with touchscreens, and
anyone with a spare unit for the bench. Read [docs/TESTERS.md](docs/TESTERS.md)
first: testing means flashing experimental software onto your own unit.
Issues, patches and reports are welcome; [CONTRIBUTING.md](CONTRIBUTING.md)
has the few rules that matter.

For questions, setup help and general chat, join the
[OpenP2000 Discord](https://discord.gg/2DZj4ah2f). Please put bugs and test
reports in [GitHub issues](https://github.com/ygoz88/OpenP2000/issues), so
they do not get lost in the chat. In both places, leave out vendor firmware,
passphrases, serial numbers and MAC addresses, and check logs and
screenshots for them before you post.

## Licence

OpenP2000 is free software under the GPL: GPL-3.0-or-later for my own
programs and documentation, GPL-2.0 for everything that is part of the Linux
kernel. The ArkMicro kernel drivers I ported keep their original GPL notices.
Details in [LICENSING.md](LICENSING.md), the parts of an image and their
licences in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), where to get the
corresponding source in [SOURCE.md](SOURCE.md), and the origin of every kernel
file in [kernel-boot/PROVENANCE.md](kernel-boot/PROVENANCE.md).

## Credits

- **Based on LIVI by Lasse Heitgres (https://github.com/f-io/LIVI).** The
  OpenP2000 user interface, with LIVI's CarPlay and Android Auto stacks, is
  a fork of LIVI, used under GPL-3.0-or-later with LIVI's attribution term. The About screen on the unit carries the same
  line and LIVI's copyright notice.
- **Thomas Hack ([@ThomasHack](https://github.com/ThomasHack))**, from
  [his fork for the Porsche PCM 3.0](https://github.com/ThomasHack/OpenP2000):
  Android Auto on the P2000, the USB fix it needs by cable, touch and its
  calibration, the 400x240 layouts, the overall volume, the camera formats
  and the camera input fix, Restart System, the MCU simulator and fixes to
  the offline tests. The UI patches `openp2000-0501` to `0536` are his.
- **dest**, a member of the [M3Post](https://www.m3post.com) forum, for the
  idea of a split screen with live telemetry beside CarPlay, proposed there
  as SplitDrive. The telemetry panel grew out of it.
- **ArkMicro's Linux 4.19 SDK for the ARK1668**, as published by Wh1terat in
  [`Wh1terat/linux-arkmicro`](https://github.com/Wh1terat/linux-arkmicro).
  It is the source of the chip maker's GPL drivers (display, NAND, USB,
  sound, timer, GPIO, Hantro decoder access) that I ported to Linux 6.12.
- **yogihybo's [P305 project](https://github.com/yogihybo/Limcet-P305-Box-Android-Auto-Carplay)**
  (an independent open source project for the Limcet P305 unit, not
  affiliated with Limcet, like mine for the P2000). Its research notes on a
  sister unit with the same SoC and boot chain were an inspiration and helped
  me understand the boot loaders, the NAND layout and the video decoder. Its
  changes to ArkMicro's SDK are part of the display driver and of some of the
  drivers I ported.
- The Linux kernel and its mainline drivers (`hantro`, `rtw88`, `musb`,
  `btrtl` and others), Debian, BusyBox, PipeWire, GStreamer, BlueZ, WebRTC
  audio processing, Dropbear and [Monocypher](kernel-boot/k612/ota/monocypher/README.md).
