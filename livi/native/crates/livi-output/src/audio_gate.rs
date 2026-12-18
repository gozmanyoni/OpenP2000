// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: when a media audio output is built. Its stream is answered before (`late`), so the
//! build waits on the output's own thread, never on the command loop:
//!
//! * not while a video stream starts: on the car (2026-12-18, run15) the phone asked for media
//!   audio 0.5 s after the screen, and the first AAC output's build (1.4 s) and start (2.5 s) ran
//!   during the video start, which took 1.81 s from the screen's SETUP to its first keyframe
//!   (0.17 s in the run before). A media output now waits for the first decoded picture or
//!   `LIVI_AUDIO_DEFER_MS` (default 1500, 0: off); Siri and calls never wait for the video;
//! * not before the audio server: the same output started before pipewire-pulse was up. Every
//!   output waits for the pulse socket, up to `LIVI_AUDIO_PULSE_WAIT_MS` (default 5000, 0: off);
//! * a media output that fails is tried again once, 500 ms later (`LIVI_AUDIO_BUILD_TRIES`).
//!
//! The first picture is the video player's count of first decoded pictures
//! (`livi_video_player::first_pictures`), kept with or without its start trace.
//!
//! The same gate pauses the audio half of the host's plugin preload while a video stream starts
//! ([`preload_yield`], `LIVI_GST_PREPARE_YIELD_MS`): on the car (2026-12-19, run16) it was still
//! loading at the screen's SETUP, and the screen's pipeline took 225 ms to build (41 ms without
//! it). A low-latency stream (Siri, a call) asked for meanwhile ends the pause at once
//! ([`low_latency_asked`]): its output needs those plugins and never waits for the video.
//!
//! And it spaces the low-latency and microphone prewarms out of a video's start
//! ([`wait_for_calm`]): on the car (run16) the screen's decoder p95 rose from 27 to 64 and 128 ms
//! in the windows they ran in. Each one waits until no video is starting and its first picture
//! is `LIVI_AUDIO_PREWARM_CALM_MS` old (default 3000), and the next one `LIVI_AUDIO_PREWARM_GAP_MS`
//! after the last (default 2000). The player gives no steadier "calm" signal than its first
//! picture: no decoder queue level reaches the host.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a media output waits for a starting video's first picture at most.
pub const DEFER: Duration = Duration::from_millis(1500);

/// A video start older than this no longer holds audio back (its picture never came).
pub const START_STALE: Duration = Duration::from_secs(10);

/// How long an output waits for the audio server's socket at most.
pub const PULSE_WAIT: Duration = Duration::from_millis(5000);

const POLL: Duration = Duration::from_millis(20);

fn ms_env(name: &str, default: Duration) -> Duration {
    ms(std::env::var(name).ok().as_deref(), default)
}

fn ms(wanted: Option<&str>, default: Duration) -> Duration {
    wanted
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(default, Duration::from_millis)
}

