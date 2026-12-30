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
//! * not while the start's queue drains: the first picture is not the end of the start. On the car
//!   (2026-12-19, run20) the output's build (1.9 s, then 0.7 s to start) began at the first picture,
//!   with 17 to 25 pictures still queued in front of the decoder: it then took 26.6 ms a picture
//!   (15 before), pictures waited 125 ms at the sink and 5 were dropped. The build now also waits
//!   until the fed-and-not-decoded count (`livi_video_player::start_queued`) stays at most
//!   `LIVI_AUDIO_SETTLE_QUEUED` (default 2) for `LIVI_AUDIO_SETTLE_QUIET_MS` (default 300), and in
//!   any case ends `LIVI_AUDIO_SETTLE_MAX_MS` (default 2500; 1000 in the P2000 build, `arkfb-sink`,
//!   the value its car tests ran with) after the first picture.
//!   `LIVI_AUDIO_SETTLE=0` turns this off. The stream is answered at once and its packets are held
//!   meanwhile (`late::Hold`, extended by the cap);
//! * not before the audio server: the same output started before pipewire-pulse was up. Every
//!   output waits for the pulse socket, up to `LIVI_AUDIO_PULSE_WAIT_MS` (default 5000, 0: off);
//! * a media output that fails is tried again once, 500 ms later (`LIVI_AUDIO_BUILD_TRIES`).
//!
//! The first picture is the video player's count of first decoded pictures
//! (`livi_video_player::first_pictures`), kept with or without its start trace.
//!
//! The same gate holds back the audio part of the host's plugin preload while a video stream
//! starts (`preload`).
//!
//! And it spaces the low-latency and microphone prewarms out of a video's start
//! ([`wait_for_calm`]): on the car (run16) the screen's decoder p95 rose from 27 to 64 and 128 ms
//! in the windows they ran in. Each one waits until no video is starting and its first picture
//! is `LIVI_AUDIO_PREWARM_CALM_MS` old (default 3000), and the next one `LIVI_AUDIO_PREWARM_GAP_MS`
//! after the last (default 2000). The player gives no steadier "calm" signal than its first
//! picture: no decoder queue level reaches the host.

use std::path::{Path, PathBuf};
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

/// What the start settle reads of the video player: when the latest first picture came and how
/// many pictures are queued (fed, not decoded).
#[derive(Clone, Copy)]
pub struct Probe {
    pub first_at: fn() -> Option<Instant>,
    pub queued: fn() -> usize,
}

pub const PLAYER: Probe = Probe {
    first_at: livi_video_player::first_picture_at,
    queued: livi_video_player::start_queued,
};

/// The start settle's limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settle {
    pub on: bool,
    /// Ends this long after the first picture whatever the queue does.
    pub max: Duration,
    /// At most this many pictures queued counts as drained.
    pub queued: usize,
    /// Drained for this long ends the wait.
    pub quiet: Duration,
}

/// OpenP2000: the settle cap. The P2000 build (`arkfb-sink`) uses the 1000 ms its car tests ran
/// with (speedtest13 on; the 2500 ms cap was reached in speedtest12 and not needed); elsewhere
/// it stays 2500 ms.
const SETTLE_MAX: Duration = if cfg!(feature = "arkfb-sink") {
    Duration::from_millis(1000)
} else {
    Duration::from_millis(2500)
};

impl Settle {
    pub const DEFAULT: Self = Self {
        on: true,
        max: SETTLE_MAX,
        queued: 2,
        quiet: Duration::from_millis(300),
    };

    pub fn from_env() -> Self {
        Self::from_vars(|n| std::env::var(n).ok())
    }

    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Self {
        let d = Self::DEFAULT;
        let num = |n: &str| var(n).and_then(|v| v.trim().parse::<u64>().ok());
        Self {
            on: var("LIVI_AUDIO_SETTLE").is_none_or(|v| v.trim() != "0"),
            max: num("LIVI_AUDIO_SETTLE_MAX_MS").map_or(d.max, Duration::from_millis),
            queued: num("LIVI_AUDIO_SETTLE_QUEUED").map_or(d.queued, |n| n as usize),
            quiet: num("LIVI_AUDIO_SETTLE_QUIET_MS").map_or(d.quiet, Duration::from_millis),
        }
    }

    /// What the cap adds to a media stream's packet hold (zero when off).
    pub fn extra_hold(&self) -> Duration {
        if self.on { self.max } else { Duration::ZERO }
    }
}

/// How far a video's start is: after its first picture, until its queue drained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settling {
    /// No first picture within the cap: nothing to wait for.
    No,
    /// The first picture came this long ago, `queued` pictures are queued.
    Waiting { since: Duration, queued: usize },
    /// Drained: queue at most `Settle::queued` for `Settle::quiet`.
    Drained,
    /// The cap after the first picture passed.
    Capped,
}

