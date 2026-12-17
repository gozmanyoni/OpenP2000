# Debugging LIVI

How to turn on diagnostics and where to read the logs when something misbehaves.

## Process layout

LIVI runs as several processes, which is why the flags below take effect in
different places. Every flag is an environment variable, and the child processes
inherit whatever you set before the LIVI command:

```
LIVI_GST_DEBUG=1 ./LIVI*.AppImage
```

- **core** is `livi-core`. It drives USB, sessions, the projection drivers and the
  settings, and starts the other processes.
- **UI** is the `LIVI` window (Slint). On Linux core starts it, on macOS it starts
  core. It talks to core over a unix socket.
- **livi-output** is a standalone native binary that runs the GStreamer video
  pipeline. Core spawns it and talks to it over a unix socket.
- **livi-compositor** is LIVI's own Wayland compositor on Linux. Core spawns it.
- **helper** is `livi-helperd`, a native binary core runs as root. It sets up
  Bluetooth, Wi-Fi and the access point for native Android Auto and CarPlay.

## Where the logs go

- **stdout / stderr**: everything is printed to the console, timestamped. When LIVI
  is started from the autostart entry, the output is redirected to `LIVI.log` next
  to the AppImage.
- **access point**: LIVI's own access point and the internet shared with it run in their
  own service, so `[wifi-ap]` and `[gateway]` lines are in `journalctl -u livi-wifi-ap`.
- **livi-output crash backtrace**: on a pipeline crash the child writes
  `livi-output-crash.log` next to the AppImage (or the working directory), and
  core prints it as well.

## Debug flags

### General

| Flag      | Effect                                                     |
| --------- | ---------------------------------------------------------- |
| `DEBUG=1` | General debug logging. Also enables the helper debug flag. |
| `TRACE=1` | Trace level logging.                                       |
| `LIVI_LOG_UPTIME=1` | Add the time since boot to every line of the core log (`[uptime 12.345]`, helper lines included), next to the wall clock. |
| `TOKIO_WORKER_THREADS=<n>` | Tokio worker threads for core (and the helper, which inherits the environment); read by tokio, default one per CPU. On a one-core machine `2` keeps one blocking task from holding every other one. |
| `LIVI_UPDATE=0` | No update checker: the update actions answer that updates are not available. Without it the checker runs but builds its HTTP client (and loads the system certificates) only on the first check. |

### Video and GStreamer

| Flag                        | Effect                                                                                                                                                                                                                                                            |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `LIVI_GST_DEBUG=1`          | GStreamer debug logging with Pi-tuned categories (`v4l2codecs-decoder:6,v4l2codecs-h265dec:6,waylandsink:5,wl_dmabuf:6`). Any other value is used verbatim as the GStreamer debug string, for example `LIVI_GST_DEBUG="waylandsink:6"` or `LIVI_GST_DEBUG="*:5"`. |
| `LIVI_GST_SWDEC=1`          | Force software decoding (avdec_*), bypassing the hardware decoder. Use it to tell a broken hardware decoder apart from a broken stream.                                                                                                                           |
| `LIVI_GST_SINK=<element>`   | Override the video sink (default `waylandsink` on Linux, `glimagesink` on macOS, which gets GL memory).                                                                                                                                                           |
| `LIVI_GST_PRELOAD=<lib.so>` | LD_PRELOAD a library into the livi-output child only.                                                                                                                                                                                                             |
| `LIVI_GST_CODECS=<json>` | Use this decoder list instead of running `livi-gst-host --probe` at start, in the probe's format, e.g. `{"h264":{"hw":true,"sw":true}}`; codecs left out count as absent. |
| `LIVI_AUDIO_DEVICE_MONITOR=0` | Do not run `gst-device-monitor-1.0` (the audio device lists stay empty). |
| `LIVI_AUDIO_DEVICE_MONITOR_DELAY_S=<s>` | Start `gst-device-monitor-1.0` that many seconds after core starts. |

### Compositor and Wayland

