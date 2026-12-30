// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Phone-free reproducer for the delay of a CarPlay call and for the stutter
//! when a new low-latency stream starts. Runs against a PipeWire graph with
//! null nodes named like the P2000's (`ark_dac`, `ark_adc`).
//!
//! `REPRO_ROLE` (default `call`):
//! - `call`: a 16 kHz Opus call downlink of clicks (one per second, click k
//!   at 500 + 250 * (k % 8) Hz, 30 ms) pushed in real time through LIVI's
//!   own `Player`, plus LIVI's own microphone `Uplink` (Opus) sending to
//!   127.0.0.1:`REPRO_PORT`. A stall of the whole process (SIGSTOP from
//!   outside, the way a starved `livi-gst-host` stalls) keeps the push
//!   schedule: the packets that were due come in one burst afterwards, as
//!   from the kernel's socket buffer.
//! - `receive`: the phone's side of the uplink. Unseals the packets, keeps
//!   their arrival times, decodes them at the end and prints one line per
//!   click found: `click <index> arrival_ms <ms since first packet>`.
//! - `stutter`: a continuous 440 Hz "music" output (a media-like Opus output:
//!   1 s jitter buffer, 300 ms sink buffer), then after `REPRO_START_S` a
//!   new speech output (24 kHz Opus, 1 kHz tone) and a microphone uplink are
//!   opened. Prints the process CPU time spent until the speech output plays.
//!   `REPRO_PT=101` makes it a navigation prompt (alternate audio, latency
//!   `REPRO_LATENCY_MS`, no microphone).
//!
//! Other variables: `REPRO_SECONDS` (30; `stutter`: 14), `REPRO_PREWARM=1` builds the speech
//! output (and with `LIVI_UPLINK_PREWARM=1` the microphone path) ahead, the
//! way `livi-gst-host` does at the first media stream; every `LIVI_*`
//! variable of the player and the uplink applies as in `livi-gst-host`.

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use livi_audio::player::uplink::{Uplink, UplinkConfig};
use livi_audio::player::{Config, Player, ensure_init};
use livi_audio::stream::Codec;
use livi_audio::uplink::{RTP_HEADER_LEN, UplinkCodec};
use std::time::{Duration, Instant};

const KEY: [u8; 32] = [7u8; 32];

fn env<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        })
        .unwrap_or(0)
}

fn cpu_ms() -> u64 {
    // SAFETY: an all-zero rusage is a valid out value for getrusage.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: u is a valid out pointer.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let ms = |t: libc::timeval| t.tv_sec as u64 * 1000 + t.tv_usec as u64 / 1000;
    ms(u.ru_utime) + ms(u.ru_stime)
}

/// Opus frames of `seconds` of audio at `rate`: clicks (`clicks`) or a
/// continuous tone at `tone` Hz.
fn encode(seconds: u32, rate: u32, clicks: bool, tone: u32) -> Vec<Vec<u8>> {
    let frames = seconds * 50;
    let spb = rate / 50;
    let mut pcm: Vec<i16> = Vec::with_capacity((seconds * rate) as usize);
    for n in 0..seconds * rate {
        let t = f64::from(n) / f64::from(rate);
        let v = if clicks {
            let k = n / rate;
            let within = n % rate;
            if within < rate * 30 / 1000 {
                let f = 500.0 + 250.0 * f64::from(k % 8);
                0.6 * (2.0 * std::f64::consts::PI * f * t).sin()
            } else {
                0.0
            }
        } else {
            0.5 * (2.0 * std::f64::consts::PI * f64::from(tone) * t).sin()
        };
        pcm.push((v * 32767.0) as i16);
    }
    let desc = format!(
        "appsrc name=src format=time caps=audio/x-raw,format=S16LE,rate={rate},channels=1,layout=interleaved ! \
         opusenc frame-size=20 bitrate=48000 ! appsink name=out sync=false"
    );
    let pipeline = gst::parse::launch(&desc)
        .expect("encoder pipeline")
        .downcast::<gst::Pipeline>()
        .unwrap();
    let src = pipeline
        .by_name("src")
        .unwrap()
        .downcast::<gst_app::AppSrc>()
        .unwrap();
    let sink = pipeline
        .by_name("out")
        .unwrap()
        .downcast::<gst_app::AppSink>()
        .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    for (i, chunk) in pcm.chunks(spb as usize).enumerate().take(frames as usize) {
        let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut b = gst::Buffer::from_mut_slice(bytes);
        b.get_mut()
            .unwrap()
            .set_pts(gst::ClockTime::from_mseconds(20 * i as u64));
        let _ = src.push_buffer(b);
    }
    let _ = src.end_of_stream();
    let mut out = Vec::new();
    while let Ok(sample) = sink.pull_sample() {
        if let Some(b) = sample.buffer()
            && let Ok(m) = b.map_readable()
        {
            out.push(m.to_vec());
        }
    }
    let _ = pipeline.set_state(gst::State::Null);
    out
}

