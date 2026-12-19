// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: skipping the backlog a stream builds up while its pipeline starts.
//!
//! On the car (2026-12-19, run17) 74 pictures queued in front of the decoder while the host
//! built and started the screen's pipeline (33 in run16), and the decoder only just outran
//! their arrival: the picture ran up to 1.7 s behind for several seconds (first window decoder
//! p50 1774 ms). All of them hang off one keyframe, so none can be dropped on its own.
//!
//! After the first picture, when more than `LIVI_VIDEO_CATCHUP_QUEUED` pictures (default 15)
//! are queued or the newest decoded one came out more than `LIVI_VIDEO_CATCHUP_LATE_MS` (default
//! 250) after it went in, for `LIVI_VIDEO_CATCHUP_PERSIST_MS` (default 500), the player asks
//! for a fresh keyframe (the host passes it to core, core to the phone). Meanwhile everything
//! goes on as before. When a keyframe comes, the player flushes what is queued and goes on
//! from it: it only ever resumes at a keyframe, and the screen keeps the last picture until
//! the new one is decoded. Once per stream start, [`GAP`] apart at least, and given up when no
//! keyframe comes within [`KEYFRAME_WAIT`]. `LIVI_VIDEO_CATCHUP=0` turns it off.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Asks at most this often, across stream starts.
pub const GAP: Duration = Duration::from_secs(10);

/// No keyframe this long after the ask: given up (nothing skipped).
pub const KEYFRAME_WAIT: Duration = Duration::from_secs(3);

/// Fewer queued pictures than this when the keyframe comes: nothing worth a flush.
pub const SKIP_MIN: usize = 3;

/// The pictures fed and not yet decoded that [`Backlog`] keeps track of at most.
const TRACKED_MAX: usize = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub on: bool,
    pub queued: usize,
    pub late: Duration,
    pub persist: Duration,
    /// Asks per stream start.
    pub asks: u32,
}

impl Config {
    pub const DEFAULT: Self = Self {
        on: true,
        queued: 15,
        late: Duration::from_millis(250),
        persist: Duration::from_millis(500),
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
            asks: d.asks,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Behind since this time (`None`: not behind).
    Watching(Option<Instant>),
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
    /// Ask for a keyframe: this many pictures queued, the newest this late.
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
}

/// One stream start's catch-up.
#[derive(Debug)]
pub struct CatchUp {
    cfg: Config,
    phase: Phase,
    asked: u32,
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
        }
    }

    /// Whether a keyframe is awaited.
    pub fn asked(&self) -> bool {
        matches!(self.phase, Phase::Asked { .. })
    }

    /// After a push: `shown` once the stream's first picture was decoded, `queued` pictures fed
    /// and not decoded yet, `late` how long the newest decoded one took, `last_ask` the latest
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
                self.phase = self.after_ask();
                Verdict::GaveUp { waited }
            }
            Phase::Watching(_) if !shown => Verdict::Nothing,
            Phase::Watching(since) => {
                let behind = queued > self.cfg.queued || late > self.cfg.late;
                if !behind {
                    self.phase = Phase::Watching(None);
                    return Verdict::Nothing;
                }
                let since = since.unwrap_or(now);
                self.phase = Phase::Watching(Some(since));
                let gap_ok = last_ask.is_none_or(|t| now.saturating_duration_since(t) >= GAP);
                if now.saturating_duration_since(since) < self.cfg.persist || !gap_ok {
                    return Verdict::Nothing;
                }
                self.asked += 1;
                self.phase = Phase::Asked { at: now, queued };
                Verdict::Ask { queued, late }
            }
        }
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
        self.phase = self.after_ask();
        let after = now.saturating_duration_since(at);
        if queued < SKIP_MIN {
            return AtKeyframe::Caught { queued, after };
        }
        AtKeyframe::Skip {
            queued,
            asked_queued,
            after,
        }
    }

    fn after_ask(&self) -> Phase {
        if self.asked < self.cfg.asks {
            Phase::Watching(None)
        } else {
            Phase::Spent
        }
    }
}

