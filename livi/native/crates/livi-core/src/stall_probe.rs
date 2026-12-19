// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: a probe for stalls of core's runtime, and slow handler lines.
//!
//! On the car (2026-12-19, speedtest11 run19/run20) core took the media host's "screen started"
//! up 3.4 s and 6.4 s late, a keyframe ask sat 1.15 s in the socket and 2.2 s more in the
//! projection loop, and a telemetry request of the UI went unanswered for 2 s. Whether a worker
//! was blocked (a page fault, a lock, a blocking call) or core got no CPU could not be told from
//! the logs. This probe tells it:
//!
//! - a task on the runtime ticks every [`TICK`]; a tick that comes more than [`LATE`] late gives
//!   `[core] stall: runtime did not run for N ms (from uptime U)`;
//! - a thread of its own (Linux) sees the same from outside while the stall lasts and samples
//!   core's threads from `/proc/self/task`: their state (R running or waiting for the CPU, D
//!   waiting for the disk or a page fault, S sleeping), the CPU time and major faults each took
//!   meanwhile, and the kernel function they wait in (`wchan`), with the system's running and
//!   blocked counts: `[core] stall probe: runtime quiet N ms ...`;
//! - [`Timed`] gives `[core] slow: <what> took N ms` for a handler that took [`SLOW`] or more.
//!
//! - [`spawn`] names a task by its spawn site: a single poll of 200 ms or more gives `[core]
//!   long poll: <crate/file.rs:line> ran N ms without yielding`, and the probe line adds the
//!   sites whose tasks ran most over its window and what each thread is polling right now
//!   (`livi_base::poll_probe`).
//!
//! `LIVI_STALL_PROBE=0` turns the probe off (the slow handler lines stay; they cost one clock
//! read per handler).

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How often the runtime's tick task runs.
pub const TICK: Duration = Duration::from_millis(100);
/// A tick this much later than due is a stall.
pub const LATE: Duration = Duration::from_millis(400);
/// A handler that takes this long gets a `[core] slow:` line.
pub const SLOW: Duration = Duration::from_millis(200);

/// `LIVI_STALL_PROBE=0` turns the probe off.
pub fn enabled() -> bool {
    std::env::var("LIVI_STALL_PROBE").map_or(true, |v| v.trim() != "0")
}

/// Starts the tick task on the current runtime and, on Linux, the watching thread.
pub fn start() {
    if !enabled() {
        return;
    }
    livi_base::poll_probe::enable();
    // OpenP2000: `LIVI_STALL_PROBE_CPU=0` leaves the thread CPU out of the long-poll lines
    if std::env::var("LIVI_STALL_PROBE_CPU").map_or(true, |v| v.trim() != "0") {
        livi_base::poll_probe::enable_cpu();
    }
    let beat = Arc::new(AtomicU64::new(since_start(Instant::now())));
    tokio::spawn(tick(beat.clone(), |line| println!("{line}")));
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let spawned = std::thread::Builder::new()
            .name("stall-watch".into())
            .spawn(move || watch::run(&beat));
        if let Err(e) = spawned {
            eprintln!("[core] stall probe: no watching thread: {e}");
        }
    }
}

/// `tokio::spawn` with the task named by its spawn site for the probe (see the module notes).
#[track_caller]
pub fn spawn<F>(task: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(livi_base::poll_probe::traced(
        std::panic::Location::caller(),
        task,
    ))
}

fn epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// ms from the probe's epoch to `at`.
fn since_start(at: Instant) -> u64 {
    at.saturating_duration_since(epoch()).as_millis() as u64
}

/// The tick task: stores when it last ran in `beat` and reports each late tick.
async fn tick(beat: Arc<AtomicU64>, report: impl Fn(String)) {
    let mut last = Instant::now();
    loop {
        tokio::time::sleep(TICK).await;
        let now = Instant::now();
        beat.store(since_start(now), Ordering::Relaxed);
        if let Some(line) = stall_line(now.saturating_duration_since(last), boot_ms()) {
            report(line);
        }
        last = now;
    }
}

/// The line for a tick `gap` after the previous one (`now_ms`: the boot clock), if late.
fn stall_line(gap: Duration, now_ms: Option<u64>) -> Option<String> {
    if gap < TICK + LATE {
        return None;
    }
    let gap_ms = gap.as_millis() as u64;
    let from = now_ms.map_or_else(String::new, |now| {
        let at = now.saturating_sub(gap_ms);
        format!(" (from uptime {}.{:03})", at / 1000, at % 1000)
    });
    Some(format!(
        "[core] stall: runtime did not run for {gap_ms} ms{from}"
    ))
}

