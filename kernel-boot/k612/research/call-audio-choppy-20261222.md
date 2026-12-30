# Choppy call audio on 0.7.1, and short chop at Siri and prompt starts

Offline work of 2026-12-22; first car run 2026-12-23 (next section). The changes are launcher and
configuration files only; every LIVI switch they set already exists in the fork binary that
0.7.1 ships (117 patches, fork tip `170c8972`, patch 0117), and was read there.

Labels: **[car]** seen or measured on the car, **[off]** measured offline (reproducer, qemu, a
test), **[R]** read in the source (fork at `170c8972`; PipeWire 1.4.2 and GStreamer 1.26.2 as
read for earlier notes), **[I]** inferred, **[E]** estimate.

## On the car, 2026-12-23 (0.7.1-alpha.calltest1)

- The owner's test call was smooth **[car, owner's report]**. No dump holds a call, so its CPU load, drop
  counts and thread priorities are not measured, and one good call does not prove the cause.
- The dump (run35, 119 s of uptime, music and four Siri turns) **[car]**: `pipewire` and `pipewire-pulse` main
  threads at nice -11 from 40 s; the Siri output threads at FIFO 5; `gst-device-monitor-1.0` off; no
  late or lost microphone audio, no xrun line, no UDP drops; ALSA period 1024; 25 % idle in the 5 s sample
  with music playing and the dump itself running.
- Seen, not explained: one `overrun recover` of a capture stream in pipewire-pulse at 42 s, between two
  Siri turns; WirePlumber's threads at nice -11 where `openp2000-services` means 10 (its code is
  unchanged here; probably module-rt sets it after the renice **[I]**), idle in the sample; a
  low-latency output's `rtpjitterbuffer` thread at 9.8 % with only music playing (6.3 % since boot in
  the 0.6.0-rc1 dump too), now at FIFO 5: corrected on 2026-12-23: most likely
  the music decoder on a thread whose priority was not lowered, `music-video-under-load-20261223.md`.

## The report

