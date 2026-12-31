// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The touch panel's calibration on the screen: four crosses, then a fifth to
//! prove the result (`ui/touch_calibration.slint`).
//!
//! It works on the panel's raw values (`touch::Touch::raw`), so it does not
//! matter how wrong the matrix in use is. That one stays in use until the
//! fifth cross has been hit with the new one: a bad calibration, or one left
//! alone, changes nothing.

use std::time::{Duration, Instant};

use livi_ui_model::settings::custom::touch::TARGETS;
use livi_ui_model::settings::touch_panel::{calibrate, off};

/// Closed after this long without a touch.
pub const IDLE: Duration = Duration::from_secs(30);
/// How long there is to hit the fifth cross.
pub const CONFIRM: Duration = Duration::from_secs(15);
/// The fifth cross: off both axes, so that a turned result misses it.
pub const CHECK: (f64, f64) = (0.75, 0.25);
/// How close to it is a hit (a fraction of each axis).
const HIT: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Nothing,
    /// Something else is to be shown.
    Changed,
    /// The new matrix, proven: to be used and kept.
    Done([f64; 6]),
}

#[derive(Debug)]
pub struct Calibration {
    /// The raw points touched so far, one per cross.
    touched: Vec<(f64, f64)>,
    /// The matrix to prove, once all four are touched.
    new: Option<[f64; 6]>,
    /// The raw values of the finger on the glass.
    finger: Vec<(f64, f64)>,
    until: Instant,
    /// The last try was refused, or the fifth cross missed.
    again: bool,
}

/// What the screen shows.
#[derive(Debug, PartialEq)]
pub struct View {
    pub target: (f64, f64),
    pub title: &'static str,
    pub hint: String,
}

impl Calibration {
    pub fn new(now: Instant) -> Self {
        Self {
            touched: Vec::new(),
            new: None,
            finger: Vec::new(),
            until: now + IDLE,
            again: false,
        }
    }

    /// A finger on the glass (raw fractions), or lifted.
    pub fn heard(&mut self, finger: Option<(f64, f64)>, now: Instant) -> Step {
        if let Some(at) = finger {
            self.finger.push(at);
            if self.new.is_none() {
                self.until = now + IDLE;
            }
            return Step::Nothing;
        }
        let Some(at) = median(&std::mem::take(&mut self.finger)) else {
            return Step::Nothing;
        };
        if let Some(m) = self.new {
            if off(&m, at, CHECK) <= HIT {
                return Step::Done(m);
            }
            self.again = true;
            return Step::Changed;
        }
        self.touched.push(at);
        if self.touched.len() == TARGETS.len() {
            self.new = calibrate(&self.touched);
            self.again = self.new.is_none();
            self.touched.clear();
            if self.new.is_some() {
                self.until = now + CONFIRM;
            }
        }
        Step::Changed
    }

    /// The time left; zero: to be closed.
    pub fn left(&self, now: Instant) -> Duration {
        self.until.saturating_duration_since(now)
    }

    pub fn view(&self) -> View {
        if self.new.is_some() {
            return View {
                target: CHECK,
                title: if self.again { "Missed. Touch it again" } else { "Touch this cross to finish" },
                hint: "The old calibration returns after 15 seconds".into(),
            };
        }
        let n = self.touched.len();
        View {
            target: TARGETS[n.min(TARGETS.len() - 1)],
            title: if self.again && n == 0 {
                "That did not fit. Once more"
            } else {
                "Touch the middle of the cross"
            },
            hint: format!("{} of {} · Back cancels", n + 1, TARGETS.len()),
        }
    }
}

/// Each axis' middle value: a stray one while the finger lands or lifts does
/// not count.
fn median(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let middle = |axis: fn(&(f64, f64)) -> f64| {
        let mut values: Vec<f64> = points.iter().map(axis).collect();
        values.sort_by(f64::total_cmp);
        values.get(values.len() / 2).copied()
    };
    Some((middle(|p| p.0)?, middle(|p| p.1)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrored and shifted.
    fn panel((x, y): (f64, f64)) -> (f64, f64) {
        (0.95 - x * 0.85, y * 0.8 + 0.12)
    }

    fn tap(c: &mut Calibration, at: (f64, f64), now: Instant) -> Step {
        assert_eq!(c.heard(Some(panel(at)), now), Step::Nothing);
        c.heard(None, now)
    }

    #[test]
    fn four_crosses_and_a_fifth_give_the_matrix() {
        let now = Instant::now();
        let mut c = Calibration::new(now);
        for (n, target) in TARGETS.into_iter().enumerate() {
            assert_eq!(c.view().target, target);
            assert!(c.view().hint.starts_with(&format!("{} of 4", n + 1)));
            assert_eq!(tap(&mut c, target, now), Step::Changed);
        }
        assert_eq!(c.view().target, CHECK);
        let Step::Done(m) = tap(&mut c, CHECK, now) else {
            panic!("{c:?}")
        };
        assert!(off(&m, panel((0.3, 0.8)), (0.3, 0.8)) < 1e-6);
    }

    #[test]
    fn a_wrong_touch_starts_it_again() {
        let now = Instant::now();
        let mut c = Calibration::new(now);
        for target in [TARGETS[0], TARGETS[1], (0.5, 0.5), TARGETS[3]] {
            tap(&mut c, target, now);
        }
        assert_eq!((c.view().target, c.view().title), (TARGETS[0], "That did not fit. Once more"));
        for target in TARGETS {
            tap(&mut c, target, now);
        }
        assert_eq!(c.view().target, CHECK);
    }

    #[test]
    fn a_miss_may_be_repeated_but_the_time_runs() {
        let now = Instant::now();
        let mut c = Calibration::new(now);
        for target in TARGETS {
            tap(&mut c, target, now);
        }
        let later = now + CONFIRM - Duration::from_secs(1);
        assert_eq!(tap(&mut c, (0.25, 0.75), later), Step::Changed);
        assert_eq!(c.view().title, "Missed. Touch it again");
        assert_eq!(c.left(later), Duration::from_secs(1), "a miss gives no more time");
        assert_eq!(c.left(now + CONFIRM), Duration::ZERO);
    }

    #[test]
    fn it_closes_when_nobody_touches_it() {
        let now = Instant::now();
        let mut c = Calibration::new(now);
        assert_eq!(c.left(now), IDLE);
        let later = now + IDLE - Duration::from_secs(1);
        tap(&mut c, TARGETS[0], later);
        assert_eq!(c.left(later), IDLE, "each touch gives the time again");
        assert_eq!(c.left(later + IDLE), Duration::ZERO);
    }

    #[test]
    fn stray_values_do_not_count() {
        assert_eq!(median(&[(0.0, 1.0), (0.4, 0.5), (0.41, 0.5), (0.4, 0.51), (1.0, 0.0)]), Some((0.4, 0.5)));
        assert_eq!(median(&[]), None);
        let mut c = Calibration::new(Instant::now());
        assert_eq!(c.heard(None, Instant::now()), Step::Nothing, "a lift without a touch");
    }
}
