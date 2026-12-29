// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The drive recorder's laps. The driver presses once at the start and finish line; after that
//! each time the car's position goes over that line the same way ends a lap. Without a
//! position every press ends one.
//!
//! The car tells its position about twice a second. Between two of them the way is taken as
//! straight and even, for the press as for each time over the line, so that a delay
//! of the position is in both and falls out. Tenths of a second, no finer: how good the times
//! are on a track is not known.
//!
//! No `Debug` on anything with a position: none is to end up in a log.

/// Degrees north and east.
pub type Place = (f64, f64);

/// m: over the line within so much of where it was set.
const BESIDE: f64 = 25.0;
/// m: so far away before the line counts again.
const AWAY: f64 = 60.0;
/// m between two places that give a direction.
const MOVED: f64 = 3.0;
/// s between two places; after more nobody knows the way.
const APART: f64 = 3.0;
/// m/s: faster is a jump of the position.
const JUMP: f64 = 100.0;

struct Line {
    at: Place,
    /// East and north, of length 1.
    way: (f64, f64),
}

#[derive(Default)]
pub struct Laps {
    line: Option<Line>,
    /// The press whose place, or direction, is still to come.
    pending: Option<(f64, Option<Place>)>,
    last: Option<(f64, Place)>,
    began: Option<f64>,
    away: bool,
    /// Tenths of a second.
    times: Vec<u16>,
}

/// East and north of `from`, m.
fn metres(from: Place, to: Place) -> (f64, f64) {
    ((to.1 - from.1) * 111_195.0 * from.0.to_radians().cos(), (to.0 - from.0) * 111_195.0)
}

fn between(a: Place, b: Place, part: f64) -> Place {
    (a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part)
}

/// To a tenth, as the log has it.
fn tenth(at: f64) -> f64 {
    (at * 10.0).round() / 10.0
}

impl Laps {
    /// The driver's press at `at`, s. The time to mark, unless the line has just been counted.
    /// `placed`: positions come.
    pub fn press(&mut self, at: f64, placed: bool) -> Option<f64> {
        if placed && (self.line.is_some() && !self.away || self.pending.is_some()) {
            return None;
        }
        self.pending = placed.then_some((at, None));
        Some(self.over(at))
    }

    /// The next place. The time at which the car went over the line since the last one.
    pub fn place(&mut self, at: f64, place: Place) -> Option<f64> {
        let last = self.last.filter(|(then, _)| at - then <= APART);
        if let Some((then, from)) = last {
            let (east, north) = metres(from, place);
            if at <= then || east.hypot(north) > JUMP * (at - then) {
                return None;
            }
        }
        self.last = Some((at, place));
        let (then, from) = last?;
        self.set(then, from, at, place);
        let line = self.line.as_ref()?;
        let along = |p: Place| {
            let (east, north) = metres(line.at, p);
            (east * line.way.0 + north * line.way.1, (east * line.way.1 - north * line.way.0).abs())
        };
        let ((a, _), (b, _)) = (along(from), along(place));
        let mut over = None;
        if self.away && a < 0.0 && b >= 0.0 {
            let part = a / (a - b);
            if along(between(from, place, part)).1 <= BESIDE {
                over = Some(then + part * (at - then));
            }
        }
        if let Some(at) = over {
            return Some(self.over(at));
        }
        let (east, north) = metres(line.at, place);
        self.away |= east.hypot(north) > AWAY;
        None
    }

    /// The line, once the place of the press and a direction are known.
    fn set(&mut self, then: f64, from: Place, at: f64, place: Place) {
        let Some((press, known)) = self.pending else { return };
        if press > at {
            return;
        }
        // (a press before the first of the two: from where that is)
        let line = known.unwrap_or_else(|| between(from, place, ((press - then) / (at - then)).clamp(0.0, 1.0)));
        let (east, north) = metres(from, place);
        let way = east.hypot(north);
        if way < MOVED {
            self.pending = Some((press, Some(line)));
            return;
        }
        (self.line, self.pending, self.away) = (Some(Line { at: line, way: (east / way, north / way) }), None, false);
    }

