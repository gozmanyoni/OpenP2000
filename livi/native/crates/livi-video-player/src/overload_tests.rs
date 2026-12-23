// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: a call in numbers. The phone makes 55 pictures a second, the decoder manages 80,
//! and 35 for the 30 seconds of the call. The pictures go through a model of the phone's send
//! queue and our socket buffer, then through the real [`Backlog`], [`CatchUp`] and [`Pace`], wired
//! up as `Player` does it. A model of the phone, not the phone: how it answers a full window
//! ([`Phone`]) and that it answers a keyframe ask after 473 ms (car, 2026-12-23, run35) are put in.

use crate::catch_up::{self, AtKeyframe, Backlog, CatchUp, Verdict};
use crate::pace::{self, Pace};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const STEP_MS: u64 = 5;
const CALL: std::ops::Range<u64> = 20_000..50_000;
const END: u64 = 80_000;
const ANSWER_MS: u64 = 473;

#[derive(Clone, Copy, PartialEq)]
enum Phone {
    /// Leaves pictures out before it encodes them while four wait to be sent (what the car showed
    /// with a small window on 2026-11-22).
    LeavesOut,
    /// Queues every picture, however long it takes.
    Queues,
}

#[derive(Clone, Copy)]
struct Picture {
    made: u64,
    key: bool,
}

struct Run {
    /// (ms, how old the picture on the screen was when it came up)
    shown: Vec<(u64, u64)>,
    asks: usize,
}

impl Run {
    fn within(&self, from: u64, to: u64) -> impl Iterator<Item = (u64, u64)> + '_ {
        let shown = self.shown.iter().copied();
        shown.filter(move |(at, _)| (from..to).contains(at))
    }

    fn worst(&self, from: u64, to: u64) -> u64 {
        self.within(from, to).map(|(_, age)| age).max().unwrap_or(0)
    }

    fn mean(&self, from: u64, to: u64) -> u64 {
        let (n, sum) = self
            .within(from, to)
            .fold((0, 0), |(n, s), (_, age)| (n + 1, s + age));
        sum / n.max(1)
    }

    /// The longest time without a new picture.
    fn freeze(&self, from: u64, to: u64) -> u64 {
        let at: Vec<u64> = self.within(from, to).map(|(at, _)| at).collect();
        at.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0)
    }

    fn line(&self, name: &str) -> String {
        let ages: Vec<String> = (15_000..END)
            .step_by(5_000)
            .map(|from| self.worst(from, from + 5_000).to_string())
            .collect();
        format!(
            "{name:<34} call: mean {:>5} worst {:>5} ms, {:.0} pictures/s, longest gap {:>4} ms, {} asks | worst per 5 s from 15 s: {}",
            self.mean(CALL.start, CALL.end),
            self.worst(CALL.start, CALL.end),
            self.within(CALL.start, CALL.end).count() as f64 / 30.0,
            self.freeze(CALL.start, CALL.end),
            self.asks,
            ages.join(" ")
        )
    }
}