/// The boot clock (`[uptime N]` in the log) in ms.
pub fn boot_ms() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let clock = libc::CLOCK_BOOTTIME;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let clock = libc::CLOCK_MONOTONIC;
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec it is given.
    if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
        return None;
    }
    Some(u64::try_from(ts.tv_sec).ok()? * 1000 + u64::try_from(ts.tv_nsec).ok()? / 1_000_000)
}

/// A handler's clock: dropped after [`SLOW`] or more, it prints `[core] slow: <what> took N ms`.
pub struct Timed {
    what: String,
    began: Instant,
}

impl Timed {
    pub fn new(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            began: Instant::now(),
        }
    }

    /// For a message: its kind, the start of its `Debug` text (at most [`NAME_MAX`] characters
    /// are formatted, so a large message costs no more than a small one).
    pub fn of(source: &str, msg: &impl std::fmt::Debug) -> Self {
        Self::new(format!("{source} {}", kind(msg)))
    }
}

impl Drop for Timed {
    fn drop(&mut self) {
        if let Some(line) = slow_line(&self.what, self.began.elapsed()) {
            println!("{line}");
        }
    }
}

fn slow_line(what: &str, took: Duration) -> Option<String> {
    (took >= SLOW).then(|| format!("[core] slow: {what} took {} ms", took.as_millis()))
}

/// At most this many characters of a message's `Debug` text are formatted for its kind.
pub const NAME_MAX: usize = 48;

/// A message's kind: its `Debug` text up to the first field (`Started { plane: 1 }` gives
/// `Started`; `Ok(Started { .. })` gives `Ok(Started`), formatted no further than [`NAME_MAX`].
pub fn kind(msg: &impl std::fmt::Debug) -> String {
    struct Capped(String);
    impl std::fmt::Write for Capped {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            for c in s.chars() {
                if self.0.len() >= NAME_MAX {
                    return Err(std::fmt::Error);
                }
                self.0.push(c);
            }
            Ok(())
        }
    }
    let mut capped = Capped(String::new());
    let _ = write!(capped, "{msg:?}");
    let text = capped.0;
    let end = text.find([' ', '{', ',', '[', '"']).unwrap_or(text.len());
    text[..end].trim_end_matches('(').to_string()
}

/// The watching thread (Linux): samples core's threads while the runtime is quiet.
#[cfg(any(target_os = "linux", target_os = "android"))]
mod watch {
    use super::*;
    use livi_base::poll_probe::{self, SiteStats};

    /// How often the thread looks at the tick task's beat.
    const EVERY: Duration = Duration::from_millis(100);
    /// A beat this old: the threads are sampled, as a base for the deltas.
    const SUSPECT: Duration = Duration::from_millis(250);
    /// A beat this old is a stall: a line, then one each [`AGAIN`], at most [`LINES`] a stall.
    const QUIET: Duration = Duration::from_millis(500);
    const AGAIN: Duration = Duration::from_millis(1000);
    const LINES: u32 = 10;

    pub fn run(beat: &AtomicU64) {
        let mut base: Option<(Instant, Vec<Thread>, Vec<SiteStats>)> = None;
        let mut last_line: Option<Instant> = None;
        let mut lines = 0;
        loop {
            let asked = Instant::now();
            std::thread::sleep(EVERY);
            let woke = Instant::now();
            let late = woke.saturating_duration_since(asked).saturating_sub(EVERY);
            let quiet = Duration::from_millis(
                since_start(woke).saturating_sub(beat.load(Ordering::Relaxed)),
            );
            if quiet < SUSPECT {
                base = None;
                last_line = None;
                lines = 0;
                continue;
            }
            let Some((since, before, sites_before)) = base.as_ref() else {
                base = Some((woke, threads(), poll_probe::sites()));
                continue;
            };
            let due = last_line.is_none_or(|at| woke.saturating_duration_since(at) >= AGAIN);
            if quiet < QUIET || !due || lines >= LINES {
                continue;
            }
            let now = threads();
            let sites_now = poll_probe::sites();
            let window = woke.saturating_duration_since(*since);
            println!(
                "{}{}",
                probe_line(quiet, late, window, before, &now, &system()),
                tasks_part(sites_before, &sites_now, &poll_probe::polling())
            );
            lines += 1;
            last_line = Some(woke);
            base = Some((woke, now, sites_now));
        }
    }