    fn over(&mut self, at: f64) -> f64 {
        let at = tenth(at);
        if let Some(began) = self.began.replace(at) {
            self.times.push(((at - began) * 10.0).round().clamp(1.0, 65_534.0) as u16);
        }
        self.away = false;
        at
    }

    /// When the lap that is being driven began.
    pub fn began(&self) -> Option<f64> {
        self.began
    }

    pub fn times(&self) -> &[u16] {
        &self.times
    }

    pub fn best(&self) -> Option<u16> {
        self.times.iter().copied().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A place on a circle of 2 km around, `way` m from its south, driven to the east.
    fn round(way: f64) -> Place {
        let (r, a) = (2000.0 / std::f64::consts::TAU, way / 2000.0 * std::f64::consts::TAU);
        let (east, north) = (r * a.sin(), -r * a.cos());
        (-37.0 + north / 111_195.0, 145.0 + east / 111_195.0 / (-37.0f64).to_radians().cos())
    }

    /// Two places a second at `speed` m/s; what is marked. `off`: when they come, s.
    fn go(laps: &mut Laps, from: f64, to: f64, speed: f64, off: f64) -> Vec<f64> {
        let count = ((to - from) * 2.0) as u32;
        (0..count).map(|i| from + off + f64::from(i) / 2.0).filter_map(|at| laps.place(at, round(speed * at))).collect()
    }

    #[test]
    fn one_press_then_by_itself() {
        // 40 m/s: 50 s a lap
        let mut laps = Laps::default();
        assert!(go(&mut laps, 0.0, 20.0, 40.0, 0.17).is_empty() && laps.began().is_none());
        assert_eq!(laps.press(20.0, true), Some(20.0));
        let marks = go(&mut laps, 20.0, 180.0, 40.0, 0.17);
        assert_eq!(marks.len(), 3, "{marks:?}");
        assert!(laps.times().iter().all(|t| t.abs_diff(500) <= 1), "{:?}", laps.times());
        assert!(laps.best().is_some_and(|b| b.abs_diff(500) <= 1));
        assert!((laps.began().unwrap() - 170.0).abs() < 0.15);
    }

    #[test]
    fn what_is_no_lap() {
        let mut laps = Laps::default();
        go(&mut laps, 0.0, 10.0, 40.0, 0.0);
        laps.press(10.0, true);
        go(&mut laps, 10.0, 11.0, 40.0, 0.0);
        assert_eq!(laps.press(11.0, true), None, "still at the line");
        // back over it the other way, and over it far beside
        for (at, way) in [(12.0, 500.0), (13.0, 450.0), (14.0, 390.0), (15.0, 330.0)] {
            assert_eq!(laps.place(at, round(way)), None);
        }
        let beside = |way: f64| (round(way).0, round(way).1 + 45.0 / 111_195.0);
        for (at, way) in [(16.0, 330.0), (17.0, 380.0), (18.0, 440.0), (19.0, 480.0)] {
            assert_eq!(laps.place(at, beside(way)), None);
        }
        assert_eq!(laps.place(19.1, (0.0, 0.0)), None, "a jump");
        assert!(laps.times().is_empty());
    }

    #[test]
    fn standing_at_the_line_or_without_a_position() {
        let mut laps = Laps::default();
        // (it stands, and its place trembles)
        for i in 0..40 {
            let shake = f64::from(i % 3) * 0.6;
            laps.place(f64::from(i) / 2.0, round(shake));
            if i == 20 {
                assert!(laps.press(10.2, true).is_some());
            }
        }
        assert!(laps.line.is_none() && laps.times().is_empty());
        for i in 0..140 {
            let t = f64::from(i) / 2.0;
            laps.place(20.0 + t, round(40.0 * t));
        }
        assert_eq!(laps.times().len(), 1);
        assert!(laps.times()[0].abs_diff(598) <= 2, "9.8 s standing and 50 s: {:?}", laps.times());
        let mut hand = Laps::default();
        assert_eq!([5.0, 65.24, 120.0].map(|at| hand.press(at, false).is_some()), [true; 3]);
        assert_eq!((hand.times(), hand.best()), (&[602, 548][..], Some(548)));
    }
}