/// `spent`: the one ask of the old rule is used up (as in run35).
fn run(cfg: catch_up::Config, spent: bool, paced: bool, phone: Phone) -> Run {
    let t = Instant::now();
    let at = |ms: u64| t + Duration::from_millis(ms);
    let mut catch_up = CatchUp::new(cfg);
    let mut pace = Pace::new(pace::Config {
        on: paced,
        ..pace::Config::DEFAULT
    });
    let backlog = Backlog::default();
    let mut last_ask = None;
    if spent {
        // a start backlog of long ago took it
        let ago = t.checked_sub(Duration::from_secs(60)).unwrap();
        let ms = |ms| ago + Duration::from_millis(ms);
        for n in [0, 5000, 5500] {
            catch_up.observe(ms(n), true, 40, Duration::from_millis(900), None);
        }
        assert!(matches!(
            catch_up.keyframe(ms(6000), 40),
            AtKeyframe::Skip { .. }
        ));
    }
    let (mut sending, mut socket, mut queue) = (
        VecDeque::<Picture>::new(),
        VecDeque::<Picture>::new(),
        VecDeque::<Picture>::new(),
    );
    let (mut due, mut credit) = (0.0f64, 0.0f64);
    let mut key_at = None;
    let mut out = Run {
        shown: Vec::new(),
        asks: 0,
    };
    for ms in (0..END).step_by(STEP_MS as usize) {
        let now = at(ms);
        // the phone
        due += 55.0 * STEP_MS as f64 / 1000.0;
        if due >= 1.0 {
            due -= 1.0;
            if phone == Phone::Queues || sending.len() < 4 {
                let key = key_at.is_some_and(|k| ms >= k);
                if key {
                    key_at = None;
                }
                sending.push_back(Picture { made: ms, key });
            }
        }
        // the network and our socket buffer: 160 KB, about 10 KB a picture
        while socket.len() < 16
            && let Some(p) = sending.pop_front()
        {
            socket.push_back(p);
        }
        // the receiver and Player::push
        let (queued, late, decoded) = backlog.now(now);
        let open = catch_up.settled(now) && !catch_up.asked();
        if !pace.holds(now, open, queued, late, decoded) {
            for p in socket.drain(..) {
                pace.lag(now, Duration::from_millis(ms - p.made));
                if p.key {
                    let (queued, late, _) = backlog.now(now);
                    let skips = matches!(catch_up.keyframe(now, queued), AtKeyframe::Skip { .. })
                        || catch_up.skips_unasked(now, queued, late);
                    if skips {
                        queue.clear();
                        backlog.flushed();
                        pace.skipped();
                    }
                }
                backlog.fed(now);
                queue.push_back(p);
                let (queued, late, decoded) = backlog.now(now);
                let far = pace.too_far_behind(now);
                let verdict = match (
                    catch_up.observe(now, decoded > 0, queued, late, last_ask),
                    far,
                ) {
                    (Verdict::Nothing, Some(lag)) => catch_up.lagging(now, queued, lag, last_ask),
                    (v, _) => v,
                };
                if matches!(verdict, Verdict::Ask { .. }) {
                    last_ask = Some(now);
                    key_at = Some(ms + ANSWER_MS);
                    out.asks += 1;
                }
            }
        }
        // the decoder
        let rate = if CALL.contains(&ms) { 35.0 } else { 80.0 };
        credit = (credit + rate * STEP_MS as f64 / 1000.0).min(2.0);
        if credit >= 1.0
            && let Some(p) = queue.pop_front()
        {
            credit -= 1.0;
            backlog.decoded();
            out.shown.push((ms, ms - p.made));
        }
    }
    out
}

const OLD: catch_up::Config = catch_up::Config {
    rearm: false,
    ..catch_up::Config::DEFAULT
};
const NEW: catch_up::Config = catch_up::Config::DEFAULT;

#[test]
fn a_call_with_the_old_rule_and_the_new_ones() {
    let old_spent = run(OLD, true, false, Phone::Queues);
    let old = run(OLD, false, false, Phone::Queues);
    let new = run(NEW, true, false, Phone::Queues);
    let paced = run(NEW, true, true, Phone::LeavesOut);
    let paced_queues = run(NEW, true, true, Phone::Queues);
    for (name, r) in [
        ("old, its ask spent", &old_spent),
        ("old, its ask left", &old),
        ("new", &new),
        ("new, paced, phone leaves out", &paced),
        ("new, paced, phone queues", &paced_queues),
    ] {
        println!("{}", r.line(name));
    }
    // the old rule: later and later as long as the call lasts, and for long after it
    assert!(old_spent.worst(CALL.start, CALL.end) > 10_000);
    assert!(old.worst(CALL.start, CALL.end) > 9_000);
    assert!(old_spent.worst(60_000, 65_000) > 3_000);
    // the new one: bounded, however long the call, and current again soon after it
    assert!(new.worst(CALL.start, CALL.end) < 5_500);
    assert!(new.mean(CALL.start, CALL.end) * 2 < old_spent.mean(CALL.start, CALL.end));
    assert!(new.worst(65_000, END) < 100);
    // paced: under a second behind throughout (what waits in the phone, the socket and the
    // player), no ask, no jump
    assert!(paced.worst(CALL.start, CALL.end) < 900);
    assert!(paced.freeze(CALL.start, CALL.end) < 100);
    assert_eq!(paced.asks, 0);
    // and no worse than the catch-up alone when the phone does not play along
    assert!(paced_queues.worst(CALL.start, CALL.end) < 5_500);
    assert!(paced_queues.worst(65_000, END) < 100);
}

#[test]
fn without_a_call_nothing_changes() {
    for paced in [false, true] {
        for phone in [Phone::LeavesOut, Phone::Queues] {
            let r = run(NEW, false, paced, phone);
            assert_eq!(
                r.worst(5_000, CALL.start),
                run(OLD, false, false, phone).worst(5_000, CALL.start)
            );
            assert!(r.within(0, CALL.start).count() >= 1_095);
        }
    }
}
