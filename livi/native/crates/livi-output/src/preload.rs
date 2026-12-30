// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: when the audio part of the host's plugin preload loads its next element
//! (`livi_video_player::prepare_with`). GStreamer loads plugins one at a time under its own
//! lock, and a load cannot be paused once begun. On the car (2026-12-19, run17) the preload ran
//! at nice 10 with the AAC decoder first: that one load (`avdec_aac`) took 4040 ms through the
//! whole screen start (SETUP to keyframe 1.06 s, 0.41 s the run before), and the first media
//! output's build took 6841 ms (143 ms preloaded): it waited for the plugin lock behind the
//! low-priority preload. So, before each audio element:
//!
//! * an audio output's build (any kind) runs first: the preload waits until no build runs
//!   ([`building`]), so a build waits at most for the one load in flight. A preload thread at a
//!   lower priority is raised back to nice 0 when a build begins;
//! * a starting video goes first (the audio gate's start mark), up to
//!   `LIVI_GST_PREPARE_YIELD_MS` (default 3000, 0: off);
//! * the AAC decoder, the one heavy load, comes last and waits until the video is calm (its
//!   first picture `LIVI_GST_PREPARE_AAC_CALM_MS` old, default 2000), at most
//!   `LIVI_GST_PREPARE_AAC_HOLD_MS` (default 15000, 0: no hold). A media output asked for
//!   meanwhile ([`aac_asked`]) releases it at once, even while the video starts: that output
//!   needs it, and loading it from the ask keeps the media audio as early as when it was
//!   preloaded before the screen (speedtest8).
//!
//! The thread runs at `LIVI_GST_PREPARE_NICE` (default 0 again: nice 10 starved it).

use crate::audio_gate::{self, Video};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How long a load waits for a starting video at most (`LIVI_GST_PREPARE_YIELD_MS`).
pub const YIELD: Duration = Duration::from_millis(3000);

/// How old the first picture is before the AAC decoder loads (`LIVI_GST_PREPARE_AAC_CALM_MS`).
pub const AAC_CALM: Duration = Duration::from_millis(2000);

/// How long the AAC decoder is held back at most (`LIVI_GST_PREPARE_AAC_HOLD_MS`, 0: not held).
pub const AAC_HOLD: Duration = Duration::from_millis(15000);

/// A build that runs longer than this ends the preload: the build loads what it needs.
pub const BUILD_WAIT: Duration = Duration::from_secs(10);

const POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub yield_max: Duration,
    pub aac_calm: Duration,
    pub aac_hold: Duration,
}

impl Limits {
    pub fn from_env() -> Self {
        let ms = |name, default: Duration| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map_or(default, Duration::from_millis)
        };
        Self {
            yield_max: ms("LIVI_GST_PREPARE_YIELD_MS", YIELD),
            aac_calm: ms("LIVI_GST_PREPARE_AAC_CALM_MS", AAC_CALM),
            aac_hold: ms("LIVI_GST_PREPARE_AAC_HOLD_MS", AAC_HOLD),
        }
    }
}