fn first_pictures() -> u64 {
    livi_video_player::first_pictures()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Video {
    /// No video is starting.
    Idle,
    /// A video stream started this long ago and has shown no picture yet.
    Starting(Duration),
    /// The starting video's first picture was decoded.
    Shown,
}

struct Start {
    at: Instant,
    pictures: u64,
}

/// The picture count as last read, and when it was first seen to move (the latest first
/// picture, as far as the gate's readers saw it).
struct Seen {
    pictures: u64,
    moved_at: Option<Instant>,
}

pub struct VideoGate {
    start: Mutex<Option<Start>>,
    pictures: fn() -> u64,
    seen: Mutex<Seen>,
    /// Low-latency streams asked for (Siri, calls): a pause that sees it move ends.
    low_latency: AtomicU64,
}

impl VideoGate {
    pub const fn new(pictures: fn() -> u64) -> Self {
        Self {
            start: Mutex::new(None),
            pictures,
            seen: Mutex::new(Seen {
                pictures: 0,
                moved_at: None,
            }),
            low_latency: AtomicU64::new(0),
        }
    }

    /// Reads the picture count; notes when it moved.
    fn pictures_now(&self, now: Instant) -> u64 {
        let n = (self.pictures)();
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if n != seen.pictures {
            seen.pictures = n;
            seen.moved_at = Some(now);
        }
        n
    }

    /// How long ago a video's first picture was seen, `None` when none was. Seen means read by
    /// one of the gate's users ([`Self::state`], this), so up to one poll late.
    pub fn since_picture(&self, now: Instant) -> Option<Duration> {
        self.pictures_now(now);
        let seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.moved_at.map(|at| now.saturating_duration_since(at))
    }

    /// A low-latency stream was asked for: pauses on this gate end.
    pub fn low_latency_asked(&self) {
        self.low_latency.fetch_add(1, Ordering::AcqRel);
    }

    fn low_latency_count(&self) -> u64 {
        self.low_latency.load(Ordering::Acquire)
    }

    /// A video stream starts (the screen's receiver or player is set up, a feed's video
    /// starts). One already starting keeps its time.
    pub fn starting(&self, now: Instant) {
        let pictures = self.pictures_now(now);
        let mut start = self.start.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = &*start
            && pictures == s.pictures
            && now.saturating_duration_since(s.at) < START_STALE
        {
            return;
        }
        *start = Some(Start { at: now, pictures });
    }

    pub fn state(&self, now: Instant) -> Video {
        let pictures = self.pictures_now(now);
        let mut start = self.start.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = &*start else {
            return Video::Idle;
        };
        let since = now.saturating_duration_since(s.at);
        if pictures != s.pictures {
            *start = None;
            return Video::Shown;
        }
        if since >= START_STALE {
            *start = None;
            return Video::Idle;
        }
        Video::Starting(since)
    }

    /// Waits while a video starts, up to `deadline` from now (zero: not at all). Returns what
    /// ended the wait and how long it took (`None` when nothing was starting).
    pub fn defer(&self, deadline: Duration) -> Option<(&'static str, Duration)> {
        self.wait_while_starting(deadline, false)
    }

    /// As [`Self::defer`]; with `for_low_latency`, a low-latency stream asked for meanwhile
    /// ([`Self::low_latency_asked`]) also ends the wait. A video start that ends while another
    /// reader of the gate took its first picture counts as the first picture.
    pub fn wait_while_starting(
        &self,
        deadline: Duration,
        for_low_latency: bool,
    ) -> Option<(&'static str, Duration)> {
        let asked = Instant::now();
        let low_latency = self.low_latency_count();
        let mut first = true;
        loop {
            let now = Instant::now();
            let waited = now.saturating_duration_since(asked);
            match self.state(now) {
                Video::Idle if first => return None,
                Video::Idle if self.since_picture(now).is_some_and(|ago| ago <= waited) => {
                    return Some(("first picture decoded", waited));
                }
                Video::Idle => return Some(("the video start went stale", waited)),
                Video::Shown => return Some(("first picture decoded", waited)),
                Video::Starting(_) if deadline.is_zero() => return None,
                Video::Starting(_)
                    if for_low_latency && self.low_latency_count() != low_latency =>
                {
                    return Some(("a low-latency stream was asked for", waited));
                }
                Video::Starting(_) if waited >= deadline => return Some(("deadline", waited)),
                Video::Starting(_) => std::thread::sleep(POLL.min(deadline - waited)),
            }
            first = false;
        }
    }

    /// Whether background audio work may start now: no video is starting and the latest first
    /// picture (if any was seen) is at least `after` old. `Err` holds what it waits for.
    pub fn calm(&self, now: Instant, after: Duration) -> Result<(), Duration> {
        if let Video::Starting(_) = self.state(now) {
            return Err(after);
        }
        match self.since_picture(now) {
            Some(ago) if ago < after => Err(after - ago),
            _ => Ok(()),
        }
    }
}

/// The host's gate: marked by the command loop, read by the outputs' threads.
pub fn video() -> &'static VideoGate {
    static GATE: VideoGate = VideoGate::new(first_pictures);
    &GATE
}

/// The command loop saw a video stream start.
pub fn video_starting() {
    video().starting(Instant::now());
}