fn speech_cfg(rate: u32, label: &str) -> Config {
    Config {
        codec: Codec::Opus,
        payload_type: 100,
        clock_rate: rate,
        channels: 1,
        latency_ms: 80,
        realtime: true,
        paced: false,
        device: None,
        label: label.into(),
        codec_data: Vec::new(),
    }
}

fn uplink(rate: u32, port: u16) -> Uplink {
    let up = Uplink::new(UplinkConfig {
        codec: UplinkCodec::Opus,
        payload_type: 100,
        sample_rate: rate,
        channels: 1,
        bitrate: 48000,
        frame_ms: 20,
        key: KEY,
        device: std::env::var("REPRO_INPUT_DEVICE").ok(),
        phone: "127.0.0.1".into(),
        port,
        label: "mic".into(),
    })
    .expect("uplink");
    up.start();
    up
}

/// Pushes `frames` in real time (absolute schedule from `t0`).
fn push_all(player: &Player, frames: &[Vec<u8>], rate: u32, pt: u8, t0: Instant) {
    let step = rate / 50;
    let mut ts: u32 = 0;
    for (i, frame) in frames.iter().enumerate() {
        let due = t0 + Duration::from_millis(20 * i as u64);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        let mut rtp = vec![0x80, pt];
        rtp.extend_from_slice(&(i as u16).wrapping_add(1).to_be_bytes());
        rtp.extend_from_slice(&ts.to_be_bytes());
        rtp.extend_from_slice(&0x1234_5678u32.to_be_bytes());
        rtp.extend_from_slice(frame);
        player.push_rtp(&rtp);
        ts = ts.wrapping_add(step);
    }
}

fn call() {
    let seconds: u32 = env("REPRO_SECONDS", 30);
    let rate: u32 = 16000;
    let port: u16 = env("REPRO_PORT", 47000);
    let frames = encode(seconds, rate, true, 0);
    let cfg = speech_cfg(rate, "call");
    if std::env::var("REPRO_PREWARM").is_ok_and(|v| v == "1") {
        let c0 = cpu_ms();
        livi_audio::player::prewarm(&cfg);
        if let Some(device) = livi_audio::player::uplink::prewarm_device(
            std::env::var("LIVI_UPLINK_PREWARM").ok().as_deref(),
        ) {
            livi_audio::player::uplink::prewarm(rate, device.as_deref(), Duration::from_secs(1));
        }
        eprintln!("repro: prewarm cpu {} ms", cpu_ms() - c0);
    }
    let c0 = cpu_ms();
    let built = Instant::now();
    let player = Player::new(&cfg).expect("player");
    player.set_volume(0.95, 0);
    player.start();
    let up = uplink(rate, port);
    eprintln!(
        "repro: call outputs built in {} ms, cpu {} ms",
        built.elapsed().as_millis(),
        cpu_ms() - c0
    );
    std::thread::sleep(Duration::from_millis(300));
    eprintln!("repro: sending {} packets", frames.len());
    // marks the push schedule's start for the analysis (wall clock, ms)
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    eprintln!("repro: push t0 {}", now.as_millis());
    push_all(&player, &frames, rate, 100, Instant::now());
    std::thread::sleep(Duration::from_millis(1500));
    eprintln!("repro: output delay at the end {:?}", player.output_delay());
    drop(up);
    player.stop();
}

