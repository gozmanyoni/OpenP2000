// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: letting the phone feel that the decoder is behind, so that it sends fewer pictures.
//!
//! Every CarPlay picture refers to the one before it, so a backlog cannot be thinned out on our
//! side: each queued picture has to be decoded, or all of them skipped at a keyframe
//! (`catch_up`). While a call leaves the decoder less of the core than the phone's picture rate
//! needs, skipping alone gives a sawtooth of growing delay and jumps. The sender can leave
//! pictures out evenly, before it encodes them. On the car (2026-11-22, docs/KERNEL_612.md) the
//! phone sent 26 to 30 pictures a second instead of 60, none lost, while our TCP window was
//! small, and 57 to 70 once it was not.
//!
//! So with `LIVI_VIDEO_PACE=1` (default off: how the phone answers has not been tried on purpose)
//! the receiver stops reading the screen's socket while `LIVI_VIDEO_PACE_QUEUED` pictures
//! (default 8) or more are queued and the oldest of them has waited [`LATE`], and reads on once
//! half of them are decoded. Never in the stream's first seconds (`LIVI_VIDEO_CATCHUP_SETTLE_MS`),
//! never while a keyframe is awaited (it is behind everything unread), and not when the decoder
//! hands nothing out for [`STUCK`].
//!
//! A phone that queues instead of leaving pictures out would fall behind where the player cannot
//! see it. The receiver's lag figure (`livi-screen-stream`) shows it: without that figure nothing
//! is held back, and when it stays at `LIVI_VIDEO_PACE_LAG_MS` (default 1000) or more for
//! [`LAG_PERSIST`] while pictures are held back, the player asks for a keyframe as for a backlog
//! of its own (same gaps between asks) and skips to it.

use std::time::{Duration, Instant};

/// A burst the decoder is just working off is not held back: the oldest must have waited this.
pub const LATE: Duration = Duration::from_millis(100);
/// Nothing decoded for this long: reading on, whatever is queued.
pub const STUCK: Duration = Duration::from_millis(500);
/// How long the lag must last before a keyframe is asked for.
pub const LAG_PERSIST: Duration = Duration::from_secs(1);
/// The lag counts as the pacing's when something was held back this recently.
const HELD_RECENTLY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub on: bool,
    pub queued: usize,
    pub lag: Duration,
}

impl Config {
    pub const DEFAULT: Self = Self {
        on: false,
        queued: 8,
        lag: Duration::from_millis(1000),
    };

    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Self {
        let d = Self::DEFAULT;
        let num = |name: &str| var(name).and_then(|v| v.trim().parse::<u64>().ok());
        Self {
            on: var("LIVI_VIDEO_PACE").map_or(d.on, |v| v.trim() == "1"),
            // the pipeline itself holds up to three
            queued: num("LIVI_VIDEO_PACE_QUEUED").map_or(d.queued, |n| (n as usize).max(4)),
            lag: num("LIVI_VIDEO_PACE_LAG_MS").map_or(d.lag, Duration::from_millis),
        }
    }
}

/// One player's pacing.
#[derive(Debug)]
pub struct Pace {
    cfg: Config,
    holding: bool,
    held_at: Option<Instant>,
    /// The decoder's count, and when it last changed.
    decoded: (u64, Option<Instant>),
    /// The last picture's lag; None: the stream's timestamps say nothing.
    lag: Option<Duration>,
    /// Lagging by the threshold since.
    lagging: Option<Instant>,
}