| Flag                   | Effect                                                                                  |
| ---------------------- | --------------------------------------------------------------------------------------- |
| `LIVI_WLR_DEBUG=1`     | Raise the compositor log level to debug.                                                |
| `LIVI_DEBUG_BG=1`      | Paint a magenta debug background in the compositor, to see the layout and video planes. |
| `LIVI_NO_COMPOSITOR=1` | Start without the nested compositor.                                                    |
| `LIVI_HOST_DISPLAYS=0` | Do not ask the desktop (GNOME Mutter) for its monitors at start; `=1` always asks. By default the question is skipped only with `LIVI_NO_COMPOSITOR=1` and neither `WAYLAND_DISPLAY` nor `DISPLAY` set. |

### UI

| Flag                          | Effect                                                                                    |
| ----------------------------- | ----------------------------------------------------------------------------------------- |
| `LIVI_NO_UI=1`                | Run livi-core without starting the UI.                                                    |
| `LIVI_UI_CMD=<command>`       | Start this shell command as the UI instead.                                               |
| `LIVI_UI_SIZE=<w>x<h>`        | Open the UI window at this size, e.g. `320x200`.                                          |
| `LIVI_UI_PAGE=<page>`         | Open the UI on `projection`, `media`, `dashboard` or `settings`.                          |
| `LIVI_UI_SETTINGS=<path>`     | With the settings page, open this settings path, e.g. `general/connections`.              |
| `LIVI_UI_SNAPSHOT=<file.png>` | Save a picture of the UI window 3 s after start, `LIVI_UI_SNAPSHOT_MS` sets another wait. |
| `LIVI_UI_STATE=<file.json>`   | Show this core state without a core, e.g. `native/crates/livi-ui/fixtures/dab.json`.      |

### CarPlay, Bluetooth and Wi-Fi helper

| Flag              | Effect                                                          |
| ----------------- | --------------------------------------------------------------- |
| `LIVI_CP_DEBUG=1` | Verbose CarPlay and helper logging (also enabled by `DEBUG=1`). |
| `LIVI_DONGLE=0` | No LIVI dongle: neither core (status poll every 1.5 s, radio switches, link speed) nor the helper watches for one. |
| `LIVI_CAMERAS=0` | No camera watch: the media host does not start GStreamer's device monitor for cameras nor list the video devices every 3 s. LIVI's camera page then has no camera. The media host is still started at the same moment, before any session. |
| `LIVI_HELPER_FIRST=1` | Start the helper as soon as core listens, before core's other start work (device and Wi-Fi watchers, setup checks, the display query, the UI). |
| `LIVI_WIFI_AP_EXTERNAL=1` | The access point is managed outside LIVI (an image's own hostapd): core leaves `livi-wifi-ap.service` alone and does not poll `livi-helperd --wifi-ap-status`. Keep the Wi-Fi settings equal to what it runs. |
| `LIVI_BT_PAGE_AT_ONCE=1` | Page the first reconnect target as soon as the adapter is up (no first 1 s wait), and as soon as core names one while there is none. A look that could not page because BlueZ does not know the phone yet or the access point has no link-local address yet is repeated after 200 ms (up to 25 times in a row) and logged once per reason. The 1 s interval and the backoff between paging attempts stay. |
| `LIVI_BT_POWER_FIRST=1` | Power the adapter alongside the agent and profile registration instead of after it. A phone reconnecting on its own may find no profile for that moment. |
| `LIVI_WIREPLUMBER_ROLES_SHIPPED=1` | The image ships the WirePlumber Bluetooth roles (`bluez5.roles = [ a2dp_sink a2dp_source ]`): core does not write `~/.config/wireplumber/wireplumber.conf.d/99-livi-hfp.conf` nor run `systemctl --user restart wireplumber`. |

## Common workflows

**Video does not show up.** Look at the hardware path and its log first, then
isolate against software decode:

```
LIVI_GST_DEBUG=1 ./LIVI*.AppImage        # what the decoder and sink report
LIVI_GST_SWDEC=1 ./LIVI*.AppImage        # does software decode work at all
```

If software decode works and hardware does not, the hardware decoder or the GPU
behind it is the problem, not the stream.

**Touch or layout problems, or a black video plane.**

```
LIVI_WLR_DEBUG=1 ./LIVI*.AppImage        # compositor, seat and input events
LIVI_DEBUG_BG=1 ./LIVI*.AppImage         # make the plane layout visible
```

**CarPlay, Bluetooth or Wi-Fi bring-up.**

```
LIVI_CP_DEBUG=1 ./LIVI*.AppImage
```
