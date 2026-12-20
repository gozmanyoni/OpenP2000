// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: each picture of a stream's first seconds, from its arrival to the screen.
//!
//! On the car (2026-12-19, run18) the CarPlay video seemed to appear picture by picture at the
//! start: every picture was shown (rx = shown = 125, none dropped) but late (first window decoder
//! latency p50 512 ms, p95 924 ms; the next 7.75 / 12.25 ms) with only about 3 queued. Whether
//! that is a real queue, a picture that only comes out when the next one goes in, or the CPU
//! being taken, needs each picture's times. For [`WINDOW`] after the stream's first picture came
//! to the player, each picture's times are kept (ms after that first arrival): when it came to the
//! player (`arrived`), went into appsrc (`fed`, with the pictures queued then: fed and not yet
//! out of the decoder), came out of the decoder (`out`) and reached the sink (`sink`, for the
//! ARK layer the moment it is put on screen). Columns are matched by order: a picture skipped
//! before the decoder (a flush, waiting for a keyframe) shifts the later ones, so the counts are
//! printed too. Written once, in a few packed lines, when the window is over (on the next
//! picture) or when the player goes. `LIVI_VIDEO_START_TRACE=1` turns it on (default off).

use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long after the first picture's arrival the pictures are traced.
pub const WINDOW: Duration = Duration::from_secs(5);

/// Pictures kept per column at most.
const MAX: usize = 400;

/// Pictures per written line.
const PER_LINE: usize = 20;

pub fn on() -> bool {
    on_from(std::env::var("LIVI_VIDEO_START_TRACE").ok().as_deref())
}

fn on_from(v: Option<&str>) -> bool {
    v.is_some_and(|v| v.trim() == "1")
}

#[derive(Debug, Default)]
struct Cols {
    start: Option<Instant>,
    arrived: Vec<u32>,
    fed: Vec<(u32, u16)>,
    out: Vec<u32>,
    sink: Vec<u32>,
    written: bool,
}

#[derive(Debug, Default)]
pub struct StartPics {
    cols: Mutex<Cols>,
}

impl StartPics {
    fn cols(&self) -> std::sync::MutexGuard<'_, Cols> {
        self.cols.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The ms since the first arrival, or None once the window is over (or nothing came yet,
    /// for all but `arrived`).
    fn at(c: &mut Cols, now: Instant, first: bool) -> Option<u32> {
        if c.written {
            return None;
        }
        let start = match c.start {
            Some(s) => s,
            None if first => *c.start.insert(now),
            None => return None,
        };
        let since = now.saturating_duration_since(start);
        (since < WINDOW).then_some(since.as_millis() as u32)
    }

    /// A picture came to the player.
    pub fn arrived(&self, now: Instant) {
        let mut c = self.cols();
        if let Some(ms) = Self::at(&mut c, now, true)
            && c.arrived.len() < MAX
        {
            c.arrived.push(ms);
        }
    }

    /// A picture went into appsrc, `queued` pictures fed and not yet out of the decoder.
    pub fn fed(&self, now: Instant, queued: usize) {
        let mut c = self.cols();
        if let Some(ms) = Self::at(&mut c, now, false)
            && c.fed.len() < MAX
        {
            c.fed.push((ms, queued.min(u16::MAX as usize) as u16));
        }
    }

    /// A picture came out of the decoder.
    pub fn out(&self, now: Instant) {
        let mut c = self.cols();
        if let Some(ms) = Self::at(&mut c, now, false)
            && c.out.len() < MAX
        {
            c.out.push(ms);
        }
    }

    /// A picture reached the sink.
    pub fn sink(&self, now: Instant) {
        let mut c = self.cols();
        if let Some(ms) = Self::at(&mut c, now, false)
            && c.sink.len() < MAX
        {
            c.sink.push(ms);
        }
    }

    /// The lines, once: when the window is over at `now`, or at any time with `force` (the
    /// player goes). None before, after, or with nothing traced.
    pub fn lines(&self, player: usize, now: Instant, force: bool) -> Option<Vec<String>> {
        let mut c = self.cols();
        let start = c.start?;
        if c.written || (!force && now.saturating_duration_since(start) < WINDOW) {
            return None;
        }
        c.written = true;
        Some(write(player, &c))
    }
}

fn write(player: usize, c: &Cols) -> Vec<String> {
    let n = c
        .arrived
        .len()
        .max(c.fed.len())
        .max(c.out.len())
        .max(c.sink.len());
    let mut lines = vec![format!(
        "[gst_video] start pictures, player {player}: {} arrived, {} fed, {} out of the decoder, {} at the sink in the first {} ms (each i:arrived/fed qQUEUED/out/sink, ms after the first arrival; - none)",
        c.arrived.len(),
        c.fed.len(),
        c.out.len(),
        c.sink.len(),
        WINDOW.as_millis()
    )];
    let ms = |v: Option<&u32>| v.map_or_else(|| "-".to_owned(), u32::to_string);
    for from in (0..n).step_by(PER_LINE) {
        let mut line = format!("[gst_video] start pictures, player {player}:");
        for i in from..n.min(from + PER_LINE) {
            let fed = c
                .fed
                .get(i)
                .map_or_else(|| "-".to_owned(), |(at, q)| format!("{at}q{q}"));
            let _ = write!(
                line,
                " {i}:{}/{fed}/{}/{}",
                ms(c.arrived.get(i)),
                ms(c.out.get(i)),
                ms(c.sink.get(i))
            );
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn each_picture_gets_its_times_in_packed_lines() {
        let p = StartPics::default();
        let t = Instant::now();
        // nothing before the first arrival
        p.out(t);
        assert!(p.lines(0, t + WINDOW, true).is_none());
        p.arrived(t);
        p.fed(t + MS(2), 0);
        p.arrived(t + MS(33));
        p.fed(t + MS(33), 1);
        p.out(t + MS(340));
        p.sink(t + MS(352));
        assert!(p.lines(0, t + MS(4999), false).is_none(), "the window runs");
        // after the window: not kept
        p.out(t + WINDOW);
        let lines = p.lines(0, t + WINDOW, false).unwrap();
        assert_eq!(
            lines,
            [
                "[gst_video] start pictures, player 0: 2 arrived, 2 fed, 1 out of the decoder, 1 at the sink in the first 5000 ms (each i:arrived/fed qQUEUED/out/sink, ms after the first arrival; - none)",
                "[gst_video] start pictures, player 0: 0:0/2q0/340/352 1:33/33q1/-/-",
            ]
        );
        // once
        assert!(p.lines(0, t + WINDOW, true).is_none());
        p.arrived(t + WINDOW + MS(10));
        assert!(p.lines(0, t + WINDOW * 2, true).is_none());
    }

    #[test]
    fn a_long_start_is_cut_into_lines_and_capped() {
        let p = StartPics::default();
        let t = Instant::now();
        for i in 0..(MAX as u64 + 50) {
            p.arrived(t + MS(i * 10));
        }
        let lines = p.lines(1, t + MS(10), true).unwrap();
        assert_eq!(lines.len(), 1 + MAX.div_ceil(PER_LINE));
        assert!(lines[1].starts_with("[gst_video] start pictures, player 1: 0:0/-/-/- 1:10/-/-/-"));
    }

    #[test]
    fn the_switch() {
        assert!(!on_from(None), "off unless asked for");
        assert!(on_from(Some(" 1 ")));
        assert!(!on_from(Some("0")));
    }
}
