// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

#[cfg(target_os = "macos")]
pub fn promote(label: &str) {
    use std::time::Duration;

    const PERIOD: Duration = Duration::from_millis(10);
    const COMPUTATION: Duration = Duration::from_millis(3);

    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_timebase_info(info: *mut Timebase) -> libc::c_int;
    }

    let mut tb = Timebase { numer: 0, denom: 0 };
    // SAFETY: tb is a valid out pointer for the call.
    if unsafe { mach_timebase_info(&mut tb) } != 0 || tb.numer == 0 {
        return;
    }
    let ticks =
        |d: Duration| (d.as_nanos() as u64 * u64::from(tb.denom) / u64::from(tb.numer)) as u32;
    let mut policy = libc::thread_time_constraint_policy {
        period: ticks(PERIOD),
        computation: ticks(COMPUTATION),
        constraint: ticks(PERIOD),
        preemptible: 1,
    };
    // SAFETY: the policy is a time-constraint policy of the stated count for the calling thread.
    let rc = unsafe {
        libc::thread_policy_set(
            libc::pthread_mach_thread_np(libc::pthread_self()),
            libc::THREAD_TIME_CONSTRAINT_POLICY as libc::thread_policy_flavor_t,
            (&raw mut policy).cast(),
            libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT,
        )
    };
    if rc != 0 {
        eprintln!("[audio] {label}: real-time scheduling denied (kern {rc}), normal priority");
    }
}

#[cfg(not(target_os = "macos"))]
pub fn promote(label: &str) {
    // SAFETY: an all-zero sched_param is valid.
    let mut param: libc::sched_param = unsafe { std::mem::zeroed() };
    param.sched_priority = 10;
    // SAFETY: param is a valid sched_param for the calling thread.
    let rc = unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param) };
    if rc != 0 && !raise_nice() {
        eprintln!("[audio] {label}: real-time priority denied (rc={rc}), normal priority");
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn raise_nice() -> bool {
    const AUDIO_NICE: libc::c_int = -19;
    // SAFETY: gettid has no preconditions, and setpriority only changes the calling thread.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, AUDIO_NICE) == 0 }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn raise_nice() -> bool {
    false
}

/// Raises the calling thread with `raise` for one task and remembers what it
/// was before, for `leave`. GStreamer runs its streaming tasks on a pool: when
/// a task ends its thread goes back and later runs another pipeline's task,
/// with whatever priority it still has. A thread raised for a call and not
/// lowered again then decodes music or video in real time.
pub(crate) fn enter(raise: impl FnOnce() -> bool) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    before::remember();
    raise()
}

/// The end of a task that began with `enter`: once every such task of the
/// calling thread has ended, it is scheduled as it was before the first.
/// (PulseAudio's client thread serves several sinks and enters once for each.)
pub(crate) fn leave() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    before::restore();
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod before {
    use std::cell::Cell;

    #[derive(Clone, Copy)]
    struct Before {
        tasks: u32,
        policy: libc::c_int,
        param: libc::sched_param,
        nice: libc::c_int,
    }

    thread_local! {
        static BEFORE: Cell<Option<Before>> = const { Cell::new(None) };
    }

    fn nice() -> libc::c_int {
        // SAFETY: gettid has no preconditions, and getpriority only reads.
        unsafe { libc::getpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t) }
    }

    pub(super) fn remember() {
        BEFORE.with(|cell| {
            let now = match cell.get() {
                Some(b) => Before {
                    tasks: b.tasks + 1,
                    ..b
                },
                None => {
                    let mut policy = libc::SCHED_OTHER;
                    // SAFETY: an all-zero sched_param is valid.
                    let mut param: libc::sched_param = unsafe { std::mem::zeroed() };
                    // SAFETY: both are valid out pointers for the calling thread.
                    unsafe {
                        libc::pthread_getschedparam(libc::pthread_self(), &mut policy, &mut param);
                    }
                    Before {
                        tasks: 1,
                        policy,
                        param,
                        nice: nice(),
                    }
                }
            };
            cell.set(Some(now));
        });
    }

    pub(super) fn restore() {
        BEFORE.with(|cell| {
            let Some(b) = cell.get() else {
                return;
            };
            if b.tasks > 1 {
                cell.set(Some(Before {
                    tasks: b.tasks - 1,
                    ..b
                }));
                return;
            }
            cell.set(None);
            // SAFETY: plain calls on the calling thread with initialised parameters.
            unsafe {
                libc::pthread_setschedparam(libc::pthread_self(), b.policy, &b.param);
                if nice() != b.nice {
                    libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, b.nice);
                }
            }
        });
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Raising the nice value needs no privilege, a real-time policy does.
    fn nice(add: libc::c_int) -> bool {
        // SAFETY: plain calls on the calling thread.
        unsafe {
            let tid = libc::gettid() as libc::id_t;
            let now = libc::getpriority(libc::PRIO_PROCESS, tid);
            libc::setpriority(libc::PRIO_PROCESS, tid, now + add) == 0
        }
    }

    fn policy() -> libc::c_int {
        // SAFETY: reads the calling thread's policy.
        unsafe { libc::sched_getscheduler(0) }
    }

    #[test]
    fn a_thread_is_as_before_only_after_its_last_task() {
        std::thread::spawn(|| {
            let was = policy();
            leave();
            assert_eq!(policy(), was, "nothing entered, nothing changed");

            let batch = || {
                // SAFETY: an all-zero sched_param is valid, plain call on this thread.
                unsafe {
                    let param: libc::sched_param = std::mem::zeroed();
                    libc::sched_setscheduler(0, libc::SCHED_BATCH, &param) == 0
                }
            };
            assert!(enter(batch));
            assert!(enter(|| true));
            leave();
            assert_eq!(policy(), libc::SCHED_BATCH, "one task still runs");
            leave();
            assert_eq!(policy(), was);
            leave();
            assert_eq!(policy(), was);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_refused_raise_leaves_the_thread_usable() {
        std::thread::spawn(|| {
            assert!(!enter(|| false));
            leave();
            assert!(nice(0));
        })
        .join()
        .unwrap();
    }
}
