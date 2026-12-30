// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: skipping the backlog a stream builds up while its pipeline starts, or later when the
//! decoder falls behind the phone.
//!
//! On the car (2026-12-19, run17) 74 pictures queued in front of the decoder while the host
//! built and started the screen's pipeline (33 in run16), and the decoder only just outran
//! their arrival: the picture ran up to 1.7 s behind for several seconds (first window decoder
//! p50 1774 ms). All of them hang off one keyframe, so none can be dropped on its own.
//!
//! After the first picture, when at least `LIVI_VIDEO_CATCHUP_QUEUED` pictures (default 15) are
//! queued (fed and not decoded yet) and the oldest of them went in at least
//! `LIVI_VIDEO_CATCHUP_LATE_MS` (default 250) ago, for `LIVI_VIDEO_CATCHUP_PERSIST_MS` (default
//! 500), the player asks for a fresh keyframe (the host passes it to core, core to the phone).
//! Only a queue counts: on a still screen the phone sends no pictures, and the one picture the
//! pipeline holds until the next one comes looks late without anything being behind it (car,
//! 2026-12-19, run18: an ask at `1 queued, 892 ms behind` from an 871 ms gap in the phone's
//! input). Meanwhile everything goes on as before. When a keyframe comes, the player flushes
//! what is queued and goes on from it: it only ever resumes at a keyframe, and the screen keeps
//! the last picture until the new one is decoded. Asks are [`GAP`] apart at least, and given up when no keyframe comes within [`KEYFRAME_WAIT`]: on a timer, on the next
//! picture, and at a keyframe that comes later than that (fed as usual, nothing flushed).
//! `LIVI_VIDEO_CATCHUP=0` turns it off.
//!
//! It asks only for a queue that is not draining, and not in the stream's first
//! `LIVI_VIDEO_CATCHUP_SETTLE_MS` (default 5000) after its first picture. On the car (2026-12-19,
//! run19) it asked for 17 queued, the oldest 296 ms, while the queue was already falling (23 to
//! 9 in a second): by the time a keyframe could come there was nothing left to skip, and the
//! ask went round the phone for 6 s for nothing. A queue counts as draining when it fell by at
//! least [`DRAIN_MIN`] pictures and a tenth over the persist window (the window then starts
//! again from the new depth).
//!
//! It watches the whole session. It used to ask once per stream start and never again: on the car
//! (2026-12-23, run35) the one ask went at 40.6 s of uptime, and the two windows after it ran at a
//! decoder p50 of 512 ms (1646 ms at most) with nothing left to skip them; a call, which leaves the
//! decoder little of the core, would run further behind for as long as it lasts. An ask that
//! skipped nothing (no keyframe in time, or the queue gone meanwhile) doubles the gap to the next
//! one, up to [`GAP_MAX`]; a skip sets it back to [`GAP`]. A keyframe nobody waits for any more (it
//! came after [`KEYFRAME_WAIT`], or the phone sent it on its own) is used the same way while the
//! video is behind by both thresholds. `LIVI_VIDEO_CATCHUP_REARM=0` asks once per stream start.
//!
//! The defaults, from the car (2026-12-19): run17 had 74 queued at the start and the decoder only
//! just outran their arrival (first window decoder p50 1774 ms); run18 had at most about 3 queued
//! and the steady state of both runs holds at most 6 (`heldmax`). 15 is well above the steady
//! state and well below a real start backlog (15 pictures are 0.25 to 0.5 s of video).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Asks at most this often, across stream starts.
pub const GAP: Duration = Duration::from_secs(10);

/// The gap grows to this at most while asks skip nothing.
pub const GAP_MAX: Duration = Duration::from_secs(60);

/// No keyframe this long after the ask: given up (nothing skipped).
pub const KEYFRAME_WAIT: Duration = Duration::from_secs(3);

/// Fewer queued pictures than this when the keyframe comes: nothing worth a flush.
pub const SKIP_MIN: usize = 3;

/// A queue that fell by at least this many pictures (and a tenth of its depth) over the persist
/// window is draining.
pub const DRAIN_MIN: usize = 3;

/// The pictures fed and not yet decoded that [`Backlog`] keeps track of at most.
const TRACKED_MAX: usize = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub on: bool,
    pub queued: usize,
    pub late: Duration,
    pub persist: Duration,
    /// No ask this long after the stream's first picture.
    pub settle: Duration,
    /// Watch on after an ask is over; off: [`Config::asks`] per stream start.
    pub rearm: bool,
    /// Asks per stream start without `rearm`.
    pub asks: u32,
}

