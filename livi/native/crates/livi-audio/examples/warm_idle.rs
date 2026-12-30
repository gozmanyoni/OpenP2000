// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the outputs that are built ahead cost while they wait (Linux only).
//!
//! Prewarms the low-latency Opus outputs the way `livi-gst-host` does with
//! the first media stream, leaves them parked and prints the CPU time every
//! thread of this process used meanwhile. Needs a PulseAudio server, like
//! the player itself.
//!
//! Environment (all optional):
//! - `LIVI_AUDIO_PREWARM_OPUS_RATES`  rates to build, as in the host ("24000")
//! - `IDLE_SECONDS`    how long to watch the parked outputs (5)
//! - `IDLE_MAX_TICKS`  exit 1 when the threads used more clock ticks than
//!   this in that time (unset: only report)
//! - `IDLE_DEVICE`     sink device (default: the server's default sink)

use livi_audio::player::{Config, prewarm, prewarm_opus_rates};
use livi_audio::stream::Codec;
use std::collections::BTreeMap;
use std::time::Duration;

/// Thread id -> (name, user + system clock ticks) of this process.
fn threads() -> BTreeMap<u32, (String, u64)> {
    let mut out = BTreeMap::new();
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return out;
    };
    for task in tasks.flatten() {
        let Some(tid) = task.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(task.path().join("stat")) else {
            continue;
        };
        // "tid (name) state ..." and the name may hold spaces: split at the last ')'.
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        let ticks = |at: usize| fields.get(at).and_then(|f| f.parse::<u64>().ok());
        if let (Some(user), Some(system)) = (ticks(11), ticks(12)) {
            out.insert(tid, (stat[open + 1..close].to_owned(), user + system));
        }
    }
    out
}

fn main() {
    let seconds: u64 = std::env::var("IDLE_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let limit: Option<u64> = std::env::var("IDLE_MAX_TICKS")
        .ok()
        .and_then(|v| v.parse().ok());
    let rates = prewarm_opus_rates(
        std::env::var("LIVI_AUDIO_PREWARM_OPUS_RATES")
            .ok()
            .as_deref(),
    );

    for clock_rate in &rates {
        prewarm(&Config {
            codec: Codec::Opus,
            payload_type: 100,
            clock_rate: *clock_rate,
            channels: 1,
            latency_ms: 80,
            realtime: true,
            paced: false,
            device: std::env::var("IDLE_DEVICE").ok(),
            label: format!("Opus {clock_rate}"),
            codec_data: Vec::new(),
        });
    }

    let before = threads();
    std::thread::sleep(Duration::from_secs(seconds));
    let after = threads();

    let mut total = 0;
    for (tid, (name, ticks)) in &after {
        let used = ticks - before.get(tid).map_or(0, |(_, t)| *t);
        total += used;
        println!("thread {tid} {name}: {used} ticks");
    }
    println!(
        "{} output(s) parked for {seconds} s, {} threads, {total} clock ticks in all",
        rates.len(),
        after.len()
    );
    if limit.is_some_and(|limit| total > limit) {
        eprintln!("the parked outputs are not idle");
        std::process::exit(1);
    }
}