/// Watches one start settle; `quiet_since` is when the queue first stayed at or under the limit
/// after it had been over it (a queue that was never over it is drained at once).
#[derive(Default)]
pub struct SettleWatch {
    quiet_since: Option<Instant>,
    /// The queue was above the limit at some look of this watch. A start that never queued
    /// pictures has nothing to drain: the build is not held for a calm it already has.
    queued_seen: bool,
}

impl SettleWatch {
    pub fn look(&mut self, now: Instant, cfg: &Settle, probe: &Probe) -> Settling {
        let Some(first) = (probe.first_at)() else {
            return Settling::No;
        };
        let since = now.saturating_duration_since(first);
        if !cfg.on || since >= cfg.max {
            return if cfg.on && since < START_STALE {
                Settling::Capped
            } else {
                Settling::No
            };
        }
        let queued = (probe.queued)();
        if queued > cfg.queued {
            self.quiet_since = None;
            self.queued_seen = true;
            return Settling::Waiting { since, queued };
        }
        if !self.queued_seen {
            return Settling::Drained;
        }
        let quiet = *self.quiet_since.get_or_insert(now);
        if now.saturating_duration_since(quiet) >= cfg.quiet {
            Settling::Drained
        } else {
            Settling::Waiting { since, queued }
        }
    }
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
    /// ended the wait and how long it took (`None` when nothing was starting). A video start
    /// that ends while another reader of the gate took its first picture counts as the first
    /// picture.
    pub fn defer(&self, deadline: Duration) -> Option<(&'static str, Duration)> {
        let asked = Instant::now();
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

/// On an output's thread after [`defer_for_video`]: a media output waits while the start's queue
/// drains ([`Settle`]). One line when it began to wait, one when it ended with the reason.
pub fn defer_for_settle(label: &str, realtime: bool) {
    let cfg = Settle::from_env();
    if realtime || !cfg.on || ms_env("LIVI_AUDIO_DEFER_MS", DEFER).is_zero() {
        return;
    }
    settle_on(label, &cfg, &PLAYER, POLL, |l| eprintln!("{l}"));
}

/// The wait itself; `say` takes the log lines. Returns how long it waited (`None`: not at all).
pub fn settle_on(
    label: &str,
    cfg: &Settle,
    probe: &Probe,
    poll: Duration,
    say: impl Fn(&str),
) -> Option<Duration> {
    let asked = Instant::now();
    let mut watch = SettleWatch::default();
    let mut began = false;
    loop {
        let now = Instant::now();
        let waited = now.saturating_duration_since(asked);
        let (why, again) = match watch.look(now, cfg, probe) {
            Settling::Waiting { since, queued } => {
                if !began {
                    began = true;
                    say(&format!(
                        "[cp_audio:{label}] output build deferred: the video start is in progress, its first picture came {} ms ago and {queued} pictures are queued; waits for the queue to drain, up to {} ms after the first picture (uptime {})",
                        since.as_millis(),
                        cfg.max.as_millis(),
                        crate::startlog::uptime()
                    ));
                }
                ("", true)
            }
            Settling::Drained => ("the start's queue drained", false),
            Settling::Capped => ("the cap after the first picture", false),
            Settling::No => ("no video start in progress", false),
        };
        if again {
            std::thread::sleep(poll);
            continue;
        }
        if !began {
            return None;
        }
        say(&format!(
            "[cp_audio:{label}] output build starts after {} ms: {why} (uptime {})",
            waited.as_millis(),
            crate::startlog::uptime()
        ));
        return Some(waited);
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
            // another output's deferral may read it first and end the start
            gate.state(Instant::now());
        });
        let (why, _) = gate.defer(Duration::from_secs(5)).unwrap();
        other.join().unwrap();
        assert_eq!(why, "first picture decoded");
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

    // OpenP2000: the start settle. Each test has its own player state (fn pointers need statics).
    macro_rules! player {
        ($first:ident, $queued:ident, $probe:ident) => {
            static $first: Mutex<Option<Instant>> = Mutex::new(None);
            static $queued: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            const $probe: Probe = Probe {
                first_at: || *$first.lock().unwrap(),
                queued: || $queued.load(Ordering::Relaxed),
            };
        };
    }

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn run20_the_first_picture_with_a_queue_is_not_the_end_of_the_start() {
        // run20: first picture at 21.49, 17 to 25 pictures queued for the first 1.3 s
        player!(FIRST, QUEUED, PROBE);
        let t = Instant::now();
        *FIRST.lock().unwrap() = Some(t);
        QUEUED.store(17, Ordering::Relaxed);
        let cfg = CAP_2500;
        let mut w = SettleWatch::default();
        assert!(matches!(
            w.look(t, &cfg, &PROBE),
            Settling::Waiting { queued: 17, .. }
        ));
        QUEUED.store(25, Ordering::Relaxed);
        assert!(matches!(
            w.look(t + MS(900), &cfg, &PROBE),
            Settling::Waiting { .. }
        ));
        // drained at 1.3 s: the build still waits for 300 ms of calm
        QUEUED.store(1, Ordering::Relaxed);
        assert!(matches!(
            w.look(t + MS(1300), &cfg, &PROBE),
            Settling::Waiting { .. }
        ));
        assert!(matches!(
            w.look(t + MS(1500), &cfg, &PROBE),
            Settling::Waiting { .. }
        ));
        assert_eq!(w.look(t + MS(1600), &cfg, &PROBE), Settling::Drained);
    }

    #[test]
    fn a_queue_that_refills_starts_the_calm_again() {
        player!(FIRST, QUEUED, PROBE);
        let t = Instant::now();
        *FIRST.lock().unwrap() = Some(t);
        let cfg = Settle::DEFAULT;
        let mut w = SettleWatch::default();
        QUEUED.store(0, Ordering::Relaxed);
        assert!(matches!(
            w.look(t + MS(100), &cfg, &PROBE),
            Settling::Drained
        ));
        QUEUED.store(9, Ordering::Relaxed);
        assert!(matches!(
            w.look(t + MS(300), &cfg, &PROBE),
            Settling::Waiting { queued: 9, .. }
        ));
        QUEUED.store(0, Ordering::Relaxed);
        assert!(matches!(
            w.look(t + MS(500), &cfg, &PROBE),
            Settling::Waiting { .. }
        ));
        assert!(matches!(
            w.look(t + MS(700), &cfg, &PROBE),
            Settling::Waiting { .. }
        ));
        assert_eq!(w.look(t + MS(800), &cfg, &PROBE), Settling::Drained);
    }

    #[test]
    fn a_start_that_never_queued_is_not_waited_for() {
        player!(FIRST, QUEUED, PROBE);
        let t = Instant::now();
        *FIRST.lock().unwrap() = Some(t);
        QUEUED.store(2, Ordering::Relaxed);
        // at the limit is not over it: drained at the first look, no quiet period
        assert_eq!(
            SettleWatch::default().look(t, &Settle::DEFAULT, &PROBE),
            Settling::Drained
        );
        assert!(
            !matches!(
                SettleWatch::default().look(t, &Settle::DEFAULT, &PROBE),
                Settling::Waiting { .. }
            ),
            "the start is over"
        );
        let lines = std::sync::Mutex::new(Vec::new());
        let began = Instant::now();
        let r = settle_on("AacLc", &Settle::DEFAULT, &PROBE, MS(5), |l| {
            lines.lock().unwrap().push(l.to_owned())
        });
        assert_eq!(r, None, "no wait");
        assert!(began.elapsed() < MS(100));
        assert!(lines.into_inner().unwrap().is_empty(), "and nothing said");
    }

    #[test]
    fn a_queue_that_never_drains_adds_nothing_after_the_cap() {
        player!(FIRST, QUEUED, PROBE);
        // the first picture came 700 ms ago, the cap is 1000 ms after it
        *FIRST.lock().unwrap() = Some(Instant::now() - MS(700));
        QUEUED.store(59, Ordering::Relaxed);
        let cfg = Settle { max: MS(1000), ..Settle::DEFAULT };
        let lines = std::sync::Mutex::new(Vec::new());
        let waited = settle_on("AacLc", &cfg, &PROBE, MS(5), |l| {
            lines.lock().unwrap().push(l.to_owned())
        })
        .expect("it waited");
        // about the 300 ms that are left of the cap, not the cap again
        assert!(waited >= MS(250) && waited < MS(450), "{waited:?}");
        let lines = lines.into_inner().unwrap();
        assert!(lines[1].contains("the cap after the first picture"), "{lines:?}");
        // a first picture older than the cap: not waited for at all
        *FIRST.lock().unwrap() = Some(Instant::now() - MS(1200));
        assert_eq!(settle_on("AacLc", &cfg, &PROBE, MS(5), |_| {}), None);
    }

    #[test]
    fn the_cap_ends_the_wait_whatever_the_queue_does() {
        player!(FIRST, QUEUED, PROBE);
        let t = Instant::now();
        *FIRST.lock().unwrap() = Some(t);
        QUEUED.store(40, Ordering::Relaxed);
        let cfg = CAP_2500;
        let mut w = SettleWatch::default();
        assert!(matches!(
            w.look(t + MS(2499), &cfg, &PROBE),
            Settling::Waiting { .. }
        ));
        assert_eq!(w.look(t + MS(2500), &cfg, &PROBE), Settling::Capped);
    }

    #[test]
    fn no_first_picture_or_an_old_one_waits_for_nothing() {
        player!(FIRST, QUEUED, PROBE);
        let t = Instant::now();
        let cfg = CAP_2500;
        QUEUED.store(40, Ordering::Relaxed);
        assert_eq!(SettleWatch::default().look(t, &cfg, &PROBE), Settling::No);
        *FIRST.lock().unwrap() = Some(t);
        // a calm stream a minute later: a later media ask is not delayed
        assert_eq!(
            SettleWatch::default().look(t + Duration::from_secs(60), &cfg, &PROBE),
            Settling::No
        );
        // off
        let off = Settle { on: false, ..cfg };
        assert_eq!(SettleWatch::default().look(t, &off, &PROBE), Settling::No);
        assert_eq!(off.extra_hold(), Duration::ZERO);
        assert_eq!(cfg.extra_hold(), MS(2500));
    }

    #[test]
    fn the_settle_wait_logs_when_deferred_and_when_it_starts_with_the_reason() {
        player!(FIRST, QUEUED, PROBE);
        *FIRST.lock().unwrap() = Some(Instant::now());
        QUEUED.store(12, Ordering::Relaxed);
        let cfg = Settle {
            quiet: MS(30),
            max: MS(5000),
            ..Settle::DEFAULT
        };
        let lines = std::sync::Mutex::new(Vec::new());
        let drain = std::thread::spawn(|| {
            std::thread::sleep(MS(80));
            QUEUED.store(0, Ordering::Relaxed);
        });
        let waited = settle_on("AacLc", &cfg, &PROBE, MS(5), |l| {
            lines.lock().unwrap().push(l.to_owned())
        })
        .expect("it waited");
        drain.join().unwrap();
        assert!(
            waited >= MS(80) && waited < Duration::from_secs(3),
            "{waited:?}"
        );
        let lines = lines.into_inner().unwrap();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].contains("output build deferred")
                && lines[0].contains("12 pictures are queued")
        );
        assert!(
            lines[1].contains("output build starts after")
                && lines[1].contains("the start's queue drained")
        );
        // the cap's reason
        QUEUED.store(50, Ordering::Relaxed);
        *FIRST.lock().unwrap() = Some(Instant::now());
        let cfg = Settle { max: MS(60), ..cfg };
        let lines = std::sync::Mutex::new(Vec::new());
        settle_on("AacLc", &cfg, &PROBE, MS(5), |l| {
            lines.lock().unwrap().push(l.to_owned())
        });
        assert!(lines.into_inner().unwrap()[1].contains("the cap after the first picture"));
    }

    #[test]
    fn a_calm_start_is_not_waited_for() {
        player!(FIRST, QUEUED, PROBE);
        *FIRST.lock().unwrap() = None;
        let lines = std::sync::Mutex::new(Vec::new());
        let r = settle_on("AacLc", &Settle::DEFAULT, &PROBE, MS(5), |l| {
            lines.lock().unwrap().push(l.to_owned())
        });
        assert_eq!(r, None);
        assert!(lines.into_inner().unwrap().is_empty());
    }

    /// The cap the tests above were written for (the default outside the P2000 build).
    const CAP_2500: Settle = Settle {
        max: Duration::from_millis(2500),
        ..Settle::DEFAULT
    };

    #[test]
    fn the_p2000_build_caps_the_settle_at_1000_ms() {
        let want = if cfg!(feature = "arkfb-sink") { 1000 } else { 2500 };
        assert_eq!(Settle::DEFAULT.max, MS(want));
        assert_eq!(Settle::from_vars(|_| None).extra_hold(), MS(want));
    }

    #[test]
    fn the_settle_switches() {
        assert_eq!(Settle::from_vars(|_| None), Settle::DEFAULT);
        let c = Settle::from_vars(|n| match n {
            "LIVI_AUDIO_SETTLE" => Some("0".into()),
            "LIVI_AUDIO_SETTLE_MAX_MS" => Some(" 1000 ".into()),
            "LIVI_AUDIO_SETTLE_QUEUED" => Some("5".into()),
            "LIVI_AUDIO_SETTLE_QUIET_MS" => Some("x".into()),
            _ => None,
        });
        assert!(!c.on);
        assert_eq!(
            (c.max, c.queued, c.quiet),
            (MS(1000), 5, Settle::DEFAULT.quiet)
        );
    }

    #[test]
    fn a_realtime_stream_is_never_settled() {
        // returns at once, before reading any state
        let t = Instant::now();
        defer_for_settle("Opus", true);
        assert!(t.elapsed() < MS(100));
    }
}
