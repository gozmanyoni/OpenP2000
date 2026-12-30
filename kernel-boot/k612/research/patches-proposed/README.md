# The OpenP2000 fork of LIVI as patches

`openp2000-0001` to `openp2000-0133` are the whole OpenP2000 fork of LIVI
(https://github.com/f-io/LIVI, by Lasse Heitgres and the LIVI authors, GPL-3.0-or-later)
as one hundred and thirty-three topic commits, since 2026-12-25 on upstream LIVI 11.0.0, `85a9bd23` (2026-12-24;
before that on `6f08c8c8`, see `../livi-11-rebase-20261225.md`). They are written with
`git format-patch --zero-commit --no-signature 85a9bd23` from the fork branch `openp2000/fix2` (`openp2000/rc` plus patches 0105 to 0116; 0117 from `openp2000/revcam1`, 0118 to 0125 from `p2000/calltest2`, 0126 to 0133 from `openp2000/media-sources-073`, see below); do not edit
them by hand.

`openp2000-0501` to `0536` are Thomas Hack's commits for the Porsche PCM 3.0, from his fork
<https://github.com/ThomasHack/OpenP2000> (2026-12-24), with his authorship; since 2026-12-25 fitted to LIVI 11
where it conflicted. 0520 is left out: LIVI 11 does the same itself. `0537` to `0539` are this repository's own;
`0538` puts the PCM 3.0's values behind a car profile. `0540` to `0543` fit the
series to LIVI 11. New patches continue from 0575 (there is no 0565).

```bash
git clone https://github.com/f-io/LIVI && cd LIVI && git checkout 85a9bd23
git am /path/to/patches-proposed/openp2000-*.patch
```

| Patch | Area |
| --- | --- |
| 0001 | P2000 platform: ARK video layer, video player sink, key bridge, `platform/p2000` build |
| 0002 | Audio: realtime outputs, call microphone, fixed codecs |
| 0003 | Core and helper options, the P2000 config profile, Bluetooth reconnect pacing |
| 0004 | Settings model: the P2000 tree, equalizer, kept settings, SSH, web interface (with Show Wi-Fi password), About; no Call quality page since r6 |
| 0005 | UI: design, Home, reverse view, knob navigation, back chevrons on Media and CarPlay's page |
| 0006 | The P2000 UI binary (`openp2000_simulator`) and its checks; Media buttons send the phone's media commands |
| 0007 | NOTICE, README and docs |
| 0008 | Raspberry Pi 5 install and trial scripts |
| 0009 | OpenP2000 0.2.0: the version the About page shows by default |
| 0010 | Fork branch `openp2000/wired-fix` (162212ad): wired CarPlay arbitration (Bluetooth waits for the cable, at most 3 starts per session) and a bulk-only NCM bridge. Swapped into r6 over SSH on 2026-12-12; wired CarPlay still did not work |
| 0011 | Fork branch `openp2000/wired-wifi-setup` (688af152, on 0010): the first-start setup (welcome, Wi-Fi country from `/lib/p2000/wifi-country.tab`, clock note; knob and touch; Settings > System > Setup runs it again), the live Wi-Fi switch through `/bin/p2000-wifi-country` when no phone session runs, and the top bar's clock from the phone's time and offset (blank before). The setup was shown on the car (2026-12-16); the rest built and tested offline, not confirmed on the car (`../first-start-setup-20261215.md`) |
| 0012 | Fork branch `openp2000/wired-wifi-audio` (19d90694, on 0011; first written as `openp2000/audio-smooth` c4de7c30 on 0010): a bound on how late a call's microphone audio is sent, with the RTP time moved on by what a stall lost; the warm output pool size and one warm output for every low-latency stream type of its rate; a microphone prewarm; `examples/call_delay_repro`. All opt-in, set by `openp2000-carplay` (`../audio-first-stream-and-call-delay-20261215.md`). Built, not confirmed on the car |
| 0013 | Fork branch `openp2000/wired-ncm-notify` (62499d35, on 0012): the NCM bridge reads the phone's notification endpoint again (one read kept queued, never cancelled; what the phone reports is logged), and a wired session whose USB network carries nothing from the phone for 30 s, or that has no NCM function, is given up until the phone has been off the bus for 60 s, so Bluetooth can start wireless CarPlay (`../wired-carplay-r7-20261216.md`). Confirmed on the car with wired CarPlay working (2026-12-16); the 30 s give-up has not been needed there yet |
| 0014 | Fork branch `openp2000/wired-ncm-notify` (a3b77797, on 0013): a low-latency 16-bit PCM stream (wired CarPlay's Siri, calls and prompts) goes through `rtpjitterbuffer ! rtpL16depay` like Opus instead of straight to the converter; `LIVI_AUDIO_PCM_JITTER=0` keeps the earlier path (`../wired-carplay-r7-20261216.md`). Built and tested offline (unit tests; the chain on ARMv7 GStreamer 1.26 under 0 to 60 ms jitter); confirmed on the car: Siri's answers over the cable play in full (2026-12-16) |
| 0015 | Fork branch `openp2000/carplay-hand-icon` (7654e0a4, on 0014): the driving side (`hand`, LIVI's Steering Wheel Position) moves from the Developer page to the end of the CarPlay page as "Driving side" and becomes the eighth kept setting (`settings/kept.rs`, `hand=0|1`); `carplay-config.sh` takes it over the stick's `CP_HAND` (`../carplay-hand-and-button-20261216.md`). Confirmed on the car on the screen (2026-12-16); the web interface's setting is not yet |
| 0016 | Fork branch `openp2000/carplay-hand-icon` (90a555dc, on 0015): the default pictures of CarPlay's button back to the car (`livi-core-proto/res/icon-{120,180,256}.b64`) are the OpenP2000 ring from `../../branding/carplay-icon-*.png` instead of LIVI's logo tile; the web interface's own name and pictures replace them (`../carplay-hand-and-button-20261216.md`). The default ring confirmed on the car (2026-12-16); a picture from the web interface not yet |
| 0017 | Fork branch `openp2000/amber-release` (cc09aa10, on 0016, tree `800ff164`; first written as `amber` 5715cd73, then 3fe381dc with only the commit message corrected, tree `ee132531`, which the first 0.4.0-alpha candidate was built from; 9dd7519a adds the About rows fix, the Roboto Light and Medium weights and Roboto Medium body text, which the second candidate was built from; cc09aa10 adds the baked Settings preview emblem): the [Amber rotary interface](../amber-ui-20261216.md): vertical knob menu with a preview on the right, 22 illustrations in `ui/assets/amber` and the mountain landscape `ui/assets/ridge.png`, media with album art, settings with equalizer and preset previews, the reverse view's overlays, short focus motion on the partial repaint path, `OPENP2000_MOTION=0` and `OPENP2000_ACCENT`. Built for ARMv7 and checked in the simulator under QEMU; in release 0.4.0-alpha; the first candidate (3fe381dc) runs on the car, the later fixes are simulator only |
| 0018 | Fork branch `openp2000/pairing-fixes` (72425e76, on 0017 as `git am` gives it, tree `5d1eb418`): a phone can pair from the screen. The UI shows LIVI's pairing page over any page when core publishes a pairing request (`examples/openp2000/pairing.rs`; knob, push, Back declines, touch; a change of `interaction` alone wakes the controller, `core_link.rs: follows_change`); before it, every request went unanswered and was declined after 10 s. The helper's agent waits 25 s; the reconnect loop leaves a phone with an open request alone and pages a phone that keeps failing less often (30 s doubling to 120 s), a mitigation for the controller that stopped taking connections; Settings > SSH access no longer waits for the output of a program the helper left running ([stock round trip note](../stock-round-trip-20261217.md)). Pairing from the prompt and SSH access confirmed on the car with the release build of c21f102; the over-any-page fix confirmed on the car with the 0.5.0-alpha candidates |
| 0019 | Fork branch `openp2000/cameras-warmup` (9e5f9dd6, on 0018, tree `3e629185`; first version `openp2000/no-camera-scan` 49a4b2db): `LIVI_CAMERAS=0`, set by `openp2000-carplay`: LIVI's watch for cameras (GStreamer's device monitor and a listing of the video devices every 3 s) is left out. Core still starts the media host at the same moment (`Output::warm_up`): without it, the first 0.5.0 candidate started the host only at the phone's screen SETUP, which got no answer in 4 s (dataPort=0, no picture, the phone dropped the session; seen on the car 2026-12-17). The reverse view does not use it (kernel driver `src/revcam` and the UI's own page). Built and tested offline (450 livi-core and 31 livi-media unit tests). Confirmed on the car with the second 0.5.0 candidate: wireless CarPlay connects after a cold start |
| 0020 | Fork branch `openp2000/perf-next` (on 0019): the P2000 app build sets `AWS_LC_SYS_NO_JITTER_ENTROPY=1`. aws-lc then seeds only from the kernel (`getrandom`). With its CPU jitter collector, core's first random draw (the key for the phone's pair-verify M1) held the reply 2-8 s on the car. The cost is aws-lc's second entropy source. Measured offline only (`../boot-next-20261218.md`) |
| 0021 | Fork branch `openp2000/perf-next` (on 0020, tree `092c2b36`): log lines when the Bluetooth profiles are registered and the adapter is powered; the `rfkill` tool runs only for a radio that is soft-blocked or cannot be read. Tested offline |
| 0022 | Fork branch `openp2000/wave2` (on 0021): the helper waits for a late system bus and a late `org.bluez`, and registers everything again when bluetoothd restarts. With today's start order nothing changes. Tested offline with a real dbus-daemon under qemu |
| 0023 | The Bonjour publisher and browser wait for Avahi (`-f`), and a keeper restarts the publisher with a backoff. Tested offline |
| 0024 | Video measurement for the arkfb sink: `[vstats]` lines with frames shown and dropped, rate, longest gap and arrival-to-display times, and one line for the first picture with the uptime. Measurement only. Tested offline |
| 0025 | Core logs when the media host connected and how long each screen and audio answer took |
| 0026 | The media host logs its start, GStreamer's start, what happened to the registry and whether a hardware H.264 decoder is registered |
| 0027 | `OP_PREPARE`: at the CarPlay control connection the host loads the plugins of the first streams. `LIVI_GST_PREPARE=0` turns it off |
| 0028 | That loading runs on its own thread, so the screen receiver request never waits behind it |
| 0029 | UI: per-frame log behind `OPENP2000_FRAME_LOG`, CPU time and page faults in the start-up trace |
| 0030 | UI link order (`platform/p2000/ui-link-order.ld`, tree `d8194af2`): the code run up to the first frame is linked together, so about half as much is read from NAND before it. Frames are byte-identical to 0.5.0's. Measured offline only (`../ui-first-frame-20261218.md`) |
| 0031 | The media host starts that plugin loading itself, right after it connects to core. On the car (speedtest2) loading from the control connection took 3.5 s and overlapped the receiver requests; the media audio stream got no answer within 4 s |
| 0032 | The media host logs each audio stream's answer: ports, time to answer, time the output took |
| 0033 | Audio outputs are built and started on their own thread; the ports are answered within about 0.25 s, never before both sockets are bound, and packets that arrive meanwhile are held (newest 64) and played first. On the car the first AAC output's start blocked the host's loop for about 5 s (`../audio-answer-20261218.md`). Tested offline |
| 0034 | The link-local address of the access point is read with `getifaddrs` on Linux instead of starting `ip`; a line with the time the lookup took |
| 0035 | `[core] up` and `[helperd] up` lines with the uptime at the start of both programs |
| 0036 | The `/info` configuration is rebuilt when the control connection is accepted and the first `/info` waits for that; not cached across connections (the access point's state is not watched) |
| 0037 | The MFi certificate is kept in memory after its first valid read; the chip still signs every time |
| 0038 | `[vstats]` stamps each picture at its input, before decoding: new fields at the end of each summary (decode times, input gaps, stalls) |
| 0039 | One `[gst_video] start:` line per step from the pipeline's build to the first decoded picture, with free contiguous memory. Measurement only |
| 0040 | Failed pages are logged, rate-limited (the first and every 15th), timeouts included |
| 0041 | A watch on the Wi-Fi leg after `CarPlayStartSession` over Bluetooth: no session after 15 s, the start is sent once more |
| 0042 | The watch's second window is 60 s; then only the iAP2 link is given up, never for a phone core does not list for reconnecting, never during a call. `LIVI_BT_START_WINDOW_S`, `LIVI_BT_START_DROP_S` (0: off / never give up). Tested offline; the wiring into `run_bluetooth` not end to end |
| 0043 | An audio stream's ports are bound before its output is waited for |
| 0044 | The media host stamps each step of an audio stream's answer |
| 0045 | Core stamps the answer (read, matched, resumed) and, for a long wait, what it cost (CPU, faults, run-queue wait) |
| 0046 | `LIVI_AUDIO_PREWARM_DELAY_MS` holds the audio prewarms back (unset: unchanged) |
| 0047 | The media host logs the caps appsrc really carries (CarPlay: avc, au, codec_data) |
| 0048 | The media host logs the phone's SPS facts |
| 0049 | Video traces: which element holds a picture, three more start steps |
| 0050 | `LIVI_H264_COMPLIANCE` sets the decoder's output mode (unset: unchanged; not tried on the decoder) |
| 0051 | SPS rewriter: `max_dec_frame_buffering` raised bit-exactly (avcC and in-band), refused for anything unexpected |
| 0052 | The player raises the DPB by `LIVI_H264_DPB_EXTRA` (default 1; 0: off) so GStreamer's decoder outputs each picture at once. Proven against libgstcodecs 1.26.2 with a fake decoder; not on the hardware decoder |
| 0053 | A media audio stream is answered at once (`LIVI_AUDIO_ANSWER_FIRST`) and holds 4 s (`LIVI_AUDIO_HOLD_MS`), the newest 1 s played (`LIVI_AUDIO_HOLD_PLAY_MS`) |
| 0054 | A media audio output waits for the video's first picture (`LIVI_AUDIO_DEFER_MS`, 1500) and for the audio server's socket; one retry |
| 0055 | The preload loads the screen's video elements first |
| 0056 | The first decoded picture is counted by a probe, read through `first_pictures()` |
| 0057 | The preload loads the configured AAC decoder, not a fixed `faad` |
| 0058 | The helper starts the Bluetooth adapter first, on its own task (`LIVI_BT_ADAPTER_FIRST`, default on) |
| 0059 | The audio preload yields to a starting video (`LIVI_GST_PREPARE_YIELD_MS`, 3000; `LIVI_GST_PREPARE_NICE`, 10); the AAC decoder loads first of the audio part |
| 0060 | Audio prewarms wait for a calm video, one at a time (`LIVI_AUDIO_PREWARM_CALM_MS`, 3000; `LIVI_AUDIO_PREWARM_GAP_MS`, 2000) |
| 0061 | The first three clock sync requests go out 100 ms apart (`LIVI_TIMESYNC_FAST_FIRST`, default on) |
| 0062 | The audio preload runs at normal priority, never holds up the video start or an audio build, and keeps `avdec_aac` until the picture is up |
| 0063 | The screen asks the phone for a keyframe after the first picture when the video is behind (`LIVI_VIDEO_CATCHUP`, default on) |
| 0064 | The helper's start priority (`LIVI_HELPER_START_NICE`, unset: -5; 0: off) and timing lines for its start steps |
| 0065 | A knob step repaints only the two rows it moves between; no highlight or chevron animation |
| 0066 | Knob steps that already wait are applied before one frame is drawn |
| 0067 | The partial-repaint frame fingerprint samples every eighth pixel |
| 0068 | The video catch-up asks only on a real queue (`LIVI_VIDEO_CATCHUP_QUEUED` 15, `_LATE_MS` 250, `_PERSIST_MS` 500) and gives the ask up in time |
| 0069 | The catch-up's keyframe ask carries the host's clock and each hop logs how long it took |
| 0070 | The screen's started reply waits for the first decoded picture (`LIVI_VIDEO_STARTED_ON_PICTURE`, default on; 1.5 s at most) |
| 0071 | Each picture's times in a stream's first five seconds (`LIVI_VIDEO_START_TRACE`, default on) |
| 0072 | The connecting spinner follows the clock; the overlay is hidden in one frame when the projection opens |
| 0073 | The catch-up asks only for a queue that is not draining, and not in the first 5 s (`LIVI_VIDEO_CATCHUP_SETTLE_MS`) |
| 0074 | A media audio output's build waits for the video start's queue to drain (`LIVI_AUDIO_SETTLE`, default on) |
| 0075 | Core reports stalls of its runtime and what its threads did (`LIVI_STALL_PROBE`, default on) |
| 0076 | Core names a handler that holds its loop for 200 ms or more |
| 0077 | "Screen started" says how long each hop to core took |
| 0078 | The UI uncovers the first picture at the host's mark, not core's word (`LIVI_PICTURE_MARK`, default on) |
| 0079 | The frame log names a late or slow loop pass and a long quiet |
| 0080 | The `--core` loop builds no status and writes no state.json per frame |
| 0081 | The connecting spinner is one picture a step |
| 0082 | The flip to the phone's picture draws no full-screen frame |
| 0083 | The helper pages the last session's phone first, and no device during a session |
| 0084 | Core leaves a config that only lacks default settings alone, and times its start |
| 0085 | Core names the spawned task its runtime is busy with (task-level poll probe, `crate::spawn`) |
| 0086 | CarPlay pairing and auth-setup steps say how long they took |
| 0087 | UI: the host's picture first, the album cover decoded off the loop thread |
| 0088 | Media host: the preload stays paused until the output is built |
| 0089 | CarPlay control and the media host socket on their own threads (`livi_base::lane`, `LIVI_LANES=0` turns it off) |
| 0090 | Less work per state change in core (fewer publishes and file writes) |
| 0091 | Core does not start what the P2000 does not use (`LIVI_CAR_BRIDGE`, `LIVI_CP_RADIO`, `LIVI_WIFI_OPTIONS`) |
| 0092 | The stall probe shows CPU time beside wall time |
| 0093 | `LIVI_AUDIO_SINK`: `pipewiresink` as an opt-in sink for music; `OPENP2000_CORE_URL_VIDEO=0` builds core without OpenSSL (`platform/p2000/build.sh`) |
| 0094 | Drop the task poll tracer (plain `tokio::spawn` again) |
| 0095 | Drop the `[core] slow:` handler timing lines |
| 0096 | Drop core's runtime stall probe |
| 0097 | Drop the hop times from "screen started" |
| 0098 | Video start and hold traces off unless asked for |
| 0099 | Core's start-up step lines only with `LIVI_START_STEPS=1` |
| 0100 | The helper's start priority is off by default |
| 0101 | A 1000 ms audio settle cap in the P2000 host build |
| 0102 | Music through `pipewiresink` by default in the P2000 build |
| 0103 | The P2000 build makes core without url-video (no OpenSSL) by default; `OPENP2000_CORE_URL_VIDEO=1` builds it with |
| 0104 | Core asks bluetoothd for the adapter address once, not per refresh |
| 0105 | Re-pairing after "Forget this car" on the phone (`../repair-after-forget-20261221.md`): a phone that asks to pair is protected for a grace period (90 s from the request and again from its acceptance; `LIVI_BT_PAIR_GRACE_MS`, 0 = off): the reconnect loop neither drops its link for want of a CarPlay session nor pages any phone meanwhile. Ends early with the phone's session. Tested offline; not yet on the car |
| 0106 | A phone that answers a page with "key missing" (it forgot the unit) is not paged again this boot and its dead bond is removed (`RemoveDevice`), so it pairs like a new phone; two authentication failures in a row stop the pages, the bond kept. Tested offline; not yet on the car |
| 0107 | A phone that pairs again starts afresh in the reconnect loop (page backoff, strikes and the "not paged" mark reset). Tested offline; not yet on the car |
| 0108 | Core: `forgetAllDevices` forgets every phone (list, paging, session) and removes every phone bond BlueZ has. Tested offline with a stand-in helper |
| 0109 | Settings > Phones: each phone with Forget, then Forget all phones, both asking first (Cancel focused); a touch on a settings row opens its page as the knob does. Tested in the simulator (unit tests and the `--check` scenario); not yet on the car |
| 0110 | Interaction of 0106 and 0108: forgetting a phone whose bond the self-heal already removed works (BlueZ's "does not exist" counts as removed; no error), and a forgotten phone's pairing grace is dropped. Tested offline |
| 0111 | Reconnect gives up on a phone that takes the Bluetooth link but never starts a session: strikes with a longer backoff, so the loop stops hammering a phone that is itself in a bad state. Tested offline; not yet on the car |
| 0112 | Reconnect sends one page at a time: no `Connect` starts while the previous one is still running. Tested offline; not yet on the car |
| 0113 | A busy radio (repeated "busy" answers to `Connect`) and the first start after a Forget power-cycle the adapter once (`LIVI_BT_BUSY_RESET`, 0 = off). Tested offline; not yet on the car |
| 0114 | Core logs whether forgetting a phone removed its bond. Tested offline |
| 0115 | The helper logs why it drops a Bluetooth link (the reason of each disconnect). Tested offline |
| 0116 | Settings > Phones puts Forget on each phone's row (Forget all phones stays). Tested in the simulator; not yet on the car |
| 0117 | Reverse view: `--reverse-camera FILE` makes the camera area see-through only while the camera driver's `showing` file reads 1 (`../revcam-build-20261222.md`). Only on the local test branch `test/revcam1` (fork branch `openp2000/revcam1`); unit test only, not on the car |
| 0118 | A streaming thread raised to real time for a call or Siri gets its old priority back before it returns to GStreamer's pool (`../music-video-under-load-20261223.md`). Tested offline |
| 0119 | `LIVI_AUDIO_WARM_PARK=paused` pauses a parked output one second after its last use, so a prompt's end is not cut. Tested offline |
| 0120 | Music on a busy CPU: `LIVI_AUDIO_PW_LOOP_PRIO` (pipewiresink's client loop), `LIVI_AUDIO_MEDIA_AHEAD_MS` (decoded ahead) and `LIVI_AUDIO_MEDIA_THREAD_PRIO`; all off when unset, set by `openp2000-carplay`. Tested offline |
| 0121 | `examples/music_repro` stalls the CPU and lists its threads (measurement only) |
| 0122 | The video catch-up watches the whole session instead of asking once per stream; `LIVI_VIDEO_CATCHUP_REARM=0` is the old rule. Tested offline |
| 0123 | The screen receiver keeps its read buffer instead of zeroing 64 KiB per read. Tested offline |
| 0124 | `[cp_screen] recv` lines say how far the video runs behind the phone and count non-reference pictures. Tested offline |
| 0125 | `LIVI_VIDEO_PACE=1`: stop reading the video socket while the decoder is behind. **Off**; the phone's answer to it is unknown. Tested offline |
| 0126 | Files and AirPlay on the ARK video layer with one owner at a time, fitted with the layer's scaler; codecs the hardware cannot decode are refused with a reason. Offline only, like all of 0126 to 0133 (`../media-sources-20261223.md`) |
| 0127 | DAB sticks (16c0:05dc) are told by their USB endpoints, not their product name; old replies are read away before init |
| 0128 | Files, AirPlay and the phone hand the one decoder over; `files.error` in core's state |
| 0129 | Drive scan and radio start 5 s after the phone's first picture, after 30 s without a phone, or when asked for |
| 0130 | 80 ms reserve for local music (part of LIVI 5d777e00) |
| 0131 | Settings > Media with the AirPlay switch, kept across a power-off |
| 0132 | The Media page's sources: USB drives, DAB+ radio, AirPlay and video |
| 0133 | Link order of the UI made again |
| 0501 | The P2000 UI builds on a Mac without GStreamer |
| 0502 | The UI takes the MCU listener's touch lines; `openp2000_window` shows it in a window |
| 0503 | Layouts for 400x240 |
| 0504 | Phones at 400x240: icon buttons, one wide Forget all |
| 0505 | Touch calibration |
| 0506 | The car settings are hidden when the image has no default file |
| 0507 | `openp2000_window --mcu`: the simulated MCU in between |
| 0508 | A phone picture larger than the panel is scaled down by the video layer, with the scaler of 0126 |
| 0509 | Android phones get 30 s from the Bluetooth link to the session; `LIVI_BT_EXTERNAL=1`: the helper leaves bluetoothd alone |
| 0510 | P2000 defaults for the PCM 3.0 (since 0538 only with the profile `pcm30`): 800x480 at 30 pictures/s, touch, wireless Android Auto on |
| 0511 | Settings: Wireless Android Auto, kept across a power-off |
| 0512 | Touches on the phone's picture go to the phone |
| 0513 | The desktop UI builds again (three fields of 0504 were missing there) |
| 0514 | The reverse view draws no parking sensors unless `--parking-sensors` is given |
| 0515 | An open touch calibration is hidden while reversing, so it does not cover the camera's picture |
| 0516 | Hands-free is offered to phones, so a newly paired Android phone finds a service and stays connected |
| 0517 | Restart System asks and restarts core and its helper, instead of an empty page |
| 0518 | A wired Android Auto session ends when the phone's data stops, and the phone connects again |
| 0519 | Phones are told the car's own make and model (`LIVI_CAR_MAKE`, `LIVI_CAR_MODEL`); CarPlay's button is "Porsche PCM" |
| 0520 | Left out since LIVI 11, which does it itself: Android phones are told the hotspot's own address, not LIVI's 10.10.0.1 |
| 0521 | Android Auto's sound (and files) through `pulsesink`: three plain PCM outputs through `pipewiresink` stopped the audio graph |
| 0522 | A phone on Bluetooth alone is listed in Settings > Phones |
| 0523 | Restart System restarts the unit (`/bin/p2000-restart`), as does "Restart now" in Settings > Media; a reachable phone is "Connected" (music from a stick is upstream's, 0126 to 0132) |
| 0524 | Both phones are told the panel's real shape (`projectionWidthMm`, `projectionHeightMm`: 106 x 59 mm): CarPlay the size, Android Auto the pixel aspect 1.078 |
| 0525 | The UI is told which phone's Bluetooth link is up (`bluetooth` in `DeviceView`), for the symbol on Home. Needs 0526 to show |
| 0526 | The small panel in the look of the newer PCM: bar at the bottom of Home, slim top row, flat tiles; new names; the switch Wireless CarPlay, kept across a power-off |
| 0527 | Settings > Car > Tyres: Summer or Winter chooses the owner's picture on Home; kept in `tyres.conf`. The row is there only when the build has both pictures |
| 0528 | Small panel: icon and texts centred on the pages without a phone, the "Connecting" spinner as one line, the red line on previous, play and next, red circles in the equalizer. The desktop window shows equalizer, pairing request and "Connecting" card |
| 0529 | CarPlay's button back to the car takes a picture from `ui/assets/local/` (not in the repository) where the build has all three sizes, else the ring |
| 0530 | Settings > Audio > Overall volume (11/58 through `openp2000-dsp --volume`) and Settings > Car > Camera format (`revcam.conf`, from the next start); touches on a slider's page work |
| 0531 | The Media page's sources, player and video controls at 400x240 |
| 0532 | "Now Playing" on the small panel is called "Media" again |
| 0533 | The small panel's font weights come from `ui/assets/theme.conf`, overridden by a build's own `ui/assets/local/theme.conf`; a font of one's own is every `.ttf` there; Home's bar has white icons where there are no logos |
| 0534 | Thinner row arrows on the small panel, and a link as the icon of Settings > Connections |
| 0535 | A generic car on the small panel's Home, on summer or winter tyres, where the build has no pictures of its own |
| 0536 | Touch on the small panel: options of a choice, a number's minus and plus, shuffle and repeat that show whether they are on, a page of its own for CarPlay's tile while Android Auto runs (and the other way round), the title as Back |
| 0537 | A phone's picture with empty bands (Android Auto's 1280x720 on 1280x480) is cut to the screen's shape instead of scaled down |
| 0538 | Car profiles `cic` (default: no touch, the values before 0510, 0514, 0519 and 0524) and `pcm30`, from `OPENP2000_CAR` or the root image's `/etc/openp2000/car-profile`; wireless Android Auto is on for both |
| 0539 | The wide Home's first tile and its page are called "Phone", and "CarPlay" or "Android Auto" while one runs |
| 0540 | Fitted to LIVI 11: the vehicle API (VISS, port 6443) is off on the P2000 (`LIVI_API=1` starts it), the CarPlay lane takes connections of the new network stack, the knob's `RowStep`, the settings tree. Offline only, like 0541 to 0543 (`../livi-11-rebase-20261225.md`) |
| 0541 | A music file's position is written every 30 s of playing, not only at ignition off |
| 0542 | The headlights' night mode goes over core's socket; LIVI 11 has no telemetry port 4000 |
| 0543 | Link order of the UI made again |
| 0544 | A push on Back leaves the Overall volume page; it started adjusting the level. Offline only |
| 0545 | Settings > Car > Camera size (beside the parking display, full screen, full screen with parking on top) and Camera shape (stretched, original, cropped); needs the driver's `view` and `picture` files. In the test image that worked well on the car (2026-12-26) |
| 0546 | Settings > Audio > Microphone boost: +6, +12 (default), +18 or +24 dB for calls, in `/var/lib/openp2000/mic-boost.conf`, read by `openp2000-call-aec` at the next call. In the test image that worked well on the car (2026-12-26) |
| 0547 | Room for a panel at one edge of the 1280x480 screen: CarPlay's picture beside it (896x480) or below it, and the car's values as vehicle signals for CarPlay. A position is neither logged nor saved |
| 0548 | Settings > Car > Telemetry, only with an MCU that reports car data ([a separate project](https://github.com/ygoz88/openp2000-mcu), not in this repository): gauges beside CarPlay and Android Auto and on Home, engine and supercharger choices, an estimated boost (neither with an engine that comes with a turbo or a supercharger), the car's warnings over the phone's picture. The gauges beside CarPlay and the warnings ran on one car as a test build (2026-12-27); the rest is simulator only |
| 0549 | The UI decodes the car's messages itself (`cardata.rs`, `bmw.rs`); the MCU only passes them on (format 2). With an MCU of another format one row says what to update. Simulator only |
| 0550 | Settings > Car > Camera shape on the PCM 3.0: the camera area is the car's own panel, 400x240, not 848x480, which the driver refuses there. The CIC is as before. Unit tests and `--check` for both profiles; not on a unit |
| 0551 | Test only: the small panel's scroll check goes to the list's real end; with the Camera shape row the Car page is longer than two screens |
| 0552 | Settings > Car > Music in reverse: music at 100 (default), 50, 25 or 0 % while the car is in reverse (`Action::ReverseVolume`, multiplied with the phone's own ducking in core, never saved), in `/var/lib/openp2000/reverse-volume.conf`. Picture (on the CarPlay page) and Camera picture (Settings > Car): brightness, contrast and saturation, -50 to 50 %, in `/var/lib/openp2000/picture.conf`, written to the colour registers of VIDEO2 (phone, 0x134) and VIDEO1 (camera, 0x1d8) with `ARKFB_SET_REG_VALUE`; no kernel change. LIVI's own calibration pages are for its compositor and stay hidden. The microphone boost's row is called Call microphone boost: only phone calls go through it. Offline only |
| 0553 | Telemetry in three pages, Engine, Performance and Trip, with the metal icons of `design/telemetry/`; the wheel's Source button (1D6) goes to the next, held back from the CIC by an MCU that can; no engine speed. Simulator only: `../telemetry-pages-20261228.md` |
| 0554 | Settings > Car > Wheel buttons: four rows, each learned from a press (one bit that rises in a message the decoder names, 1D6 on a BMW), with an action, cleared one by one or all at once; an MCU of minor number 1 holds those with an action back from the original radio; `button1=` to `button4=` in `telemetry.conf`. Replaces 0553's built-in Source button. Settings > Screen, a top-level page, takes the place of 0552's two picture pages: `SCREEN_*` for all layers (OSD1 0x144, OSD3 0x154, VIDEO2 0x134, VIDEO1 0x1d8) and `CAMERA_*` on top of it for VIDEO1, in `picture.conf`; no kernel change. It ran on the car on 2026-12-29, not each part was noted: `../telemetry-pages-20261228.md` |
| 0555 | While a row of Wheel buttons waits, every button of the wheel is held back from the original radio (all bits of 1D6 that are 0 at rest, as two rules), and the pressed one until it is let go. Needs an MCU of minor number 1; no new MCU build. On the car 2026-12-29 |
| 0556 | The first-start setup follows the vehicle and its MCU: a plan of steps for each car; with a modified MCU a notice to accept (nothing is asked of it before) and, on the CIC, engine and supercharger. `../first-start-setup-20261215.md` section 8. In a test image that worked well on the car, 2026-12-29 |
| 0557 | Settings > Screen > Camera > Sharpness: how much the camera's decoder sharpens, 0 (default, as the original firmware) to 100 %; `REVCAM_SHARPNESS` in `revcam.conf`, and at once the driver's `sharpness` file. Needs that driver. In a test image that worked well on the car, 2026-12-29 |
| 0558 | The notice of 0556 is accepted for one build of the MCU (`mcu_build=` in `setup.conf`: platform, format, minor number, build); with another it shows again, the engine stays. In the same test image; a change of the MCU's build in the simulator only |
| 0559 | Home > Vehicle > Fault codes: reads and clears the fault codes of the car's units, with texts for 458 codes from Klemme15 (GPL-3.0-or-later), only with an MCU of minor number 2 (build 06 of openp2000-mcu); `MCU_NOTICE` 2. Needs `--fault-codes` of `p2000-mcu-ready` and the listener's `faults` line. `../fault-codes-20261229.md`. Ran on the car on 2026-12-29 |
| 0560 | The car's warnings are up on every page, not only over the phone's picture, and stay up when the page changes: the banner is written over the UI's layer and frames are written around it. None while reversing; they come up after. It applies with and without 0559. Unit tests, `--check` for both profiles and a run with a stand-in core (2026-12-29); not on a unit |
| 0561 | Vehicle > Fault codes: what clearing did, for each unit; lost and busy requests are sent again; status in words; every answer in the log; engine, gearbox and stability control are not asked any more. On the car 2026-12-29: two codes cleared, none left at the next reading; no refusal, busy unit or lost clearing came up there |
| 0562 | Telemetry panel: plain glass is up at once, from the UI's thread; the panel's thread runs at normal priority until its first page is up and needs only that page's picture for it. Unit tests, simulator only (2026-12-29); not on a unit. `../panel-and-menu-speed-20261229.md` |
| 0563 | Menus: the settings menu's large picture follows 120 ms after the knob rests; the look for seams reads edges only; no frame fingerprint in the unit's loop; the framebuffer is mapped. Settled pictures identical to before on 780 knob steps; simulator only (2026-12-29); not on a unit. Same note |
| 0564 | The software renderer does not fill a plain ground that the next one covers: 43 % fewer pixels written for a step of a scrolled list, 33 % for a step between rows. Same picture on 1,487 knob steps at both screen sizes; simulator only (2026-12-29); not on a unit. Same note |
| 0566 | Menus: the highlighted row is painted once; its flat tint is mixed into the gradient's colours. At most 3 of 255 levels off on 719 knob steps on the wide screen, the same picture on 768 on the small one; simulator only (2026-12-30); not on a unit. Same note |
| 0567 | Wheel buttons: the action "Answer or end call" (core's `AnswerOrEndCall`, which knows whether a call rings or goes on), and the controller's buttons (267) with an MCU of minor number 3 (build 07 of openp2000-mcu). `../controller-buttons-20261230.md`. In a test image on the car 2026-12-30: a button of the wheel, not yet one of the controller, and no call |
| 0568 | Home > Vehicle > Record: a live view, started by hand, with laps from the car's own position (`34A`); timers (0-100, 100-200, 80-120 km/h, 0-60 mph, quarter mile), also as a fourth telemetry page; a log in RAM for the phone's page; Drives, and Delete all drives (`../drive-recorder-20261229.md`). In a test image on the car 2026-12-30: one drive recorded and stopped, the rest not noted |
| 0569 | Wheel and controller buttons: every button with an action is held back from the original radio, whatever is up. Before, a telemetry page's only with the gauges up and a lap's only while recording, so the radio got the press otherwise; also, each change of that list let go of all buttons for a moment. `../controller-buttons-20261230.md`. In a test image on the car 2026-12-30: the buttons worked well (owner's report) |
| 0570 | 400x240 only: Back lights up with its title while it is touched, in the first-start setup too; the red line of Home's bar has 3 pixels instead of 2. Unit tests and `--check` (2026-12-30); not on a unit |
| 0571 | 400x240 only: Media opens the player while something plays, else the sources; Back leads to the sources, then Home. The sources begin with "Now playing"; a drive opens on its folders and the radio on its stations, which no longer starts it; a red dot marks the source that plays. The wide screen's 237 check pictures are the same as before. Unit tests and `--check` (2026-12-30); not on a unit |
| 0572 | An owner's own icons (`ASSETS`) also for folders, videos, the radio, AirPlay, the top row's USB (`usb-status`) and Media in Settings (`music-note`). Without them nothing changes. `--check` at both sizes, with and without own icons (2026-12-30); not on a unit |
| 0573 | The phone replaces a source that is only paused: a USB song loaded again at the start stayed on air while Android Auto played (seen on a PCM 3.0, 2026-12-30). A source held by a call is left alone. Unit tests; the fix is not on a unit |
| 0574 | About shows the whole MCU version of a PCM 3.0; it was cut at its dot. Unit tests; not on a unit |

On Thomas Hack's PCM 3.0, as he reports: 0501 to 0523 ran on a unit on top of 0125 (2026-12-23). On top of 0133, 0501 to 0535 run on a unit since 2026-12-24; the faults found there are fixed in 0536, which has not run on one; the tests on the Mac pass (2026-12-24).

Patches 0001 through 0016 correspond to the fork branch `openp2000/main-pr` (2026-12-16): the branches named above with the author address of 0009 and 0010 set to the GitHub noreply address; same tree (`c5396452`).

The rebase onto `6f08c8c8`, what changed and what was checked: `../livi-upstream-rebase-20261210.md`.
The earlier series (aec, audio, core, knob, mic, mu, rt, st and ui patches on the older base `e7b20b81`)
and their notes are in Git history before that note.

`bt-mfi.dtsi-fragment` is a device-tree fragment for the kernel (`../bt-mfi-integration.md`).
`ui-0001-smoke.py` and `ui-0002-smoke.py` are smoke tests kept from the earlier series (they still
use the old client name and some old expectations: their known failures are the same before and
after 0011). `ui-0003-setup-smoke.py` checks 0011's setup in the `--core` mode with a fake core:
`python3 ui-0003-setup-smoke.py path/to/openp2000_simulator` (a Linux build of the example).
