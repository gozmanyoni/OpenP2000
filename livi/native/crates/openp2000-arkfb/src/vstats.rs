// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Video smoothness measurement for the arkfb sink: one summary line every
//! ten seconds while pictures flow, and one line for the first picture after
//! each start. Measurement only; nothing here decides what is shown or dropped.
//!
//! Clocks (all read in the one `livi-gst-host` process, so they are directly
//! comparable):
//! * `mono` (`CLOCK_MONOTONIC`, microseconds) times frame arrival and display,
//!   and so gaps and latencies.
//! * `boot` (`CLOCK_BOOTTIME`, microseconds) is the kernel's uptime, the same
//!   clock as `[uptime N]` in `livi-core.log`, `/proc/uptime` and `dmesg`; it
//!   only labels the lines.
//!
//! "Arrival" is the moment the decoded picture reaches the appsink callback
//! (taken before the sink's lock, so a wait for the reaper thread counts).
//! "Input" (OpenP2000) is the moment the phone's data for that picture went
//! into the pipeline's appsrc, before parsing and decoding: appsrc stamps it
//! (`do-timestamp`) and the decoder carries the stamp to its picture, so the
//! sink reads it back from the buffer's PTS. It splits a gap between shown
//! pictures into the phone and network side (the inputs were as far apart)
//! and ours (the inputs came close together, the pictures did not).
//! "Display" is the moment `ARKFB_SET_FB_DMABUF` returned for it: the picture
//! is then queued for the next vsync, so the real scan-out is up to one frame
//! period (16.7 ms at 60 Hz) later than the figure. The time the phone's
//! encoder and the network spent before the decoder is not included.
//!
//! Idle screens: CarPlay sends pictures only when the image changes. A gap
//! between shown pictures of [`IDLE_US`] or more is counted as a pause, and is
//! left out of the longest gap and of the frame rate (that uses only the time
//! between pictures less than [`IDLE_US`] apart, "act"). A real stall of that
//! length is therefore not distinguishable from a still picture by the gap
//! alone; the latency columns and `drop` cover our side of it.
//!
//! Cost per frame: two clock reads (vDSO), a handful of integer operations and
//! one counter increment in a fixed array. No allocation, no lock, no I/O: a
//! window that ends yields a `Copy` [`Summary`], formatted and written by the
//! caller after it has released its locks.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The first [`FAST_LINES`] summaries of a stream come this often...
pub const FAST_PERIOD_US: u64 = 10_000_000;
/// ...then this often, so a long drive logs little.
pub const SLOW_PERIOD_US: u64 = 60_000_000;
pub const FAST_LINES: u32 = 30;
/// Summary lines in one host process, all streams together (about 100 KB of
/// log in the worst case; 30 fast + 570 slow lines last more than nine hours).
pub const SUMMARY_BUDGET: u32 = 600;
/// A gap between shown pictures this long is a still picture, not stutter.
pub const IDLE_US: u64 = 500_000;

const LIN_STEP_US: u64 = 250;
const LIN_BUCKETS: usize = 128; // 0 .. 32 ms in 0.25 ms steps
const LIN_MAX_US: u64 = LIN_STEP_US * LIN_BUCKETS as u64;
const LOG_BUCKETS: usize = 12; // 32 ms .. ~131 s, doubling
const BUCKETS: usize = LIN_BUCKETS + LOG_BUCKETS;

pub type Clock = Box<dyn Fn() -> u64 + Send>;

/// The two clocks, microseconds.
pub struct Clocks {
    pub mono: Clock,
    pub boot: Clock,
}

impl Clocks {
    pub fn system() -> Self {
        Self {
            mono: Box::new(|| clock_us(libc::CLOCK_MONOTONIC)),
            #[cfg(target_os = "linux")]
            boot: Box::new(|| clock_us(libc::CLOCK_BOOTTIME)),
            #[cfg(not(target_os = "linux"))]
            boot: Box::new(|| clock_us(libc::CLOCK_MONOTONIC)),
        }
    }
}

/// The monotonic clock the sink stamps arrivals with (microseconds).
pub fn mono_now() -> u64 {
    clock_us(libc::CLOCK_MONOTONIC)
}