/// What the preload sees before a load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub video: Video,
    /// How long ago the latest first picture was seen, `None`: none yet.
    pub since_picture: Option<Duration>,
    /// An audio output is being built.
    pub building: bool,
    /// A media (AAC) output was asked for.
    pub aac_asked: bool,
    /// An audio output was asked for and is not built yet (waits for the video start or the
    /// audio server, or builds).
    pub deferred: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Load now; why, for the line after a pause.
    Load(&'static str),
    Wait(&'static str),
    /// Load nothing more.
    Stop(&'static str),
}

/// The decision before one load; `waited` is how long this element has waited so far.
pub fn step(heavy: bool, seen: Seen, waited: Duration, limits: Limits) -> Step {
    if seen.building {
        if waited >= BUILD_WAIT {
            return Step::Stop("an audio output's build runs longer than 10 s");
        }
        return Step::Wait("an audio output is being built");
    }
    // the output's own build loads the decoder once the start has settled: not before
    if seen.deferred {
        return Step::Wait("an audio output's build is pending");
    }
    if heavy && seen.aac_asked {
        return Step::Load("a media audio output asks for it");
    }
    let starting = matches!(seen.video, Video::Starting(_));
    if starting && !limits.yield_max.is_zero() && waited < limits.yield_max {
        return Step::Wait("a video stream starts");
    }
    if heavy && !limits.aac_hold.is_zero() {
        let calm = !starting && seen.since_picture.is_some_and(|ago| ago >= limits.aac_calm);
        if calm {
            return Step::Load("the video is calm");
        }
        if waited < limits.aac_hold {
            return Step::Wait("the AAC decoder waits for a calm video");
        }
        return Step::Load("the AAC decoder's hold ended");
    }
    if starting {
        return Step::Load("deadline");
    }
    Step::Load("nothing holds it back")
}

/// The host's preload state, shared by the preload thread and the outputs' threads.
pub struct State {
    building: AtomicU32,
    aac_asked: AtomicBool,
    /// Outputs asked for whose build is not over.
    deferred: AtomicU32,
    /// The preload thread's id while it runs at a lower priority, else 0.
    lowered: AtomicI32,
}

impl State {
    pub const fn new() -> Self {
        Self {
            building: AtomicU32::new(0),
            aac_asked: AtomicBool::new(false),
            deferred: AtomicU32::new(0),
            lowered: AtomicI32::new(0),
        }
    }

    pub fn seen(&self, gate: &audio_gate::VideoGate, now: Instant) -> Seen {
        let video = gate.state(now);
        Seen {
            video,
            since_picture: gate.since_picture(now),
            building: self.building.load(Ordering::Acquire) > 0,
            aac_asked: self.aac_asked.load(Ordering::Acquire),
            deferred: self.deferred.load(Ordering::Acquire) > 0,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

fn state() -> &'static State {
    static STATE: State = State::new();
    &STATE
}

/// An audio output's build runs while this is held: the preload loads nothing new meanwhile.
pub struct Building(&'static State);

impl Drop for Building {
    fn drop(&mut self) {
        self.0.building.fetch_sub(1, Ordering::AcqRel);
    }
}

/// On an output's thread around its build and start.
pub fn building(label: &str) -> Building {
    building_on(state(), label)
}

fn building_on(s: &'static State, label: &str) -> Building {
    s.building.fetch_add(1, Ordering::AcqRel);
    let tid = s.lowered.swap(0, Ordering::AcqRel);
    if tid != 0 {
        let ok = set_priority(tid, 0);
        eprintln!(
            "[gst_video] preload thread back to nice 0 for the {label} output's build: {} (uptime {})",
            if ok { "done" } else { "not allowed" },
            crate::startlog::uptime_precise()
        );
    }
    Building(s)
}

/// An audio output is asked for and not built yet while this is held, from its ask until its
/// build (and a second try) is over: the preload loads nothing meanwhile (its AAC release by
/// [`aac_asked`] then comes after the build, not before). It covers the gaps between the
/// output's waits (the video start, the audio server) and its [`Building`] hold.
pub struct Deferred(&'static State);

impl Drop for Deferred {
    fn drop(&mut self) {
        self.0.deferred.fetch_sub(1, Ordering::AcqRel);
    }
}

/// On the command loop at an output's ask: held until its build is over.
pub fn deferred() -> Deferred {
    let s = state();
    s.deferred.fetch_add(1, Ordering::AcqRel);
    Deferred(s)
}

/// A media (AAC) output was asked for: the preload loads the AAC decoder now.
pub fn aac_asked() {
    state().aac_asked.store(true, Ordering::Release);
}

/// On the preload's thread before it loads an audio element: waits as [`step`] says. One line
/// when it paused (and when the reason changed), one when it resumed or stopped; silent when
/// nothing holds it back. `false`: load nothing more.
pub fn before(element: &str, heavy: bool) -> bool {
    before_on(
        state(),
        audio_gate::video(),
        element,
        heavy,
        Limits::from_env(),
        POLL,
    )
}

fn before_on(
    s: &State,
    gate: &audio_gate::VideoGate,
    element: &str,
    heavy: bool,
    limits: Limits,
    poll: Duration,
) -> bool {
    let asked = Instant::now();
    let mut paused: Option<&'static str> = None;
    loop {
        let now = Instant::now();
        let waited = now.saturating_duration_since(asked);
        match step(heavy, s.seen(gate, now), waited, limits) {
            Step::Load(why) => {
                if let Some(held) = paused {
                    eprintln!(
                        "[gst_video] preload resumes before {element} after {} ms: {why}; it was paused for: {held} (uptime {})",
                        waited.as_millis(),
                        crate::startlog::uptime_precise()
                    );
                }
                return true;
            }
            Step::Stop(why) => {
                eprintln!(
                    "[gst_video] preload stops before {element} after {} ms: {why} (uptime {})",
                    waited.as_millis(),
                    crate::startlog::uptime_precise()
                );
                return false;
            }
            Step::Wait(why) => {
                if paused != Some(why) {
                    eprintln!(
                        "[gst_video] preload paused before {element}: {why} (uptime {})",
                        crate::startlog::uptime_precise()
                    );
                    paused = Some(why);
                }
                std::thread::sleep(poll);
            }
        }
    }
}

/// The preload thread's nice value (`LIVI_GST_PREPARE_NICE`, default 0: unchanged).
pub const NICE: i32 = 0;

pub fn nice(wanted: Option<&str>) -> i32 {
    wanted
        .and_then(|v| v.trim().parse::<i32>().ok())
        .map_or(NICE, |n| n.clamp(0, 19))
}

/// Lowers the calling (preload) thread to `nice` (Linux; elsewhere nothing) and notes it, so a
/// build raises it back. Whether it took.
pub fn lower_this_thread(nice: i32) -> bool {
    if nice <= 0 {
        return false;
    }
    let Some(tid) = this_thread() else {
        return false;
    };
    if !set_priority(tid, nice) {
        return false;
    }
    state().lowered.store(tid, Ordering::Release);
    true
}

/// The preload thread ends: nothing to raise any more.
pub fn preload_done() {
    state().lowered.store(0, Ordering::Release);
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn this_thread() -> Option<i32> {
    // SAFETY: gettid has no preconditions.
    Some(unsafe { libc::gettid() })
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn this_thread() -> Option<i32> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_priority(tid: i32, nice: i32) -> bool {
    // SAFETY: setpriority only changes the named thread of this process.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, nice) == 0 }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn set_priority(_tid: i32, _nice: i32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_gate::VideoGate;
    use std::sync::atomic::AtomicU64;

    const LIMITS: Limits = Limits {
        yield_max: YIELD,
        aac_calm: AAC_CALM,
        aac_hold: AAC_HOLD,
    };

    fn seen(video: Video, since_picture: Option<u64>) -> Seen {
        Seen {
            video,
            since_picture: since_picture.map(Duration::from_millis),
            building: false,
            aac_asked: false,
            deferred: false,
        }
    }

    const ZERO: Duration = Duration::ZERO;
    const START: Video = Video::Starting(Duration::from_millis(100));

    #[test]
    fn small_elements_load_unless_a_video_starts() {
        assert_eq!(
            step(false, seen(Video::Idle, None), ZERO, LIMITS),
            Step::Load("nothing holds it back")
        );
        assert_eq!(
            step(false, seen(START, None), ZERO, LIMITS),
            Step::Wait("a video stream starts")
        );
        assert_eq!(
            step(false, seen(START, None), YIELD, LIMITS),
            Step::Load("deadline")
        );
        let off = Limits {
            yield_max: ZERO,
            ..LIMITS
        };
        assert!(matches!(
            step(false, seen(START, None), ZERO, off),
            Step::Load(_)
        ));
    }

    #[test]
    fn the_aac_decoder_waits_for_a_calm_video() {
        // no picture yet, nothing starting: held (the screen usually starts within seconds)
        assert_eq!(
            step(true, seen(Video::Idle, None), ZERO, LIMITS),
            Step::Wait("the AAC decoder waits for a calm video")
        );
        // starting: the video goes first
        assert_eq!(
            step(true, seen(START, None), ZERO, LIMITS),
            Step::Wait("a video stream starts")
        );
        // past the yield deadline but still starting: still held
        assert_eq!(
            step(true, seen(START, None), YIELD, LIMITS),
            Step::Wait("the AAC decoder waits for a calm video")
        );
        // first picture, too recent
        assert_eq!(
            step(true, seen(Video::Shown, Some(500)), ZERO, LIMITS),
            Step::Wait("the AAC decoder waits for a calm video")
        );
        // calm
        assert_eq!(
            step(true, seen(Video::Idle, Some(2000)), ZERO, LIMITS),
            Step::Load("the video is calm")
        );
        // no video at all: loads when the hold ends
        assert_eq!(
            step(true, seen(Video::Idle, None), AAC_HOLD, LIMITS),
            Step::Load("the AAC decoder's hold ended")
        );
        // hold off: like the others
        let off = Limits {
            aac_hold: ZERO,
            ..LIMITS
        };
        assert!(matches!(
            step(true, seen(Video::Idle, None), ZERO, off),
            Step::Load(_)
        ));
    }

    #[test]
    fn a_media_ask_releases_the_aac_decoder_even_during_a_video_start() {
        let mut s = seen(START, None);
        s.aac_asked = true;
        assert_eq!(
            step(true, s, ZERO, LIMITS),
            Step::Load("a media audio output asks for it")
        );
        // but small elements still yield to the video
        assert_eq!(
            step(false, s, ZERO, LIMITS),
            Step::Wait("a video stream starts")
        );
    }

    #[test]
    fn a_build_goes_first_and_a_long_one_ends_the_preload() {
        let mut s = seen(Video::Idle, Some(5000));
        s.building = true;
        s.aac_asked = true;
        for heavy in [false, true] {
            assert_eq!(
                step(heavy, s, ZERO, LIMITS),
                Step::Wait("an audio output is being built")
            );
            assert!(matches!(step(heavy, s, BUILD_WAIT, LIMITS), Step::Stop(_)));
        }
    }

    #[test]
    fn the_preload_runs_through_without_anything_in_the_way() {
        static S: State = State::new();
        let gate = VideoGate::new(|| 0);
        let started = Instant::now();
        assert!(before_on(&S, &gate, "opusdec", false, LIMITS, POLL));
        assert!(started.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn a_build_holds_the_preload_until_it_ends() {
        static S: State = State::new();
        let gate = VideoGate::new(|| 0);
        let guard = building_on(&S, "t");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(guard);
        });
        let started = Instant::now();
        assert!(before_on(
            &S,
            &gate,
            "pulsesink",
            false,
            LIMITS,
            Duration::from_millis(5)
        ));
        release.join().unwrap();
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(50), "{took:?}");
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn a_media_ask_ends_the_aac_hold() {
        static S: State = State::new();
        static N: AtomicU64 = AtomicU64::new(0);
        let gate: &'static VideoGate =
            Box::leak(Box::new(VideoGate::new(|| N.load(Ordering::Relaxed))));
        gate.starting(Instant::now());
        let ask = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            S.aac_asked.store(true, Ordering::Release);
        });
        let started = Instant::now();
        assert!(before_on(
            &S,
            gate,
            "avdec_aac",
            true,
            LIMITS,
            Duration::from_millis(5)
        ));
        ask.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_build_raises_a_lowered_preload_thread() {
        static S: State = State::new();
        // a made-up thread id is taken off at the first build, raised or not
        S.lowered.store(i32::MAX, Ordering::Release);
        let guard = building_on(&S, "t");
        assert_eq!(S.lowered.load(Ordering::Acquire), 0);
        assert_eq!(S.building.load(Ordering::Acquire), 1);
        drop(guard);
        assert_eq!(S.building.load(Ordering::Acquire), 0);
    }

    #[test]
    fn the_nice_switch() {
        assert_eq!(nice(None), 0);
        assert_eq!(nice(Some("0")), 0);
        assert_eq!(nice(Some(" 5 ")), 5);
        assert_eq!(nice(Some("40")), 19);
        assert_eq!(nice(Some("-5")), 0);
        assert_eq!(nice(Some("x")), 0);
        assert!(!lower_this_thread(0));
    }

    #[test]
    fn a_deferred_media_build_holds_the_preload_even_with_the_ask() {
        // the ask's release of the AAC decoder comes with the build, after the start settled
        let mut s = seen(START, None);
        s.aac_asked = true;
        s.deferred = true;
        assert_eq!(
            step(true, s, ZERO, LIMITS),
            Step::Wait("an audio output's build is pending")
        );
        s.deferred = false;
        assert_eq!(
            step(true, s, ZERO, LIMITS),
            Step::Load("a media audio output asks for it")
        );
    }

    #[test]
    fn the_deferred_guard_counts() {
        static S: State = State::new();
        let g = &S;
        g.deferred.fetch_add(1, Ordering::AcqRel);
        let d = Deferred(g);
        assert!(
            S.seen(&audio_gate::VideoGate::new(|| 0), Instant::now())
                .deferred
        );
        drop(d);
        assert!(
            !S.seen(&audio_gate::VideoGate::new(|| 0), Instant::now())
                .deferred
        );
    }

    #[test]
    fn the_preload_stays_paused_from_the_ask_to_the_end_of_the_build_with_no_gap() {
        // run24: the settle ended and the audio server was waited for before the build's own
        // hold began; the preload resumed in that gap and loaded beside the build.
        static S: State = State::new();
        static DONE: AtomicBool = AtomicBool::new(false);
        let gate = VideoGate::new(|| 0);
        S.deferred.fetch_add(1, Ordering::AcqRel);
        let pending = Deferred(&S);
        let output = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40)); // the settle, then the pulse wait
            {
                let _building = building_on(&S, "t");
                std::thread::sleep(Duration::from_millis(40)); // the build
            }
            // between the build and the end of the output's work: still held
            std::thread::sleep(Duration::from_millis(30));
            DONE.store(true, Ordering::Release);
            drop(pending);
        });
        assert!(before_on(
            &S,
            &gate,
            "avdec_aac",
            true,
            LIMITS,
            Duration::from_millis(2)
        ));
        assert!(
            DONE.load(Ordering::Acquire),
            "the preload went on before the output was built"
        );
        output.join().unwrap();
    }
}