impl Config {
    pub const DEFAULT: Self = Self {
        on: true,
        queued: 15,
        late: Duration::from_millis(250),
        persist: Duration::from_millis(500),
        settle: Duration::from_millis(5000),
        rearm: true,
        asks: 1,
    };

    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Self {
        let d = Self::DEFAULT;
        let num = |name: &str| var(name).and_then(|v| v.trim().parse::<u64>().ok());
        Self {
            on: var("LIVI_VIDEO_CATCHUP").is_none_or(|v| v.trim() != "0"),
            queued: num("LIVI_VIDEO_CATCHUP_QUEUED").map_or(d.queued, |n| n as usize),
            late: num("LIVI_VIDEO_CATCHUP_LATE_MS").map_or(d.late, Duration::from_millis),
            persist: num("LIVI_VIDEO_CATCHUP_PERSIST_MS").map_or(d.persist, Duration::from_millis),
            settle: num("LIVI_VIDEO_CATCHUP_SETTLE_MS").map_or(d.settle, Duration::from_millis),
            rearm: var("LIVI_VIDEO_CATCHUP_REARM").map_or(d.rearm, |v| v.trim() != "0"),
            asks: d.asks,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Behind since this time, the queue being this deep then (`None`: not behind).
    Watching(Option<(Instant, usize)>),
    Asked {
        at: Instant,
        queued: usize,
    },
    Spent,
}

/// What the player does after looking at its backlog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Nothing,
    /// Ask for a keyframe: this many pictures queued, the oldest of them this long ago.
    Ask {
        queued: usize,
        late: Duration,
    },
    /// No keyframe came in time.
    GaveUp {
        waited: Duration,
    },
}

/// What the player does with a keyframe that came in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtKeyframe {
    /// Not waiting for one: feed it as usual.
    Feed,
    /// Flush the queued pictures, then feed it.
    Skip {
        queued: usize,
        asked_queued: usize,
        after: Duration,
    },
    /// Waited for it, but the backlog had gone meanwhile: feed it as usual.
    Caught { queued: usize, after: Duration },
    /// It came after [`KEYFRAME_WAIT`]: given up, fed as usual, nothing flushed.
    TooLate { queued: usize, after: Duration },
}

/// One stream's catch-up.
#[derive(Debug)]
pub struct CatchUp {
    cfg: Config,
    phase: Phase,
    asked: u32,
    /// When the first picture was seen decoded.
    shown_at: Option<Instant>,
    /// The next ask comes this long after the last one at least.
    gap: Duration,
}