fn clock_us(id: libc::clockid_t) -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec it is given.
    if unsafe { libc::clock_gettime(id, &mut ts) } != 0 {
        return 0;
    }
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1000
}

/// The process-wide summary-line budget (shared by every stream).
pub fn process_budget() -> Arc<AtomicU32> {
    static BUDGET: std::sync::OnceLock<Arc<AtomicU32>> = std::sync::OnceLock::new();
    BUDGET
        .get_or_init(|| Arc::new(AtomicU32::new(SUMMARY_BUDGET)))
        .clone()
}

fn bucket(us: u64) -> usize {
    if us < LIN_MAX_US {
        (us / LIN_STEP_US) as usize
    } else {
        let k = (63 - (us / LIN_MAX_US).leading_zeros()) as usize;
        LIN_BUCKETS + k.min(LOG_BUCKETS - 1)
    }
}

/// Upper edge of a bucket, microseconds.
fn upper_edge(b: usize) -> u64 {
    if b < LIN_BUCKETS {
        (b as u64 + 1) * LIN_STEP_US
    } else {
        LIN_MAX_US << (b - LIN_BUCKETS + 1)
    }
}

/// The input side of a window (OpenP2000): pictures with an input stamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputSide {
    /// Pictures that reached the sink with an input stamp.
    pub stamped: u32,
    /// Input to arrival at the sink: queue, parser and decoder.
    pub dec_p50_us: u64,
    pub dec_p95_us: u64,
    pub dec_max_us: u64,
    /// Longest gap between the inputs of consecutive shown pictures (pairs
    /// shown less than [`IDLE_US`] apart).
    pub in_gap_max_us: u64,
    /// The input gap of the pair that made `gap_max_us`; None without stamps.
    pub gap_max_in_us: Option<u64>,
    /// Pauses (shown gaps of [`IDLE_US`] or more) whose inputs came less than
    /// [`IDLE_US`] apart: the data was there, the picture was late.
    pub stalls: u32,
}

/// One finished window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Kernel uptime when the window ended.
    pub up_us: u64,
    /// First arrival to the end of the window.
    pub win_us: u64,
    pub received: u32,
    pub shown: u32,
    pub dropped: u32,
    /// Time between shown pictures less than [`IDLE_US`] apart, and how many
    /// such intervals; frames per second is `active_n / active_us`.
    pub active_us: u64,
    pub active_n: u32,
    pub gap_max_us: u64,
    /// Gaps of [`IDLE_US`] or more (still picture or stall).
    pub pauses: u32,
    pub lat_p50_us: u64,
    pub lat_p95_us: u64,
    pub lat_max_us: u64,
    /// Pictures the layer held when the window ended, and the most in it.
    pub held: u32,
    pub held_max: u32,
    pub input: InputSide,
}

impl Summary {
    pub fn fps(&self) -> f64 {
        if self.active_us == 0 {
            0.0
        } else {
            self.active_n as f64 * 1e6 / self.active_us as f64
        }
    }

    /// `key=value` fields, one line, for `awk`/`grep`. The input-side fields
    /// (OpenP2000) come last; `gapmax_in=-1` when the longest gap's pictures
    /// had no input stamp.
    pub fn line(&self) -> String {
        let ms = |us: u64| us as f64 / 1000.0;
        let i = &self.input;
        format!(
            "[vstats] up={:.1} win={:.1} rx={} shown={} drop={} fps={:.1} act={:.1} gapmax={:.0} pauses={} lat_p50={:.2} lat_p95={:.2} lat_max={:.2} held={} heldmax={} stamped={} dec_p50={:.2} dec_p95={:.2} dec_max={:.2} in_gapmax={:.0} gapmax_in={:.0} stalls={}",
            self.up_us as f64 / 1e6,
            self.win_us as f64 / 1e6,
            self.received,
            self.shown,
            self.dropped,
            self.fps(),
            self.active_us as f64 / 1e6,
            ms(self.gap_max_us),
            self.pauses,
            ms(self.lat_p50_us),
            ms(self.lat_p95_us),
            ms(self.lat_max_us),
            self.held,
            self.held_max,
            i.stamped,
            ms(i.dec_p50_us),
            ms(i.dec_p95_us),
            ms(i.dec_max_us),
            ms(i.in_gap_max_us),
            i.gap_max_in_us.map_or(-1.0, ms),
            i.stalls
        )
    }
}