/// On an output's thread before its build: a media output (not `realtime`) waits while a video
/// starts (`LIVI_AUDIO_DEFER_MS`). One line when it began to wait, one when it ended.
pub fn defer_for_video(label: &str, realtime: bool) {
    if realtime {
        return;
    }
    let deadline = ms_env("LIVI_AUDIO_DEFER_MS", DEFER);
    if deadline.is_zero() {
        return;
    }
    if let Video::Starting(since) = video().state(Instant::now()) {
        eprintln!(
            "[cp_audio:{label}] output build deferred: a video stream started {} ms ago and shows no picture yet; waits up to {} ms (uptime {})",
            since.as_millis(),
            deadline.as_millis(),
            crate::startlog::uptime()
        );
    } else {
        return;
    }
    if let Some((why, waited)) = video().defer(deadline) {
        eprintln!(
            "[cp_audio:{label}] output build resumes after {} ms: {why} (uptime {})",
            waited.as_millis(),
            crate::startlog::uptime()
        );
    }
}

/// A low-latency stream (Siri, a call) is asked for: a paused preload resumes.
pub fn low_latency_asked() {
    video().low_latency_asked();
}

/// How long the audio half of the preload waits for a starting video's first picture at most
/// (`LIVI_GST_PREPARE_YIELD_MS`, 0: no pause).
pub const PRELOAD_YIELD: Duration = Duration::from_millis(3000);

/// On the preload's thread before it loads an audio element: while a video stream starts, waits
/// for its first picture, a low-latency stream, or `LIVI_GST_PREPARE_YIELD_MS`. One line when
/// it paused, one when it resumed; silent when nothing starts.
pub fn preload_yield(element: &str) {
    let deadline = ms_env("LIVI_GST_PREPARE_YIELD_MS", PRELOAD_YIELD);
    preload_yield_on(video(), element, deadline);
}

fn preload_yield_on(
    gate: &VideoGate,
    element: &str,
    deadline: Duration,
) -> Option<(&'static str, Duration)> {
    if deadline.is_zero() {
        return None;
    }
    let Video::Starting(since) = gate.state(Instant::now()) else {
        return None;
    };
    eprintln!(
        "[gst_video] preload paused before {element}: a video stream started {} ms ago and shows no picture yet; waits up to {} ms (uptime {})",
        since.as_millis(),
        deadline.as_millis(),
        crate::startlog::uptime_precise()
    );
    let ended = gate.wait_while_starting(deadline, true);
    let (why, waited) = ended.unwrap_or(("the video start ended", Duration::ZERO));
    eprintln!(
        "[gst_video] preload resumes after {} ms: {why} (uptime {})",
        waited.as_millis(),
        crate::startlog::uptime_precise()
    );
    ended
}

/// The preload's thread runs at this nice value for its audio half (`LIVI_GST_PREPARE_NICE`,
/// 0: unchanged). Loading plugins makes no thread that outlives the load, so nothing inherits it.
pub const PRELOAD_NICE: i32 = 10;

pub fn preload_nice(wanted: Option<&str>) -> i32 {
    wanted
        .and_then(|v| v.trim().parse::<i32>().ok())
        .map_or(PRELOAD_NICE, |n| n.clamp(0, 19))
}

/// Lowers the calling thread's priority to `nice` (Linux; elsewhere nothing). Whether it took.
pub fn lower_this_thread(nice: i32) -> bool {
    if nice <= 0 {
        return false;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // SAFETY: gettid has no preconditions, and setpriority only changes the calling thread.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, nice) == 0 }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        false
    }
}

/// How old a video's first picture is before a prewarm starts (`LIVI_AUDIO_PREWARM_CALM_MS`).
pub const PREWARM_CALM: Duration = Duration::from_millis(3000);

/// The pause between two prewarms (`LIVI_AUDIO_PREWARM_GAP_MS`).
pub const PREWARM_GAP: Duration = Duration::from_millis(2000);

/// A prewarm waits for a calm video this long at most, then runs anyway (a start goes stale
/// after [`START_STALE`], so this is reached only when starts keep coming).
pub const CALM_MAX: Duration = Duration::from_secs(30);

pub fn prewarm_calm() -> Duration {
    ms_env("LIVI_AUDIO_PREWARM_CALM_MS", PREWARM_CALM)
}

