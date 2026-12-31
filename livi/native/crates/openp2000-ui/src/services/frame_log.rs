// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Per-frame log. Off unless the environment variable `OPENP2000_FRAME_LOG`
//! is set; then every frame that is drawn or written prints one line to
//! stderr:
//!
//! `frame up=12.345 reason=core-state render_us=1234 cpu_us=1100 majflt=2 write_us=210 px=60180 rects=3`
//!
//! `up` is the uptime (CLOCK_BOOTTIME, the clock of the boot and core logs)
//! when the frame was done; `reason` what made the loop draw; `render_us`
//! the wall time of the render, `cpu_us` and `majflt` this thread's CPU time
//! and major page faults during it (wall much above CPU: the CPU was busy
//! elsewhere or the code waited for the flash); `write_us` the framebuffer
//! write; `px` and `rects` what was written (`held`: rendered while the
//! display is held at start-up, nothing written yet; the first write after
//! the hold is the whole frame). Disabled cost: one relaxed atomic load per
//! frame.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static REASON: Cell<&'static str> = const { Cell::new("frame") };
    static LAST_FRAME: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

pub fn init(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// What the next frame is drawn for (kept until set again).
pub fn reason(why: &'static str) {
    REASON.with(|r| r.set(why));
}

/// What the last `reason` said.
pub fn reason_now() -> &'static str {
    REASON.with(Cell::get)
}

/// This thread's CPU time (µs) and major page faults so far.
#[cfg(target_os = "linux")]
pub fn thread_usage() -> (u64, i64) {
    // SAFETY: plain syscalls writing into the zeroed structs passed.
    unsafe {
        let mut ts: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts);
        let mut ru: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_THREAD, &mut ru);
        (ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1000, ru.ru_majflt as i64)
    }
}
#[cfg(not(target_os = "linux"))]
pub fn thread_usage() -> (u64, i64) {
    (0, 0)
}

/// The whole process's CPU time (µs, user and system) and major page faults.
#[cfg(target_os = "linux")]
pub fn process_usage() -> (u64, i64) {
    // SAFETY: a plain syscall writing into the zeroed struct passed.
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut ru);
        let us = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
        (us(ru.ru_utime) + us(ru.ru_stime), ru.ru_majflt as i64)
    }
}
#[cfg(not(target_os = "linux"))]
pub fn process_usage() -> (u64, i64) {
    (0, 0)
}

/// Seconds since boot, as in the boot and core logs.
#[cfg(target_os = "linux")]
fn uptime() -> f64 {
    // SAFETY: a plain syscall writing into the zeroed struct passed.
    unsafe {
        let mut ts: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts);
        ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
    }
}
#[cfg(not(target_os = "linux"))]
fn uptime() -> f64 {
    0.0
}

/// The text of one frame's line (`usage` from `thread_usage` before and
/// after the render).
pub fn format(
    up: f64,
    why: &str,
    render_us: u32,
    usage: ((u64, i64), (u64, i64)),
    write_us: u32,
    px: usize,
    rects: usize,
    held: bool,
) -> String {
    let ((cpu0, flt0), (cpu1, flt1)) = usage;
    format!(
        "frame up={up:.3} reason={why} render_us={render_us} cpu_us={} majflt={} write_us={write_us} px={px} rects={rects}{}",
        cpu1.saturating_sub(cpu0),
        (flt1 - flt0).max(0),
        if held { " held" } else { "" }
    )
}

pub fn line(
    render_us: u32,
    usage: ((u64, i64), (u64, i64)),
    write_us: u32,
    px: usize,
    rects: usize,
    held: bool,
) {
    let why = REASON.with(Cell::get);
    let now = std::time::Instant::now();
    // A rendered frame after a long quiet: say how long (the connecting
    // card's first spinner step came 2.8 s after the card in run20).
    if let Some(gap) = LAST_FRAME.with(|l| l.replace(Some(now))).map(|t| now.duration_since(t))
        && let Some(text) = gap_line(uptime(), gap)
    {
        eprintln!("{text}");
    }
    eprintln!("{}", format(uptime(), why, render_us, usage, write_us, px, rects, held));
}

