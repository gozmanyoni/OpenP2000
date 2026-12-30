# OpenP2000

**Exploratory branch only. No merge into main or production firmware is authorized.**

OpenP2000 is [LIVI](https://github.com/f-io/LIVI) (the native Rust/Slint software
with the CarPlay and Android Auto stacks, by Lasse Heitgres and the LIVI authors),
combined with OpenP2000's own design and platform support for the P2000 MMI. For the
Mr12Volt P2000 the port retains Linux 3.4 and uses an ARK Hantro backend. Start
with [the P2000 port notes](docs/OPENP2000.md). OpenP2000's own source address is planned as
https://github.com/gozmanyoni/OpenP2000 (placeholder, the repository does not exist yet).
The About page shows it from one constant, `OPENP2000_SOURCE_URL`. This first branch provides a tested
CIC-sized simulator UI and H.264 ingress; connected phone and actual accelerator
qualification remain pending.

The inherited LIVI baseline and its attribution follow below.

# OpenP2000 interface for the BMW CIC (Pi 5 baseline)

An open-source **BMW CIC infotainment interface**, starting with an E90 M3,
with an NBT Evo ID6-inspired native interface and wireless Apple CarPlay.

Based on LIVI by Lasse Heitgres (https://github.com/f-io/LIVI).

OpenP2000 is an independent BMW-inspired fork, not a BMW product or an official
NBT implementation. It retains LIVI 10.2's native Rust/Slint architecture,
hardware-accelerated GStreamer video, low-latency audio, touch and D-Pad input,
and Apple CarPlay and Android Auto connectivity.

![OpenP2000 home screen, simulator frame](docs/media/openp2000-sim-home.png)

The native interface uses an ID6-style carousel with three live tiles per page,
glossy red focus headers, graphite panels, OpenP2000's own ring emblem and rendered
artwork. Settings use a split list-and-illustration layout. Menus lead to working native
features; navigation uses phone projection. See the
[menu mapping, previews and verification guide](docs/OPENP2000_DESIGN.md).
The screenshot is a simulator frame, not a live vehicle capture.

The original CIC remains headless as MOST master and OEM audio backend. The
interface is being adapted for the 1600×600 BMW display; live BMW telemetry, CAN
input and OEM vehicle controls require separate integration and validation.
See [the project architecture](docs/BMW_CIC_PROJECT.md) and
[the session handoff](docs/SESSION_HANDOFF.md) before starting work.

The Pi 5 with the Waveshare 1600×600 touch panel has been tested with wireless
CarPlay using a privately approved experimental software authentication identity.
The identity and private flash image are excluded from Git. This local test path
supplements the upstream hardware authentication documentation below; acceptance
on other devices or future iOS versions has not been established.
[Pi image and measured startup work](scripts/install/pi5-fast/README.md).

The product name is OpenP2000. Existing `livi-*` binaries, `LIVI` config/runtime
directories, service names and pairing identities remain compatible with the
working Pi installation. Repository and package filenames also retain LIVI.
Software Update checks this fork's releases and nightly channel by default;
it does not fall back to upstream LIVI. A check may report an error until this
fork publishes the selected release channel. Existing explicit `UPDATE_FEED`
and `UPDATE_REPO` overrides still take precedence.

## Upstream foundation

The documentation and screenshots below describe inherited LIVI capabilities;
they do not establish that equivalent OEM BMW functions have been connected.
The badges report the upstream project, not OpenP2000's release or test status.

<p align="center">
  <img alt='LIVI upstream foundation' src='docs/media/banner.png' width="1200" />
</p>

![Release](https://img.shields.io/github/v/release/f-io/LIVI?label=release)
![Main Version](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/f-io/LIVI/version/.github/badges/main-version.json)
![Checks Main](https://img.shields.io/github/actions/workflow/status/f-io/LIVI/checks.yml?branch=main&label=checks%20main)
![Build Main](https://img.shields.io/github/actions/workflow/status/f-io/LIVI/build.yml?branch=main&label=build%20main)
<a href="https://discord.gg/cv6Gd8wDKB"><img alt="Discord" src="https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white" /></a>

## Native Connectivity

- **Apple CarPlay** (wired & wireless) on Linux, Android and Mac
- **Android Auto** (wired & wireless) on Linux, Android and Mac - wireless on Mac requires a LIVI Link
- **AirPlay 2** audio streaming and Screen Mirroring on Linux, Android and Mac
- **Vehicle API**: [COVESA VSS 6.1 over VISS 3.3](API.md) via WebSocket and HTTPS, with JWT tokens
- **Eclipse KUKSA** broker support

## Media Sources

- **Phone**: carplay, android auto and AirPlay
- **DAB+** and **FM** via USB receiver
- **CD**: audio CDs with metadata support
- **USB**: music and video from USB drives
- **Local**: music and video from the user's Music and Videos folders
- **Line in**: any audio input, e.g. a USB sound card

## Native Apple CarPlay Ultra

LIVI implements the CarPlay accessory side natively, wired and wireless, on Linux, Android and macOS.

- main and instrument cluster video (H.264 and H.265/HEVC, hardware decoded, zero-copy)
- configurable cluster content: map or maneuver card, compass, ETA, speed limit
- media, navigation prompts, phone calls and Siri
- bidirectional volume control between phone and LIVI
- now playing in both directions, with metadata and controls
- turn-by-turn navigation data incl. lane guidance
- touch, knob/d-pad and hard-key input
- GPS forwarding and clock synchronization
- day/night mode
- dock position left, right or bottom, right-hand drive
- multi-session with live switching between multiple connected phones
- wireless sessions move to the cable when plugged in
- video in the car (no FairPlay-protected content)
- AirPlay mirror
- climate control in the CarPlay dock
- Radio, Climate and Car apps\*
- extended vehicle data\*
- car maker themes\*

\* CarPlay Ultra only

Wireless CarPlay requires a Bluetooth and a Wi-Fi interface. Both can come from the host or a [LIVI Link](LIVI-LINK.md). Select them in the settings. Wired CarPlay works on any USB port (no OTG required).

## CarPlay authentication

CarPlay requires the accessory to authenticate against the phone. The tested
OpenP2000 Pi installation uses LIVI's file-backed authentication with a private
certificate **and its matching private key**, without an MFi chip or dongle.
Those identity files are not included in this repository or public packages.
The local test result does not establish acceptance on other phones or future
iOS versions.

The upstream hardware authentication routes remain available:

- MFi coprocessor on the I²C bus
- [LIVI Link](LIVI-LINK.md)
- Certificate import

Both hardware routes work on Linux. A Mac has no I²C bus for an onboard
coprocessor; LIVI Link is the upstream hardware option there.

Certificate import is supported under Settings → General → MFi → Certificate. The files are not part of LIVI and are neither shipped nor distributed with it.

Due to the lack of an official API LIVI does not support Apple's Basic Accessory Authentication on macOS.

Native CarPlay needs a usable authentication backend. Android Auto does not
use this authentication backend.

## AirPlay 2 Audio

Buffered AirPlay 2 audio uses PTP to follow the sender's clock. LIVI binds the PTP ports (319/320) only while a stream is playing. If that fails, e.g. on Android without root, it falls back to the local clock.

Realtime streams (Spotify, for example) don't use PTP. LIVI holds the latency the iPhone requests instead.

## Wireless

Wireless sessions do not need a router. LIVI brings up its own Wi-Fi access point and the phone joins that. Bluetooth carries the pairing and the handover, the session itself then runs over Wi-Fi.

Wireless CarPlay and wireless Android Auto are enabled separately, so a head unit can offer one, both, or neither. With Auto Connect on, a phone that has been paired before is picked up again on its own.

The Wi-Fi page sets the band, password, channel and country for the access point and picks the Wi-Fi interface. The Bluetooth adapter is picked next to it, under Bluetooth. With a local adapter that page also finds and pairs A2DP, HFP, AVRCP or bluetooth HID devices.

Dedicated Interface reserves the Wi-Fi adapter for the access point and brings it up during boot, out of NetworkManager's hands. Without it the access point is started on demand and the interface is handed back afterwards.

With Share Internet in the Wi-Fi or Ethernet settings, the host's uplink is shared with clients connected to the access point.

Android does not support internet over Wi-Fi during wireless Android Auto. This is a limitation set by Google. LIVI shares the internet over Bluetooth instead, which is slow but all we have.

On Linux and Android, LIVI can be updated from a phone on its Wi-Fi at http://livi.local, or http://livi.local:8080 on Android in case port 80 is not available. The page checks for a release or nightly and links the AppImage or APK. Upload the downloaded file there and confirm the installation on the display.

Configure under Settings → General → Connections.

<p align="center">
  <img src="docs/media/connections.png" alt="Connection settings" width="42%" align="top" />
  &emsp;
  <img src="docs/media/wifi.png" alt="Wi-Fi access point settings" width="42%" align="top" />
</p>

## Multi-Session

Several phones can be connected at the same time. All of them are tracked live: every session keeps its state, its media metadata and its turn-by-turn navigation up to date in the background.

Switching is a handover, not a reconnect. The drivers stay armed and the video and audio paths stay open, so bringing another phone forward takes milliseconds instead of multiple seconds.

Wireless CarPlay, wired CarPlay and wireless Android Auto each take several devices at once. Wired Android Auto is currently limited to one device. Everything within that limit can be combined freely, so a mixed set of CarPlay and Android Auto phones over cable and Wi-Fi is a normal case, not an exception.

Each device is shown with its transport, its battery level and its carrier or signal strength. The active session is highlighted, the others are marked as available.

Switch from the device list, or bind a key under Settings → General → Key Bindings → Cycle Session to step through the connected phones. Removing a device ends its session and forgets the pairing.

Manage under Settings → Devices.

<p align="center">
  <img src="docs/media/devices.png" alt="Connected devices" width="70%" />
</p>

## Display Calibration

Car displays are rarely colour accurate. Cheap panels wash out blacks, run cold or warm, or crush the shadows once the sun hits them. LIVI can correct this in software.

Gamma, contrast, and the red, green and blue channels are adjustable independently. The correction is applied by the compositor as a single pass over the finished frame, so it covers everything on screen: the LIVI interface, the dashboards, and the projected CarPlay or Android Auto video alike.

The pass only runs while a value differs from its default, so a display that needs no correction costs nothing.

Configure under Settings → Appearance → Contrast / Gamma and Settings → Appearance → Color.

<p align="center">
  <img src="docs/media/contrast_gamma.png" alt="Contrast and gamma calibration" width="42%" align="top" />
  &emsp;
  <img src="docs/media/color.png" alt="Colour channel calibration" width="42%" align="top" />
</p>

## Digital Signal Processing

LIVI has a parametric EQ to tune the sound to the car.

Add as many filters as needed: bell, low shelf and high shelf with 6 or 12 dB/oct, and notch, each with its own frequency, gain and Q. A high pass and a low pass come on top, as Butterworth, Linkwitz-Riley or Bessel with 6 to 48 dB/oct. An overall gain and a separate delay for the left and right channel complete the set, so the stereo image can be centred on the driver.

The resulting curve is drawn live while editing, with every filter marked by its number at its frequency.

EQs are saved as named sets. The active one applies to every audio stream LIVI plays, and can be switched from the settings or through the [API](API.md) with `Vehicle.Cabin.Infotainment.Media.EqProfile`. Without an active EQ the stage is skipped.

Configure under Settings → Audio → EQ.

<p align="center">
  <img src="docs/media/eq.png" alt="EQ settings" width="42%" align="top" />
  &emsp;
  <img src="docs/media/eq_filters.png" alt="EQ filters" width="42%" align="top" />
</p>

## Dashboard

The Dashboard is LIVI's own instrument cluster: speed, rpm, gear, range, warning lights, turn-by-turn and ETA, over the navigation map or on its own. Switch layouts with a swipe, the page dots or the Cluster Layout key. The values come from the car as [VSS signals](API.md).

The dashboard is a WIP. The API takes every VSS signal, the UI currently only shows a subset. Widgets and layouts will be extended over time.

### Publishing signals

LIVI's core binary talks to a running LIVI over its [VISS](API.md) API. `publish` feeds values
as the car does, `set` changes an actuator as an app does, `get` reads. On macOS the binary sits in
`LIVI.app/Contents/Resources/core/livi-core`, on Linux the AppImage hands it over:
`./LIVI-<version>.AppImage api publish Powertrain.Transmission.SelectedGear=-1`. Every signal is
listed in [API.md](API.md), the leading `Vehicle.` may be left out.

```bash
# Plausible values for common signals at once
livi-core api demo
```

Examples for reading, setting actuators and access from other devices are covered in [API.md](API.md).

<p align="center">
  <img src="docs/media/dash.png" alt="Dashboard" width="70%" />
</p>

## Climate

LIVI describes the car's climate to CarPlay.

Every control works both ways. A change on the phone is published as VSS signals, a published
signal reaches the phone. The last state is kept in `state/climate.json` and restored on start.

Covered: on/off, AUTO, A/C, MAX A/C, MAX defrost, recirculation, synced zones, temperature per
seat, fan level and fan AUTO, vents, front and rear window heating, and two-step seat heating.

```bash
# Driver at 22 °C, fan level 3 of 7 (43 %)
livi-core api publish Cabin.HVAC.Station.Row1.Driver.Temperature=22 Cabin.HVAC.Station.Row1.Driver.FanSpeed=43

# Driver seat heating on the second step (100 %)
livi-core api publish Cabin.Seat.Row1.DriverSide.HeatingCooling=100
```

<p align="center">
  <img src="docs/media/climate/climate_01.png" alt="Climate controls in the CarPlay dock" width="42%" align="top" />
  &emsp;
  <img src="docs/media/climate/climate_02.png" alt="Climate app" width="42%" align="top" />
</p>

## GPS

LIVI reads a GNSS receiver on a serial port. The fix is published as
`Vehicle.CurrentLocation` signals, from where the existing adapters carry it to CarPlay and Android Auto.

Any receiver speaking **NMEA-0183** works. On **u-blox** modules LIVI additionally polls
UBX for the module identity and the RF front end. Development and testing were done with
a **NEO-M9N**. Configure under Settings → General → GPS. The NEO-M9N uses 38400 baud by default, older modules 9600.

The receiver also serves as a **time source**. Its satellite clock sets the system time, ahead of the time a phone offers at CarPlay session start, and the fix position selects the system timezone, so daylight saving follows the tz database instead of a manual switch.

Settings → General → GPS shows the live values under **GPS Data**, and the module identity together with antenna and interference state under **HW Info**. The same data is
mirrored to `state/gps.json` for external tools.

On a Raspberry Pi 5, `/dev/ttyAMA0` on GPIO 14/15 (PIN 8/10) does not exist until `dtoverlay=uart0` is set in `config.txt`.

<p align="center">
  <img src="docs/media/gps/gps.png" alt="GPS data" width="70%" />
</p>

## DAB+ and FM

DAB+ and FM radio via USB RTL-SDR (RTL2832U with R820T2), or DAB+ only via Raontech-based sticks such as the wRadio C100.

- station scan, station list with logos and favourites
- radio text and station logos in LIVI's media player
- station order and hidden stations in Settings → General → DAB+ / FM

<p align="center">
  <img src="docs/media/dabplus.png" alt="DAB+" width="70%" />
</p>

## Multi-Display

LIVI can run as multiple windows at once, each placeable on its own physical display.
The Cluster and Aux windows can show any combination of features.

Configure each window under Settings → General → Screen Settings
(Main Screen / Cluster Screen / Aux Screen), and assign features under
Settings → General → Tab Settings.

<p align="center">
  <img src="docs/media/multi-display/cluster.png" alt="Cluster Screen" width="70%" />
</p>

<p align="center">
  <img src="docs/media/multi-display/auxilary.png" alt="Aux Screen" width="34%" align="top" />
  <img src="docs/media/multi-display/main.png" alt="Main Screen" width="34%" align="top" />
</p>

## Codec and Input Policy

Two keys (`config.json`) limit what the phone is told, for head units with a H.264-only decoder or an iDrive-style controller instead of a touchscreen. Both need a restart.

| Key                    | Default   | Description                                                                                                    |
| ---------------------- | --------- | -------------------------------------------------------------------------------------------------------------- |
| `projectionVideoCodec` | `"auto"`  | `"auto"` offers what the decoder probe finds. `"h264"` offers H.264 only, for CarPlay and Android Auto         |
| `carPlayPrimaryInput`  | `"touch"` | `"touch"` declares the touchscreen. `"knob"` makes the knob the main display's input and drops the touchscreen |

## Images

<p align="center">
  <img src="docs/media/cp.png" alt="CarPlay" width="42%" align="center" />
  &emsp;
  <img src="docs/media/aa.png" alt="Android Auto" width="42%" align="center" />
</p>

<p align="center">
  <img src="docs/media/media.png" alt="Media" width="42%" align="top" />
  &emsp;
  <img src="docs/media/settings.png" alt="Settings" width="42%" align="top" />
</p>

## Installation

The existing Pi installation is retained; this rename does not migrate its
configuration, pairing or private authentication files. For the private Pi image
workflow, see [the Pi build instructions](scripts/install/pi5-fast/README.md).

The following **upstream LIVI installer** installs upstream releases, without
OpenP2000's BMW interface or private authentication identity. It supports desktop
and headless hosts, auto-detecting which (override with `--desktop` /
`--headless`), using apt, dnf or pacman on arm64 and x86_64.

```bash
curl -fL -o install.sh https://raw.githubusercontent.com/f-io/LIVI/main/scripts/install/install.sh
chmod +x install.sh
./install.sh
```

_Tested on Raspberry Pi OS, Ubuntu 26.04 and Fedora 44._

> [!NOTE]
> The Pi Zero 2 W, Pi 3, Pi 4, CM 4, Pi 5 and CM 5 require Trixie (Debian 13).

## Linux (x86_64)

This AppImage has been tested on Debian Trixie (13) with Wayland, Fedora 44 (GNOME) and Ubuntu 26.04.

```bash
chmod +x LIVI-*-linux-x64.AppImage
```

> **Hardware video decode (optional):** LIVI uses the system VA-API driver for GPU video decode (it is not bundled, since it must match your GPU and kernel). Most desktops ship it, a minimal install may not. Without it LIVI still works via software decode. For HW decode install the driver for your GPU and verify with `vainfo`: `i965-va-driver` (older Intel, e.g. Broadwell), `intel-media-va-driver` (Gen9+ Intel), `mesa-va-drivers` (AMD).

## Mac (arm64)

Download the `-arm64.dmg`, open it, and drag **LIVI.app** into Applications.

When launching the app for the first time, macOS may block it.
In that case:

1. Try to open the app once (it will be blocked)
2. Go to **System Settings → Privacy & Security**
3. Scroll down and click **“Open Anyway”**
4. Confirm the dialog

After this, the app will launch normally and future updates will work without additional steps.

## Android (arm64)

> [!NOTE]
> Tested on AOSP Android 17 and on a Pixel 8 with latest GrapheneOS. If LIVI does not run on your device, please open an issue.

Install `LIVI-*-android-arm64.apk` on Android 10 or newer.

- Wired and wireless CarPlay and Android Auto, wireless over the device's own Bluetooth and Wi-Fi or over a LIVI Link
- The LIVI Link's web page is at http://livi-link.local from a client on Wi-Fi

## iOS (arm64)

LIVI also runs on iOS and iPadOS. The releases carry an unsigned `ipa`, which Apple does not let onto a device as it is. Sign it with your own Apple developer account on a Mac with Xcode:

```bash
scripts/ios/sign.sh LIVI-<version>-ios-arm64.ipa "<signing identity>" <profile.mobileprovision> [bundle id]
```

The bundle id is taken from the profile, a wildcard profile needs it passed. Install the signed `ipa` with Xcode or `xcrun devicectl device install app`. To build the app yourself, use `cargo xtask package-ios`.

## Build Environment

![rust](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/f-io/LIVI/version/.github/badges/main-rust.json)
![slint](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/f-io/LIVI/version/.github/badges/main-slint.json)
![gstreamer](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/f-io/LIVI/version/.github/badges/main-gstreamer.json)

### System Requirements (build)

Make sure the following packages and tools are installed on your system before building. The lists below cover both building and running, including everything native CarPlay needs:

- **Rust** (via rustup)
- **build-essential** (Linux: includes `gcc`, `g++`, `make`, etc.)
- **libgstreamer1.0-dev** + **libgstreamer-plugins-base1.0-dev** (required to build the `livi-output` binary)
- **libssl-dev** (Linux only: native CarPlay links OpenSSL)
- **pkg-config**, **cmake** (AWS-LC build), **libwayland-dev** + **libxkbcommon-dev** (Linux only: the embedded Wayland compositor links both)
- **libfontconfig1-dev** (Linux only: the UI looks up fonts through fontconfig)
- **libudev-dev**, **libinput-dev**, **libseat-dev**, **libgbm-dev** (Linux only: the compositor drives the display directly)
- runtime packages for native CarPlay and wireless Android Auto (Debian names): **bluez**, **libspa-0.2-bluetooth**, **hostapd**, **nftables**, **iw**, **rfkill**, **avahi-daemon**, **avahi-utils**, **pulseaudio-utils**

On Debian/Ubuntu/Raspberry Pi OS, install everything with:

```bash
sudo apt-get update
sudo apt-get install -y git build-essential \
  pkg-config cmake libssl-dev \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libwayland-dev libxkbcommon-dev libfontconfig1-dev \
  libudev-dev libinput-dev libseat-dev libgbm-dev \
  fuse3 bluez libspa-0.2-bluetooth hostapd nftables iw rfkill avahi-daemon avahi-utils \
  pulseaudio-utils
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
```

On Fedora, install everything with:

```bash
sudo dnf install -y git gcc gcc-c++ make \
  pkgconf-pkg-config systemd-devel cmake openssl-devel \
  gstreamer1-devel gstreamer1-plugins-base-devel \
  wayland-devel libxkbcommon-devel fontconfig-devel \
  libinput-devel libseat-devel mesa-libgbm-devel \
  fuse3 fuse3-libs \
  bluez pipewire-libs util-linux hostapd nftables iw avahi avahi-tools pulseaudio-utils
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
```

On macOS, building needs Rust and the GStreamer framework (runtime and devel pkg from gstreamer.freedesktop.org).

### Clone & Build

```bash
# Git clone
git clone --branch main --single-branch https://github.com/gozmanyoni/LIVI.git \
  && cd LIVI

cd native

# Linux
cargo xtask package-linux

# macOS
cargo xtask package-mac
cargo xtask package-mac --arch x64    # Intel on Apple Silicon

# Android, needs cargo-ndk and the SDK and NDK named in android/gradle.properties
cargo xtask package-android

# Native binaries only
cargo xtask build-native
```

## Debugging

Diagnostic environment flags and where to find the logs are documented in [DEBUGGING.md](DEBUGGING.md).

## Credits

See [CREDITS](CREDITS.md) for acknowledgements and prior art.

## Projects based on LIVI

See [DERIVED](DERIVED.md) for projects that build on LIVI, directly or through another project.

## Disclaimer

_BMW, M3, iDrive and NBT are trademarks of BMW AG. Apple, AirPlay and CarPlay are trademarks of Apple Inc. Android and Android Auto are trademarks of Google LLC. OpenP2000 is not affiliated with or endorsed by BMW, Apple or Google. All product names, logos, and brands are the property of their respective owners._

## License

OpenP2000 is free software, based on LIVI and licensed under the **GNU General Public License v3.0 or later** (`GPL-3.0-or-later`). See [LICENSE](LICENSE) for the full text.

Under section 7(b) of the GPL, [NOTICE](NOTICE) adds one term: works based on LIVI, including ports to other languages, keep the attribution "Based on LIVI by Lasse Heitgres".

Copyright (C) 2025-2026 Lasse Heitgres (LIVI)

OpenP2000 additions Copyright (C) 2026 Yoni Gozman

You are free to use, study, share, and modify LIVI. If you distribute it or a modified version, you must pass on the same freedoms and make the corresponding source available under the GPL. It comes with NO WARRANTY, to the extent permitted by law.
