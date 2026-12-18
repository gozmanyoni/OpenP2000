// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: what core and the system did while core waited for an answer from the media host.
//!
//! On the car (2026-12-18) the media audio stream's answer reached core's handler about 0.9 s
//! after the host had written it, while the host built its first audio output. Whether core was
//! not given the CPU (its threads runnable but waiting), was blocked reading code from flash
//! (major faults), or was not woken at all is not in the logs. A [`Sample`] at the ask and one at
//! the answer tell them apart: core's own CPU time and major faults, the time its threads waited
//! on the run queue (where the kernel keeps `schedstat`), and the system's idle share and major
//! faults. Only procfs files are read, a few small ones; where one is missing that part says `?`.

use std::collections::HashMap;
use std::time::Instant;

/// Ticks per second of the CPU times in `/proc` (`USER_HZ`, 100 on Linux).
const TICK_MS: u64 = 10;

#[derive(Debug, Default, Clone)]
pub struct Sample {
    /// Core's user and system time, ticks.
    cpu: Option<u64>,
    /// Core's major faults.
    majflt: Option<u64>,
    /// Run-queue wait of each of core's threads, ns, with the thread's name.
    waits: HashMap<u32, (String, u64)>,
    /// All CPU time and the idle part of it (idle and iowait), ticks.
    system: Option<(u64, u64)>,
    /// Major faults of the whole system.
    system_majflt: Option<u64>,
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

impl Sample {
    pub fn now() -> Self {
        let own = read("/proc/self/stat").and_then(|t| parse_self_stat(&t));
        Self {
            cpu: own.map(|(cpu, _)| cpu),
            majflt: own.map(|(_, majflt)| majflt),
            waits: thread_waits(),
            system: read("/proc/stat").and_then(|t| parse_cpu_line(&t)),
            system_majflt: read("/proc/vmstat").and_then(|t| parse_vmstat_majflt(&t)),
        }
    }

    /// One line: what happened between `self` (the ask) and `later` (the answer).
    pub fn report(&self, later: &Sample) -> String {
        let diff = |a: Option<u64>, b: Option<u64>| b.zip(a).map(|(b, a)| b.saturating_sub(a));
        let or_unknown = |v: Option<String>| v.unwrap_or_else(|| "?".into());
        let cpu = or_unknown(diff(self.cpu, later.cpu).map(|t| (t * TICK_MS).to_string()));
        let majflt = or_unknown(diff(self.majflt, later.majflt).map(|n| n.to_string()));
        let waits = if later.waits.is_empty() {
            "?".to_string()
        } else {
            let mut grew: Vec<(&str, u64)> = later
                .waits
                .iter()
                .map(|(tid, (name, ns))| {
                    let before = self.waits.get(tid).map_or(0, |(_, b)| *b);
                    (name.as_str(), ns.saturating_sub(before) / 1_000_000)
                })
                .collect();
            grew.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            let total: u64 = grew.iter().map(|(_, ms)| ms).sum();
            match grew.first() {
                Some((name, ms)) if *ms > 0 => format!("{total} ms (most: {name} {ms} ms)"),
                _ => format!("{total} ms"),
            }
        };
        let idle = or_unknown(self.system.zip(later.system).and_then(|(a, b)| {
            let total = b.0.checked_sub(a.0)?;
            let idle = b.1.checked_sub(a.1)?;
            (total > 0).then(|| (idle * 100 / total).to_string())
        }));
        let system_majflt =
            or_unknown(diff(self.system_majflt, later.system_majflt).map(|n| n.to_string()));
        format!(
            "core CPU {cpu} ms, core major faults {majflt}, core run-queue wait {waits}; system idle {idle} %, system major faults {system_majflt}"
        )
    }
}

/// User plus system ticks and major faults from `/proc/<pid>/stat`.
fn parse_self_stat(text: &str) -> Option<(u64, u64)> {
    // The name in parentheses can hold spaces; the fields after it start with the state (3).
    let rest = &text[text.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let at = |n: usize| fields.get(n - 3)?.parse::<u64>().ok();
    Some((at(14)? + at(15)?, at(12)?))
}

/// All ticks and the idle ones (idle and iowait) from the first line of `/proc/stat`.
fn parse_cpu_line(text: &str) -> Option<(u64, u64)> {
    let line = text.lines().next()?;
    let mut fields = line.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let ticks: Vec<u64> = fields.filter_map(|f| f.parse().ok()).collect();
    let idle = ticks.get(3)? + ticks.get(4).copied().unwrap_or(0);
    Some((ticks.iter().sum(), idle))
}

fn parse_vmstat_majflt(text: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix("pgmajfault "))
        .and_then(|v| v.trim().parse().ok())
}

/// The run-queue wait (ns), the second field of `schedstat`.
fn parse_schedstat(text: &str) -> Option<u64> {
    text.split_whitespace().nth(1)?.parse().ok()
}

fn thread_waits() -> HashMap<u32, (String, u64)> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return HashMap::new();
    };
    tasks
        .flatten()
        .filter_map(|t| {
            let tid: u32 = t.file_name().to_str()?.parse().ok()?;
            let dir = t.path();
            let wait = parse_schedstat(&std::fs::read_to_string(dir.join("schedstat")).ok()?)?;
            let name = std::fs::read_to_string(dir.join("comm")).unwrap_or_default();
            Some((tid, (name.trim().to_string(), wait)))
        })
        .collect()
}

