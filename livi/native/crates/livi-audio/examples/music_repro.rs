// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Phone-free reproducer for the CarPlay music output (AAC-LC).
//!
//! Reads an ADTS AAC file, wraps every frame in an RTP packet the way a
//! CarPlay phone sends it (one access unit, no AU header: the player adds
//! it), and pushes the packets in real time through the same `Player` that
//! `livi-gst-host` builds for a media stream. Volume changes (a duck and its
//! release are ramps) can be scheduled. Record the sink's monitor while it
//! runs to measure what comes out, or count the streaming thread's CPU.
//!
//! Environment:
//! - `REPRO_AAC`      the ADTS file (required; it is looped)
//! - `REPRO_SECONDS`  how much audio to send (default 10)
//! - `REPRO_RATE`     the stream's rate (48000; the file must match)
//! - `REPRO_LEVEL`    level set at the start without a ramp, as the core does
//!   for a new stream (0.95)
//! - `REPRO_VOLUME`   changes, `at_ms:level:ramp_ms` separated by commas,
//!   e.g. `3000:0.3:500,6000:0.95:500` for a duck and its release
//! - `REPRO_DEVICE`   sink device (default: the server's default sink)
//! - `REPRO_STALL`    `prio:ms:every_ms`: a thread at `SCHED_FIFO` `prio` that
//!   takes the CPU for `ms` every `every_ms`, e.g. `3:200:2000`. With the whole
//!   program on one CPU everything below `prio` stands still meanwhile, as
//!   under a burst of video on a single-core host
//! - `REPRO_SPEECH_FIRST`  `1`: a low-latency Opus output plays silence and
//!   ends before the music starts (with `LIVI_AUDIO_WARM_REALTIME=0` it is
//!   torn down, else parked)
//! - `REPRO_THREADS`  `1`: the policy, priority and CPU ticks of every thread
//!   while the music plays (Linux)

use livi_audio::player::{Config, Player, ensure_init};
use livi_audio::stream::Codec;
use std::time::{Duration, Instant};

fn env<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The access units of an ADTS stream, headers stripped.
fn access_units(adts: &[u8]) -> Vec<&[u8]> {
    let mut units = Vec::new();
    let mut at = 0;
    while at + 7 <= adts.len() {
        let h = &adts[at..];
        if h[0] != 0xff || h[1] & 0xf6 != 0xf0 {
            at += 1;
            continue;
        }
        let len = (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
        let header = if h[1] & 1 != 0 { 7 } else { 9 };
        if len <= header || at + len > adts.len() {
            break;
        }
        units.push(&adts[at + header..at + len]);
        at += len;
    }
    units
}

fn volume_changes(spec: &str) -> Vec<(u64, f64, u64)> {
    spec.split(',')
        .filter_map(|c| {
            let mut f = c.trim().split(':');
            Some((
                f.next()?.parse().ok()?,
                f.next()?.parse().ok()?,
                f.next()?.parse().ok()?,
            ))
        })
        .collect()
}

/// `prio:ms:every_ms`.
fn stall(spec: &str) -> Option<(i32, u64, u64)> {
    let mut f = spec.trim().split(':');
    Some((
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
    ))
}

#[cfg(target_os = "linux")]
fn fifo(prio: i32) -> bool {
    // SAFETY: a plain call on the calling thread with an initialised parameter.
    unsafe {
        let mut param: libc::sched_param = std::mem::zeroed();
        param.sched_priority = prio;
        libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param) == 0
    }
}

