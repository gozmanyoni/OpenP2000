// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use livi_crypto::{ChaCha, nonce64};

pub const RTP_HEADER_LEN: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UplinkCodec {
    Opus,
    Pcm,
}

#[derive(Default)]
pub struct Counters {
    pub seq: u16,
    pub timestamp: u32,
    pub nonce: u64,
}

/// Follows the capture timestamps of what the uplink sends, so that audio it
/// never sends (dropped as late, or lost by the capture source) leaves a gap
/// of the same length in the RTP stream instead of pulling every later
/// packet earlier. A receiver that plays by RTP timestamp would otherwise
/// take those later packets as late and add the missing time to its delay.
#[derive(Default)]
pub struct Gaps {
    next: Option<u64>,
}

impl Gaps {
    /// Whole frames of `frame_ns` missing between the end of the buffer
    /// before and one from `pts_ns` to `end_ns` (all in nanoseconds of the
    /// capture clock); half a frame or less counts as none.
    pub fn missing(&mut self, pts_ns: u64, end_ns: u64, frame_ns: u64) -> u32 {
        let n = match self.next {
            Some(next) if frame_ns > 0 && pts_ns > next + frame_ns / 2 => {
                u32::try_from((pts_ns - next + frame_ns / 2) / frame_ns).unwrap_or(u32::MAX)
            }
            _ => 0,
        };
        self.next = Some(end_ns.max(pts_ns));
        n
    }
}

/// What to do with one uplink packet (`LateGate::judge`).
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Send it.
    Send,
    /// Do not send it: its audio is older than the bound.
    Drop,
    /// The capture lost this many whole frames of time for good (it stalled
    /// and the audio server let the audio go, so the sample count runs
    /// behind the clock): move the counters on by them, then send it.
    Resync(u32),
}

/// Bounds how late the uplink sends microphone audio, by the pipeline clock.
/// A packet whose newest sample is more than `bound` behind the clock (less
/// the time already accounted as lost) is not sent. Lateness that stays above
/// the bound for `settle` is not a backlog that will drain but lost time: the
/// sample count of the capture now runs that far behind the clock (measured
/// after a stall: 2.36 s, unchanged to the end of the call). The gate then
/// counts it as lost, once, so the RTP timestamps keep real time and the
/// packets after it are sent again.
pub struct LateGate {
    bound_ns: u64,
    settle_ns: u64,
    frame_ns: u64,
    offset_ns: u64,
    late: Option<(u64, u64)>,
}

impl LateGate {
    pub fn new(bound_ns: u64, settle_ns: u64, frame_ns: u64) -> Self {
        Self {
            bound_ns,
            settle_ns,
            frame_ns: frame_ns.max(1),
            offset_ns: 0,
            late: None,
        }
    }

    /// `now_ns`: the pipeline clock's running time; `end_ns`: the end of the
    /// packet's audio on the same clock.
    pub fn judge(&mut self, now_ns: u64, end_ns: u64) -> Verdict {
        let excess = now_ns.saturating_sub(end_ns).saturating_sub(self.offset_ns);
        if excess <= self.bound_ns {
            self.late = None;
            return Verdict::Send;
        }
        let (since, least) = match self.late {
            Some((since, least)) => (since, least.min(excess)),
            None => (now_ns, excess),
        };
        if now_ns.saturating_sub(since) < self.settle_ns {
            self.late = Some((since, least));
            return Verdict::Drop;
        }
        self.late = None;
        let frames = least / self.frame_ns;
        self.offset_ns += frames * self.frame_ns;
        Verdict::Resync(u32::try_from(frames).unwrap_or(u32::MAX))
    }
}

/// Moves the counters on by `frames` packets that were not sent: the
/// sequence number shows them as lost, the timestamp keeps the time.
pub fn skip_frames(counters: &mut Counters, frames: u32, samples: u32) {
    counters.seq = counters.seq.wrapping_add(frames as u16);
    counters.timestamp = counters
        .timestamp
        .wrapping_add(frames.wrapping_mul(samples));
}

pub fn rtp_header(payload_type: u8, seq: u16, timestamp: u32) -> [u8; RTP_HEADER_LEN] {
    let mut header = [0u8; RTP_HEADER_LEN];
    header[0] = 0x80;
    header[1] = payload_type & 0x7f;
    header[2..4].copy_from_slice(&seq.to_be_bytes());
    header[4..8].copy_from_slice(&timestamp.to_be_bytes());
    header
}

pub fn seal_packet(
    key: &ChaCha,
    payload_type: u8,
    counters: &mut Counters,
    body: &[u8],
    samples: u32,
) -> Vec<u8> {
    let header = rtp_header(payload_type, counters.seq, counters.timestamp);

    let sealed = key.seal(&nonce64(counters.nonce), body, &header[4..]);

    let mut packet = Vec::with_capacity(RTP_HEADER_LEN + sealed.len() + 8);
    packet.extend_from_slice(&header);
    packet.extend_from_slice(&sealed);
    packet.extend_from_slice(&counters.nonce.to_le_bytes());

    counters.seq = counters.seq.wrapping_add(1);
    counters.timestamp = counters.timestamp.wrapping_add(samples);
    counters.nonce += 1;
    packet
}

