// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: which spawned task a runtime worker is polling, and how much each spawn site's
//! tasks ran.
//!
//! On the car (speedtest12, 2026-12-19) core's tokio runtime missed its 100 ms tick for 2-5 s
//! after the CarPlay video started, both workers running and burning CPU, and no handler line
//! named the code. [`traced`] wraps a spawned future: each poll stores the task's spawn site
//! (`crate/file.rs:line`) in a slot of the polling thread, adds its time to the site's sums, and
//! a single poll of [`LONG`] or more prints `[core] long poll: <site> ran N ms without
//! yielding`. [`polling`] and [`sites`] let a watching thread say what a quiet runtime was
//! doing. Off (the default, and with `LIVI_STALL_PROBE=0` in core) a traced future costs one
//! branch per poll.

use std::cell::Cell;
use std::future::Future;
use std::panic::Location;
use std::pin::Pin;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::Instant;

/// A single poll this long gets a `[core] long poll:` line.
pub const LONG_MS: u64 = 200;
/// Threads that can show what they poll; more are counted in the sums only.
const SLOTS: usize = 32;

static ENABLED: AtomicBool = AtomicBool::new(false);
static CPU: AtomicBool = AtomicBool::new(false);

/// Turns the probe on for futures wrapped from now on.
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// OpenP2000: a long poll's line also gives the thread CPU time it used (`(thread cpu M ms)`),
/// so wall time and CPU time are side by side; costs one clock read per outermost poll.
pub fn enable_cpu() {
    CPU.store(true, Ordering::Relaxed);
}

/// One spawn site and what its tasks ran so far.
pub struct Site {
    name: String,
    busy_us: AtomicU64,
    polls: AtomicU64,
    longest_us: AtomicU64,
}

static SITES: Mutex<Vec<(&'static str, u32, &'static Site)>> = Mutex::new(Vec::new());

fn site(at: &'static Location<'static>) -> &'static Site {
    let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, s)) = sites
        .iter()
        .find(|(file, line, _)| *line == at.line() && *file == at.file())
    {
        return s;
    }
    let s: &'static Site = Box::leak(Box::new(Site {
        name: site_name(at.file(), at.line()),
        busy_us: AtomicU64::new(0),
        polls: AtomicU64::new(0),
        longest_us: AtomicU64::new(0),
    }));
    sites.push((at.file(), at.line(), s));
    s
}

/// `crates/livi-cp/src/stack.rs` line 368 gives `livi-cp/stack.rs:368`.
pub fn site_name(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let short = file
        .rsplit_once("crates/")
        .map_or(file.as_str(), |(_, s)| s);
    format!("{}:{line}", short.replacen("/src/", "/", 1))
}

/// What one thread is polling.
struct Slot {
    tid: AtomicU32,
    site: AtomicPtr<Site>,
    since_us: AtomicU64,
}

#[allow(clippy::declare_interior_mutable_const)]
const FREE: Slot = Slot {
    tid: AtomicU32::new(0),
    site: AtomicPtr::new(ptr::null_mut()),
    since_us: AtomicU64::new(0),
};
static NOW: [Slot; SLOTS] = [FREE; SLOTS];

thread_local! {
    static MINE: Cell<Option<Option<usize>>> = const { Cell::new(None) };
    /// Time spent in traced polls nested in the current one (a traced future polled by another).
    static NESTED_US: Cell<u64> = const { Cell::new(0) };
    /// How many traced polls the thread is inside.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Leaves one traced poll's depth, also when the poll panics.
struct Depth(u32);

impl Depth {
    fn enter() -> Self {
        Self(DEPTH.with(|d| d.replace(d.get() + 1)))
    }
}

impl Drop for Depth {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(self.0));
    }
}

fn my_slot() -> Option<&'static Slot> {
    let index = MINE.with(|mine| {
        if let Some(index) = mine.get() {
            return index;
        }
        let tid = thread_id();
        let index = NOW.iter().position(|s| {
            s.tid
                .compare_exchange(0, tid, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        });
        mine.set(Some(index));
        index
    });
    index.map(|i| &NOW[i])
}

fn thread_id() -> u32 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // SAFETY: gettid has no preconditions.
        let tid = unsafe { libc::syscall(libc::SYS_gettid) };
        u32::try_from(tid).unwrap_or(u32::MAX).max(1)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_us() -> u64 {
    epoch().elapsed().as_micros() as u64
}

/// A future whose polls are counted for its spawn site.
pub struct Traced<F> {
    site: Option<&'static Site>,
    inner: Pin<Box<F>>,
}

/// Wraps `task` for the site `at` (`Location::caller()` of a `#[track_caller]` spawn). With
/// the probe off it is polled as it is.
pub fn traced<F: Future>(at: &'static Location<'static>, task: F) -> Traced<F> {
    Traced {
        site: enabled().then(|| site(at)),
        inner: Box::pin(task),
    }
}