fn receive() {
    let port: u16 = env("REPRO_PORT", 47000);
    let seconds: u64 = env("REPRO_SECONDS", 30);
    let sock = std::net::UdpSocket::bind(("127.0.0.1", port)).expect("bind");
    sock.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let mut packets: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut first: Option<Instant> = None;
    let end = Instant::now() + Duration::from_secs(seconds + 15);
    let mut buf = [0u8; 2048];
    while Instant::now() < end {
        let Ok(n) = sock.recv(&mut buf) else {
            continue;
        };
        let at = *first.get_or_insert_with(Instant::now);
        let p = &buf[..n];
        if n < RTP_HEADER_LEN + 8 {
            continue;
        }
        let counter = u64::from_le_bytes(p[n - 8..].try_into().unwrap());
        let Some(body) = livi_crypto::chacha_open(
            &KEY,
            &livi_crypto::nonce64(counter),
            &p[RTP_HEADER_LEN..n - 8],
            &p[4..RTP_HEADER_LEN],
        ) else {
            continue;
        };
        let seq = u16::from_be_bytes([p[2], p[3]]);
        let ts = u32::from_be_bytes([p[4], p[5], p[6], p[7]]);
        let ms = at.elapsed().as_millis() as u64;
        println!("pkt {ms} {seq} {ts}");
        packets.push((ms, body));
    }
    eprintln!("receive: {} packets", packets.len());
    if let Some(at) = first {
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            - at.elapsed().as_millis();
        eprintln!("receive: first packet wall {wall}");
    }
    // decode, one packet at a time, at 16 kHz
    let pipeline = gst::parse::launch(
        "appsrc name=src format=time caps=audio/x-opus,channel-mapping-family=0,channels=1,rate=48000 ! \
         opusdec plc=false ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=16000,channels=1 ! \
         appsink name=out sync=false",
    )
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let src = pipeline
        .by_name("src")
        .unwrap()
        .downcast::<gst_app::AppSrc>()
        .unwrap();
    let sink = pipeline
        .by_name("out")
        .unwrap()
        .downcast::<gst_app::AppSink>()
        .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut pcm: Vec<(u64, Vec<i16>)> = Vec::new();
    for (i, (at, body)) in packets.iter().enumerate() {
        let mut b = gst::Buffer::from_slice(body.clone());
        b.get_mut()
            .unwrap()
            .set_pts(gst::ClockTime::from_mseconds(20 * i as u64));
        let _ = src.push_buffer(b);
        if let Ok(sample) = sink.pull_sample()
            && let Some(b) = sample.buffer()
            && let Ok(m) = b.map_readable()
        {
            let s: Vec<i16> = m
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes(*c))
                .collect();
            pcm.push((*at, s));
        }
    }
    let _ = pipeline.set_state(gst::State::Null);
    // click onsets: a 2 ms step above the threshold after 200 ms of quiet;
    // the click's index from the strongest of its 8 frequencies over 25 ms
    let mut flat: Vec<i16> = Vec::new();
    let mut when: Vec<u64> = Vec::new();
    for (at, s) in &pcm {
        flat.extend_from_slice(s);
        when.extend(std::iter::repeat_n(*at, s.len()));
    }
    let mut quiet = 0usize;
    let mut n = 0usize;
    while n + 400 < flat.len() {
        let w = &flat[n..n + 32];
        let e = w.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / 32.0;
        if e > 1.0e6 && quiet >= 3200 {
            let win = &flat[n..n + 400];
            let idx = (0..8)
                .map(|k| {
                    let f = 500.0 + 250.0 * f64::from(k);
                    let (mut re, mut im) = (0.0, 0.0);
                    for (j, v) in win.iter().enumerate() {
                        let ph = 2.0 * std::f64::consts::PI * f * j as f64 / 16000.0;
                        re += f64::from(*v) * ph.cos();
                        im += f64::from(*v) * ph.sin();
                    }
                    (k, re * re + im * im)
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(0, |(k, _)| k);
            println!("click {idx} arrival_ms {}", when[n]);
            quiet = 0;
            n += 400;
            continue;
        }
        quiet = if e <= 1.0e6 { quiet + 32 } else { 0 };
        n += 32;
    }
}

fn stutter() {
    let seconds: u32 = env("REPRO_SECONDS", 14);
    let start_s: u64 = env("REPRO_START_S", 5);
    let music_frames = encode(seconds, 48000, false, 440);
    let speech_frames = encode(3, 24000, false, 1000);
    if std::env::var("REPRO_PREWARM").is_ok_and(|v| v == "1") {
        // REPRO_PREWARM_RATES (24000): one parked output per rate, in order
        let rates = std::env::var("REPRO_PREWARM_RATES").unwrap_or_else(|_| "24000".into());
        let (mut c1, mut r1) = (cpu_ms(), rss_kb());
        for rate in rates
            .split(',')
            .filter_map(|r| r.trim().parse::<u32>().ok())
        {
            let (c0, r0) = (c1, r1);
            livi_audio::player::prewarm(&speech_cfg(rate, "speech"));
            (c1, r1) = (cpu_ms(), rss_kb());
            eprintln!(
                "repro: parked output {rate} Hz built: cpu {} ms, rss +{} kB",
                c1 - c0,
                r1.saturating_sub(r0)
            );
        }
        if let Some(device) = livi_audio::player::uplink::prewarm_device(
            std::env::var("LIVI_UPLINK_PREWARM").ok().as_deref(),
        ) {
            livi_audio::player::uplink::prewarm(24000, device.as_deref(), Duration::from_secs(1));
            eprintln!(
                "repro: microphone path run once: cpu {} ms, rss +{} kB",
                cpu_ms() - c1,
                rss_kb().saturating_sub(r1)
            );
        }
    }
    let music = Player::new(&Config {
        codec: Codec::Opus,
        payload_type: 102,
        clock_rate: 48000,
        channels: 1,
        latency_ms: 1000,
        realtime: false,
        paced: false,
        device: None,
        label: "music".into(),
        codec_data: Vec::new(),
    })
    .expect("music");
    music.start();
    let t0 = Instant::now();
    let pusher = std::thread::spawn(move || {
        push_all(&music, &music_frames, 48000, 102, t0);
        std::thread::sleep(Duration::from_millis(1500));
        music.stop();
    });
    std::thread::sleep(Duration::from_secs(start_s));
    let c0 = cpu_ms();
    let built = Instant::now();
    eprintln!("repro: new stream at {} ms", t0.elapsed().as_millis());
    // a navigation prompt: REPRO_PT=101 (its latency REPRO_LATENCY_MS), no microphone
    let pt: u8 = env("REPRO_PT", 100);
    let stream = Config {
        payload_type: pt,
        latency_ms: env("REPRO_LATENCY_MS", 80),
        ..speech_cfg(24000, "speech")
    };
    let player = Player::new(&stream).expect("speech");
    player.set_volume(0.5, 0);
    player.start();
    let up = (pt == 100).then(|| uplink(24000, env("REPRO_PORT", 47000)));
    eprintln!(
        "repro: speech output and uplink built in {} ms, cpu {} ms",
        built.elapsed().as_millis(),
        cpu_ms() - c0
    );
    push_all(&player, &speech_frames, 24000, pt, Instant::now());
    eprintln!(
        "repro: cpu from the new stream to its end {} ms",
        cpu_ms() - c0
    );
    drop(up);
    drop(player);
    let _ = pusher.join();
}

fn main() {
    ensure_init();
    match std::env::var("REPRO_ROLE").as_deref() {
        Ok("receive") => receive(),
        Ok("stutter") => stutter(),
        _ => call(),
    }
}