    pub(super) fn threads() -> Vec<Thread> {
        let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
            return Vec::new();
        };
        dir.filter_map(|e| {
            let e = e.ok()?;
            let tid: u32 = e.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
            let mut t = parse_stat(tid, &stat)?;
            t.wchan = std::fs::read_to_string(e.path().join("wchan"))
                .map(|w| w.trim().to_string())
                .unwrap_or_default();
            Some(t)
        })
        .collect()
    }

    pub(super) fn system() -> String {
        let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
        procs_line(&stat)
    }
}

/// One of core's threads as `/proc/self/task/<tid>/stat` gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    pub tid: u32,
    pub name: String,
    pub state: char,
    /// User and system time, in clock ticks.
    pub ticks: u64,
    /// OpenP2000: the user part of `ticks`.
    pub user_ticks: u64,
    pub majflt: u64,
    pub wchan: String,
}

/// Parses a `stat` line; the name may hold spaces and parentheses, so the fields after it are
/// counted from its last `)`.
pub fn parse_stat(tid: u32, stat: &str) -> Option<Thread> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let name = stat.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = stat.get(close + 1..)?.split_whitespace().collect();
    // rest[0] is field 3 (state); majflt is field 12, utime 14, stime 15.
    let field = |n: usize| rest.get(n - 3).and_then(|v| v.parse::<u64>().ok());
    Some(Thread {
        tid,
        name,
        state: rest.first()?.chars().next()?,
        ticks: field(14)? + field(15)?,
        user_ticks: field(14)?,
        majflt: field(12)?,
        wchan: String::new(),
    })
}

/// `procs_running` and `procs_blocked` of `/proc/stat`: threads on or waiting for the CPU, and
/// threads waiting for the disk.
pub fn procs_line(stat: &str) -> String {
    let value = |key: &str| {
        stat.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.trim().to_string())
            .unwrap_or_else(|| "?".into())
    };
    format!(
        "running {}, blocked {}",
        value("procs_running "),
        value("procs_blocked ")
    )
}

/// ms per clock tick of `/proc` times.
fn tick_ms() -> u64 {
    // SAFETY: sysconf has no preconditions.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz > 0 { 1000 / hz as u64 } else { 10 }
}

/// The watching thread's line: how long the runtime was quiet, how late the thread itself woke
/// (late too: core as a whole got no CPU), and each thread's state, CPU time and major faults
/// over the `window` since `before` (the tokio workers always, other threads that ran, faulted
/// or are not sleeping), then the system's counts.
pub fn probe_line(
    quiet: Duration,
    late: Duration,
    window: Duration,
    before: &[Thread],
    now: &[Thread],
    system: &str,
) -> String {
    let per_tick = tick_ms();
    let mut parts = Vec::new();
    for t in now {
        let prev = before.iter().find(|b| b.tid == t.tid);
        let cpu = prev.map_or(0, |p| t.ticks.saturating_sub(p.ticks)) * per_tick;
        let user = prev.map_or(0, |p| t.user_ticks.saturating_sub(p.user_ticks)) * per_tick;
        let faults = prev.map_or(0, |p| t.majflt.saturating_sub(p.majflt));
        // OpenP2000: the lanes (`livi_base::lane`) are shown like the workers
        let worker = t.name.starts_with("tokio-rt") || t.name.starts_with("lane-");
        if !worker && cpu == 0 && faults == 0 && t.state == 'S' {
            continue;
        }
        let wchan = if t.wchan.is_empty() || t.wchan == "0" {
            String::new()
        } else {
            format!(" in {}", t.wchan)
        };
        // OpenP2000: user and system time apart (kernel work charged to the thread shows as sys)
        let split = if cpu > 0 {
            format!(" (usr {user} sys {})", cpu.saturating_sub(user))
        } else {
            String::new()
        };
        parts.push(format!(
            "{}/{} {} cpu+{cpu} ms{split} majflt+{faults}{wchan}",
            t.name, t.tid, t.state
        ));
    }
    let threads = if parts.is_empty() {
        "none ran".to_string()
    } else {
        parts.join(", ")
    };
    format!(
        "[core] stall probe: runtime quiet {} ms, the probe thread woke {} ms late; over the last {} ms: {threads}; system: {system}",
        quiet.as_millis(),
        late.as_millis(),
        window.as_millis()
    )
}

/// How many spawn sites the probe line names.
const BUSIEST: usize = 5;