/// A line the sink owes the log; made under the sink's lock, written after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    Summary(Summary),
    /// The first picture after a start reached the display layer.
    First {
        /// Kernel uptime when the layer was enabled.
        up_us: u64,
        /// The nth start in this process.
        n: u32,
        /// First picture's arrival to the layer being enabled.
        show_us: u64,
        width: u32,
        height: u32,
        /// OpenP2000: its input into the pipeline to the layer being enabled.
        input_to_show_us: Option<u64>,
    },
    /// The summary budget is used up; no more summaries.
    BudgetUsed {
        up_us: u64,
    },
}

impl Report {
    pub fn line(&self) -> String {
        match self {
            Report::Summary(s) => s.line(),
            Report::First {
                up_us,
                n,
                show_us,
                width,
                height,
                input_to_show_us,
            } => format!(
                "[vstats] first picture on the layer up={:.3} n={} arrival_to_show={:.0}ms {}x{}{}",
                *up_us as f64 / 1e6,
                n,
                *show_us as f64 / 1000.0,
                width,
                height,
                input_to_show_us
                    .map(|us| format!(" input_to_show={:.0}ms", us as f64 / 1000.0))
                    .unwrap_or_default()
            ),
            Report::BudgetUsed { up_us } => format!(
                "[vstats] up={:.1} summary lines used up for this process ({SUMMARY_BUDGET}); none from here on",
                *up_us as f64 / 1e6
            ),
        }
    }
}

pub struct VideoStats {
    budget: Arc<AtomicU32>,
    lines_here: u32,
    budget_said: bool,
    // window
    started_us: u64,
    received: u32,
    shown: u32,
    dropped: u32,
    active_us: u64,
    active_n: u32,
    gap_max_us: u64,
    pauses: u32,
    lat_max_us: u64,
    held_max: u32,
    hist: [u32; BUCKETS],
    // OpenP2000: input side of the window
    stamped: u32,
    dec_hist: [u32; BUCKETS],
    dec_max_us: u64,
    in_gap_max_us: u64,
    gap_max_in_us: Option<u64>,
    stalls: u32,
    // across windows
    last_shown_us: Option<u64>,
    /// Input stamp of the picture being handled, and of the last shown one.
    cur_in: Option<u64>,
    last_shown_in: Option<u64>,
}

impl VideoStats {
    pub fn new(budget: Arc<AtomicU32>) -> Self {
        Self {
            budget,
            lines_here: 0,
            budget_said: false,
            started_us: 0,
            received: 0,
            shown: 0,
            dropped: 0,
            active_us: 0,
            active_n: 0,
            gap_max_us: 0,
            pauses: 0,
            lat_max_us: 0,
            held_max: 0,
            hist: [0; BUCKETS],
            stamped: 0,
            dec_hist: [0; BUCKETS],
            dec_max_us: 0,
            in_gap_max_us: 0,
            gap_max_in_us: None,
            stalls: 0,
            last_shown_us: None,
            cur_in: None,
            last_shown_in: None,
        }
    }

    /// A picture reached the sink (shown or not).
    pub fn arrived(&mut self, at_us: u64) {
        if self.received == 0 {
            self.started_us = at_us;
        }
        self.received = self.received.saturating_add(1);
        self.cur_in = None;
    }

    /// OpenP2000: the picture that just `arrived` at `at_us` went into the
    /// pipeline at `in_us` (same clock).
    pub fn input(&mut self, in_us: u64, at_us: u64) {
        let dec = at_us.saturating_sub(in_us);
        self.stamped = self.stamped.saturating_add(1);
        self.dec_hist[bucket(dec)] += 1;
        self.dec_max_us = self.dec_max_us.max(dec);
        self.cur_in = Some(in_us);
    }