/// When each picture still in the pipeline was fed, and how late the newest decoded one came out.
/// Fed from the pushing thread, read off at the decoder's output.
#[derive(Debug, Default)]
pub struct Backlog {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    fed: VecDeque<Instant>,
    late: Duration,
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
        }
        i.fed.push_back(now);
    }

    /// A picture came out of the decoder.
    pub fn decoded(&self, now: Instant) {
        let mut i = self.inner();
        i.decoded += 1;
        if let Some(at) = i.fed.pop_front() {
            i.late = now.saturating_duration_since(at);
        }
    }

    /// Everything queued was flushed.
    pub fn flushed(&self) {
        let mut i = self.inner();
        i.fed.clear();
        i.late = Duration::ZERO;
    }

    /// (pictures queued, how late the newest decoded one was, pictures decoded)
    pub fn now(&self) -> (usize, Duration, u64) {
        let i = self.inner();
        (i.fed.len(), i.late, i.decoded)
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

    fn on() -> CatchUp {
        CatchUp::new(Config::DEFAULT)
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
    fn a_backlog_that_persists_asks_once() {
        let mut c = on();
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

    #[test]
    fn a_short_backlog_asks_nothing() {
        let mut c = on();
        let t = Instant::now();
        assert_eq!(c.observe(t, true, 30, MS(100), None), Verdict::Nothing);
        // caught up before it persisted: the clock starts again
        assert_eq!(
            c.observe(t + MS(300), true, 5, MS(100), None),
            Verdict::Nothing
        );
        assert_eq!(
            c.observe(t + MS(600), true, 30, MS(100), None),
            Verdict::Nothing
        );
        assert_eq!(
            c.observe(t + MS(1000), true, 30, MS(100), None),
            Verdict::Nothing
        );
        assert!(matches!(
            c.observe(t + MS(1100), true, 30, MS(100), None),
            Verdict::Ask { .. }
        ));
    }

    #[test]
    fn late_pictures_alone_count_as_a_backlog() {
        let mut c = on();
        let t = Instant::now();
        assert_eq!(c.observe(t, true, 10, MS(251), None), Verdict::Nothing);
        assert!(matches!(
            c.observe(t + MS(500), true, 10, MS(400), None),
            Verdict::Ask { .. }
        ));
        // at the thresholds exactly: not behind
        let mut c = on();
        assert_eq!(c.observe(t, true, 15, MS(250), None), Verdict::Nothing);
        assert_eq!(
            c.observe(t + MS(900), true, 15, MS(250), None),
            Verdict::Nothing
        );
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
        let mut c = on();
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
            _ => None,
        });
        assert!(c.on);
        assert_eq!(c.queued, 30);
        assert_eq!(c.late, Config::DEFAULT.late);
        assert_eq!(c.persist, Duration::ZERO);
    }

    #[test]
    fn the_backlog_counts_what_is_fed_and_not_decoded() {
        let b = Backlog::default();
        let t = Instant::now();
        for n in 0..5 {
            b.fed(t + MS(n * 10));
        }
        assert_eq!(b.now(), (5, Duration::ZERO, 0));
        b.decoded(t + MS(300));
        assert_eq!(b.now(), (4, MS(300), 1));
        b.decoded(t + MS(305));
        assert_eq!(b.now(), (3, MS(295), 2));
        b.flushed();
        assert_eq!(b.now(), (0, Duration::ZERO, 2));
        // more decoded than fed (a flush raced): nothing breaks
        b.decoded(t + MS(400));
        assert_eq!(b.now(), (0, Duration::ZERO, 3));
        for _ in 0..TRACKED_MAX + 10 {
            b.fed(t);
        }
        assert_eq!(b.now().0, TRACKED_MAX);
    }
}