impl Pace {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            holding: false,
            held_at: None,
            decoded: (0, None),
            lag: None,
            lagging: None,
        }
    }

    pub fn on(&self) -> bool {
        self.cfg.on
    }

    /// Whether to leave the socket alone for now. `open`: the stream has settled and awaits no
    /// keyframe; `queued`, `late` and `decoded` as `catch_up::Backlog::now` has them.
    pub fn holds(
        &mut self,
        now: Instant,
        open: bool,
        queued: usize,
        late: Duration,
        decoded: u64,
    ) -> bool {
        if !self.cfg.on || self.lag.is_none() || !open {
            self.holding = false;
            return false;
        }
        let since = match self.decoded {
            (n, Some(at)) if n == decoded => at,
            _ => {
                self.decoded = (decoded, Some(now));
                now
            }
        };
        let level = if self.holding {
            self.cfg.queued / 2 + 1
        } else {
            self.cfg.queued
        };
        self.holding = queued >= level
            && (self.holding || late >= LATE)
            && now.saturating_duration_since(since) < STUCK;
        if self.holding {
            self.held_at = Some(now);
        }
        self.holding
    }

    /// A picture came in that ran `lag` behind the phone.
    pub fn lag(&mut self, now: Instant, lag: Duration) {
        self.lag = Some(lag);
        let ours = self
            .held_at
            .is_some_and(|t| now.saturating_duration_since(t) < HELD_RECENTLY);
        if lag < self.cfg.lag || !ours {
            self.lagging = None;
        } else if self.lagging.is_none() {
            self.lagging = Some(now);
        }
    }

    /// The lag that has lasted long enough to be skipped at a keyframe.
    pub fn too_far_behind(&self, now: Instant) -> Option<Duration> {
        let since = self.lagging?;
        (now.saturating_duration_since(since) >= LAG_PERSIST)
            .then_some(self.lag)
            .flatten()
    }

    /// Everything up to a keyframe was skipped.
    pub fn skipped(&mut self) {
        self.lagging = None;
        self.holding = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn on() -> Pace {
        let mut p = Pace::new(Config {
            on: true,
            ..Config::DEFAULT
        });
        p.lag(Instant::now(), Duration::ZERO);
        p
    }

    #[test]
    fn it_holds_from_the_high_mark_to_the_low_one() {
        let (mut p, t) = (on(), Instant::now());
        let steps = [
            (3, false),
            (7, false),
            (8, true),
            (7, true),
            (5, true),
            (4, false),
            (7, false),
            (12, true),
        ];
        for (n, (queued, holds)) in steps.into_iter().enumerate() {
            let now = t + MS(n as u64 * 30);
            assert_eq!(p.holds(now, true, queued, MS(150), n as u64), holds, "{n}");
        }
    }

    #[test]
    fn a_burst_just_come_in_is_not_held() {
        let (mut p, t) = (on(), Instant::now());
        assert!(!p.holds(t, true, 20, MS(99), 1));
        assert!(p.holds(t + MS(10), true, 20, MS(109), 2));
    }

    #[test]
    fn it_never_holds_when_off_unproven_or_not_open() {
        let t = Instant::now();
        let mut off = Pace::new(Config::DEFAULT);
        off.lag(t, Duration::ZERO);
        assert!(!off.holds(t, true, 80, MS(900), 1));
        let mut unproven = Pace::new(Config {
            on: true,
            ..Config::DEFAULT
        });
        assert!(!unproven.holds(t, true, 80, MS(900), 1));
        let mut p = on();
        assert!(!p.holds(t, false, 80, MS(900), 1));
        assert!(p.holds(t, true, 80, MS(900), 1));
        // a keyframe is awaited from here on: everything is read
        assert!(!p.holds(t + MS(10), false, 80, MS(900), 1));
    }

    #[test]
    fn a_decoder_that_hands_nothing_out_does_not_stop_the_reading_for_good() {
        let (mut p, t) = (on(), Instant::now());
        assert!(p.holds(t, true, 8, MS(200), 5));
        assert!(p.holds(t + MS(499), true, 8, MS(699), 5));
        for ms in [500, 900, 5000] {
            assert!(!p.holds(t + MS(ms), true, 20, MS(ms), 5), "at {ms}");
        }
        // it goes on: held back again
        assert!(p.holds(t + MS(5010), true, 20, MS(900), 6));
    }

    #[test]
    fn a_lag_counts_only_when_it_lasts_and_the_pacing_may_be_its_cause() {
        let t = Instant::now();
        // the network's: nothing was held
        let mut p = on();
        for ms in (0..5000).step_by(50) {
            p.lag(t + MS(ms), MS(3000));
            assert_eq!(p.too_far_behind(t + MS(ms)), None);
        }
        let mut p = on();
        for ms in (0..1000).step_by(50) {
            p.holds(t + MS(ms), true, 9, MS(200), ms);
            p.lag(t + MS(ms), MS(1000 + ms));
            assert_eq!(p.too_far_behind(t + MS(ms)), None);
        }
        p.lag(t + MS(1000), MS(2000));
        assert_eq!(p.too_far_behind(t + MS(1000)), Some(MS(2000)));
        p.skipped();
        assert_eq!(p.too_far_behind(t + MS(1000)), None);
        // short of the threshold once: it starts again
        p.lag(t + MS(1050), MS(1500));
        p.lag(t + MS(1500), MS(999));
        p.lag(t + MS(1550), MS(1500));
        assert_eq!(p.too_far_behind(t + MS(2100)), None);
    }

    #[test]
    fn the_switches() {
        assert_eq!(Config::from_vars(|_| None), Config::DEFAULT);
        let c = Config::from_vars(|n| match n {
            "LIVI_VIDEO_PACE" => Some(" 1 ".into()),
            "LIVI_VIDEO_PACE_QUEUED" => Some("1".into()),
            "LIVI_VIDEO_PACE_LAG_MS" => Some("700".into()),
            _ => None,
        });
        assert_eq!((c.on, c.queued, c.lag), (true, 4, MS(700)));
        assert!(!Config::from_vars(|_| Some("0".into())).on);
    }
}