impl<F: Future> Future for Traced<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let this = self.get_mut();
        let Some(site) = this.site else {
            return this.inner.as_mut().poll(cx);
        };
        let began = Instant::now();
        let slot = my_slot();
        let outer = slot.map(|s| {
            let at = began.saturating_duration_since(epoch()).as_micros() as u64;
            (
                s.site
                    .swap(ptr::from_ref(site).cast_mut(), Ordering::Relaxed),
                s.since_us.swap(at, Ordering::Relaxed),
            )
        });
        let nested_before = NESTED_US.with(|n| n.replace(0));
        let depth = Depth::enter();
        let cpu_before = (depth.0 == 0 && CPU.load(Ordering::Relaxed))
            .then(thread_cpu_ns)
            .flatten();
        let out = this.inner.as_mut().poll(cx);
        drop(depth);
        let took = began.elapsed().as_micros() as u64;
        let own = took.saturating_sub(NESTED_US.with(Cell::get));
        NESTED_US.with(|n| n.set(nested_before + took));
        if let (Some(s), Some((before, since))) = (slot, outer) {
            s.site.store(before, Ordering::Relaxed);
            s.since_us.store(since, Ordering::Relaxed);
        }
        site.busy_us.fetch_add(own, Ordering::Relaxed);
        site.polls.fetch_add(1, Ordering::Relaxed);
        site.longest_us.fetch_max(own, Ordering::Relaxed);
        if took / 1000 >= LONG_MS {
            let cpu_ms = cpu_before
                .zip(thread_cpu_ns())
                .map(|(a, b)| b.saturating_sub(a) / 1_000_000);
            if let Some(line) = long_line(&site.name, took / 1000, cpu_ms) {
                println!("{line}");
            }
        }
        out
    }
}

fn long_line(name: &str, ms: u64, cpu_ms: Option<u64>) -> Option<String> {
    let cpu = cpu_ms.map_or_else(String::new, |c| format!(" (thread cpu {c} ms)"));
    (ms >= LONG_MS).then(|| format!("[core] long poll: {name} ran {ms} ms{cpu} without yielding"))
}

/// What a spawn site's tasks ran so far; `longest_ms` is the longest single poll since the
/// previous [`sites`] call.
#[derive(Debug, Clone, PartialEq)]
pub struct SiteStats {
    pub name: String,
    pub busy_us: u64,
    pub polls: u64,
    pub longest_us: u64,
}

/// Every traced spawn site's sums (one reader: the longest poll is reset on each call).
pub fn sites() -> Vec<SiteStats> {
    let sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
    sites
        .iter()
        .map(|(_, _, s)| SiteStats {
            name: s.name.clone(),
            busy_us: s.busy_us.load(Ordering::Relaxed),
            polls: s.polls.load(Ordering::Relaxed),
            longest_us: s.longest_us.swap(0, Ordering::Relaxed),
        })
        .collect()
}

/// A thread in the middle of a traced poll.
#[derive(Debug, Clone, PartialEq)]
pub struct Polling {
    pub tid: u32,
    pub name: String,
    pub for_ms: u64,
}

/// The threads now inside a traced poll, and since when.
pub fn polling() -> Vec<Polling> {
    let now = now_us();
    NOW.iter()
        .filter_map(|s| {
            let tid = s.tid.load(Ordering::Relaxed);
            let site = s.site.load(Ordering::Relaxed);
            if tid == 0 || site.is_null() {
                return None;
            }
            let since = s.since_us.load(Ordering::Relaxed);
            // SAFETY: slots only hold pointers to leaked, never freed `Site`s.
            let name = unsafe { &*site }.name.clone();
            Some(Polling {
                tid,
                name,
                for_ms: now.saturating_sub(since) / 1000,
            })
        })
        .collect()
}

/// The wall and thread CPU time of a synchronous step (a handshake's cryptography), for a
/// `took N ms (thread cpu M ms)` line while the probe is on.
pub struct StepClock {
    began: Instant,
    cpu_ns: Option<u64>,
}

impl StepClock {
    /// A clock, if the probe is on.
    pub fn start() -> Option<Self> {
        enabled().then(|| Self {
            began: Instant::now(),
            cpu_ns: thread_cpu_ns(),
        })
    }

    /// `<what> took N ms`, for a step that awaited (its thread's CPU says nothing then).
    pub fn wall_line(&self, what: &str) -> String {
        format!("{what} took {} ms", self.began.elapsed().as_millis())
    }

    /// `<what> took N ms (thread cpu M ms)`; call it on the thread that ran the step.
    pub fn line(&self, what: &str) -> String {
        let ms = self.began.elapsed().as_millis();
        match (self.cpu_ns, thread_cpu_ns()) {
            (Some(a), Some(b)) => format!(
                "{what} took {ms} ms (thread cpu {} ms)",
                b.saturating_sub(a) / 1_000_000
            ),
            _ => format!("{what} took {ms} ms"),
        }
    }
}

