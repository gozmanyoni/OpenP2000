// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The drive recorder's timers: the car's speed in, times out. No files, no clock.
//!
//! They start by themselves. 0-100 km/h, 0-60 mph and the quarter mile start with
//! the car standing for [`REST`]; 100-200 and 80-120 as the lower speed is
//! passed upwards. A run ends without a result when the speed falls [`DROP`]
//! below its highest, when samples are missing, in reverse, or after [`LONGEST`].
//!
//! The car sends its speed every 0.1 s, but it comes here with some delay, so the
//! message's own count says when it was sent ([`Steps`]). The start lies between two
//! messages: a line through the first two that move finds it. By a simulation that is
//! good for 0.01 s (OpenP2000, research/drive-recorder/timer-sim.py); the car's own error
//! of speed comes on top and is not known. So tenths are shown, not hundredths.

use std::time::Instant;

pub const TESTS: usize = 5;
pub const TO_100: usize = 0;
pub const TO_200: usize = 1;
pub const TO_120: usize = 2;
pub const TO_60_MPH: usize = 3;
pub const QUARTER: usize = 4;

/// s, standing, before a start counts.
const REST: f64 = 1.0;
/// km/h
const DROP: f64 = 3.0;
/// s
const LONGEST: f64 = 30.0;
const QUARTER_MILE: f64 = 402.336;
const MPH_60: f64 = 96.560_64;
/// Those that start with the lower speed: which one, from, to.
const ROLLING: [(usize, f64, f64); 2] = [(TO_200, 100.0, 200.0), (TO_120, 80.0, 120.0)];

/// When a sample was sent, in s from any beginning; `None`: too much is missing before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct When {
    pub at: f64,
    /// Samples are missing between the last one and this.
    pub gap: bool,
}

/// Times the samples by their count (0 to 14). As the car's own bus has it the
/// count is the sender's, one each 20 ms, of which every fifth message comes through;
/// in two recordings it was one a message. The one that fits the time of arrival counts.
#[derive(Default)]
pub struct Steps {
    last: Option<(Instant, u8, f64)>,
}

impl Steps {
    /// How far count and arrival may be apart, s.
    const APART: f64 = 0.15;
    /// More than this between two samples is a gap, s.
    const GAP: f64 = 0.25;

    /// `None`: the same message again.
    pub fn at(&mut self, heard: Instant, count: u8) -> Option<When> {
        let Some((before, last, at)) = self.last else {
            self.last = Some((heard, count, 0.0));
            return Some(When { at: 0.0, gap: true });
        };
        let passed = heard.saturating_duration_since(before).as_secs_f64();
        let steps = (count + 15 - last) % 15;
        if steps == 0 && passed < Self::APART {
            return None;
        }
        // (once round is 0.3 s, or 1.5 s where each message counts one)
        let nearest = |unit: f64| {
            let round = 15.0 * unit;
            let one = f64::from(steps) * unit;
            let time = one + ((passed - one) / round).round().max(0.0) * round;
            if time > 0.0 { time } else { round }
        };
        let (a, b) = (nearest(0.02), nearest(0.1));
        let by_count = if (a - passed).abs() <= (b - passed).abs() { a } else { b };
        let sure = (by_count - passed).abs() <= Self::APART;
        let step = if sure { by_count } else { passed };
        let when = When { at: at + step, gap: !sure || step > Self::GAP };
        self.last = Some((heard, count, when.at));
        Some(when)
    }
}

/// One sample of the car's speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub when: When,
    /// km/h
    pub speed: f64,
    pub backwards: bool,
    pub engine: bool,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    began: f64,
    top: f64,
    /// m
    way: f64,
}

#[derive(Clone, Copy, Debug, Default)]
enum Start {
    #[default]
    None,
    /// Standing since.
    Rest(f64),
    /// The first sample that moves, and the last that did not.
    First { rest: f64, at: f64, speed: f64 },
    Running(Run),
}

/// What came of the time between two halts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Outcome {
    /// s, the shortest if there were several.
    pub times: [Option<f64>; TESTS],
    /// There was a start from standing.
    pub started: bool,
}

#[derive(Default)]
pub struct Timers {
    last: Option<Sample>,
    start: Start,
    rolling: [Option<Run>; ROLLING.len()],
    so_far: Outcome,
    moving: bool,
}