impl CatchUp {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            phase: if cfg.on {
                Phase::Watching(None)
            } else {
                Phase::Spent
            },
            asked: 0,
            shown_at: None,
            gap: GAP,
        }
    }

    /// Whether parameter sets are worth keeping: a keyframe may be skipped to.
    pub fn keeps_params(&self) -> bool {
        self.asked() || (self.cfg.on && self.cfg.rearm)
    }

    /// Whether the stream's start is over ([`Config::settle`] after its first picture).
    pub fn settled(&self, now: Instant) -> bool {
        self.shown_at
            .is_some_and(|t| now.saturating_duration_since(t) >= self.cfg.settle)
    }

    /// A keyframe came that was not (or no longer) awaited: whether the video is behind by both
    /// thresholds, so that it is worth going on from it. The caller then flushes the queue.
    pub fn skips_unasked(&mut self, now: Instant, queued: usize, late: Duration) -> bool {
        let skips = self.cfg.on
            && self.cfg.rearm
            && !self.asked()
            && self.settled(now)
            && queued >= self.cfg.queued.max(SKIP_MIN)
            && late >= self.cfg.late;
        if skips {
            self.phase = Phase::Watching(None);
            self.gap = GAP;
        }
        skips
    }

    /// Whether a keyframe is awaited.
    pub fn asked(&self) -> bool {
        matches!(self.phase, Phase::Asked { .. })
    }

    /// After a push: `shown` once the stream's first picture was decoded, `queued` pictures fed
    /// and not decoded yet, `late` how long ago the oldest of them was fed, `last_ask` the latest
    /// ask of any stream (for [`GAP`]).
    pub fn observe(
        &mut self,
        now: Instant,
        shown: bool,
        queued: usize,
        late: Duration,
        last_ask: Option<Instant>,
    ) -> Verdict {
        match self.phase {
            Phase::Spent => Verdict::Nothing,
            Phase::Asked { at, .. } => {
                let waited = now.saturating_duration_since(at);
                if waited < KEYFRAME_WAIT {
                    return Verdict::Nothing;
                }
                self.for_nothing();
                Verdict::GaveUp { waited }
            }
            Phase::Watching(_) if !shown => Verdict::Nothing,
            Phase::Watching(since) => {
                let shown_at = *self.shown_at.get_or_insert(now);
                // the start settles first: the backlog of a start drains on its own
                let settled = now.saturating_duration_since(shown_at) >= self.cfg.settle;
                // a queue only: a late picture with nothing queued behind it is a gap in the input
                let behind = queued >= self.cfg.queued.max(1) && late >= self.cfg.late;
                if !behind || !settled {
                    self.phase = Phase::Watching(None);
                    return Verdict::Nothing;
                }
                let (since, depth) = since.unwrap_or((now, queued));
                self.phase = Phase::Watching(Some((since, depth)));
                if now.saturating_duration_since(since) < self.cfg.persist {
                    return Verdict::Nothing;
                }
                let gap_ok = last_ask.is_none_or(|t| now.saturating_duration_since(t) >= self.gap);
                // draining: a keyframe could not skip what is gone by then; look again. Too soon
                // after the last ask: look again too, so that the ask goes by the queue of then
                if !gap_ok || depth.saturating_sub(queued) >= DRAIN_MIN.max(depth / 10) {
                    self.phase = Phase::Watching(Some((now, queued)));
                    return Verdict::Nothing;
                }
                self.asked += 1;
                self.phase = Phase::Asked { at: now, queued };
                Verdict::Ask { queued, late }
            }
        }
    }

    /// The pictures run `lag` behind the phone before they are fed (`pace`): asks like a backlog
    /// of our own, with the same gaps between asks.
    pub fn lagging(
        &mut self,
        now: Instant,
        queued: usize,
        lag: Duration,
        last_ask: Option<Instant>,
    ) -> Verdict {
        let gap_ok = last_ask.is_none_or(|t| now.saturating_duration_since(t) >= self.gap);
        if !matches!(self.phase, Phase::Watching(_)) || !self.settled(now) || !gap_ok {
            return Verdict::Nothing;
        }
        self.asked += 1;
        self.phase = Phase::Asked { at: now, queued };
        Verdict::Ask { queued, late: lag }
    }

    /// A keyframe came in, `queued` pictures fed before it and not decoded yet.
    pub fn keyframe(&mut self, now: Instant, queued: usize) -> AtKeyframe {
        let Phase::Asked {
            at,
            queued: asked_queued,
        } = self.phase
        else {
            return AtKeyframe::Feed;
        };
        self.for_nothing();
        let after = now.saturating_duration_since(at);
        if after >= KEYFRAME_WAIT {
            return AtKeyframe::TooLate { queued, after };
        }
        if queued < SKIP_MIN {
            return AtKeyframe::Caught { queued, after };
        }
        self.gap = GAP;
        AtKeyframe::Skip {
            queued,
            asked_queued,
            after,
        }
    }

    /// On a timer: the ask made at `asked` is given up when no keyframe came within
    /// [`KEYFRAME_WAIT`] (nothing when that ask is over already).
    pub fn expire(&mut self, now: Instant, asked: Instant) -> Option<Duration> {
        let Phase::Asked { at, .. } = self.phase else {
            return None;
        };
        let waited = now.saturating_duration_since(at);
        if at != asked || waited < KEYFRAME_WAIT {
            return None;
        }
        self.for_nothing();
        Some(waited)
    }

    /// When the keyframe awaited was asked for.
    #[cfg(test)]
    pub fn asked_at(&self) -> Option<Instant> {
        match self.phase {
            Phase::Asked { at, .. } => Some(at),
            _ => None,
        }
    }

    /// The ask is over; it counts as one that skipped nothing until a skip sets the gap back.
    fn for_nothing(&mut self) {
        self.phase = self.after_ask();
        self.gap = (self.gap * 2).min(GAP_MAX);
    }

    fn after_ask(&self) -> Phase {
        if self.cfg.rearm || self.asked < self.cfg.asks {
            Phase::Watching(None)
        } else {
            Phase::Spent
        }
    }
}

/// The pictures fed and not decoded yet, over all of the process's players (the sum of every
/// [`Backlog`]). The media host's start settle (livi-output `audio_gate`) reads it.
static QUEUED: AtomicUsize = AtomicUsize::new(0);

/// OpenP2000: how many pictures are fed into the players' pipelines and not decoded yet.
pub fn start_queued() -> usize {
    QUEUED.load(Ordering::Relaxed)
}

fn queued_sub(n: usize) {
    let mut q = QUEUED.load(Ordering::Relaxed);
    while let Err(now) =
        QUEUED.compare_exchange_weak(q, q.saturating_sub(n), Ordering::Relaxed, Ordering::Relaxed)
    {
        q = now;
    }
}

/// When each picture still in the pipeline was fed. Fed from the pushing thread, read off at the
/// decoder's output.
#[derive(Debug, Default)]
pub struct Backlog {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    fed: VecDeque<Instant>,
    decoded: u64,
}