pub fn prewarm_gap() -> Duration {
    ms_env("LIVI_AUDIO_PREWARM_GAP_MS", PREWARM_GAP)
}

/// Waits until [`VideoGate::calm`] holds for `after` on the host's gate, at most `max`. Returns
/// how long it waited and whether the video was calm at the end.
pub fn wait_for_calm(after: Duration, max: Duration) -> (Duration, bool) {
    wait_for_calm_on(video(), after, max, Duration::from_millis(100))
}

fn wait_for_calm_on(
    gate: &VideoGate,
    after: Duration,
    max: Duration,
    poll: Duration,
) -> (Duration, bool) {
    let asked = Instant::now();
    loop {
        let now = Instant::now();
        let waited = now.saturating_duration_since(asked);
        match gate.calm(now, after) {
            Ok(()) => return (waited, true),
            Err(_) if waited >= max => return (waited, false),
            Err(left) => std::thread::sleep(left.min(poll).min(max - waited)),
        }
    }
}

/// The audio server's socket from `PULSE_SERVER` (`unix:` only) or `XDG_RUNTIME_DIR`; `None`
/// when neither names one (then nothing is waited for).
pub fn pulse_socket(server: Option<&str>, runtime_dir: Option<&str>) -> Option<PathBuf> {
    match server.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s
            .strip_prefix("unix:")
            .filter(|p| p.starts_with('/'))
            .map(PathBuf::from),
        None => runtime_dir
            .filter(|d| !d.is_empty())
            .map(|d| Path::new(d).join("pulse").join("native")),
    }
}

/// Polls `ready` until it holds or `max` passed: how long it took, `None` when it never held.
pub fn wait_until(max: Duration, poll: Duration, ready: impl Fn() -> bool) -> Option<Duration> {
    let asked = Instant::now();
    loop {
        if ready() {
            return Some(asked.elapsed());
        }
        let waited = asked.elapsed();
        if waited >= max {
            return None;
        }
        std::thread::sleep(poll.min(max - waited));
    }
}

/// On an output's thread before its build: waits for the audio server's socket
/// (`LIVI_AUDIO_PULSE_WAIT_MS`). Silent when it is there.
pub fn wait_for_audio_server(label: &str) {
    static SOCKET: OnceLock<Option<PathBuf>> = OnceLock::new();
    let Some(socket) = SOCKET.get_or_init(|| {
        pulse_socket(
            std::env::var("PULSE_SERVER").ok().as_deref(),
            std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
        )
    }) else {
        return;
    };
    if socket.exists() {
        return;
    }
    let max = ms_env("LIVI_AUDIO_PULSE_WAIT_MS", PULSE_WAIT);
    if max.is_zero() {
        return;
    }
    match wait_until(max, Duration::from_millis(50), || socket.exists()) {
        Some(took) => eprintln!(
            "[cp_audio:{label}] waited {} ms for the audio server's socket (uptime {})",
            took.as_millis(),
            crate::startlog::uptime()
        ),
        None => eprintln!(
            "[cp_audio:{label}] the audio server's socket is not there after {} ms, building anyway (uptime {})",
            max.as_millis(),
            crate::startlog::uptime()
        ),
    }
}

/// How often a media output is tried when it fails (`LIVI_AUDIO_BUILD_TRIES`, unset: 2; 1:
/// once, as before), [`RETRY_PAUSE`] apart. Its stream is answered before the output is built,
/// so a failure no longer reaches the phone as a missing answer: the retry covers an audio
/// server that was not up yet. Siri and calls are tried once, as before.
pub const BUILD_TRIES: u32 = 2;
pub const RETRY_PAUSE: Duration = Duration::from_millis(500);

pub fn build_tries(wanted: Option<&str>) -> u32 {
    wanted
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map_or(BUILD_TRIES, |n| n.max(1))
}

pub fn build_tries_for(realtime: bool) -> u32 {
    if realtime {
        return 1;
    }
    build_tries(std::env::var("LIVI_AUDIO_BUILD_TRIES").ok().as_deref())
}