impl Timers {
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// The outcome, once the car stands.
    pub fn hear(&mut self, s: Sample) -> Option<Outcome> {
        let at = s.when.at;
        let last = self.last.replace(s).filter(|_| !s.when.gap);
        if s.when.gap || s.backwards {
            // (with a gap nobody knows whether it stood)
            self.start = Start::None;
            self.rolling = [None; ROLLING.len()];
        }
        if s.speed <= 0.0 {
            self.rolling = [None; ROLLING.len()];
            if !matches!(self.start, Start::Rest(_)) {
                self.start = Start::Rest(at);
            }
            let halted = std::mem::take(&mut self.moving);
            return halted.then(|| std::mem::take(&mut self.so_far));
        }
        self.moving = true;
        if let Some(last) = last.filter(|_| !s.backwards) {
            self.standing(last, s);
            self.passing(last, s);
        }
        None
    }

    fn done(&mut self, test: usize, time: f64) {
        let best = &mut self.so_far.times[test];
        *best = Some(best.map_or(time, |b| b.min(time)));
    }

    fn standing(&mut self, last: Sample, s: Sample) {
        let at = s.when.at;
        match self.start {
            Start::None => {}
            Start::Rest(since) => {
                let ready = last.speed <= 0.0 && last.when.at - since >= REST && s.engine;
                self.start = if ready { Start::First { rest: last.when.at, at, speed: s.speed } } else { Start::None };
            }
            Start::First { rest, at: first, speed } => {
                self.so_far.started = true;
                self.start = Start::None;
                if s.speed > speed {
                    let began = (first - speed * (at - first) / (s.speed - speed)).clamp(rest, first);
                    let way = speed / 3.6 * (first - began) / 2.0;
                    self.run(Run { began, top: speed, way }, last, s);
                }
            }
            Start::Running(run) => self.run(run, last, s),
        }
    }

    /// A step of the run from standing.
    fn run(&mut self, mut run: Run, last: Sample, s: Sample) {
        let step = (last.speed + s.speed) / 7.2 * (s.when.at - last.when.at);
        for (test, goal) in [(TO_100, 100.0), (TO_60_MPH, MPH_60)] {
            if let Some(at) = passed(last, s, goal)
                && run.top < goal
            {
                self.done(test, at - run.began);
            }
        }
        if run.way < QUARTER_MILE && run.way + step >= QUARTER_MILE {
            let part = (QUARTER_MILE - run.way) / step;
            self.done(QUARTER, last.when.at + part * (s.when.at - last.when.at) - run.began);
        }
        run.way += step;
        run.top = run.top.max(s.speed);
        let over = s.speed < run.top - DROP || s.when.at - run.began > LONGEST;
        self.start = if over { Start::None } else { Start::Running(run) };
    }

    fn passing(&mut self, last: Sample, s: Sample) {
        for (i, (test, from, to)) in ROLLING.into_iter().enumerate() {
            if let Some(began) = passed(last, s, from) {
                self.rolling[i] = Some(Run { began, top: from, way: 0.0 });
            }
            let Some(mut run) = self.rolling[i] else { continue };
            if let Some(at) = passed(last, s, to) {
                self.done(test, at - run.began);
                self.rolling[i] = None;
                continue;
            }
            run.top = run.top.max(s.speed);
            let over = s.speed < run.top - DROP || s.when.at - run.began > LONGEST;
            self.rolling[i] = (!over).then_some(run);
        }
    }
}

/// When the speed came to `goal`, if between these two.
fn passed(last: Sample, s: Sample, goal: f64) -> Option<f64> {
    let part = (goal - last.speed) / (s.speed - last.speed);
    (last.speed < goal && goal <= s.speed).then(|| last.when.at + part * (s.when.at - last.when.at))
}

/// A time as it is kept, in hundredths of a second.
pub fn hundredths(time: f64) -> u16 {
    (time * 100.0).round().clamp(1.0, 65_535.0) as u16
}

/// As it is shown: in tenths.
pub fn tenths(time: u16) -> u16 {
    (time + 5) / 10
}

// ------------------------------------------------------- the page on the panel

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    NoData,
    Ready,
    Timing,
    /// The car stands, after a run as fast as the best before it, or a slower one.
    Best,
    Result,
    NotCounted,
}