On 0.7.1 (release from `main`), during a CarPlay phone call, the owner and the other person heard
each other choppy, both ways, for the whole call **[car, owner's report]**. Earlier calls did not
sound like that. With music on, the start of Siri or of a navigation prompt is sometimes choppy for
a moment and then smooth **[car, owner's report; also reported for r6]**. No log of the call exists.

## Findings

1. **No call has been logged on the car since r6 (0.3.0).** The call path changed several times
   after that without a car check: delay bounds (0.4.0), warm outputs across types, the
   microphone prewarm (0.4.0), music through `pipewiresink` (0.6.0). **[car: absence of a record]**
2. **A call loads the single core 90-100 %.** Stick-free session 2026-12-06: 99-100 % busy for
   the whole call (canceller loop 15.8 %, PipeWire loops 13.1 %, downlink decode thread
   `rtpjitterbuffer` 16.8 %, uplink thread `audio-source:src` 14.8 %; `docs/KERNEL_612.md`,
   CPU section) **[car]**. The benchmarked aecm call had left 10-20 % idle (same section)
   **[car]**.
3. **The delay bounds turn an overloaded core into chop.** 0.4.0 set
   `LIVI_AUDIO_REALTIME_MAX_DELAY_MS=120` and `LIVI_UPLINK_MAX_DELAY_MS=200`, checked offline only.
   `audio-first-stream-and-call-delay-20261215.md` names the risk: if the call chain runs slower
   than real time for long, the bounds drop audio again and again, "choppy instead of late". What
   they do **[R]**:
   - Downlink (`player.rs` `desc_bounded`): any value turns on `drop-on-latency=true` in the
     jitter buffer (its latency stays `max(negotiated, 100)` ms, not this value) and makes the
     output queue `leaky=downstream` with `max-size-time` = the value. With `sync=false` the sink
     plays in arrival order, so after every stall the backlog lands in the server buffer (110 ms
     with pulsesink's 200/10 ms defaults) and then in this queue; whatever is above the bound is
     dropped. The jitter buffer drops when its own thread (decoder, converters) stalls for more
     than its latency.
   - Uplink (`uplink.rs` `LateGate`): a packet whose newest sample is more than the bound behind
     the pipeline clock is not sent; lateness that stays above the bound for 200 ms (fixed) is
     taken as lost capture time and the RTP time moves on by it.
   - So with r6's lag mechanism still there (a stall leaves backlog), each stall now costs a gap
     **plus** dropped audio, and a core that keeps falling behind drops all the time **[I]**.
4. **The call's audio passes twice through a nice-5 thread.** `pipewire-pulse` and the PipeWire
   daemon run their main threads at nice 5 (`45-p2000-nice.conf`, set so that PipeWire does not
   compete with LIVI's start; `carplay-startup.md`). pipewire-pulse serves its clients from that
   one thread: it receives every block LIVI's `pulsesink` writes, sends the write grants, and hands
   the recorded microphone blocks to `pulsesrc`; only the per-cycle copy into the graph runs in its
   real-time data thread **[R, earlier notes `livi-realtime-audio-backlog.md` 2.2 and
   `audio-first-stream-and-call-delay-20261215.md`; I for the weight of it]**. At nice 5 it has
   about a third of the CPU share of a nice-0 thread (CFS weights 335 against 1024); in a call at
   100 % it competes with video, the UI, core's workers and LIVI's own decode threads. The call's
   canceller process (`pipewire -c`) by contrast runs its main thread at -11 and its data loop at
   FIFO 60 **[R, call-aec.conf]**.
5. **LIVI's call threads run at normal priority.** `LIVI_AUDIO_PROMOTE_THREADS=0` (all audio
   threads at SCHED_OTHER, because promoting music's threads to FIFO 10 competed with video), and
   the two switches that raise only the call/Siri/prompt threads, `LIVI_AUDIO_REALTIME_THREAD_PRIO`
   and `LIVI_UPLINK_THREAD_PRIO`, were never set **[R]**. Priorities around them: `cp-audio-rx`
   (the network receive thread) FIFO 10 (`realtime.rs` `promote`), canceller data loop FIFO 60,
   PipeWire's data loop FIFO 88, pipewire-pulse's 83 **[R; off: `ps -L` in the 0.7.1 root under
   qemu]**.
6. **The DAC's period flips at every call's start and end.** `max-quantum` was 2048. The
   speech/call `pulsesink` with its 200/10 ms defaults asks for 4320 frames, so parked outputs held
   `ark_dac` at 2048 (car `pw-top` 2026-11-24: 2048, `ERR` 50 **[car]**). Reproduced with the
   0.7.1 root under qemu, null ARK nodes, PipeWire's profiler on for `pw-top` **[off]**:
   | 0.7.1 settings (max-quantum 2048) | `ark_dac` period |
   | --- | --- |
   | a 200 ms `pulsesink` alone (like a parked output) | 2048 |
   | the same plus a plain `pulsesrc` (Siri's microphone) | 2048 (the microphone runs in `ark_adc`'s own graph at 1024) |
   | the same plus the call's canceller (`openp2000-call-aec start`) and a `pulsesrc` on `p2000_mic` | **1024**, with `ark_adc` now a follower in `ark_dac`'s graph (the canceller's nodes ask 480/16000) |
   | max-quantum 1024: a 200 ms `pulsesink` alone | 1024 |
   | max-quantum 2048, `pulsesink buffer-time=100000 latency-time=20000` alone, then a `pulsesrc` | 1024 (node latency 1440), 1024 |

   So with music and parked outputs the DAC ran at 2048, a call moved it to 1024 and its end back
   to 2048. A period change re-plans the graph and is a likely click or short gap **[I]**. Siri
   opens no canceller, so the flip does **not** explain the moment of chop at a Siri start, nor at
   a navigation prompt; those are more likely the stream's set-up on the busy core (findings 4 and
   5: pipewire-pulse at nice 5 creating the stream, the output's threads at normal priority) **[I]**.
7. **The device monitor runs twice at call start and end.** `livi-core/src/audio/audio_devices.rs`
   keeps `gst-device-monitor-1.0 -f` running from 60 s after the start; every device that appears
   or goes (the canceller's `p2000_mic` and its capture/playback nodes at a call's start and end)
   starts a full `refresh`: two more runs of the monitor (sinks, then sources), each loading the
   GStreamer registry **[R]**; about 333 ms of CPU each, emulated **[off]**. The lists only fill
   `system.audio_sinks`/`audio_sources` in core's state, which only LIVI's settings pickers read
   (`livi-ui-model` `OptionSource::AudioSinks/AudioSources`); the P2000 profile hides
   `audio:audioOutputDevice` and `audio:audioInputDevice` ("Fixed audio devices",
   `settings/profile.rs`) **[R]**. Nothing else reads them.

## Changes (built, not confirmed on the car)

| # | Change | Where | Why |
| --- | --- | --- | --- |
| 1 | Main threads of `pipewire` and `pipewire-pulse` back to module-rt's -11 once the start is over | `openp2000-services` (`pw_renice_late`) | finding 4 |
| 2 | `LIVI_AUDIO_REALTIME_THREAD_PRIO=5`, `LIVI_UPLINK_THREAD_PRIO=5` | `openp2000-carplay` | finding 5 |
| 3 | `LIVI_AUDIO_DEVICE_MONITOR=0` | `openp2000-carplay` | finding 7 |
| 4 | `LIVI_AUDIO_REALTIME_SINK_ARGS="sync=false buffer-time=100000 latency-time=20000"`; `default.clock.max-quantum = 1024` | `openp2000-carplay`, `pipewire.conf.d/50-p2000-ark.conf` | finding 6 |
| 5 | `LIVI_AUDIO_REALTIME_MAX_DELAY_MS=250` (was 120), `LIVI_UPLINK_MAX_DELAY_MS=400` (was 200) | `openp2000-carplay` | finding 3 |

### 1. PipeWire's main threads after the start

`openp2000-services start audio` still starts the trio niced (5/5/10) and module-rt still applies
`nice.level = 5`. At the end of the audio part it now starts one detached waiter
(`$RUN/pw-renice.pid`): it waits while the timing record shows " autostart start " without
" autostart done " (at most 300 s; the same shell-builtin test as `openp2000-carplay`'s
`autostart_running`), then `OPENP2000_PW_RENICE_DELAY` (20 s, as the web page waits), then
renices the thread whose id is the pid of `pipewire` and of `pipewire-pulse` to
`OPENP2000_NICE_PW_RUN` (-11). It writes one timing line per daemon with the value read back from
`/proc/PID/stat` ("services pipewire-pulse main thread at nice -11"). Details:

- Checked in the 0.7.1 root under qemu with CAP_SYS_NICE (`check-inside.sh`, 4 s delay): main
  threads 5 → -11, WirePlumber 10, data loops still FIFO 88 / 83 **[off]**.
- `renice -11 -p PID` with the value first: absolute in util-linux 2.41 (the root's; checked in a
  trixie container: `-n` is absolute there too unless `POSIXLY_CORRECT`) and in BusyBox (whose
  `-n` would add). On Linux `setpriority(PRIO_PROCESS, tid)` changes one thread: the data loops
  (FIFO 88 / 83) and WirePlumber (nice 10) are not touched.
- Idempotent: one waiter at a time; a second `start audio` finds it; a daemon that is gone is
  skipped; the waiter never fails the caller; `stop` ends it. Equal values: no waiter.
- Why after the autostart's "done" + 20 s, and not at the first audio stream: "done" comes after
  the audio part and the phone's Bluetooth connect, and the first picture arrives at about 21-23 s
  of uptime; the first music stream starts right at the session start, together with the video,
  which is the very window nice 5 protects. Catching a stream start would need a watcher (core log
  poll or `pactl subscribe`) running on the single core all the time. A call within the first
  ~20 s after "done" still runs at nice 5; that is the trade. (No longer for CarPlay calls since
  2026-12-30, see the next section.)

### 1a. Added 2026-12-30: a call raises them itself (built, not confirmed on the car)

On the owner's first call soon after a start the other person heard him sluggishly; the next call was fine
**[car, owner's report; one call, no log]**. The trade above is a likely cause, not a proven one: in
earlier dumps the raise to -11 came 37-42 s after power-on, and a call before that runs with both
main threads at nice 5 **[I]**.

- `openp2000-call-aec start`, which LIVI runs for each CarPlay call, now first raises the main
  threads of `pipewire` and `pipewire-pulse` to `OPENP2000_NICE_PW_RUN` (-11). Without a call the
  start is unchanged, and the late waiter still runs and then finds nothing to change.
- It uses the pid files of `openp2000-services`, and only a process that still has the daemon's
  name and is not a call canceller. It touches the main thread only, never lowers a priority, and
  a missing file or a failing `renice` does not fail the call's helper. When nothing needs raising,
  no program is started for it.
- The timing record gets one line per raised thread: `call-aec pipewire-pulse main thread at nice
  -11 for a call (was 5)`. No such line in a dump with a call means the late waiter was first, or
  the helper did not run.
- The value comes from the helper's own environment (core's, so `carplay.env`), not from that of
  `openp2000-services`: to change it, set it in both.
- Not covered: Android Auto calls (they do not use this helper), a call with
  `LIVI_CALL_MIC_HELPER=` empty, and a daemon that starts only after the call has begun. The raise
  takes processor time from the first picture if a call starts at that moment.
- Checks: `audio/aec3-spa/call-aec/test-priority.sh` (in CI) and a check in `check-inside.sh`.

### 2. SCHED_FIFO 5 for the call/Siri/prompt and microphone threads

`player.rs` (`realtime_thread_prio`, bus sync handler on `STREAM_STATUS` Enter) gives each
streaming thread of a **realtime** pipeline SCHED_FIFO N. Realtime = stream types 100 (Siri,
calls) and 101 (navigation prompts), not 102 (music) (`livi-cp/src/stack/setup.rs`) **[R]**. The
threads, all GStreamer tasks:
- `appsrc` (waits for packets the receive thread pushes);
- the jitter buffer's output task, which also runs depayloader, Opus decoder, converters, volume
  and resampler into the output queue (waits for packets or its timer);
- the output queue's task, which renders into `pulsesink` (waits in `commit` for the server's
  write grant; with `leaky=downstream` the queue never blocks the thread before it).

`uplink.rs` (`raise_threads`) does the same for the uplink: one task, `pulsesrc`'s, which runs
converter, resampler, Opus encoder, payloader and the `appsink` callback (encrypt, UDP send) and
waits in `pulsesrc`'s read for the next block **[R]**. Parked (prewarmed) outputs get the priority
when they are built and sleep while parked. Not covered (stay SCHED_OTHER): libpulse's main-loop
thread in `livi-gst-host` (answers the server's requests) and the jitter buffer's timer thread.
Each covered thread blocks on its input or its sink, so it cannot spin (the fork's own comment
says the same). 5 is below `cp-audio-rx` (10), the canceller (60) and PipeWire (88,
pipewire-pulse 83), so the receive thread and the audio server still go first. CPU taken from
the CFS threads in a call: about the 30 % those threads already use **[car figures, I]**; the
kernel's RT throttling (95 %) stays. With CAP_SYS_NICE (root on the unit) the call succeeds; a refusal is logged once:
`[cp_audio:...] SCHED_FIFO 5 refused, normal priority` **[R; off: the rt-0003 reproducer]**.

### 3. No audio device monitor

`LIVI_AUDIO_DEVICE_MONITOR=0`: `start_of` returns `Never`, core logs
`[audio] gst-device-monitor-1.0 is off, the device lists stay empty` **[R]**. The P2000 loses
nothing (finding 7). `LIVI_AUDIO_DEVICE_MONITOR_DELAY_S=60` stays in the launcher, so a carplay.env
line `LIVI_AUDIO_DEVICE_MONITOR=1` brings 0.7.1's behaviour back exactly.

### 4. One graph period: 1024

- `max-quantum` 2048 → **1024**. The graph period is now always the ALSA period, whatever a
  client asks for (table in finding 6 **[off]**). Calls already ran at 1024 (the canceller forces
  it), so the call graph is unchanged and no longer flips; what changes is music with parked
  outputs, which ran at 2048 (with music through `pipewiresink`, which asks for no latency of its
  own per `read-less-start-path-20261220.md`, the only larger request was the parked outputs').
  Cost: twice the graph cycles while only music
  plays, estimated +1-3 % of the core **[E, `livi-realtime-audio-backlog.md` 7 item 6]**. Kept:
  `min-quantum` 1024 (256 took the whole core, 2026-11-23 **[car]**).
- Realtime sink: `sync=false buffer-time=100000 latency-time=20000` (`livi-realtime-audio-backlog.md`
  5.1). pipewire-pulse then gives the stream tlength 70 ms and a latency of 1440 frames (graph 1024
  even without the max-quantum change), and `pulsesink` writes 20 ms segments, one Opus frame
  **[R, arithmetic in that note]**. Delay about 40 ms lower than with 200/10 at 2048. With the
  period fixed by `max-quantum`, the buffer size no longer decides the period; it was kept at 5.1's
  values because that note's arithmetic and reproducer runs cover them, and because the downlink
  bound (5) now gives the stall headroom.

### 5. Delay bounds that tolerate stalls

The bounds stay (r6 showed 2-3 s of lasting lag without them **[car]**), with more room:

- **Downlink 250 ms** (output queue). The most audio held after a stall is server buffer 70 +
  client hold 20 + queue 250 = **~340 ms**; a stall up to that is played late (one gap, then a
  delay that stays) instead of dropped. Before: 110 + 10 + 120 = 240 ms. The jitter buffer's own
  drop (`drop-on-latency` at its 100 ms latency) is unchanged: it fires only when its thread
  stalls, which item 2 now prevents short of a real overload. `LIVI_AUDIO_REALTIME_LATENCY_MS` was
  not raised: in-order packets leave the jitter buffer at once anyway, and a larger latency makes
  each lost UDP packet hold the stream longer **[I]**.
- **Uplink 400 ms.** On the unit the microphone path's own lateness is the canceller's 30 ms
  block, a 21 ms period, the 20 ms Opus frame and pulse's fragment, plausibly 60-100 ms with a
  busy core (45 ms at most under emulation **[off]**, not measured on the car); 200 ms left only
  about 100 ms for a stall before packets were dropped, and lateness that stays over the bound for
  200 ms moved the RTP time on. With 400 ms a stall up to about 300 ms sends late packets with
  correct timestamps (the phone's adaptive jitter buffer may play them) instead of dropping them.
  The cost: capture time actually lost (a server ring overrun) is corrected only above 400 ms, so
  the RTP time can run up to 400 ms behind (before: 200), which the phone may answer with up to
  that much more buffering **[I]**. Both well under r6's 2-3 s.

### What the owner can switch without a rebuild

Every LIVI value can be set back per line in `/etc/openp2000/carplay.env` (lines are appended
after the launcher's own, so they win; `carplay.env.example` lists the 0.7.1 value of each). The
PipeWire ones are `OPENP2000_NICE_PW_RUN` / `OPENP2000_PW_RENICE_DELAY` (environment of
`openp2000-services`) and the `max-quantum` line. **There is no stick path for carplay.env**: the
root is a RAM overlay over a read-only image and neither `p2000-openmmi.conf` (fixed `CP_*` keys)
nor the autostart copies such a file in, so an A/B needs SSH or a test image (follow-up 6).

## Not changed, and why (follow-ups)

1. **Warm-park paused** (`LIVI_AUDIO_WARM_PARK=paused`): parked outputs corked would leave the
   graph (no per-cycle requests to `livi-gst-host`, no xruns on them). Its effect on the first
   chime (DAC resume) is unmeasured; a separate trial.
2. **mlock** of the audio processes: would remove page-in stalls of audio code under memory
   pressure (squashfs refaults). Needs care with 174 MiB RAM; separate work.
3. **Kernel preemption / HZ.** `PREEMPT_NONE`, HZ=100: a woken FIFO thread still waits for the
   running kernel path to reach a preemption point. `PREEMPT_VOLUNTARY` or HZ 250 is a kernel
   change with its own boot and CPU checks.
4. **Wi-Fi loss as the cause.** The same symptom comes from packet loss or bursts on the 5 GHz
   link (downlink: holes the jitter buffer conceals; uplink: the phone's side). Only the uplink
   logs its drops (`[cp_mic:...]` lines: car-side lateness); the downlink's queue and jitter buffer
   drop silently. Chop with no uplink drop lines and an idle-enough core in the dump points at the
   link: then read the Wi-Fi station counters (see the `wifi-ap-dies-until-reboot` history).
5. **WirePlumber at nice 10** handles the canceller's nodes at a call's start (hundreds of hooks);
   it delays the call's first moment, not its steady state. Left as is.
6. **carplay.env from a stick**, for A/B tests without SSH (autostart change, kernel rebuild).
7. **The unlocated 10-20 % of call CPU** (`docs/KERNEL_612.md`) and the libpulse main-loop and
   jitter-buffer timer threads at normal priority.
8. **Music during a navigation prompt**: prompt threads at FIFO 5 now go before music's decode
   thread (normal priority) for the prompt's length; expected harmless (a prompt's decode is a few
   per cent), to be listened for.

## Car test plan (each step on the unit needs the owner's go-ahead)

1. Install the image, one bring-up to a CarPlay session (the usual one-command bring-up), music
   playing.
2. After at least a minute of music (the start and the renice are over), make a 2-3 minute call
   with someone who counts aloud; repeat each number. Note any chop, in which direction, and any
   lag.
3. Hang up; with music on, ask Siri something, then let a navigation prompt play over music. Note
   any chop at their start or in the music.
4. Plug the stick in for a dump. Read:
   - `boot-times.txt`: `services pipewire renice to -11 scheduled`, then
     `services pipewire main thread at nice -11` and `services pipewire-pulse main thread at nice -11`
     some 20 s after `autostart done`.
   - `livi-core.log`: `[audio] gst-device-monitor-1.0 is off`; no `SCHED_FIFO 5 refused`;
     `[cp_mic:...] microphone audio N ms late, dropped` and `... ms of late microphone audio
     dropped` at the call's end (want none, or small); `the capture lost N ms`; `warm output
     reused` / `cold low-latency output` at Siri and the prompt.
   - If the dump has the audio section (`audio.txt`, being added to `diag.sh`): per-thread nice
     and policy (pipewire/pipewire-pulse main -11, `data-loop` FIFO 88, LIVI's `src:src`,
     `rtpjitterbuffer`, `out:src`, `audio-source:sr` threads FIFO 5 during a call) and the CPU
     split. `pw-top` shows nothing on the unit: it needs PipeWire's profiler, which the image
     leaves out (`module.profiler = false`, `40-p2000-lean.conf`); `pw-metadata -n settings`
     shows `clock.max-quantum` 1024.
5. If chop remains: set back one line at a time in carplay.env (bounds first, then the thread
   priorities) and repeat the call; or follow-up 4.

## Checks run (offline)

- `rootfs/test-services-start.sh` (new block: the waiter, the renice form, the defaults and
  wiring, nice values read back, a start by hand): macOS host: all new checks pass; the one failure
  (`btstamp`, macOS has no `/proc/uptime`) fails the same way on `main`. Linux (`p2000-k419:0.3`):
  all pass.
- CI's offline shell suites in `p2000-k419:0.3` (no network): init, bootlog, Wi-Fi, NAND, Wi-Fi
  country (2), autostart (2), `test-carplay-config.sh`, `test-services-ready.sh`,
  `test-services-start.sh`, `test-carplay-start.sh` pass. `test-webui-service.sh` (1 failure) and
  `test-webui-outside.sh` (2) fail identically on a clean `main` tree in that container (it has no
  `ps`), so not from this change.
- `python3 -m unittest discover -s tests`: 61 tests OK.
- `check-inside.sh` (updated: new launcher values; the renice after the start, with the data
  loops still FIFO 88/83; a 200 ms `pulsesink` alone keeps `ark_dac` at 1024, read with `pw-top`
  and the profiler switched on for that check only) in the 0.7.1 stick root (`p2000-root.sqsh` of
  the 0.7.1 build, its scripts identical to `main`'s) under qemu with CAP_SYS_NICE, the changed
  files copied in: **284 ok, FAILED CHECKS: 0**. The first run caught two mistakes in the new
  checks themselves (pipewire-pulse's loop is FIFO 83, not 88; `pw-top` is empty without the
  profiler), fixed before this run. The period table in finding 6 comes from the same root.
- Not run: an image build, `audio/aec3-spa/call-aec/test-inside.sh` (its PipeWire fixture now
  mirrors max-quantum 1024), anything on the car.