#[cfg(target_os = "linux")]
fn start_stalls((prio, ms, every): (i32, u64, u64)) {
    std::thread::spawn(move || {
        if !fifo(prio) {
            eprintln!("[music_repro] SCHED_FIFO {prio} refused: the stalls only compete");
        }
        std::thread::sleep(Duration::from_secs(2));
        loop {
            let from = Instant::now();
            while from.elapsed() < Duration::from_millis(ms) {
                std::hint::spin_loop();
            }
            std::thread::sleep(Duration::from_millis(every.saturating_sub(ms)));
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn start_stalls(_: (i32, u64, u64)) {
    eprintln!("[music_repro] REPRO_STALL needs Linux");
}

#[cfg(not(target_os = "linux"))]
fn fifo(_: i32) -> bool {
    false
}

/// One line per thread: name, policy (0 normal, 1 `SCHED_FIFO`), real-time
/// priority, CPU ticks so far.
fn print_threads() {
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let Ok(stat) = std::fs::read_to_string(task.path().join("stat")) else {
            continue;
        };
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        let at = |n: usize| fields.get(n).copied().unwrap_or("?");
        let ticks =
            at(11).parse::<u64>().unwrap_or_default() + at(12).parse::<u64>().unwrap_or_default();
        eprintln!(
            "[music_repro] thread {:16} policy={} rt_priority={} ticks={ticks}",
            &stat[open + 1..close],
            at(38),
            at(37)
        );
    }
}

/// A short low-latency stream of Opus silence, ended before the music.
fn speech() {
    let player = Player::new(&Config {
        codec: Codec::Opus,
        payload_type: 100,
        clock_rate: 24000,
        channels: 1,
        latency_ms: 80,
        realtime: true,
        paced: false,
        device: std::env::var("REPRO_DEVICE").ok(),
        label: "speech".into(),
        codec_data: Vec::new(),
    })
    .expect("speech player");
    player.start();
    for n in 0..50u32 {
        let mut rtp = vec![0x80, 100];
        rtp.extend_from_slice(&(n as u16).to_be_bytes());
        rtp.extend_from_slice(&(n * 480).to_be_bytes());
        rtp.extend_from_slice(&[0, 0, 0, 1, 0xf8, 0xff, 0xfe]);
        player.push_rtp(&rtp);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn main() {
    ensure_init();
    let path = std::env::var("REPRO_AAC").expect("REPRO_AAC=<file.aac>");
    let adts = std::fs::read(&path).expect("read REPRO_AAC");
    let units = access_units(&adts);
    assert!(!units.is_empty(), "no ADTS frames in {path}");
    let seconds: f64 = env("REPRO_SECONDS", 10.0);
    let rate: u32 = env("REPRO_RATE", 48000);
    let mut changes = volume_changes(&std::env::var("REPRO_VOLUME").unwrap_or_default());

    if env("REPRO_SPEECH_FIRST", 0) == 1 {
        speech();
    }
    if let Some(stall) = std::env::var("REPRO_STALL").ok().as_deref().and_then(stall) {
        start_stalls(stall);
    }

    let player = Player::new(&Config {
        codec: Codec::AacLc,
        payload_type: 96,
        clock_rate: rate,
        channels: 2,
        latency_ms: 1000,
        realtime: false,
        paced: false,
        device: std::env::var("REPRO_DEVICE").ok(),
        label: "music".into(),
        codec_data: Vec::new(),
    })
    .expect("player");
    player.start();
    player.set_volume(env("REPRO_LEVEL", 0.95), 0);

    // The packets come from the network receive thread, `SCHED_FIFO` 10.
    if std::env::var_os("REPRO_STALL").is_some() {
        fifo(10);
    }
    let frames = (seconds * f64::from(rate) / 1024.0) as u32;
    let start = Instant::now();
    for n in 0..frames {
        let due = Duration::from_micros(u64::from(n) * 1024 * 1_000_000 / u64::from(rate));
        if let Some(wait) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
        let elapsed = start.elapsed().as_millis() as u64;
        while let Some(&(at, level, ramp)) = changes.first()
            && at <= elapsed
        {
            player.set_volume(level, ramp);
            eprintln!("[music_repro] {elapsed} ms: volume {level} over {ramp} ms");
            changes.remove(0);
        }
        let au = units[n as usize % units.len()];
        let mut rtp = vec![0x80, 96];
        rtp.extend_from_slice(&(n as u16).to_be_bytes());
        rtp.extend_from_slice(&(n * 1024).to_be_bytes());
        rtp.extend_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        rtp.extend_from_slice(au);
        if !player.push_rtp(&rtp) {
            eprintln!("[music_repro] push failed at packet {n}");
            break;
        }
    }
    if env("REPRO_THREADS", 0) == 1 {
        print_threads();
    }
    // Let the jitter buffer and the sink drain.
    std::thread::sleep(Duration::from_millis(1500));
    eprintln!(
        "[music_repro] {frames} packets in {:.2} s",
        start.elapsed().as_secs_f64()
    );
    player.stop();
}
