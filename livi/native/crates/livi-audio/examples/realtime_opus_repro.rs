// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Phone-free reproducer for the realtime (Siri) Opus downlink.
//!
//! Encodes a 440 Hz tone with `opusenc`, wraps every 20 ms frame in an RTP
//! header the way a CarPlay phone does, and pushes the packets in real time
//! through the same `Player` (same pipeline string, same `appsrc
//! do-timestamp`) that `livi-gst-host` builds for a realtime stream. Record
//! the sink's monitor while it runs to measure what comes out.
//!
//! Environment (all optional):
//! - `REPRO_SECONDS`     length of the tone (default 6)
//! - `REPRO_OPUS_RATE`   rate the phone encodes and counts RTP ticks at (24000)
//! - `REPRO_CLOCK_RATE`  `clock_rate` handed to the player, i.e. what the
//!   SETUP code passes (default: `REPRO_OPUS_RATE`; 48000 = the old code)
//! - `REPRO_BURST`       packets sent back to back per burst (1 = steady)
//! - `REPRO_PACE_MS`     wall time between packets (20 = real time; more
//!   emulates a receive path that falls behind)
//! - `REPRO_LATENCY_MS`  `audioLatencyMs` of the stream (80)
//! - `REPRO_UPLINK=1`    run the microphone uplink pipeline at the same time
//! - `REPRO_DEVICE`      sink device (default: the server's default sink)
//! - `REPRO_PARK_S`      build the output ahead (`prewarm`), leave it parked
//!   this many seconds, then send the tone through the reused output
//!   (`LIVI_AUDIO_WARM_FLUSH=0` hands it over unflushed)

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use livi_audio::player::uplink::{Uplink, UplinkConfig};
use livi_audio::player::{Config, Player, ensure_init};
use livi_audio::stream::Codec;
use livi_audio::uplink::UplinkCodec;
use std::time::{Duration, Instant};

fn env<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn encode(seconds: u32, rate: u32) -> Vec<Vec<u8>> {
    let frames = seconds * 50;
    let desc = format!(
        "audiotestsrc wave=sine freq=440 volume=0.5 samplesperbuffer={spb} num-buffers={frames} ! \
         audio/x-raw,format=S16LE,rate={rate},channels=1 ! opusenc frame-size=20 bitrate=48000 ! \
         appsink name=out sync=false",
        spb = rate / 50,
    );
    let pipeline = gst::parse::launch(&desc)
        .expect("encoder pipeline")
        .downcast::<gst::Pipeline>()
        .unwrap();
    let sink = pipeline
        .by_name("out")
        .unwrap()
        .downcast::<gst_app::AppSink>()
        .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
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

fn main() {
    ensure_init();
    let seconds: u32 = env("REPRO_SECONDS", 6);
    let opus_rate: u32 = env("REPRO_OPUS_RATE", 24000);
    let clock_rate: u32 = env("REPRO_CLOCK_RATE", opus_rate);
    let burst: usize = env("REPRO_BURST", 1usize).max(1);
    let pace_ms: u64 = env("REPRO_PACE_MS", 20u64).max(1);
    let latency_ms: u32 = env("REPRO_LATENCY_MS", 80);
    let uplink_on = std::env::var("REPRO_UPLINK").is_ok_and(|v| v == "1");

    let frames = encode(seconds, opus_rate);
    eprintln!(
        "repro: {} opus frames, phone rate {opus_rate}, player clock_rate {clock_rate}, burst {burst}, pace {pace_ms} ms, latency {latency_ms} ms, uplink {uplink_on}",
        frames.len()
    );

    let _uplink = uplink_on.then(|| {
        let up = Uplink::new(UplinkConfig {
            codec: UplinkCodec::Opus,
            payload_type: 100,
            sample_rate: opus_rate,
            channels: 1,
            bitrate: 48000,
            frame_ms: 20,
            key: [7u8; 32],
            device: std::env::var("REPRO_INPUT_DEVICE").ok(),
            phone: "127.0.0.1".into(),
            port: 9,
            label: "mic".into(),
        })
        .expect("uplink");
        up.start();
        up
    });

    let cfg = Config {
        codec: Codec::Opus,
        payload_type: 100,
        clock_rate,
        channels: 1,
        latency_ms,
        realtime: true,
        paced: false,
        device: std::env::var("REPRO_DEVICE").ok(),
        label: "Opus".into(),
        codec_data: Vec::new(),
    };
    let park_s: u64 = env("REPRO_PARK_S", 0);
    if park_s > 0 {
        livi_audio::player::prewarm(&cfg);
        eprintln!("repro: parked, waiting {park_s} s");
        std::thread::sleep(Duration::from_secs(park_s));
    }
    let player = Player::new(&cfg).expect("player");
    player.set_volume(0.95, 0);
    player.start();
    // The phone starts sending a little after SETUP; the pipeline is PLAYING
    // by then.
    std::thread::sleep(Duration::from_millis(500));

    let step = opus_rate / 50;
    let ssrc: u32 = 0x1234_5678;
    // The phone starts each stream's RTP timestamps at 0 (device log).
    let mut ts: u32 = 0;
    eprintln!("repro: sending");
    let t0 = Instant::now();
    for (i, frame) in frames.iter().enumerate() {
        let due = t0 + Duration::from_millis(pace_ms * (i / burst * burst) as u64);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        let mut rtp = vec![0x80, 100];
        rtp.extend_from_slice(&(i as u16).wrapping_add(1).to_be_bytes());
        rtp.extend_from_slice(&ts.to_be_bytes());
        rtp.extend_from_slice(&ssrc.to_be_bytes());
        rtp.extend_from_slice(frame);
        player.push_rtp(&rtp);
        ts = ts.wrapping_add(step);
    }
    eprintln!("repro: sent {} packets in {:?}", frames.len(), t0.elapsed());
    // Let the tail play out, as the phone's teardown arrives some time later.
    std::thread::sleep(Duration::from_millis(1500));
    eprintln!("repro: output delay at the end {:?}", player.output_delay());
    player.stop();
}