/// When an answer core waited for was read from the host's socket and handed to its waiter.
#[derive(Debug, Clone, Copy)]
pub struct Arrival {
    pub read: Instant,
    pub matched: Instant,
}

/// Seconds since boot from `/proc/uptime` (centiseconds), `?` where there is none.
pub fn uptime() -> String {
    read("/proc/uptime")
        .and_then(|t| t.split_whitespace().next().map(str::to_owned))
        .unwrap_or_else(|| "?".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_cpu_and_major_faults_come_from_the_stat_line() {
        // pid (name with spaces) state ppid ... majflt(12) cmajflt utime(14) stime(15)
        let stat = "714 (livi core) S 1 714 714 0 -1 4194560 1532 0 143 0 300 104 0 0 20 0 9";
        assert_eq!(parse_self_stat(stat), Some((404, 143)));
        assert_eq!(parse_self_stat("714 (x) S 1"), None);
    }

    #[test]
    fn the_cpu_line_gives_all_ticks_and_idle_with_iowait() {
        let stat = "cpu  845 46 2428 51 166 0 67 0 0 0\ncpu0 845 46 2428 51 166 0 67 0 0 0\n";
        assert_eq!(parse_cpu_line(stat), Some((3603, 217)));
        assert_eq!(parse_cpu_line("intr 1 2\n"), None);
    }

    #[test]
    fn vmstat_and_schedstat_are_read() {
        assert_eq!(
            parse_vmstat_majflt("pgfault 91411\npgmajfault 406\npgsteal 0\n"),
            Some(406)
        );
        assert_eq!(parse_vmstat_majflt("pgfault 1\n"), None);
        assert_eq!(parse_schedstat("1200000 870000000 31\n"), Some(870_000_000));
    }

    #[test]
    fn the_report_says_where_the_wait_went() {
        let before = Sample {
            cpu: Some(100),
            majflt: Some(140),
            waits: HashMap::from([
                (795, ("tokio-rt-worker".into(), 1_000_000_000)),
                (796, ("tokio-rt-worker".into(), 0)),
            ]),
            system: Some((3000, 200)),
            system_majflt: Some(400),
        };
        let after = Sample {
            cpu: Some(103),
            majflt: Some(146),
            waits: HashMap::from([
                (795, ("tokio-rt-worker".into(), 1_850_000_000)),
                (796, ("tokio-rt-worker".into(), 40_000_000)),
                (900, ("log-fd1".into(), 10_000_000)),
            ]),
            system: Some((3150, 203)),
            system_majflt: Some(460),
        };
        assert_eq!(
            before.report(&after),
            "core CPU 30 ms, core major faults 6, core run-queue wait 900 ms (most: tokio-rt-worker 850 ms); system idle 2 %, system major faults 60"
        );
        assert_eq!(
            Sample::default().report(&Sample::default()),
            "core CPU ? ms, core major faults ?, core run-queue wait ?; system idle ? %, system major faults ?"
        );
    }

    #[test]
    fn a_sample_of_this_process_reads() {
        let s = Sample::now();
        let _ = s.report(&Sample::now());
    }
}