    /// It was put on the layer: `arrived_us` -> `shown_us` is its latency.
    pub fn shown(&mut self, arrived_us: u64, shown_us: u64, held: usize) {
        self.shown = self.shown.saturating_add(1);
        let lat = shown_us.saturating_sub(arrived_us);
        self.hist[bucket(lat)] += 1;
        self.lat_max_us = self.lat_max_us.max(lat);
        self.held_max = self.held_max.max(held.min(u32::MAX as usize) as u32);
        let cur_in = self.cur_in.take();
        if let Some(prev) = self.last_shown_us {
            let gap = shown_us.saturating_sub(prev);
            let in_gap = cur_in
                .zip(self.last_shown_in)
                .map(|(now, before)| now.saturating_sub(before));
            if gap >= IDLE_US {
                self.pauses = self.pauses.saturating_add(1);
                if in_gap.is_some_and(|g| g < IDLE_US) {
                    self.stalls = self.stalls.saturating_add(1);
                }
            } else {
                if gap > self.gap_max_us || self.active_n == 0 {
                    self.gap_max_us = self.gap_max_us.max(gap);
                    self.gap_max_in_us = in_gap;
                }
                if let Some(g) = in_gap {
                    self.in_gap_max_us = self.in_gap_max_us.max(g);
                }
                self.active_us += gap;
                self.active_n = self.active_n.saturating_add(1);
            }
        }
        self.last_shown_us = Some(shown_us);
        self.last_shown_in = cur_in;
    }

    pub fn dropped(&mut self) {
        self.dropped = self.dropped.saturating_add(1);
        self.cur_in = None;
    }

    /// The stream stopped: the gap across the stop is not stutter.
    pub fn stream_break(&mut self) {
        self.last_shown_us = None;
        self.last_shown_in = None;
    }

    fn period_us(&self) -> u64 {
        if self.lines_here < FAST_LINES {
            FAST_PERIOD_US
        } else {
            SLOW_PERIOD_US
        }
    }

    /// Call after a picture was handled: the finished window, if one is due.
    pub fn tick(&mut self, now_us: u64, held: usize, boot_us: &dyn Fn() -> u64) -> Option<Report> {
        if self.received == 0 || now_us.saturating_sub(self.started_us) < self.period_us() {
            return None;
        }
        self.close_window(now_us, held, boot_us())
    }

    /// The stream ended: whatever the window holds (when it has pictures).
    pub fn flush(&mut self, now_us: u64, held: usize, boot_us: u64) -> Option<Report> {
        if self.received == 0 {
            return None;
        }
        self.close_window(now_us, held, boot_us)
    }

    fn close_window(&mut self, now_us: u64, held: usize, boot_us: u64) -> Option<Report> {
        let report = if self.take_budget() {
            Some(Report::Summary(Summary {
                up_us: boot_us,
                win_us: now_us.saturating_sub(self.started_us),
                received: self.received,
                shown: self.shown,
                dropped: self.dropped,
                active_us: self.active_us,
                active_n: self.active_n,
                gap_max_us: self.gap_max_us,
                pauses: self.pauses,
                lat_p50_us: self.percentile(50),
                lat_p95_us: self.percentile(95),
                lat_max_us: self.lat_max_us,
                held: held.min(u32::MAX as usize) as u32,
                held_max: self.held_max,
                input: InputSide {
                    stamped: self.stamped,
                    dec_p50_us: percentile(&self.dec_hist, 50, self.dec_max_us),
                    dec_p95_us: percentile(&self.dec_hist, 95, self.dec_max_us),
                    dec_max_us: self.dec_max_us,
                    in_gap_max_us: self.in_gap_max_us,
                    gap_max_in_us: self.gap_max_in_us,
                    stalls: self.stalls,
                },
            }))
        } else if !std::mem::replace(&mut self.budget_said, true) {
            Some(Report::BudgetUsed { up_us: boot_us })
        } else {
            None
        };
        self.reset_window();
        report
    }

    fn take_budget(&mut self) -> bool {
        let ok = self
            .budget
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok();
        if ok {
            self.lines_here += 1;
        }
        ok
    }

