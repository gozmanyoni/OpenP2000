# Screenshots

None of these were taken in the car. The unit's screens come from the UI
simulator at the unit's resolution (1280x480); the web interface shots come
from the web interface running on my Mac against a mock unit
(`kernel-boot/k612/webui/run-mock.sh`), so the values shown are made up. What
works on the car is in [STATUS.md](STATUS.md).

## The unit's screen

### New in 0.9.0

The first entry on Home is "Phone", and changes to "CarPlay" or "Android Auto"
when one runs. The phone names are samples. Android Auto and the overall volume
are not confirmed on my car yet.

| Home, no phone | Waiting for a phone |
| --- | --- |
| <img src="images/ui-home-phone-none.png" width="420" alt="Home screen with no phone: Phone, Media and Settings, and a mountain landscape"> | <img src="images/ui-projection-disconnected.png" width="420" alt="Phone page waiting for a phone, with a glowing phone over the landscape"> |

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