/// The probe line's task part: the spawn sites whose tasks ran most since `before` (at least
/// 1 ms; with their poll count and longest single poll), then what each thread is polling now.
pub fn tasks_part(
    before: &[livi_base::poll_probe::SiteStats],
    now: &[livi_base::poll_probe::SiteStats],
    polling: &[livi_base::poll_probe::Polling],
) -> String {
    let mut ran: Vec<(u64, u64, u64, &str)> = now
        .iter()
        .map(|s| {
            let prev = before.iter().find(|b| b.name == s.name);
            let busy = s.busy_us.saturating_sub(prev.map_or(0, |p| p.busy_us)) / 1000;
            let polls = s.polls.saturating_sub(prev.map_or(0, |p| p.polls));
            (busy, polls, s.longest_us / 1000, s.name.as_str())
        })
        .filter(|(busy, ..)| *busy > 0)
        .collect();
    ran.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.3.cmp(b.3)));
    let busiest = if ran.is_empty() {
        "none".to_string()
    } else {
        ran.iter()
            .take(BUSIEST)
            .map(|(busy, polls, longest, name)| {
                format!("{name} {busy} ms in {polls} polls (longest {longest} ms)")
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut part = format!("; tasks ran: {busiest}");
    if !polling.is_empty() {
        let now = polling
            .iter()
            .map(|p| format!("{} in {} for {} ms", p.tid, p.name, p.for_ms))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = write!(part, "; polling now: {now}");
    }
    part
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_on_time_says_nothing_and_a_late_one_says_since_when() {
        assert_eq!(stall_line(Duration::from_millis(120), Some(30_000)), None);
        assert_eq!(stall_line(Duration::from_millis(499), Some(30_000)), None);
        assert_eq!(
            stall_line(Duration::from_millis(2167), Some(27_178)).as_deref(),
            Some("[core] stall: runtime did not run for 2167 ms (from uptime 25.011)")
        );
        assert_eq!(
            stall_line(Duration::from_millis(600), None).as_deref(),
            Some("[core] stall: runtime did not run for 600 ms")
        );
    }

    #[tokio::test(flavor = "current_thread", start_paused = false)]
    async fn a_blocked_runtime_is_reported() {
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = lines.clone();
        let beat = Arc::new(AtomicU64::new(0));
        let task = tokio::spawn(tick(beat.clone(), move |l| seen.lock().unwrap().push(l)));
        tokio::time::sleep(Duration::from_millis(150)).await;
        // The only worker is held: the tick cannot run.
        std::thread::sleep(Duration::from_millis(700));
        tokio::time::sleep(Duration::from_millis(250)).await;
        task.abort();
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("[core] stall: runtime did not run for "));
        assert!(beat.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn a_slow_handler_is_named_and_a_quick_one_is_not() {
        assert_eq!(slow_line("host Started", Duration::from_millis(199)), None);
        assert_eq!(
            slow_line("host Started", Duration::from_millis(250)).as_deref(),
            Some("[core] slow: host Started took 250 ms")
        );
    }

    #[test]
    fn a_message_kind_is_its_variant_and_large_ones_are_cut() {
        #[derive(Debug)]
        #[allow(dead_code)]
        enum Ev {
            Started { plane: u32 },
            Tags(Vec<u8>),
            Quit,
        }
        assert_eq!(kind(&Ev::Started { plane: 1 }), "Started");
        assert_eq!(kind(&Ev::Tags(vec![7; 100_000])), "Tags");
        assert_eq!(kind(&Ev::Quit), "Quit");
        assert_eq!(kind(&Some(Ev::Quit)), "Some(Quit)");
        assert_eq!(kind(&Ev::Tags(Vec::new())), "Tags");
        assert_eq!(kind(&Some("text")), "Some");
    }

    #[test]
    fn a_stat_line_is_read_past_a_name_with_spaces_and_parentheses() {
        let stat = "698 (tokio-rt-worker) D 645 640 640 0 -1 4194624 1499 0 48 0 120 108 0 0 20 0 9 0 939 1 2 3";
        let t = parse_stat(698, stat).unwrap();
        assert_eq!(
            (t.name.as_str(), t.state, t.ticks, t.user_ticks, t.majflt),
            ("tokio-rt-worker", 'D', 228, 120, 48)
        );
        let odd = "7 (a) b (c)) S 1 1 1 0 -1 0 0 0 5 0 3 4 0 0";
        let t = parse_stat(7, odd).unwrap();
        assert_eq!(
            (t.name.as_str(), t.state, t.ticks, t.majflt),
            ("a) b (c)", 'S', 7, 5)
        );
        assert_eq!(parse_stat(1, "garbage"), None);
    }

    #[test]
    fn the_probe_line_shows_the_workers_and_what_else_moved() {
        let t = |tid, name: &str, state, ticks, majflt, wchan: &str| Thread {
            tid,
            name: name.into(),
            state,
            ticks,
            user_ticks: ticks / 4,
            majflt,
            wchan: wchan.into(),
        };
        let before = [
            t(698, "tokio-rt-worker", 'S', 100, 10, ""),
            t(699, "tokio-rt-worker", 'S', 50, 3, ""),
            t(700, "radio", 'S', 5, 0, ""),
            t(701, "log-fd1", 'S', 5, 0, ""),
            t(702, "lane-cp", 'S', 8, 0, ""),
        ];
        let now = [
            t(
                698,
                "tokio-rt-worker",
                'D',
                100,
                14,
                "folio_wait_bit_common",
            ),
            t(699, "tokio-rt-worker", 'R', 90, 3, "0"),
            t(700, "radio", 'S', 5, 0, "do_select"),
            t(701, "log-fd1", 'S', 6, 0, "pipe_read"),
            t(702, "lane-cp", 'S', 8, 0, "do_epoll_wait"),
        ];
        let ms = tick_ms();
        let line = probe_line(
            Duration::from_millis(612),
            Duration::from_millis(3),
            Duration::from_millis(412),
            &before,
            &now,
            "running 6, blocked 2",
        );
        assert_eq!(
            line,
            format!(
                "[core] stall probe: runtime quiet 612 ms, the probe thread woke 3 ms late; over the last 412 ms: \
                 tokio-rt-worker/698 D cpu+0 ms majflt+4 in folio_wait_bit_common, \
                 tokio-rt-worker/699 R cpu+{} ms (usr {} sys {}) majflt+0, \
                 log-fd1/701 S cpu+{ms} ms (usr 0 sys {ms}) majflt+0 in pipe_read, \
                 lane-cp/702 S cpu+0 ms majflt+0 in do_epoll_wait; \
                 system: running 6, blocked 2",
                40 * ms,
                10 * ms,
                30 * ms
            )
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn this_process_threads_and_the_system_counts_are_read() {
        let name = "probe-test";
        let found = std::thread::Builder::new()
            .name(name.into())
            .spawn(watch::threads)
            .unwrap()
            .join()
            .unwrap();
        let me = found.iter().find(|t| t.name == name).expect("own thread");
        assert_eq!(me.state, 'R');
        assert!(watch::system().starts_with("running "));
        assert!(!watch::system().contains('?'));
    }

    #[test]
    fn the_task_part_names_the_busiest_sites_and_the_polls_in_progress() {
        use livi_base::poll_probe::{Polling, SiteStats};
        let s = |name: &str, busy_ms: u64, polls, longest_ms: u64| SiteStats {
            name: name.into(),
            busy_us: busy_ms * 1000,
            polls,
            longest_us: longest_ms * 1000,
        };
        let before = [
            s("livi-cp/stack.rs:368", 100, 10, 0),
            s("livi-core/hub.rs:9", 5, 3, 0),
        ];
        let now = [
            s("livi-cp/stack.rs:368", 920, 52, 310),
            s("livi-core/hub.rs:9", 5, 3, 0),
            s("livi-core/media.rs:40", 40, 400, 2),
        ];
        let polling = [Polling {
            tid: 745,
            name: "livi-cp/stack.rs:368".into(),
            for_ms: 1830,
        }];
        assert_eq!(
            tasks_part(&before, &now, &polling),
            "; tasks ran: livi-cp/stack.rs:368 820 ms in 42 polls (longest 310 ms), \
             livi-core/media.rs:40 40 ms in 400 polls (longest 2 ms); \
             polling now: 745 in livi-cp/stack.rs:368 for 1830 ms"
        );
        assert_eq!(tasks_part(&now, &now, &[]), "; tasks ran: none");
    }

    #[test]
    fn a_spawned_task_runs_and_is_counted_for_its_site() {
        livi_base::poll_probe::enable();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let line = line!() + 1;
        let got = rt.block_on(async { spawn(async { 41 + 1 }).await.unwrap() });
        assert_eq!(got, 42);
        let name = format!("livi-core/stall_probe.rs:{line}");
        let site = livi_base::poll_probe::sites()
            .into_iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("{name} not among the sites"));
        assert_eq!(site.polls, 1);
    }

    #[test]
    fn the_system_counts_come_from_proc_stat() {
        let stat = "cpu  1 2 3\nctxt 5\nprocs_running 7\nprocs_blocked 2\n";
        assert_eq!(procs_line(stat), "running 7, blocked 2");
        assert_eq!(procs_line(""), "running ?, blocked ?");
    }
}