fn thread_cpu_ns() -> Option<u64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec it is given.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } != 0 {
        return None;
    }
    Some(u64::try_from(ts.tv_sec).ok()? * 1_000_000_000 + u64::try_from(ts.tv_nsec).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::Waker;

    fn poll_once<F: Future>(f: &mut Traced<F>) -> Poll<F::Output> {
        Pin::new(f).poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn a_step_clock_counts_the_threads_cpu_and_not_its_sleep() {
        enable();
        let clock = StepClock::start().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let spin = Instant::now();
        let mut x = 0u64;
        while spin.elapsed() < std::time::Duration::from_millis(30) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let line = clock.line("[cp] pair-verify M1->M2");
        let num = |key: &str| -> u64 {
            let at = line.find(key).unwrap() + key.len();
            line[at..].split(' ').next().unwrap().parse().unwrap()
        };
        assert!(line.starts_with("[cp] pair-verify M1->M2 took "), "{line}");
        assert!(num(" took ") >= 60, "{line}");
        let cpu = num("(thread cpu ");
        assert!((20..55).contains(&cpu), "{line}");
    }

    #[test]
    fn a_site_is_named_by_its_crate_file_and_line() {
        assert_eq!(
            site_name("crates/livi-cp/src/stack.rs", 368),
            "livi-cp/stack.rs:368"
        );
        assert_eq!(
            site_name("native/crates/livi-core/src/projection/cp.rs", 7),
            "livi-core/projection/cp.rs:7"
        );
        assert_eq!(site_name("src/main.rs", 3), "src/main.rs:3");
    }

    #[test]
    fn a_long_poll_is_named_and_a_short_one_is_not() {
        assert_eq!(long_line("livi-cp/stack.rs:368", 199, None), None);
        assert_eq!(
            long_line("livi-cp/stack.rs:368", 250, None).as_deref(),
            Some("[core] long poll: livi-cp/stack.rs:368 ran 250 ms without yielding")
        );
        assert_eq!(
            long_line("livi-cp/stack.rs:368", 250, Some(31)).as_deref(),
            Some("[core] long poll: livi-cp/stack.rs:368 ran 250 ms (thread cpu 31 ms) without yielding")
        );
    }

    #[test]
    fn polls_are_counted_and_the_poller_is_shown_while_it_polls() {
        enable();
        let at = Location::caller();
        let name = site_name(at.file(), at.line());
        let mut seen = None;
        let mut f = traced(
            at,
            std::future::poll_fn(|_| {
                if seen.is_none() {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                    seen = Some(polling());
                    return Poll::Pending;
                }
                Poll::Ready(7)
            }),
        );
        assert!(poll_once(&mut f).is_pending());
        assert_eq!(poll_once(&mut f), Poll::Ready(7));
        drop(f);
        let during = seen.unwrap();
        let me = during
            .iter()
            .find(|p| p.name == name)
            .expect("shown while polling");
        assert!(me.tid > 0);
        assert!(
            polling().iter().all(|p| p.name != name),
            "not shown once the poll returned"
        );
        let stats = sites().into_iter().find(|s| s.name == name).unwrap();
        assert_eq!(stats.polls, 2);
        assert!(stats.busy_us >= 15_000, "{stats:?}");
        assert!(stats.longest_us >= 15_000, "{stats:?}");
        let again = sites().into_iter().find(|s| s.name == name).unwrap();
        assert_eq!(again.longest_us, 0, "the longest poll is reset when read");
    }

    #[test]
    fn only_the_outermost_poll_reads_the_cpu_clock_and_a_panic_leaves_no_depth() {
        enable();
        enable_cpu();
        let at: &'static Location<'static> = Location::caller();
        let mut inner = traced(at, async { DEPTH.with(Cell::get) });
        let mut outer = traced(
            at,
            std::future::poll_fn(move |cx| {
                let depth = DEPTH.with(Cell::get);
                let Poll::Ready(inner) = Pin::new(&mut inner).poll(cx) else {
                    return Poll::Pending;
                };
                Poll::Ready((depth, inner))
            }),
        );
        assert_eq!(poll_once(&mut outer), Poll::Ready((1, 2)));
        assert_eq!(DEPTH.with(Cell::get), 0);
        let mut panics = traced(at, async { panic!("in a poll") });
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = poll_once(&mut panics);
        }));
        assert!(caught.is_err());
        assert_eq!(DEPTH.with(Cell::get), 0);
    }

    #[test]
    fn a_nested_traced_poll_is_not_counted_twice() {
        enable();
        let inner_at: &'static Location<'static> = Location::caller();
        let outer_at: &'static Location<'static> = Location::caller();
        let inner_name = site_name(inner_at.file(), inner_at.line());
        let outer_name = site_name(outer_at.file(), outer_at.line());
        let mut inner = traced(inner_at, async {
            std::thread::sleep(std::time::Duration::from_millis(20));
        });
        let mut outer = traced(
            outer_at,
            std::future::poll_fn(move |cx| {
                let _ = Pin::new(&mut inner).poll(cx);
                Poll::Ready(())
            }),
        );
        assert!(poll_once(&mut outer).is_ready());
        let all = sites();
        let get = |n: &str| all.iter().find(|s| s.name == n).unwrap().busy_us;
        assert!(get(&inner_name) >= 20_000);
        assert!(get(&outer_name) < 10_000, "outer {}", get(&outer_name));
    }
}