/// `make` up to `tries` times, `pause` apart, until it gives an output.
pub fn tries<S>(
    label: &str,
    tries: u32,
    pause: Duration,
    mut make: impl FnMut() -> Option<S>,
) -> Option<S> {
    for n in 1..=tries.max(1) {
        if let Some(s) = make() {
            return Some(s);
        }
        if n < tries {
            eprintln!(
                "[cp_audio:{label}] output failed, trying again in {} ms (try {} of {tries}) (uptime {})",
                pause.as_millis(),
                n + 1,
                crate::startlog::uptime()
            );
            std::thread::sleep(pause);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SHOWN: AtomicU64 = AtomicU64::new(0);

    fn none_shown() -> u64 {
        0
    }

    #[test]
    fn nothing_is_deferred_without_a_video_start() {
        let gate = VideoGate::new(none_shown);
        assert_eq!(gate.state(Instant::now()), Video::Idle);
        let started = Instant::now();
        assert_eq!(gate.defer(Duration::from_secs(5)), None);
        assert!(started.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn a_starting_video_defers_until_the_deadline() {
        let gate = VideoGate::new(none_shown);
        gate.starting(Instant::now());
        assert!(matches!(gate.state(Instant::now()), Video::Starting(_)));
        let started = Instant::now();
        let (why, waited) = gate.defer(Duration::from_millis(60)).unwrap();
        assert_eq!(why, "deadline");
        assert!(waited >= Duration::from_millis(60));
        assert!(started.elapsed() < Duration::from_secs(2));
        // the deadline is per output: the start still holds the next one back
        assert!(matches!(gate.state(Instant::now()), Video::Starting(_)));
    }

    #[test]
    fn the_first_picture_ends_the_deferral() {
        fn shown() -> u64 {
            SHOWN.load(Ordering::Relaxed)
        }
        let gate = VideoGate::new(shown);
        gate.starting(Instant::now());
        let flip = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            SHOWN.fetch_add(1, Ordering::Relaxed);
        });
        let (why, waited) = gate.defer(Duration::from_secs(5)).unwrap();
        flip.join().unwrap();
        assert_eq!(why, "first picture decoded");
        assert!(waited < Duration::from_secs(2));
        // the next output is not deferred
        assert_eq!(gate.state(Instant::now()), Video::Idle);
        assert_eq!(gate.defer(Duration::from_secs(5)), None);
    }

    #[test]
    fn a_zero_deadline_turns_the_deferral_off() {
        let gate = VideoGate::new(none_shown);
        gate.starting(Instant::now());
        assert_eq!(gate.defer(Duration::ZERO), None);
    }

    #[test]
    fn a_stale_start_holds_nothing_back() {
        let gate = VideoGate::new(none_shown);
        let long_ago = Instant::now()
            .checked_sub(START_STALE + Duration::from_secs(1))
            .unwrap();
        gate.starting(long_ago);
        assert_eq!(gate.state(Instant::now()), Video::Idle);
    }

    #[test]
    fn a_second_start_keeps_the_first_time() {
        let gate = VideoGate::new(none_shown);
        let first = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
        gate.starting(first);
        gate.starting(Instant::now());
        match gate.state(Instant::now()) {
            Video::Starting(since) => assert!(since >= Duration::from_secs(2)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn low_latency_streams_are_not_deferred() {
        // A starting video on the host's own gate: a realtime output returns at once.
        video_starting();
        let started = Instant::now();
        defer_for_video("t", true);
        assert!(started.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn the_host_reads_the_players_picture_count() {
        // From livi-video-player; nothing has decoded in this test binary.
        assert_eq!(first_pictures(), 0);
    }

    #[test]
    fn the_pulse_socket_is_found_as_the_services_set_it() {
        assert_eq!(
            pulse_socket(Some("unix:/run/user/0/pulse/native"), Some("/x")),
            Some(PathBuf::from("/run/user/0/pulse/native"))
        );
        assert_eq!(
            pulse_socket(None, Some("/run/user/0")),
            Some(PathBuf::from("/run/user/0/pulse/native"))
        );
        assert_eq!(pulse_socket(Some("tcp:host:4713"), Some("/x")), None);
        assert_eq!(pulse_socket(None, None), None);
        assert_eq!(pulse_socket(Some(" "), Some("")), None);
    }

    #[test]
    fn the_wait_for_a_socket_ends_when_it_appears_or_at_the_bound() {
        let dir = std::env::temp_dir().join(format!("w6-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("native");
        assert_eq!(
            wait_until(Duration::from_millis(30), Duration::from_millis(5), || {
                socket.exists()
            }),
            None
        );
        let there = socket.clone();
        let make = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            std::fs::write(there, b"").unwrap();
        });
        let took = wait_until(Duration::from_secs(5), Duration::from_millis(5), || {
            socket.exists()
        });
        make.join().unwrap();
        assert!(took.is_some_and(|t| t < Duration::from_secs(2)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_build_is_tried_again() {
        let mut n = 0;
        let got = tries("t", 2, Duration::from_millis(1), || {
            n += 1;
            (n == 2).then_some(7)
        });
        assert_eq!((got, n), (Some(7), 2));
        let mut n = 0;
        let got: Option<u8> = tries("t", 2, Duration::from_millis(1), || {
            n += 1;
            None
        });
        assert_eq!((got, n), (None, 2));
        let mut n = 0;
        let _: Option<u8> = tries("t", 1, Duration::ZERO, || {
            n += 1;
            None
        });
        assert_eq!(n, 1);
    }

    fn starting_gate() -> VideoGate {
        let gate = VideoGate::new(none_shown);
        gate.starting(Instant::now());
        gate
    }

    #[test]
    fn the_preload_does_not_pause_without_a_video_start() {
        let gate = VideoGate::new(none_shown);
        let started = Instant::now();
        assert_eq!(
            preload_yield_on(&gate, "avdec_aac", Duration::from_secs(5)),
            None
        );
        assert!(started.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn the_preload_pauses_for_a_starting_video_up_to_its_deadline() {
        let gate = starting_gate();
        let (why, waited) =
            preload_yield_on(&gate, "pulsesink", Duration::from_millis(60)).unwrap();
        assert_eq!(why, "deadline");
        assert!(waited >= Duration::from_millis(60));
        // zero: off
        assert_eq!(preload_yield_on(&gate, "pulsesink", Duration::ZERO), None);
    }

    #[test]
    fn the_preload_resumes_at_the_first_picture() {
        static N: AtomicU64 = AtomicU64::new(0);
        fn count() -> u64 {
            N.load(Ordering::Relaxed)
        }
        let gate = VideoGate::new(count);
        gate.starting(Instant::now());
        let flip = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            N.fetch_add(1, Ordering::Relaxed);
        });
        let (why, waited) = preload_yield_on(&gate, "opusdec", Duration::from_secs(5)).unwrap();
        flip.join().unwrap();
        assert_eq!(why, "first picture decoded");
        assert!(waited < Duration::from_secs(2));
        // the next element does not pause
        assert_eq!(
            preload_yield_on(&gate, "volume", Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn a_first_picture_taken_by_another_reader_still_reads_as_the_first_picture() {
        static N: AtomicU64 = AtomicU64::new(0);
        fn count() -> u64 {
            N.load(Ordering::Relaxed)
        }
        let gate: &'static VideoGate = Box::leak(Box::new(VideoGate::new(count)));
        gate.starting(Instant::now());
        let other = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            N.fetch_add(1, Ordering::Relaxed);
            // a media output's deferral may read it first and end the start
            gate.state(Instant::now());
        });
        let (why, _) = gate
            .wait_while_starting(Duration::from_secs(5), true)
            .unwrap();
        other.join().unwrap();
        assert_eq!(why, "first picture decoded");
    }

    #[test]
    fn a_low_latency_stream_ends_the_preload_pause_but_not_a_media_deferral() {
        let gate: &'static VideoGate = Box::leak(Box::new(starting_gate()));
        let ask = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            gate.low_latency_asked();
        });
        let (why, waited) = preload_yield_on(gate, "opusdec", Duration::from_secs(5)).unwrap();
        ask.join().unwrap();
        assert_eq!(why, "a low-latency stream was asked for");
        assert!(waited < Duration::from_secs(2));
        // a media output's deferral ignores it
        let (why, _) = gate.defer(Duration::from_millis(40)).unwrap();
        assert_eq!(why, "deadline");
    }

    #[test]
    fn a_low_latency_stream_asked_before_the_pause_does_not_end_it() {
        let gate = starting_gate();
        gate.low_latency_asked();
        let (why, _) = preload_yield_on(&gate, "opusdec", Duration::from_millis(40)).unwrap();
        assert_eq!(why, "deadline");
    }

    #[test]
    fn calm_waits_for_the_start_and_then_for_the_time_after_the_picture() {
        static N: AtomicU64 = AtomicU64::new(0);
        fn count() -> u64 {
            N.load(Ordering::Relaxed)
        }
        let gate = VideoGate::new(count);
        let after = Duration::from_millis(50);
        let t0 = Instant::now();
        // no video ever: calm
        assert_eq!(gate.calm(t0, after), Ok(()));
        gate.starting(t0);
        assert_eq!(gate.calm(t0, after), Err(after));
        N.fetch_add(1, Ordering::Relaxed);
        let t1 = t0 + Duration::from_millis(10);
        // the picture came: not yet calm, the rest of `after` to go
        assert_eq!(gate.calm(t1, after), Err(after));
        assert_eq!(
            gate.calm(t1 + Duration::from_millis(20), after),
            Err(Duration::from_millis(30))
        );
        assert_eq!(gate.calm(t1 + after, after), Ok(()));
        // zero: calm as soon as nothing starts
        assert_eq!(gate.calm(t1, Duration::ZERO), Ok(()));
        // a new start (the screen comes back) is not calm again
        gate.starting(t1 + after);
        assert!(gate.calm(t1 + after, Duration::ZERO).is_err());
    }

    #[test]
    fn a_prewarm_waits_for_a_calm_video_up_to_its_bound() {
        static N: AtomicU64 = AtomicU64::new(0);
        fn count() -> u64 {
            N.load(Ordering::Relaxed)
        }
        let gate: &'static VideoGate = Box::leak(Box::new(VideoGate::new(count)));
        let poll = Duration::from_millis(5);
        // nothing ever started: at once
        let (waited, calm) = wait_for_calm_on(
            gate,
            Duration::from_millis(50),
            Duration::from_secs(5),
            poll,
        );
        assert!(calm && waited < Duration::from_millis(50));
        // a start without a picture: up to the bound
        gate.starting(Instant::now());
        let (waited, calm) =
            wait_for_calm_on(gate, Duration::ZERO, Duration::from_millis(40), poll);
        assert!(!calm && waited >= Duration::from_millis(40));
        // the picture comes 30 ms in: calm 60 ms after it
        let show = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(30));
            N.fetch_add(1, Ordering::Relaxed);
        });
        let (waited, calm) = wait_for_calm_on(
            gate,
            Duration::from_millis(60),
            Duration::from_secs(5),
            poll,
        );
        show.join().unwrap();
        assert!(calm);
        assert!(waited >= Duration::from_millis(85), "{waited:?}");
        assert!(waited < Duration::from_secs(2));
    }

    #[test]
    fn the_preload_nice() {
        assert_eq!(preload_nice(None), PRELOAD_NICE);
        assert_eq!(preload_nice(Some("0")), 0);
        assert_eq!(preload_nice(Some(" 5 ")), 5);
        assert_eq!(preload_nice(Some("40")), 19);
        assert_eq!(preload_nice(Some("-5")), 0);
        assert_eq!(preload_nice(Some("x")), PRELOAD_NICE);
        assert!(!lower_this_thread(0));
    }

    #[test]
    fn the_switches() {
        assert_eq!(build_tries(None), BUILD_TRIES);
        assert_eq!(build_tries(Some("1")), 1);
        assert_eq!(build_tries(Some("0")), 1);
        assert_eq!(build_tries(Some("x")), BUILD_TRIES);
        assert_eq!(build_tries_for(true), 1);
        assert_eq!(ms(None, PREWARM_CALM), PREWARM_CALM);
        assert_eq!(ms(None, PREWARM_GAP), PREWARM_GAP);
        assert_eq!(ms(None, DEFER), DEFER);
        assert_eq!(ms(Some(" 0 "), DEFER), Duration::ZERO);
        assert_eq!(ms(Some("x"), PULSE_WAIT), PULSE_WAIT);
    }
}
