// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Start-up phase trace. Off unless `--startup-trace` or the environment
//! variable `OPENP2000_STARTUP_TRACE` is set; then every `mark` prints a
//! monotonic timestamp to stderr. Disabled cost: one relaxed atomic load.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);
static LAST_US: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Turn the trace on and print how long the process had already been
/// running (kernel exec, loading the binary, runtime start) when `main`
/// was entered. That figure comes from /proc/self/stat (start time in
/// 10 ms clock ticks) against /proc/uptime, so it is only good to ~10 ms.
pub fn init(on: bool) {
    let _ = START.set(Instant::now());
    if !on {
        return;
    }
    ENABLED.store(true, Ordering::Relaxed);
    let pre_main = (|| -> Option<f64> {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let rest = stat.rsplit_once(')')?.1;
        let start_ticks: f64 = rest.split_whitespace().nth(19)?.parse().ok()?;
        let uptime: f64 = std::fs::read_to_string("/proc/uptime")
            .ok()?
            .split_whitespace()
            .next()?
            .parse()
            .ok()?;
        Some((uptime - start_ticks / 100.0) * 1000.0)
    })();
    match pre_main {
        Some(ms) => eprintln!("startup-trace pre_main_ms={ms:.0} (since exec, 10 ms resolution)"),
        None => eprintln!("startup-trace pre_main_ms=unknown"),
    }
    mark("main-entry");
}

/// Print `name` with the time since `main` (t) and since the previous mark (d),
/// and the process's CPU time and major page faults so far: a phase whose
/// d is much longer than its CPU time waited (for the CPU or for the
/// flash), and its major faults count the reads of code and data from the
/// file system (on the P2000, 64 KiB squashfs blocks from NAND).
pub fn mark(name: &str) {
    if !enabled() {
        return;
    }
    let now = START.get().map_or(0, |s| s.elapsed().as_micros() as u64);
    let last = LAST_US.swap(now, Ordering::Relaxed);
    let (cpu_us, majflt) = crate::frame_log::process_usage();
    eprintln!(
        "startup-trace t={:.1}ms d={:.1}ms cpu={:.1}ms majflt={majflt} {name}",
        now as f64 / 1000.0,
        (now - last) as f64 / 1000.0,
        cpu_us as f64 / 1000.0
    );
}

/// Like `mark`, with a second string; callers format `name` only when enabled.
pub fn mark_detail(name: &str, detail: &str) {
    if enabled() {
        mark(&format!("{name} [{detail}]"));
    }
}

/// Resident set now and the peak so far, from /proc/self/status.
pub fn memory(name: &str) {
    if !enabled() {
        return;
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.trim().to_string())
            .unwrap_or_else(|| "?".into())
    };
    eprintln!(
        "startup-trace memory {name} VmRSS={} VmHWM={}",
        field("VmRSS:"),
        field("VmHWM:")
    );
}
