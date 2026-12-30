// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! P2000 smoke test for the ARK video-layer sink without a phone: feeds an
//! Annex B H.264 file through the same `Player` CarPlay uses (appsrc ->
//! h264parse -> v4l2slh264dec -> appsink -> ARKFB_SET_FB_DMABUF), one access
//! unit per 1/fps, like a live stream arriving.
//!
//!     arkfb_smoke clip.h264 [--fps 30] [--loops 1] [--hold-ms 1000]
//!
//! Sets `LIVI_GST_SINK=arkfb` itself when unset. Reads
//! `LIVI_ARKFB_DEVICE` (default /dev/fb4) like the sink does.

use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut file = None;
    let (mut fps, mut loops, mut hold_ms) = (30.0f64, 1u32, 1000u64);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--fps" => fps = args.next().and_then(|v| v.parse().ok()).unwrap_or(fps),
            "--loops" => loops = args.next().and_then(|v| v.parse().ok()).unwrap_or(loops),
            "--hold-ms" => hold_ms = args.next().and_then(|v| v.parse().ok()).unwrap_or(hold_ms),
            _ => file = Some(a),
        }
    }
    let Some(file) = file else {
        eprintln!("usage: arkfb_smoke FILE.h264 [--fps N] [--loops N] [--hold-ms N]");
        std::process::exit(2);
    };
    if std::env::var_os("LIVI_GST_SINK").is_none() {
        // SAFETY: single-threaded here; nothing else reads the environment yet.
        unsafe { std::env::set_var("LIVI_GST_SINK", "arkfb") };
    }
    let data = std::fs::read(&file).unwrap_or_else(|e| {
        eprintln!("arkfb_smoke: {file}: {e}");
        std::process::exit(1);
    });
    let units = access_units(&data);
    eprintln!(
        "arkfb_smoke: {} access units from {file}, {fps} fps, {loops} loop(s)",
        units.len()
    );

    let Some(player) = livi_video_player::Player::new(0, livi_output_proto::VideoCodec::H264, 0, &[]) else {
        eprintln!("arkfb_smoke: no player (see the [gst_video] lines above)");
        std::process::exit(1);
    };
    player.start();
    let period = Duration::from_secs_f64(1.0 / fps.max(1.0));
    let t0 = Instant::now();
    let mut n = 0u32;
    let mut failed = 0u32;
    for _ in 0..loops {
        for unit in &units {
            let due = t0 + period * n;
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            if !player.push(unit) {
                failed += 1;
            }
            n += 1;
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    eprintln!(
        "arkfb_smoke: pushed {n} access units in {secs:.3} s ({:.1}/s), {failed} refused by appsrc",
        n as f64 / secs.max(1e-9)
    );
    std::thread::sleep(Duration::from_millis(hold_ms));
    player.stop();
    drop(player);
    eprintln!("arkfb_smoke: done");
}

/// Splits Annex B into access units: a new unit starts at an AUD, SPS, PPS
/// or SEI after a slice, or at a slice whose first_mb_in_slice is 0.
fn access_units(data: &[u8]) -> Vec<Vec<u8>> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            let at = if i > 0 && data[i - 1] == 0 { i - 1 } else { i };
            starts.push((at, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut seen_slice = false;
    for (k, &(at, payload)) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(data.len(), |s| s.0);
        let Some(&header) = data.get(payload) else {
            continue;
        };
        let kind = header & 0x1f;
        let is_slice = kind == 1 || kind == 5;
        let first_mb_zero = data.get(payload + 1).is_some_and(|b| b & 0x80 != 0);
        let starts_unit =
            (matches!(kind, 6..=9) && seen_slice) || (is_slice && first_mb_zero && seen_slice);
        if starts_unit && !current.is_empty() {
            units.push(std::mem::take(&mut current));
            seen_slice = false;
        }
        current.extend_from_slice(&data[at..end]);
        seen_slice |= is_slice;
    }
    if !current.is_empty() {
        units.push(current);
    }
    units
}

#[cfg(test)]
mod tests {
    use super::access_units;

    #[test]
    fn parameter_sets_join_the_first_picture_and_each_slice_starts_a_unit() {
        let sps = [0, 0, 0, 1, 0x67, 0x42];
        let pps = [0, 0, 0, 1, 0x68, 0xce];
        let idr = [0, 0, 1, 0x65, 0x88, 0x10];
        let p1 = [0, 0, 1, 0x41, 0x9a, 0x01];
        let p2 = [0, 0, 1, 0x41, 0x9a, 0x02];
        let data = [&sps[..], &pps, &idr, &p1, &p2].concat();
        let units = access_units(&data);
        assert_eq!(units.len(), 3);
        assert_eq!(units[0], [&sps[..], &pps, &idr].concat());
        assert_eq!(units[1], p1);
    }

    #[test]
    fn a_second_slice_of_the_same_picture_stays_with_it() {
        let a = [0, 0, 1, 0x65, 0x88];
        let b = [0, 0, 1, 0x65, 0x40]; // first_mb_in_slice != 0
        assert_eq!(access_units(&[&a[..], &b].concat()).len(), 1);
    }
}
