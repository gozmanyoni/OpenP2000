# Screenshots

None of these were taken in the car. The unit's screens come from the UI
simulator at the unit's resolution (1280x480, others where it says so); the web interface shots come
from the web interface running on my Mac against a mock unit
(`kernel-boot/k612/webui/run-mock.sh`), so the values shown are made up. What
works on the car is in [STATUS.md](STATUS.md).

## The unit's screen

### One interface for every screen (not released yet)

Home, Vehicle and the settings are the same on every screen; they differ in size, and in look by car. Only
1280x480 (BMW CIC) and 400x240 (Porsche PCM 3.0) have a car profile; the other two show that the layout
fits. The gauges and the recorder need [the MCU extension](https://github.com/ygoz88/openp2000-mcu), which has
run in one BMW and, for the PCM 3.0, is still an experiment: **without it a PCM 3.0 does not show Vehicle**, its
pictures here were made with it switched on.
All values are made up.

**1280x480**

| What is playing | With the gauges (the panel is set into the picture) |
| --- | --- |
| <img src="images/ui-home-playing.png" width="420" alt="A car at the left, a song with its cover at the right, a bar with Phone, Media and Settings"> | <img src="images/ui-telemetry-home.png" width="420" alt="The car, the bar with Phone, Media, Vehicle and Settings, and the gauges at the right"> |

| While a drive is recorded | One drive, by day |
| --- | --- |
| <img src="images/ui-home-recording.png" width="420" alt="The Vehicle entry says Recording and has a red dot"> | <img src="images/ui-one-drive-day.png" width="420" alt="Speed over time with a cursor, and six figures"> |

Settings > Car > Home picture: Sedan (above), Sports car, No car.

| Sports car | No car |
| --- | --- |
| <img src="images/ui-home-picture-sports.png" width="420" alt="Home with a dark sports car"> | <img src="images/ui-home-picture-none.png" width="420" alt="Home with the OpenP2000 ring in place of a car"> |

**400x240**

| Home | Gauges |
| --- | --- |
| <img src="images/ui-400-home.png" width="400" alt="Home with a car and the bar"> | <img src="images/ui-400-gauges.png" width="400" alt="The PCM 3.0's gauges: oil temperature large, oil pressure, coolant and gear"> |

| The PCM 3.0's fuel page | Its wheel buttons |
| --- | --- |
| <img src="images/ui-400-gauges-fuel.png" width="400" alt="Fuel large, consumption, outside temperature and distance since the start"> | <img src="images/ui-400-wheel-buttons.png" width="400" alt="Programmable button, Accept call and End call, each with Original function"> |

The recorder and the drives need values that so far only a BMW gives; here they show that the layout fits.

| Recording | Drives |
| --- | --- |
| <img src="images/ui-400-live.png" width="400" alt="Speed large, engine speed as a bar, lap times"> | <img src="images/ui-400-drives.png" width="400" alt="List of drives"> |

| The recorder's second half | One drive |
| --- | --- |
| <img src="images/ui-400-live-second.png" width="400" alt="Engine speed, power, force, temperatures and the last lap, with New lap and Stop"> | <img src="images/ui-400-one-drive.png" width="400" alt="Speed over time and six figures"> |

**800x480**

| Home | Gauges |
| --- | --- |
| <img src="images/ui-800-home.png" width="400" alt="Home with a car and the bar"> | <img src="images/ui-800-gauges.png" width="400" alt="Gauges as a page of Vehicle"> |

| Recording | Drives |
| --- | --- |
| <img src="images/ui-800-live.png" width="400" alt="Speed large, engine speed as a bar, lap times"> | <img src="images/ui-800-drives.png" width="400" alt="List of drives"> |

**640x240**

| Home | Gauges |
| --- | --- |
| <img src="images/ui-640-home.png" width="420" alt="Home with a car and the bar"> | <img src="images/ui-640-gauges.png" width="420" alt="Gauges as a page of Vehicle"> |

| Recording | Drives |
| --- | --- |
| <img src="images/ui-640-live.png" width="420" alt="Speed large, engine speed as a bar, lap times"> | <img src="images/ui-640-drives.png" width="420" alt="List of drives"> |

### Drive recorder (0.14.0)

Home > Vehicle > Record, only with [the MCU extension](https://github.com/ygoz88/openp2000-mcu). Nothing is recorded until it is started there.
From the simulator and from the web interface's code in a browser; the drives, the track and the times are made up.

| Recording | A push offers |
| --- | --- |
| <img src="images/ui-live.png" width="420" alt="Speed large in the middle, a bar for the engine speed, power, acceleration in a circle, temperatures and lap times"> | <img src="images/ui-live-stop.png" width="420" alt="The same with three buttons: Lap line here, Stop, Keep recording"> |

| After it | Vehicle |
| --- | --- |
| <img src="images/ui-live-saved.png" width="420" alt="Speed over time, two laps with the best, and six figures"> | <img src="images/ui-vehicle-record.png" width="420" alt="Record, Timers, Drives and Delete all drives"> |

| Drives | Timers |
| --- | --- |
| <img src="images/ui-drives.png" width="420" alt="List of drives, with the speed curve and the figures of the chosen one"> | <img src="images/ui-timers.png" width="420" alt="List of five timers, with the best and the last five times of 0-100 km/h"> |

The gauges over the phone's picture have a red dot while it records. The fourth page is the timers: waiting, timing, with a new best and with a slower run:

<img src="images/ui-panel-recording.png" width="210" alt="Engine gauges with a red dot at the top"> <img src="images/ui-timers-panel.png" width="840" alt="Four states of the Timers page beside each other: Ready, Timing, 4.5 s Best, 4.7 s">

On the phone, the third lap:

<img src="images/web-drive-replay.png" width="300" alt="The way coloured by speed, a button for each lap, graphs of speed, engine, power and temperatures with one cursor, and the acceleration as a dot in a circle">

### Telemetry in three pages (0.11.0)

A button of the steering wheel, chosen in Settings, goes to the next page. The pictures
are from the simulator. The values and the map are made up, boost is an estimate, and the gauges need
[the MCU extension](https://github.com/ygoz88/openp2000-mcu).

| Engine | Performance, with a supercharger chosen |
| --- | --- |
| <img src="images/ui-pages-engine.png" width="420" alt="Panel beside a map: coolant 88 °C in large numbers, oil and battery below"> | <img src="images/ui-pages-performance.png" width="420" alt="Panel beside a map: estimated boost 2.5 psi with a bar, power, torque and pedal below"> |

| Trip | Performance, any other engine |
| --- | --- |
| <img src="images/ui-pages-trip.png" width="420" alt="Panel beside a map: range 380 km, fuel and outside temperature below"> | <img src="images/ui-pages-power.png" width="420" alt="Panel beside a map: power 355 hp, torque and pedal below"> |

| On Home | Flat tyre |
| --- | --- |
| <img src="images/ui-pages-home.png" width="420" alt="Home screen with the Performance page at the right"> | <img src="images/ui-pages-flat-tyre.png" width="420" alt="Flat tyre in red in place of the page title"> |

### Wheel buttons and Screen (0.11.0)

In Settings > Car and in Settings. From the simulator.

| Wheel buttons | One button |
| --- | --- |
| <img src="images/ui-settings-wheel-buttons.png" width="420" alt="Wheel buttons: four buttons, the first set to Next telemetry page, and Clear all buttons"> | <img src="images/ui-settings-wheel-button.png" width="420" alt="One button: Button, Action and Clear this button"> |

| Screen | Screen > Camera |
| --- | --- |
| <img src="images/ui-settings-screen.png" width="420" alt="Screen settings: Brightness, Contrast, Saturation and Camera"> | <img src="images/ui-settings-screen-camera.png" width="420" alt="Camera page with its own Brightness, Contrast and Saturation"> |

### Telemetry and car warnings (0.10.0, experiment)

These need a vehicle MCU that reports car data. The original MCU firmware does
not; the extension that adds it is
[a separate project](https://github.com/ygoz88/openp2000-mcu). **With the original
MCU firmware nothing changes**: no gauges, no warnings and no new settings.

The values are made up, the blue area stands in for the phone's picture, and
boost is an estimate.

| Original MCU firmware | With the MCU extension |
| --- | --- |
| <img src="images/ui-no-telemetry-carplay.png" width="420" alt="The phone's picture over the whole screen"> | <img src="images/ui-telemetry-carplay.png" width="420" alt="Gauges at the right of the phone picture: engine speed, temperatures, power, torque, fuel, range, estimated boost, battery and throttle"> |
| <img src="images/ui-no-telemetry-home.png" width="420" alt="Home screen without gauges"> | <img src="images/ui-telemetry-home.png" width="420" alt="Home screen with the gauges at the right"> |
| <img src="images/ui-no-telemetry-settings.png" width="420" alt="Car settings ending at Camera shape, without Telemetry rows"> | <img src="images/ui-telemetry-settings.png" width="420" alt="Car settings with Telemetry, Engine, Supercharger, Maximum boost and Car warnings"> |

Warnings of the car, only with the MCU extension:

| A note | A serious warning |
| --- | --- |
| <img src="images/ui-telemetry-warning.png" width="420" alt="Banner over the phone picture: Washer fluid low"> | <img src="images/ui-telemetry-warning-red.png" width="420" alt="Red banner: Oil pressure low, stop carefully"> |

| Flat tyre | Choosing the engine |
| --- | --- |
| <img src="images/ui-telemetry-flat-tyre.png" width="420" alt="Red banner: Flat tyre, and FLAT TYRE above the gauges"> | <img src="images/ui-telemetry-engine.png" width="420" alt="Engine page with petrol and diesel groups"> |

### New in 0.9.0

The first entry on Home is "Phone", and changes to "CarPlay" or "Android Auto"
when one runs. The phone names are samples. Android Auto and the overall volume
are not confirmed on my car yet.

| Home, no phone | Waiting for a phone |
| --- | --- |
| <img src="images/ui-home-phone-none.png" width="420" alt="Home screen with no phone: a car, and a bar with Phone, Media and Settings"> | <img src="images/ui-projection-disconnected.png" width="420" alt="Phone page waiting for a phone, with a glowing phone over the landscape"> |

| Home, iPhone connected | Home, Android phone connected |
| --- | --- |
| <img src="images/ui-home-phone-carplay.png" width="420" alt="Home screen with an iPhone: the first entry is CarPlay"> | <img src="images/ui-home-phone-androidauto.png" width="420" alt="Home screen with an Android phone: the first entry is Android Auto"> |

| Settings | Android Auto and Apple CarPlay |
| --- | --- |
| <img src="images/ui-settings.png" width="420" alt="Settings menu: Connections, Android Auto and Apple CarPlay, Car, Media, Audio, System"> | <img src="images/ui-settings-carplay.png" width="420" alt="Phone settings with switches for wireless Android Auto and wireless CarPlay"> |

| Overall volume | Connections |
| --- | --- |
| <img src="images/ui-overall-volume.png" width="420" alt="Overall volume slider at 20"> | <img src="images/ui-phones-list.png" width="420" alt="Connections page with two paired sample phones and Forget buttons"> |

| System, with Restart System |
| --- |
| <img src="images/ui-settings-system.png" width="420" alt="System settings: About, Web interface, SSH access, Setup, Restart System"> |

### Media sources (0.8.0)

Under Media, next to the phone's own player. The drive, song and station names
are samples.

| Media sources | USB drive, folders |
| --- | --- |
| <img src="../kernel-boot/k612/research/screens-openp2000/9-media/media-menu-sources-usb.png" width="420" alt="Media menu with the phone, DAB+ radio, two USB drives and AirPlay"> | <img src="../kernel-boot/k612/research/screens-openp2000/9-media/media-usb-browser-now.png" width="420" alt="Folders and files of a USB drive, with the playing song at the top"> |

| USB drive, playing | Before the first video |
| --- | --- |
| <img src="../kernel-boot/k612/research/screens-openp2000/9-media/media-usb-playing-plain.png" width="420" alt="A song playing, with shuffle, previous, pause, next, repeat and a seek bar"> | <img src="../kernel-boot/k612/research/screens-openp2000/9-media/media-video-question.png" width="420" alt="Question before the first video after a start: Cancel or Parked"> |

| DAB+ radio | AirPlay |
| --- | --- |
| <img src="../kernel-boot/k612/research/screens-openp2000/9-media/media-radio-stations.png" width="420" alt="DAB+ radio page with a scan button, stations and favourite stars"> | <img src="../kernel-boot/k612/research/screens-openp2000/9-media/media-airplay-how.png" width="420" alt="AirPlay page with the three steps to connect a phone"> |

| Media settings |
| --- |
| <img src="../kernel-boot/k612/research/screens-openp2000/9-media/settings-media.png" width="420" alt="Media settings: the AirPlay switch, the Wi-Fi name and the AirPlay name"> |

## Web interface

Switched on from Settings on the unit, then opened on the phone at
`http://openp2000.local` and paired with the code the unit shows.

| Overview | Equalizer |
| --- | --- |
| <img src="images/web-overview.png" width="300" alt="Web interface overview: kernel, root, CPU, memory"> | <img src="images/web-equalizer.png" width="300" alt="Web interface equalizer: curve and band table"> |

The web equalizer is the same equalizer as the one on the screen: a change
made in one shows in the other.