/// The fourth page: 0-100, then 100-200, the quarter mile and what to
/// compare with, all in hundredths of a second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Board {
    pub stage: Stage,
    pub time: Option<u16>,
    pub rows: [Option<u16>; 3],
}

impl Board {
    /// `best`: before the run it is about.
    pub fn after(times: [Option<u16>; TESTS], best: [Option<u16>; TESTS]) -> Self {
        let time = times[TO_100];
        let stage = match (time, best[TO_100]) {
            (Some(t), Some(b)) if tenths(t) > tenths(b) => Stage::Result,
            (Some(_), _) => Stage::Best,
            _ if times[TO_200].is_some() || times[QUARTER].is_some() => Stage::Result,
            _ => Stage::NotCounted,
        };
        Self { stage, time, rows: [times[TO_200], times[QUARTER], best[TO_100]] }
    }

    pub fn waiting(stage: Stage, best: [Option<u16>; TESTS]) -> Self {
        let ready = stage == Stage::Ready;
        let row = |test: usize| best[test].filter(|_| ready);
        Self { stage, time: None, rows: [row(TO_200), row(QUARTER), best[TO_100]] }
    }

    /// How many of `all` segments are lit: the best's share of the time, all of
    /// them only for a time as good.
    pub fn lit(&self, all: usize) -> usize {
        match (self.stage, self.time, self.rows[2]) {
            (Stage::Best, ..) => all,
            (Stage::Result, Some(time), Some(best)) => (all * usize::from(tenths(best)) / usize::from(tenths(time).max(1))).min(all - 1),
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Samples of `speed` (s to km/h) from `from` to `to`, by the car's clock.
    fn drive(t: &mut Timers, from: f64, to: f64, speed: impl Fn(f64) -> f64) -> Vec<Outcome> {
        let steps = ((to - from) * 10.0).round() as usize;
        let sample = |i: usize| {
            let at = from + i as f64 / 10.0;
            let speed = (speed(at) * 10.0).round() / 10.0;
            Sample { when: When { at, gap: false }, speed: speed.max(0.0), backwards: false, engine: true }
        };
        (0..steps).filter_map(|i| t.hear(sample(i))).collect()
    }

    /// 0-100 in `T`, on and on to some 250; the start at 5.03 s.
    const T: f64 = 4.6;
    fn pull(at: f64) -> f64 {
        let t = at - 5.03;
        if t <= 0.0 { 0.0 } else { 260.0 * (1.0 - (-t / T * (260.0f64 / 160.0).ln()).exp()) }
    }
    /// When `pull` is at `v`, from the start.
    fn when(v: f64) -> f64 {
        T * (260.0 / (260.0 - v)).ln() / (260.0f64 / 160.0).ln()
    }

    #[test]
    fn a_whole_run() {
        let mut t = Timers::default();
        assert!(drive(&mut t, 0.0, 20.0, pull).is_empty() && t.moving(), "nothing is said while it moves");
        let out = drive(&mut t, 20.0, 40.0, |at| pull(20.0) - (at - 20.0) * 30.0);
        let [out] = out[..] else { panic!("{out:?}") };
        assert!(!t.moving() && out.started);
        // the quarter mile by small steps
        let (mut way, mut quarter) = (0.0, 0.0);
        while way < QUARTER_MILE {
            way += pull(5.03 + quarter + 0.0005) / 3.6 * 0.001;
            quarter += 0.001;
        }
        for (test, want) in [when(100.0), when(200.0) - when(100.0), when(120.0) - when(80.0), when(MPH_60), quarter].into_iter().enumerate() {
            let got = out.times[test].unwrap();
            assert!((got - want).abs() < 0.02, "{test}: {got} for {want}");
        }
        assert!(drive(&mut t, 40.0, 50.0, |_| 0.0).is_empty(), "once");
    }

    #[test]
    fn what_does_not_count() {
        let stop = |t: &mut Timers, from: f64| drive(t, from, from + 1.0, |_| 0.0);
        // lifted at 70
        let mut t = Timers::default();
        drive(&mut t, 0.0, 7.0, pull);
        drive(&mut t, 7.0, 8.0, |at| pull(7.0) - (at - 7.0) * 10.0);
        drive(&mut t, 8.0, 12.0, |at| pull(at - 1.0));
        let out = stop(&mut t, 12.0)[0];
        assert_eq!((out.started, out.times[TO_100], out.times[QUARTER]), (true, None, None));
        assert!(out.times[TO_120].is_some(), "80-120 did not lift");
        // no rest before it, the engine off, backwards, or a gap
        let mut t = Timers::default();
        drive(&mut t, 4.5, 14.0, pull);
        assert_eq!(stop(&mut t, 14.0)[0].times[TO_100], None, "half a second of rest");
        for odd in 0..3 {
            let mut t = Timers::default();
            for i in 0..140 {
                let at = f64::from(i) / 10.0;
                let gap = i == 0 || odd == 0 && i == 70;
                t.hear(Sample { when: When { at, gap }, speed: pull(at), backwards: odd == 1 && i == 60, engine: odd != 2 });
            }
            assert_eq!(stop(&mut t, 14.0)[0].times[TO_100], None, "{odd}");
        }
        // a slow drive
        let mut t = Timers::default();
        drive(&mut t, 0.0, 140.0, |at| at - 5.0);
        assert_eq!(stop(&mut t, 140.0)[0].times, [None; TESTS]);
    }

    #[test]
    fn a_dip_below_the_lower_speed_starts_again() {
        let mut t = Timers::default();
        drive(&mut t, 0.0, 3.0, |at| 70.0 + at * 5.0);
        drive(&mut t, 3.0, 3.5, |at| 85.0 - (at - 3.0) * 12.0);
        drive(&mut t, 3.5, 10.0, |at| 79.0 + (at - 3.5) * 10.0);
        let out = drive(&mut t, 10.0, 10.2, |_| 0.0)[0];
        assert!((out.times[TO_120].unwrap() - 4.0).abs() < 0.02 && !out.started, "{out:?}");
    }

    #[test]
    fn the_count_tells_the_time() {
        let begun = Instant::now();
        let at = |ms: u64| begun + Duration::from_millis(ms);
        let mut s = Steps::default();
        assert!(s.at(at(0), 3).unwrap().gap, "nothing is known before the first");
        let mut step = |ms, count| s.at(at(ms), count).map(|w| ((w.at * 100.0).round() as i32, w.gap));
        assert_eq!(step(130, 8), Some((10, false)), "late");
        assert_eq!(step(201, 13), Some((20, false)));
        assert_eq!(step(203, 13), None, "said twice");
        assert_eq!(step(390, 8), Some((40, false)), "one is missing");
        assert_eq!(step(500, 12), Some((48, false)), "one of four, as in the recording");
        assert_eq!(step(800, 12), Some((78, true)), "all round: 0.3 s");
        assert_eq!(step(1290, 7), Some((128, true)), "0.5 s");
        // one a message
        let mut s = Steps::default();
        s.at(at(0), 14);
        let mut step = |ms, count| s.at(at(ms), count).map(|w| ((w.at * 100.0).round() as i32, w.gap));
        assert_eq!([step(100, 0), step(230, 1), step(400, 3)], [Some((10, false)), Some((20, false)), Some((40, false))]);
    }

    #[test]
    fn what_the_panel_says() {
        let best = [Some(456), Some(1180), None, None, Some(1290)];
        let run = |time| Board::after([Some(time), None, None, None, Some(1265)], best);
        assert_eq!((run(449).stage, run(464).stage, run(465).stage), (Stage::Best, Stage::Best, Stage::Result), "by the tenths that are shown");
        assert_eq!(run(449).rows, [None, Some(1265), Some(456)]);
        assert_eq!((run(449).lit(36), run(470).lit(36), run(900).lit(36)), (36, 35, 18));
        let drawn = Board::after([Some(470), None, None, None, None], [Some(450), None, None, None, None]);
        assert_eq!(drawn.lit(36), 34, "as in the artwork");
        assert_eq!(Board::after([Some(470), None, None, None, None], [None; TESTS]).stage, Stage::Best, "the first");
        assert_eq!(Board::after([None, None, Some(300), Some(440), None], best).stage, Stage::NotCounted);
        assert_eq!(Board::waiting(Stage::Ready, best).rows, [Some(1180), Some(1290), Some(456)]);
        assert_eq!(Board::waiting(Stage::Timing, best).rows, [None, None, Some(456)]);
        assert_eq!((hundredths(4.554), tenths(455), tenths(454)), (455, 46, 45));
    }
}