pub fn to_wire_pcm(pcm_le: &[u8]) -> Vec<u8> {
    let mut out = pcm_le.to_vec();
    for pair in out.as_chunks_mut::<2>().0 {
        pair.swap(0, 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use livi_crypto::chacha_open;

    const KEY: [u8; 32] = [3u8; 32];

    #[test]
    fn the_header_carries_the_payload_type_sequence_and_timestamp() {
        let h = rtp_header(97, 0x1234, 0xdeadbeef);

        assert_eq!(h[0], 0x80);
        assert_eq!(h[1], 97);
        assert_eq!(&h[2..4], &0x1234u16.to_be_bytes());
        assert_eq!(&h[4..8], &0xdeadbeefu32.to_be_bytes());
        assert_eq!(&h[8..], &[0, 0, 0, 0]);
    }

    #[test]
    fn a_packet_opens_again_with_the_header_as_associated_data() {
        let mut c = Counters::default();
        let packet = seal_packet(&ChaCha::new(&KEY), 97, &mut c, b"hello", 480);

        let end = packet.len();
        let counter = u64::from_le_bytes(packet[end - 8..].try_into().unwrap());
        let body = &packet[RTP_HEADER_LEN..end - 8];
        let plain = chacha_open(&KEY, &nonce64(counter), body, &packet[4..RTP_HEADER_LEN]).unwrap();

        assert_eq!(plain, b"hello");
    }

    #[test]
    fn the_counters_move_on_by_one_packet_and_its_samples() {
        let mut c = Counters::default();

        seal_packet(&ChaCha::new(&KEY), 97, &mut c, b"a", 480);
        seal_packet(&ChaCha::new(&KEY), 97, &mut c, b"b", 480);

        assert_eq!(c.seq, 2);
        assert_eq!(c.timestamp, 960);
        assert_eq!(c.nonce, 2);
    }

    #[test]
    fn the_sequence_wraps_at_sixteen_bits() {
        let mut c = Counters {
            seq: 0xffff,
            timestamp: 0,
            nonce: 0,
        };

        seal_packet(&ChaCha::new(&KEY), 97, &mut c, b"a", 0);

        assert_eq!(c.seq, 0);
    }

    #[test]
    fn a_gap_in_the_capture_moves_the_counters_by_the_missing_frames() {
        const F: u64 = 20_000_000;
        let mut g = Gaps::default();
        assert_eq!(g.missing(0, F, F), 0, "the first buffer");
        assert_eq!(g.missing(F, 2 * F, F), 0, "back to back");
        assert_eq!(
            g.missing(2 * F + F / 4, 3 * F, F),
            0,
            "jitter under half a frame"
        );
        assert_eq!(g.missing(10 * F, 11 * F, F), 7);
        assert_eq!(g.missing(5 * F, 6 * F, F), 0, "a step back is no gap");

        let mut c = Counters {
            seq: 0xfffe,
            timestamp: 100,
            nonce: 9,
        };
        skip_frames(&mut c, 3, 320);
        assert_eq!((c.seq, c.timestamp, c.nonce), (1, 1060, 9));
    }

    #[test]
    fn late_audio_is_dropped_and_lost_time_is_counted_once() {
        const MS: u64 = 1_000_000;
        let mut g = LateGate::new(200 * MS, 200 * MS, 20 * MS);
        // on time, and a little behind
        assert_eq!(g.judge(1000 * MS, 990 * MS), Verdict::Send);
        assert_eq!(g.judge(1020 * MS, 960 * MS), Verdict::Send);
        // a backlog that drains within the settle time: its head is dropped
        assert_eq!(g.judge(3000 * MS, 1500 * MS), Verdict::Drop);
        assert_eq!(g.judge(3050 * MS, 2950 * MS), Verdict::Send);
        // lateness that stays: 2.36 s lost, counted after 200 ms
        assert_eq!(g.judge(6000 * MS, 3640 * MS), Verdict::Drop);
        assert_eq!(g.judge(6100 * MS, 3740 * MS), Verdict::Drop);
        assert_eq!(g.judge(6210 * MS, 3845 * MS), Verdict::Resync(118));
        assert_eq!(g.judge(6230 * MS, 3870 * MS), Verdict::Send);
        assert_eq!(g.judge(9000 * MS, 6640 * MS), Verdict::Send);
    }

    #[test]
    fn every_second_byte_leads_on_the_wire() {
        assert_eq!(
            to_wire_pcm(&[0x01, 0x02, 0x03, 0x04]),
            vec![0x02, 0x01, 0x04, 0x03]
        );
    }

    #[test]
    fn an_odd_trailing_byte_is_left_alone() {
        assert_eq!(to_wire_pcm(&[0x01, 0x02, 0x03]), vec![0x02, 0x01, 0x03]);
    }
}