/// Frames further apart than this get a `frame-gap` line.
const GAP_MS: u128 = 400;

/// `frame-gap up=22.778 ms=2774` for a quiet of `gap` before the frame.
pub fn gap_line(up: f64, gap: std::time::Duration) -> Option<String> {
    (gap.as_millis() >= GAP_MS).then(|| format!("frame-gap up={up:.3} ms={}", gap.as_millis()))
}

/// One pass of the `--core` loop, as the UI thread spent it: what woke it
/// (`kind`), how long it waited (`waited_ms`) against how long the loop
/// meant to (`due_ms`, only while the connecting overlay steps), the wall
/// time of the work after the wake apart from the frame (`work_ms`), of it
/// the time in calls to core (`core_ms`), and this thread's CPU time and
/// major faults over the pass. A late wake with little CPU is a thread
/// that was not scheduled; long work with little CPU is a call that
/// blocked (`core_ms` says whether it was core's socket); CPU and faults
/// say the thread itself was busy. Printed only for a pass that is
/// late or slow, so a quiet loop prints nothing.
/// What a pass spent its time on besides the frame, from the loop's own
/// clocks: `state_us` reading core's state (`Status::of`, the settings
/// part, the cover's key), `cover_us` the cover on this thread (handing
/// it to the cover thread, or putting a decoded one on the screen),
/// `cover_worker_ms` what the cover thread's last decode took (it ran
/// beside the loop, not in it), `settings_us` the settings page's rows
/// drawn again, `tail_us` the steps after the message (reverse view,
/// clock, connecting overlay, side asked of core). The frame's own
/// render time is on the frame line.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Detail {
    pub state_us: u64,
    pub cover_us: u64,
    pub cover_worker_ms: Option<u64>,
    pub settings_us: u64,
    pub tail_us: u64,
}

impl Detail {
    /// ` state_ms=1 cover_ms=0 ...`, as the pass line ends.
    pub fn text(&self) -> String {
        let ms = |us: u64| us / 1000;
        let worker = self.cover_worker_ms.map_or_else(|| "-".to_string(), |m| m.to_string());
        format!(
            " state_ms={} cover_ms={} cover_worker_ms={} settings_ms={} tail_ms={}",
            ms(self.state_us),
            ms(self.cover_us),
            worker,
            ms(self.settings_us),
            ms(self.tail_us)
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub fn pass_line(
    up: f64,
    kind: &str,
    waited_ms: u64,
    due_ms: Option<u64>,
    work_ms: u64,
    core_ms: u64,
    cpu_us: u64,
    majflt: i64,
    detail: &Detail,
) -> Option<String> {
    let late = due_ms.map(|due| waited_ms.saturating_sub(due));
    let slow = late.is_some_and(|l| l >= 50) || work_ms >= 50 || core_ms >= 20;
    slow.then(|| {
        let due = due_ms.map_or_else(|| "-".to_string(), |d| d.to_string());
        let late = late.map_or_else(|| "-".to_string(), |l| l.to_string());
        format!(
            "pass up={up:.3} msg={kind} waited_ms={waited_ms} due_ms={due} late_ms={late} work_ms={work_ms} core_ms={core_ms} cpu_us={cpu_us} majflt={majflt}{}",
            detail.text()
        )
    })
}

pub fn pass(
    kind: &str,
    waited: std::time::Duration,
    due: Option<std::time::Duration>,
    work: std::time::Duration,
    core: std::time::Duration,
    usage: ((u64, i64), (u64, i64)),
    detail: &Detail,
) {
    let ((cpu0, flt0), (cpu1, flt1)) = usage;
    if let Some(line) = pass_line(
        uptime(),
        kind,
        waited.as_millis() as u64,
        due.map(|d| d.as_millis() as u64),
        work.as_millis() as u64,
        core.as_millis() as u64,
        cpu1.saturating_sub(cpu0),
        (flt1 - flt0).max(0),
        detail,
    ) {
        eprintln!("{line}");
    }
}