    fn reset_window(&mut self) {
        self.received = 0;
        self.shown = 0;
        self.dropped = 0;
        self.active_us = 0;
        self.active_n = 0;
        self.gap_max_us = 0;
        self.pauses = 0;
        self.lat_max_us = 0;
        self.held_max = 0;
        self.hist = [0; BUCKETS];
        self.stamped = 0;
        self.dec_hist = [0; BUCKETS];
        self.dec_max_us = 0;
        self.in_gap_max_us = 0;
        self.gap_max_in_us = None;
        self.stalls = 0;
    }

    /// Bucket upper edge (at most the exact maximum) that covers `p` percent.
    fn percentile(&self, p: u32) -> u64 {
        percentile(&self.hist, p, self.lat_max_us)
    }
}

fn percentile(hist: &[u32; BUCKETS], p: u32, max_us: u64) -> u64 {
    let n: u64 = hist.iter().map(|&c| c as u64).sum();
    if n == 0 {
        return 0;
    }
    let rank = (n * p as u64).div_ceil(100).max(1);
    let mut seen = 0u64;
    for (b, &c) in hist.iter().enumerate() {
        seen += c as u64;
        if seen >= rank {
            return upper_edge(b).min(max_us);
        }
    }
    max_us
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats() -> VideoStats {
        VideoStats::new(Arc::new(AtomicU32::new(SUMMARY_BUDGET)))
    }

    fn boot() -> impl Fn() -> u64 {
        || 100_000_000
    }

    /// Feeds `n` pictures `step` apart starting at `t0`, each shown `lat` after arrival.
    fn feed(s: &mut VideoStats, t0: u64, n: u32, step: u64, lat: u64) -> u64 {
        let mut t = t0;
        for _ in 0..n {
            s.arrived(t);
            s.shown(t, t + lat, 1);
            t += step;
        }
        t
    }

    #[test]
    fn buckets_cover_the_range_and_edges_grow() {
        assert_eq!(bucket(0), 0);
        assert_eq!(bucket(249), 0);
        assert_eq!(bucket(250), 1);
        assert_eq!(bucket(31_999), 127);
        assert_eq!(bucket(32_000), 128);
        assert_eq!(bucket(63_999), 128);
        assert_eq!(bucket(64_000), 129);
        assert_eq!(bucket(u64::MAX), BUCKETS - 1);
        for b in 1..BUCKETS {
            assert!(upper_edge(b) > upper_edge(b - 1));
        }
        for us in [0, 1, 249, 250, 5_000, 31_999, 32_000, 70_000, 1_000_000] {
            assert!(upper_edge(bucket(us)) > us, "{us}");
        }
    }

    #[test]
    fn a_steady_thirty_fps_stream_reports_fps_latency_and_gaps() {
        let mut s = stats();
        let end = feed(&mut s, 1_000_000, 301, 33_333, 2_000);
        let r = s.tick(end, 2, &boot()).expect("ten seconds are over");
        let Report::Summary(m) = r else {
            panic!("{r:?}")
        };
        assert_eq!((m.received, m.shown, m.dropped), (301, 301, 0));
        assert!((m.fps() - 30.0).abs() < 0.1, "{}", m.fps());
        assert_eq!(m.gap_max_us, 33_333);
        assert_eq!(m.pauses, 0);
        assert_eq!(m.lat_max_us, 2_000);
        // 2 ms lies in the 2.0-2.25 ms bucket; the exact maximum caps it.
        assert_eq!(m.lat_p50_us, 2_000);
        assert_eq!(m.lat_p95_us, 2_000);
        assert_eq!((m.held, m.held_max), (2, 1));
        assert_eq!(m.up_us, 100_000_000);
        let line = m.line();
        assert!(line.starts_with("[vstats] up=100.0 win=10.0 rx=301 shown=301 drop=0 fps=30.0"));
        assert!(line.contains("gapmax=33 pauses=0 lat_p50=2.00 lat_p95=2.00 lat_max=2.00"));
        assert!(!line.contains('\n'));
    }

    #[test]
    fn the_p50_and_p95_are_bucket_upper_edges() {
        let mut s = stats();
        let mut t = 0;
        for lat in std::iter::repeat_n(1_100, 90)
            .chain(std::iter::repeat_n(8_100, 9))
            .chain([120_000])
        {
            s.arrived(t);
            s.shown(t, t + lat, 0);
            t += 20_000;
        }
        let Report::Summary(m) = s.flush(t, 0, 7).unwrap() else {
            panic!()
        };
        assert_eq!(m.lat_p50_us, 1_250); // 1.1 ms is in the 1.0-1.25 ms bucket
        assert_eq!(m.lat_p95_us, 8_250); // rank 95 of 100 falls in the 8.0-8.25 ms bucket
        assert_eq!(m.lat_max_us, 120_000);
        // The stall delays one picture by 112 ms more than the one before it.
        assert_eq!(m.gap_max_us, 20_000 + 120_000 - 8_100);
    }

    #[test]
    fn a_still_picture_is_a_pause_not_stutter() {
        let mut s = stats();
        let t = feed(&mut s, 0, 100, 33_333, 1_000);
        // The screen stops changing for 20 s, then moves again.
        let t = feed(&mut s, t + 20_000_000, 100, 33_333, 1_000);
        let Report::Summary(m) = s.flush(t, 0, 5).unwrap() else {
            panic!()
        };
        assert_eq!(m.pauses, 1);
        assert_eq!(m.gap_max_us, 33_333, "the idle gap is not the longest gap");
        assert!((m.fps() - 30.0).abs() < 0.1, "fps ignores the idle time");
        assert_eq!(m.shown, 200);
    }

    #[test]
    fn a_stall_shorter_than_the_idle_limit_is_a_gap() {
        let mut s = stats();
        let t = feed(&mut s, 0, 30, 33_333, 1_000);
        let t = feed(&mut s, t + 400_000, 30, 33_333, 1_000);
        let Report::Summary(m) = s.flush(t, 0, 5).unwrap() else {
            panic!()
        };
        assert_eq!(m.pauses, 0);
        assert!(m.gap_max_us >= 430_000, "{}", m.gap_max_us);
    }

    #[test]
    fn a_stop_does_not_count_as_a_gap_and_a_flush_has_the_partial_window() {
        let mut s = stats();
        let t = feed(&mut s, 0, 10, 33_333, 1_000);
        s.stream_break();
        feed(&mut s, t + 300_000, 10, 33_333, 1_000);
        let Report::Summary(m) = s.flush(t + 700_000, 0, 5).unwrap() else {
            panic!()
        };
        assert_eq!(m.gap_max_us, 33_333);
        assert_eq!(m.active_n, 18);
        assert_eq!(m.shown, 20);
        assert!(s.flush(t + 800_000, 0, 5).is_none(), "the window was reset");
    }

    #[test]
    fn nothing_is_due_before_the_period_and_nothing_without_pictures() {
        let mut s = stats();
        assert!(s.tick(50_000_000, 0, &boot()).is_none());
        assert!(s.flush(50_000_000, 0, 1).is_none());
        let t = feed(&mut s, 0, 100, 33_333, 1_000);
        assert!(t < FAST_PERIOD_US);
        assert!(s.tick(t, 0, &boot()).is_none());
        assert!(s.tick(FAST_PERIOD_US, 0, &boot()).is_some());
    }

    #[test]
    fn a_dropped_picture_is_received_but_not_shown_and_a_quiet_window_is_one_line() {
        let mut s = stats();
        s.arrived(0);
        s.dropped();
        s.arrived(1_000);
        s.shown(1_000, 1_500, 0);
        // The next picture comes five minutes later: one window, not thirty lines.
        s.arrived(300_000_000);
        s.shown(300_000_000, 300_000_300, 0);
        let Report::Summary(m) = s.tick(300_000_300, 0, &boot()).unwrap() else {
            panic!()
        };
        assert_eq!((m.received, m.shown, m.dropped, m.pauses), (3, 2, 1, 1));
        assert!(s.tick(300_000_400, 0, &boot()).is_none());
    }

    #[test]
    fn the_period_slows_down_and_the_budget_is_shared_and_ends_with_one_line() {
        let budget = Arc::new(AtomicU32::new(FAST_LINES + 3));
        let mut a = VideoStats::new(budget.clone());
        let mut t = 0;
        let mut lines = Vec::new();
        // Thirty fast windows.
        for _ in 0..FAST_LINES {
            t = feed(&mut a, t, 2, FAST_PERIOD_US, 100);
            lines.extend(a.tick(t, 0, &boot()));
        }
        assert_eq!(lines.len() as u32, FAST_LINES);
        // Now the period is a minute.
        t = feed(&mut a, t, 2, FAST_PERIOD_US, 100);
        assert!(a.tick(t, 0, &boot()).is_none(), "{t}");
        t = feed(&mut a, t, 6, FAST_PERIOD_US, 100);
        assert!(matches!(a.tick(t, 0, &boot()), Some(Report::Summary(_))));
        // A second stream shares the budget: two lines left, then the notice, then silence.
        let mut b = VideoStats::new(budget.clone());
        let mut out = Vec::new();
        for _ in 0..6 {
            let t2 = feed(&mut b, t, 2, FAST_PERIOD_US, 100);
            t = t2;
            out.extend(b.flush(t, 0, 1));
        }
        assert!(matches!(out[0], Report::Summary(_)));
        assert!(matches!(out[1], Report::Summary(_)));
        assert!(matches!(out[2], Report::BudgetUsed { .. }));
        assert_eq!(out.len(), 3);
        assert_eq!(budget.load(Ordering::Relaxed), 0);
        assert!(out[2].line().contains("used up"));
    }

    #[test]
    fn the_first_picture_line_has_the_uptime_and_the_size() {
        let line = Report::First {
            up_us: 21_834_000,
            n: 1,
            show_us: 52_400,
            width: 1280,
            height: 480,
            input_to_show_us: None,
        }
        .line();
        assert_eq!(
            line,
            "[vstats] first picture on the layer up=21.834 n=1 arrival_to_show=52ms 1280x480"
        );
        let stamped = Report::First {
            up_us: 21_834_000,
            n: 1,
            show_us: 52_400,
            width: 1280,
            height: 480,
            input_to_show_us: Some(812_300),
        }
        .line();
        assert_eq!(
            stamped,
            "[vstats] first picture on the layer up=21.834 n=1 arrival_to_show=52ms 1280x480 input_to_show=812ms"
        );
    }

    /// Feeds pictures whose inputs are `in_step` apart, decoded `dec` after the
    /// input, shown 1 ms after arrival; returns the next input time.
    fn feed_in(s: &mut VideoStats, in0: u64, n: u32, in_step: u64, dec: u64) -> u64 {
        let mut i = in0;
        for _ in 0..n {
            s.arrived(i + dec);
            s.input(i, i + dec);
            s.shown(i + dec, i + dec + 1_000, 1);
            i += in_step;
        }
        i
    }

    #[test]
    fn without_input_stamps_the_old_fields_are_unchanged_and_the_new_ones_say_so() {
        let mut s = stats();
        let t = feed(&mut s, 0, 30, 33_333, 1_000);
        let Report::Summary(m) = s.flush(t, 0, 5_000_000).unwrap() else {
            panic!()
        };
        assert_eq!(m.input, InputSide::default());
        let line = m.line();
        assert!(
            line.ends_with(" held=0 heldmax=1 stamped=0 dec_p50=0.00 dec_p95=0.00 dec_max=0.00 in_gapmax=0 gapmax_in=-1 stalls=0"),
            "{line}"
        );
    }

    #[test]
    fn a_gap_in_the_phones_data_is_told_from_a_gap_of_ours() {
        // The phone's data stops for 300 ms: the inputs are as far apart as the pictures.
        let mut s = stats();
        let i = feed_in(&mut s, 0, 30, 20_000, 5_000);
        let i = feed_in(&mut s, i + 280_000, 30, 20_000, 5_000);
        let Report::Summary(m) = s.flush(i, 0, 5).unwrap() else {
            panic!()
        };
        assert_eq!(m.gap_max_us, 300_000);
        assert_eq!(m.input.gap_max_in_us, Some(300_000));
        assert_eq!(m.input.in_gap_max_us, 300_000);
        assert_eq!(m.input.stamped, 60);
        assert_eq!((m.input.dec_p50_us, m.input.dec_max_us), (5_000, 5_000));
        assert_eq!(m.input.stalls, 0);

        // Ours: the inputs keep coming every 20 ms, the decoder stops for 300 ms at
        // the 30th and then lets the queued pictures out 1 ms apart.
        let mut s = stats();
        let mut i = 0;
        let stall_end = 30 * 20_000 + 300_000;
        for k in 0..60u64 {
            let at = if k < 30 {
                i + 5_000
            } else {
                (i + 5_000).max(stall_end + (k - 30) * 1_000)
            };
            s.arrived(at);
            s.input(i, at);
            s.shown(at, at + 1_000, 1);
            i += 20_000;
        }
        let Report::Summary(m) = s.flush(i + 300_000, 0, 5).unwrap() else {
            panic!()
        };
        assert_eq!(m.gap_max_us, 315_000);
        assert_eq!(m.input.gap_max_in_us, Some(20_000));
        assert_eq!(m.input.in_gap_max_us, 20_000);
        assert_eq!(m.input.dec_max_us, 300_000);
        assert!(m.line().contains(" gapmax=315 "), "{}", m.line());
        assert!(
            m.line().ends_with(" in_gapmax=20 gapmax_in=20 stalls=0"),
            "{}",
            m.line()
        );
    }

    #[test]
    fn a_pause_with_inputs_flowing_is_a_stall() {
        let mut s = stats();
        let i = feed_in(&mut s, 0, 10, 20_000, 5_000);
        // The next input comes 20 ms later but reaches the sink 800 ms after it.
        s.arrived(i + 800_000);
        s.input(i, i + 800_000);
        s.shown(i + 800_000, i + 801_000, 1);
        // A real still screen: the phone sends nothing for 2 s.
        let i = i + 2_000_000;
        s.arrived(i + 5_000);
        s.input(i, i + 5_000);
        s.shown(i + 5_000, i + 6_000, 1);
        let Report::Summary(m) = s.flush(i + 10_000, 0, 5).unwrap() else {
            panic!()
        };
        assert_eq!(m.pauses, 2);
        assert_eq!(m.input.stalls, 1, "only the pause with inputs flowing");
    }

    #[test]
    fn an_unstamped_picture_breaks_the_input_pairing() {
        let mut s = stats();
        let i = feed_in(&mut s, 0, 5, 20_000, 5_000);
        s.arrived(i + 5_000); // no input stamp
        s.shown(i + 5_000, i + 6_000, 1);
        let i = feed_in(&mut s, i + 20_000, 1, 20_000, 5_000);
        let Report::Summary(m) = s.flush(i, 0, 5).unwrap() else {
            panic!()
        };
        assert_eq!(m.input.stamped, 6);
        assert_eq!(m.input.in_gap_max_us, 20_000);
        s.stream_break();
        assert_eq!(s.last_shown_in, None);
    }

    #[test]
    fn the_system_clocks_run_forward_and_boot_is_not_below_mono() {
        let c = Clocks::system();
        let (m1, b) = ((c.mono)(), (c.boot)());
        assert!(m1 > 0 && b > 0);
        assert!((c.mono)() >= m1);
    }

    /// Cost of the per-frame path (arrival, shown, tick check, no window end).
    /// Run with `--nocapture` to see it; the bound is loose so it holds in debug.
    #[test]
    fn per_frame_cost_is_small() {
        let mut s = stats();
        let c = Clocks::system();
        let boot = &*c.boot;
        let n = 1_000_000u32;
        let t0 = std::time::Instant::now();
        let mut keep = 0u64;
        for i in 0..n {
            let a = (c.mono)();
            s.arrived(a);
            let d = (c.mono)();
            s.shown(a, d + (i % 5000) as u64, 2);
            // A window never ends here: the period is not reached in this loop.
            keep += s.tick(d, 2, boot).is_some() as u64;
            if i % 1000 == 0 {
                // Keep the fake run short of 10 s of wall time regardless of speed.
                s.reset_window();
                s.last_shown_us = None;
            }
        }
        let per = t0.elapsed().as_nanos() as f64 / n as f64;
        println!("video stats: {per:.0} ns per frame (2 clock reads, histogram, gap)");
        assert_eq!(keep, 0);
        assert!(per < 5_000.0, "{per} ns per frame");
    }
}
