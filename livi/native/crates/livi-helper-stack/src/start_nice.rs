// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the end of the helper's start priority. Core starts the helper at the nice value
//! of `LIVI_HELPER_START_NICE` (`livi_core_proto::helper::start_nice`; off unless set to
//! -10..-1), so that its load and its Bluetooth start do not wait behind the rest of the
//! start-up on a one-core machine. The helper puts its threads back to nice 0 once: when its
//! Bluetooth adapter is up, when it has none to start, or after [`CAP`] at the latest.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The longest the helper keeps its start priority (a Bluetooth start that never ends, or
/// a helper without the line that ends it).
pub const CAP: Duration = Duration::from_secs(15);

static ENDED: AtomicBool = AtomicBool::new(false);

/// Puts the helper's threads that are still at the start priority back to nice 0, once per
/// process; `why` goes into the line that says so. Nothing when the start priority is off.
pub fn end(why: &str) {
    if ENDED.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(nice) = livi_core_proto::helper::start_nice(
        std::env::var(livi_core_proto::helper::START_NICE).ok(),
    ) else {
        return;
    };
    let moved = move_threads(nice, 0);
    if moved > 0 {
        println!(
            "[helperd] start priority (nice {nice}) ended, {why}: {moved} threads back to 0 (uptime {})",
            uptime()
        );
    }
}

/// Starts the thread that ends the start priority after [`CAP`].
pub fn end_at_the_latest() {
    let _ = std::thread::Builder::new()
        .name("start-nice".into())
        .stack_size(64 * 1024)
        .spawn(|| {
            std::thread::sleep(CAP);
            end("cap reached");
        });
}

fn uptime() -> String {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next().map(str::to_owned))
        .unwrap_or_else(|| "?".into())
}

/// Sets every thread of this process that is at nice `from` to nice `to`; threads at another
/// value (set on purpose, an audio thread for one) are left alone. The number moved.
#[cfg(target_os = "linux")]
fn move_threads(from: i32, to: i32) -> usize {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return 0;
    };
    tasks
        .filter_map(|t| t.ok()?.file_name().to_str()?.parse::<libc::id_t>().ok())
        .filter(|&tid| {
            // SAFETY: getpriority and setpriority read and change one thread of this process.
            unsafe {
                *libc::__errno_location() = 0;
                let now = libc::getpriority(libc::PRIO_PROCESS, tid);
                now == from
                    && *libc::__errno_location() == 0
                    && libc::setpriority(libc::PRIO_PROCESS, tid, to) == 0
            }
        })
        .count()
}

#[cfg(not(target_os = "linux"))]
fn move_threads(_from: i32, _to: i32) -> usize {
    0
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::move_threads;

    fn nice_of(tid: libc::id_t) -> i32 {
        // SAFETY: reads the priority of a thread of this process.
        unsafe { libc::getpriority(libc::PRIO_PROCESS, tid) }
    }

    #[test]
    fn only_threads_at_the_start_value_are_moved() {
        // Raising a nice value needs no privilege, so the test moves from 7 to 9 (the helper
        // itself moves from -5 to 0).
        let (tx, rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            // SAFETY: gettid has no preconditions.
            let tid = unsafe { libc::gettid() } as libc::id_t;
            // SAFETY: setpriority changes only the calling thread.
            unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, 7) };
            tx.send(tid).unwrap();
            done_rx.recv().unwrap();
        });
        let tid = rx.recv().unwrap();
        // SAFETY: gettid has no preconditions.
        let me = unsafe { libc::gettid() } as libc::id_t;
        let mine = nice_of(me);
        assert_eq!(nice_of(tid), 7);
        assert_eq!(move_threads(7, 9), 1);
        assert_eq!(nice_of(tid), 9);
        assert_eq!(nice_of(me), mine, "a thread at another value is left alone");
        assert_eq!(move_threads(7, 9), 0);
        done_tx.send(()).unwrap();
        worker.join().unwrap();
    }
}