impl Backlog {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A picture went into the pipeline.
    pub fn fed(&self, now: Instant) {
        let mut i = self.inner();
        if i.fed.len() >= TRACKED_MAX {
            i.fed.pop_front();
        } else {
            QUEUED.fetch_add(1, Ordering::Relaxed);
        }
        i.fed.push_back(now);
    }

    /// A picture came out of the decoder.
    pub fn decoded(&self) {
        let mut i = self.inner();
        i.decoded += 1;
        if i.fed.pop_front().is_some() {
            queued_sub(1);
        }
    }

    /// Everything queued was flushed.
    pub fn flushed(&self) {
        let mut i = self.inner();
        queued_sub(i.fed.len());
        i.fed.clear();
    }

    /// At `now`: (pictures queued, how long ago the oldest of them was fed, pictures decoded).
    pub fn now(&self, now: Instant) -> (usize, Duration, u64) {
        let i = self.inner();
        let oldest = i
            .fed
            .front()
            .map_or(Duration::ZERO, |&at| now.saturating_duration_since(at));
        (i.fed.len(), oldest, i.decoded)
    }
}

impl Drop for Backlog {
    fn drop(&mut self) {
        self.flushed();
    }
}

/// The latest ask of any stream in this process, for [`GAP`].
pub fn last_ask() -> &'static Mutex<Option<Instant>> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    &LAST
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// On, without the settle time (the tests of the rule itself).
    fn on() -> CatchUp {
        CatchUp::new(Config {
            settle: Duration::ZERO,
            ..Config::DEFAULT
        })
    }

    /// Like [`on`], one ask per stream start (`LIVI_VIDEO_CATCHUP_REARM=0`).
    fn once() -> CatchUp {
        CatchUp::new(Config {
            settle: Duration::ZERO,
            rearm: false,
            ..Config::DEFAULT
        })
    }

    /// Feeds `b` a picture at each `(ms after t, the decoder hands one out)`, and returns what
    /// the catch-up says after each push.
    fn replay(
        c: &mut CatchUp,
        b: &Backlog,
        t: Instant,
        pushes: &[(u64, bool)],
    ) -> Vec<(u64, Verdict)> {
        pushes
            .iter()
            .map(|&(at, decode_one)| {
                let now = t + MS(at);
                b.fed(now);
                if decode_one {
                    b.decoded();
                }
                let (queued, late, decoded) = b.now(now);
                (at, c.observe(now, decoded > 0, queued, late, None))
            })
            .collect()
    }

    #[test]
    fn run17_a_start_backlog_asks() {
        // car, 2026-12-19, run17: 74 pictures queued in front of the decoder at the first
        // picture, the phone sending at 43 fps (rx=431 in 10 s) and the decoder only just
        // faster, the picture 1774 ms behind (first window decoder p50)
        let mut c = on();
        let b = Backlog::default();
        let t = Instant::now();
        for n in 0..74 {
            b.fed(t + MS(n * 23));
        }
        b.decoded(); // the first picture
        let start = 74 * 23;
        let mut asked = None;
        for n in 0..60u64 {
            let at = start + n * 23;
            let now = t + MS(at);
            b.fed(now);
            b.decoded();
            if n % 10 == 0 {
                b.decoded(); // the decoder gains one picture in ten
            }
            let (queued, late, decoded) = b.now(now);
            if let Verdict::Ask { queued, late } = c.observe(now, decoded > 0, queued, late, None) {
                asked = Some((at - start, queued, late));
                break;
            }
        }
        let (after, queued, late) = asked.expect("run17's backlog asks for a keyframe");
        assert!((500..=530).contains(&after), "asked {after} ms in");
        assert!(queued >= 60, "{queued} queued");
        assert!(late >= MS(1500), "{late:?}");
    }

    #[test]
    fn run18_a_still_screen_asks_nothing() {
        // car, 2026-12-19, run18: about 3 pictures queued at most; the phone sent nothing for up
        // to 871 ms on a still screen (in_gapmax), and the one picture the pipeline held meanwhile
        // came out 892 ms after it went in: the old rule asked at "1 queued, 892 ms behind"
        let mut c = on();
        let b = Backlog::default();
        let t = Instant::now();
        let mut pushes = vec![(0, false), (30, true), (60, true)];
        let mut at = 60;
        for gap in [871, 40, 33, 600, 35, 871, 400, 33, 33, 892] {
            at += gap;
            pushes.push((at, true));
        }
        // a small burst after a gap: 3 queued
        pushes.extend([(at + 5, false), (at + 10, false), (at + 40, true)]);
        for (when, v) in replay(&mut c, &b, t, &pushes) {
            assert_eq!(v, Verdict::Nothing, "at {when} ms");
        }
        // the very case of run18, given straight
        let mut c = on();
        assert_eq!(c.observe(t, true, 1, MS(892), None), Verdict::Nothing);
        assert_eq!(
            c.observe(t + MS(2000), true, 1, MS(892), None),
            Verdict::Nothing
        );
        assert_eq!(
            c.observe(t + MS(4000), true, 3, MS(1500), None),
            Verdict::Nothing
        );
    }

    #[test]
    fn a_burst_that_drains_quickly_asks_nothing() {
        // 20 pictures at once after a pause, decoded within 200 ms: queued, but not late
        let mut c = on();
        let t = Instant::now();
        for n in 0..10 {
            assert_eq!(
                c.observe(t + MS(n * 20), true, 20 - 2 * n as usize, MS(n * 20), None),
                Verdict::Nothing
            );
        }
    }

    #[test]
    fn nothing_before_the_first_picture() {
        let mut c = on();
        let t = Instant::now();
        for n in 0..100 {
            assert_eq!(
                c.observe(t + MS(n * 20), false, 80, MS(1700), None),
                Verdict::Nothing
            );
        }
    }

    #[test]
    fn a_backlog_that_persists_asks_once_without_rearm() {
        let mut c = once();
        let t = Instant::now();
        assert_eq!(c.observe(t, true, 74, MS(900), None), Verdict::Nothing);
        assert_eq!(
            c.observe(t + MS(499), true, 74, MS(900), None),
            Verdict::Nothing
        );
        assert_eq!(
            c.observe(t + MS(500), true, 70, MS(1000), None),
            Verdict::Ask {
                queued: 70,
                late: MS(1000)
            }
        );
        assert!(c.asked());
        assert_eq!(c.asked_at(), Some(t + MS(500)));
        // waiting for the keyframe: no second ask
        assert_eq!(
            c.observe(t + MS(600), true, 90, MS(1700), None),
            Verdict::Nothing
        );
        // the keyframe comes: skip, and never again for this stream
        assert_eq!(
            c.keyframe(t + MS(800), 60),
            AtKeyframe::Skip {
                queued: 60,
                asked_queued: 70,
                after: MS(300)
            }
        );
        assert!(!c.asked());
        assert_eq!(
            c.observe(t + MS(5000), true, 80, MS(2000), None),
            Verdict::Nothing
        );
        assert_eq!(c.keyframe(t + MS(6000), 80), AtKeyframe::Feed);
    }

    /// Behind from `from` ms on, looked at every 100 ms until `to`: when it asked.
    fn asks_between(
        c: &mut CatchUp,
        t: Instant,
        last: &mut Option<Instant>,
        from: u64,
        to: u64,
    ) -> Option<u64> {
        (from..to).step_by(100).find(|&ms| {
            let v = c.observe(t + MS(ms), true, 40, MS(900), *last);
            let asked = matches!(v, Verdict::Ask { .. });
            if asked {
                *last = Some(t + MS(ms));
            }
            asked
        })
    }

    #[test]
    fn a_later_backlog_asks_again_a_gap_after_the_last_ask() {
        // run35's case: the start's ask is used, then the video falls behind again
        let mut c = on();
        let (t, mut last) = (Instant::now(), None);
        assert_eq!(asks_between(&mut c, t, &mut last, 0, 3000), Some(500));
        assert!(matches!(
            c.keyframe(t + MS(900), 40),
            AtKeyframe::Skip { queued: 40, .. }
        ));
        // current again, then behind from 3 s on: nothing before the gap is over
        assert_eq!(
            c.observe(t + MS(2000), true, 2, MS(30), last),
            Verdict::Nothing
        );
        let again = asks_between(&mut c, t, &mut last, 3000, 20_000).expect("asks again");
        assert!((10_500..=11_100).contains(&again), "asked at {again} ms");
        // and as long as the session lasts
        assert!(matches!(
            c.keyframe(t + MS(again + 400), 40),
            AtKeyframe::Skip { .. }
        ));
        let third = asks_between(&mut c, t, &mut last, again + 500, again + 20_000).unwrap();
        assert!((10_000..=10_700).contains(&(third - again)), "{third}");
    }

    #[test]
    fn asks_that_skip_nothing_come_further_and_further_apart() {
        let mut c = on();
        let (t, mut last) = (Instant::now(), None);
        let mut at = asks_between(&mut c, t, &mut last, 0, 3000).unwrap();
        // no keyframe ever comes
        for gap in [20_000, 40_000, 60_000, 60_000] {
            let next = asks_between(&mut c, t, &mut last, at + 100, at + 100_000).unwrap();
            assert!((gap..=gap + 700).contains(&(next - at)), "{gap}: {next}");
            at = next;
        }
        // one that comes and skips the queue brings the short gap back
        assert!(matches!(
            c.keyframe(t + MS(at + 400), 40),
            AtKeyframe::Skip { .. }
        ));
        let next = asks_between(&mut c, t, &mut last, at + 500, at + 100_000).unwrap();
        assert!((10_000..=10_700).contains(&(next - at)), "{next}");
    }

    #[test]
    fn the_queue_at_the_end_of_the_gap_decides_not_the_one_at_its_start() {
        // 17 queued just after an ask, 200 at the worst, draining fast when the gap ends
        let mut c = on();
        let t = Instant::now();
        let last = Some(t);
        for ms in (0..9500).step_by(100) {
            let queued = if ms == 0 { 17 } else { 200 };
            assert_eq!(
                c.observe(t + MS(ms), true, queued, MS(900), last),
                Verdict::Nothing
            );
        }
        for (n, ms) in (9500..12_000).step_by(100).enumerate() {
            assert_eq!(
                c.observe(t + MS(ms), true, 200 - 7 * n, MS(900), last),
                Verdict::Nothing,
                "at {ms} ms"
            );
        }
    }

    #[test]
    fn a_keyframe_nobody_waits_for_skips_a_real_backlog_only() {
        let t = Instant::now();
        let mut c = on();
        // before the first picture was seen
        assert!(!c.skips_unasked(t, 80, MS(2000)));
        c.observe(t, true, 40, MS(900), None);
        for (queued, late) in [(14, MS(2000)), (80, MS(249)), (1, MS(892))] {
            assert!(!c.skips_unasked(t + MS(100), queued, late));
        }
        assert!(c.skips_unasked(t + MS(100), 40, MS(900)));
        // one that is awaited goes through `keyframe`
        c.observe(t + MS(200), true, 40, MS(900), None);
        c.observe(t + MS(700), true, 40, MS(900), None);
        assert!(c.asked() && !c.skips_unasked(t + MS(800), 40, MS(900)));
        // in the stream's first seconds, and with the old rule: never
        let mut c = CatchUp::new(Config::DEFAULT);
        c.observe(t, true, 40, MS(900), None);
        assert!(!c.skips_unasked(t + MS(4999), 40, MS(900)));
        assert!(c.skips_unasked(t + MS(5000), 40, MS(900)));
        let mut c = once();
        c.observe(t, true, 40, MS(900), None);
        assert!(!c.skips_unasked(t + MS(9000), 40, MS(900)) && !c.keeps_params());
    }

    #[test]
    fn a_still_screen_never_asks_however_long_it_lasts() {
        // run18's still screen for an hour, one picture held and late each time
        let mut c = on();
        let t = Instant::now();
        for n in 0..3600 {
            assert_eq!(
                c.observe(t + MS(n * 1000), true, 1 + (n % 3) as usize, MS(892), None),
                Verdict::Nothing
            );
        }
    }

    #[test]
    fn run19_a_draining_queue_asks_nothing() {
        // car, 2026-12-19, run19: 17 queued, the oldest 296 ms, the queue 23 at 30 ms and 9 at
        // 1013 ms: draining, so no ask
        let mut c = on();
        let t = Instant::now();
        let depth = |ms: u64| 23usize.saturating_sub((ms * 14 / 1000) as usize);
        for ms in (0..=700).step_by(50) {
            let q = depth(ms).max(17);
            assert_eq!(
                c.observe(t + MS(ms), true, q, MS(296), None),
                Verdict::Nothing,
                "at {ms} ms"
            );
        }
        // 23 -> 16 over the first 500 ms: draining
        let mut c = on();
        assert_eq!(c.observe(t, true, 23, MS(300), None), Verdict::Nothing);
        assert_eq!(
            c.observe(t + MS(500), true, 17, MS(296), None),
            Verdict::Nothing
        );
        // the window starts again from 17; it stalls there: asked 500 ms later
        assert_eq!(
            c.observe(t + MS(900), true, 17, MS(296), None),
            Verdict::Nothing
        );
        assert!(matches!(
            c.observe(t + MS(1000), true, 17, MS(296), None),
            Verdict::Ask { .. }
        ));
    }

    #[test]
    fn nothing_in_the_first_seconds_after_the_first_picture() {
        let mut c = CatchUp::new(Config::DEFAULT);
        let t = Instant::now();
        // a queue that does not drain, from the first picture on
        for ms in (0..5000).step_by(100) {
            assert_eq!(
                c.observe(t + MS(ms), true, 40, MS(900), None),
                Verdict::Nothing,
                "at {ms} ms"
            );
        }
        // settled: the persist window starts then
        assert_eq!(
            c.observe(t + MS(5000), true, 40, MS(900), None),
            Verdict::Nothing
        );
        assert!(matches!(
            c.observe(t + MS(5500), true, 40, MS(900), None),
            Verdict::Ask { .. }
        ));
    }

    #[test]
    fn a_short_backlog_asks_nothing() {
        let mut c = on();
        let t = Instant::now();
        assert_eq!(c.observe(t, true, 30, MS(300), None), Verdict::Nothing);
        // caught up before it persisted: the clock starts again
        assert_eq!(
            c.observe(t + MS(300), true, 5, MS(300), None),
            Verdict::Nothing
        );
        assert_eq!(
            c.observe(t + MS(600), true, 30, MS(300), None),
            Verdict::Nothing
        );
        assert_eq!(
            c.observe(t + MS(1000), true, 30, MS(300), None),
            Verdict::Nothing
        );
        assert!(matches!(
            c.observe(t + MS(1100), true, 30, MS(300), None),
            Verdict::Ask { .. }
        ));
    }

    #[test]
    fn the_thresholds_count_from_their_values() {
        let t = Instant::now();
        // at both thresholds exactly: behind
        let mut c = on();
        assert_eq!(c.observe(t, true, 15, MS(250), None), Verdict::Nothing);
        assert!(matches!(
            c.observe(t + MS(500), true, 15, MS(250), None),
            Verdict::Ask { .. }
        ));
        // one short of either: not behind
        for (queued, late) in [(14, MS(2000)), (80, MS(249))] {
            let mut c = on();
            assert_eq!(c.observe(t, true, queued, late, None), Verdict::Nothing);
            assert_eq!(
                c.observe(t + MS(900), true, queued, late, None),
                Verdict::Nothing
            );
        }
    }

    #[test]
    fn the_rate_limit_holds_across_streams() {
        let mut c = on();
        let t = Instant::now();
        let recent = Some(t);
        assert_eq!(c.observe(t, true, 74, MS(900), recent), Verdict::Nothing);
        assert_eq!(
            c.observe(t + MS(600), true, 74, MS(900), recent),
            Verdict::Nothing
        );
        assert!(matches!(
            c.observe(t + GAP, true, 74, MS(900), recent),
            Verdict::Ask { .. }
        ));
    }

    #[test]
    fn no_keyframe_in_time_gives_up_without_skipping() {
        let mut c = once();
        let t = Instant::now();
        c.observe(t, true, 74, MS(900), None);
        assert!(matches!(
            c.observe(t + MS(500), true, 74, MS(900), None),
            Verdict::Ask { .. }
        ));
        let at = t + MS(500) + KEYFRAME_WAIT;
        assert_eq!(
            c.observe(at, true, 74, MS(900), None),
            Verdict::GaveUp {
                waited: KEYFRAME_WAIT
            }
        );
        // spent: a late keyframe is fed as usual, nothing is asked again
        assert_eq!(c.keyframe(at + MS(10), 74), AtKeyframe::Feed);
        assert_eq!(
            c.observe(at + GAP, true, 74, MS(900), None),
            Verdict::Nothing
        );
    }

    #[test]
    fn a_keyframe_after_the_wait_is_not_the_one_awaited() {
        // run18: the keyframe came 4293 ms after the ask, with no picture in between to give up
        let mut c = on();
        let t = Instant::now();
        c.observe(t, true, 74, MS(900), None);
        assert!(matches!(
            c.observe(t + MS(500), true, 74, MS(900), None),
            Verdict::Ask { .. }
        ));
        assert_eq!(
            c.keyframe(t + MS(500 + 4293), 74),
            AtKeyframe::TooLate {
                queued: 74,
                after: MS(4293)
            }
        );
        assert!(!c.asked());
        assert_eq!(c.keyframe(t + MS(6000), 74), AtKeyframe::Feed);
        // just inside the wait: still the one awaited
        let mut c = on();
        c.observe(t, true, 74, MS(900), None);
        c.observe(t + MS(500), true, 74, MS(900), None);
        assert!(matches!(
            c.keyframe(t + MS(500) + KEYFRAME_WAIT - MS(1), 74),
            AtKeyframe::Skip { .. }
        ));
    }

    #[test]
    fn the_timer_gives_up_the_ask_it_was_set_for() {
        let mut c = on();
        let t = Instant::now();
        c.observe(t, true, 74, MS(900), None);
        c.observe(t + MS(500), true, 74, MS(900), None);
        let asked = c.asked_at().unwrap();
        // too early, or for another ask: nothing
        assert_eq!(c.expire(asked + MS(2999), asked), None);
        assert_eq!(c.expire(asked + KEYFRAME_WAIT, asked + MS(1)), None);
        assert!(c.asked());
        assert_eq!(c.expire(asked + KEYFRAME_WAIT, asked), Some(KEYFRAME_WAIT));
        assert!(!c.asked());
        // once only, and a keyframe after it is fed as usual
        assert_eq!(c.expire(asked + MS(4000), asked), None);
        assert_eq!(c.keyframe(asked + MS(4293), 74), AtKeyframe::Feed);
        // the keyframe came first: the timer finds nothing
        let mut c = on();
        c.observe(t, true, 74, MS(900), None);
        c.observe(t + MS(500), true, 74, MS(900), None);
        let asked = c.asked_at().unwrap();
        assert!(matches!(
            c.keyframe(asked + MS(200), 60),
            AtKeyframe::Skip { .. }
        ));
        assert_eq!(c.expire(asked + KEYFRAME_WAIT, asked), None);
    }

    #[test]
    fn a_keyframe_after_the_backlog_drained_skips_nothing() {
        let mut c = on();
        let t = Instant::now();
        c.observe(t, true, 20, MS(300), None);
        assert!(matches!(
            c.observe(t + MS(500), true, 20, MS(300), None),
            Verdict::Ask { .. }
        ));
        assert_eq!(
            c.keyframe(t + MS(700), 2),
            AtKeyframe::Caught {
                queued: 2,
                after: MS(200)
            }
        );
    }

    #[test]
    fn a_keyframe_nobody_asked_for_is_fed() {
        let mut c = on();
        assert_eq!(c.keyframe(Instant::now(), 80), AtKeyframe::Feed);
    }

    #[test]
    fn off_does_nothing() {
        let mut c = CatchUp::new(Config::from_vars(|n| {
            (n == "LIVI_VIDEO_CATCHUP").then(|| "0".to_owned())
        }));
        let t = Instant::now();
        for n in 0..50 {
            assert_eq!(
                c.observe(t + MS(n * 100), true, 80, MS(2000), None),
                Verdict::Nothing
            );
        }
        assert_eq!(c.keyframe(t, 80), AtKeyframe::Feed);
    }

    #[test]
    fn the_switches() {
        assert_eq!(Config::from_vars(|_| None), Config::DEFAULT);
        let c = Config::from_vars(|n| match n {
            "LIVI_VIDEO_CATCHUP" => Some("1".into()),
            "LIVI_VIDEO_CATCHUP_QUEUED" => Some(" 30 ".into()),
            "LIVI_VIDEO_CATCHUP_LATE_MS" => Some("x".into()),
            "LIVI_VIDEO_CATCHUP_PERSIST_MS" => Some("0".into()),
            "LIVI_VIDEO_CATCHUP_SETTLE_MS" => Some("1500".into()),
            "LIVI_VIDEO_CATCHUP_REARM" => Some(" 0 ".into()),
            _ => None,
        });
        assert_eq!(c.settle, MS(1500));
        assert_eq!(Config::DEFAULT.settle, MS(5000));
        assert!(c.on);
        assert!(!c.rearm && Config::DEFAULT.rearm);
        assert_eq!(c.queued, 30);
        assert_eq!(c.late, Config::DEFAULT.late);
        assert_eq!(c.persist, Duration::ZERO);
        // a queue of 0 would ask with nothing queued: it counts as 1
        let mut c = CatchUp::new(Config::from_vars(|n| {
            (n == "LIVI_VIDEO_CATCHUP_QUEUED").then(|| "0".to_owned())
        }));
        let t = Instant::now();
        c.observe(t, true, 0, MS(2000), None);
        assert_eq!(
            c.observe(t + MS(900), true, 0, MS(2000), None),
            Verdict::Nothing
        );
    }

    #[test]
    fn the_backlog_counts_what_is_fed_and_not_decoded() {
        let b = Backlog::default();
        let t = Instant::now();
        for n in 0..5 {
            b.fed(t + MS(n * 10));
        }
        assert_eq!(b.now(t + MS(40)), (5, MS(40), 0));
        b.decoded();
        assert_eq!(b.now(t + MS(300)), (4, MS(290), 1));
        b.decoded();
        assert_eq!(b.now(t + MS(305)), (3, MS(285), 2));
        b.flushed();
        assert_eq!(b.now(t + MS(310)), (0, Duration::ZERO, 2));
        // more decoded than fed (a flush raced): nothing breaks
        b.decoded();
        assert_eq!(b.now(t + MS(400)), (0, Duration::ZERO, 3));
        for _ in 0..TRACKED_MAX + 10 {
            b.fed(t);
        }
        assert_eq!(b.now(t).0, TRACKED_MAX);
    }
}
