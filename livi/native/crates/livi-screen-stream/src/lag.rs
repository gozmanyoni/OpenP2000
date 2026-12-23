// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: how far the pictures run behind the phone when they reach us.
//!
//! A picture that waits in the phone's send queue or in our socket buffer is late before the
//! player sees it. Bytes 8 to 15 of a picture's header are its time on the phone, an NTP
//! timestamp (32.32 fixed point, little endian), as in AirPlay's screen mirroring. That CarPlay's
//! screen stream fills it the same way is not confirmed on the car, so nothing is said before the
//! stamps have run alongside our own clock for [`PROOF`]. The two clocks need not agree: the lag
//! is what a picture took beyond the quickest one so far.

use std::time::{Duration, Instant};

/// The stamps must keep pace with our clock for this long first.
pub const PROOF: Duration = Duration::from_secs(2);

/// The quickest picture's offset may creep this much, for two clocks that drift apart.
const DRIFT_PPM: i64 = 100;

/// A jump between two pictures beyond this is a clock that was set, not a delay: start over.
const JUMP_US: i64 = 5_000_000;

#[derive(Debug, Default)]
pub struct Lag {
    run: Option<Run>,
}

#[derive(Debug)]
struct Run {
    at: Instant,
    stamp: u64,
    /// Our time less the phone's since the run's first picture (µs): the last picture's.
    last: i64,
    /// The quickest picture's, and when it came.
    least: i64,
    least_at: Instant,
}

impl Lag {
    /// A picture stamped `stamp` came at `now`: how much later than the quickest one, or None
    /// while the stamps are not proven to be a clock.
    pub fn picture(&mut self, now: Instant, stamp: u64) -> Option<Duration> {
        let new = Run {
            at: now,
            stamp,
            last: 0,
            least: 0,
            least_at: now,
        };
        let Some(run) = &mut self.run else {
            self.run = Some(new);
            return None;
        };
        let ours = micros(now.saturating_duration_since(run.at));
        let ticks = stamp.wrapping_sub(run.stamp).cast_signed();
        let phones = ((i128::from(ticks) * 1_000_000) >> 32) as i64;
        let offset = ours.saturating_sub(phones);
        if offset.saturating_sub(run.last).unsigned_abs() > JUMP_US.unsigned_abs() {
            self.run = Some(new);
            return None;
        }
        run.last = offset;
        let crept = micros(now.saturating_duration_since(run.least_at)) / 1_000_000 * DRIFT_PPM;
        if offset <= run.least + crept {
            run.least = offset;
            run.least_at = now;
        }
        // a stream that falls behind slows the stamps down against our clock, but never by this
        // much over the whole run; a stamp that stands still or counts in another unit does
        if ours < micros(PROOF) || phones < ours / 10 * 4 || phones > ours / 10 * 11 {
            return None;
        }
        let lag = offset.saturating_sub(run.least + crept).max(0);
        Some(Duration::from_micros(lag.unsigned_abs()))
    }
}

fn micros(d: Duration) -> i64 {
    i64::try_from(d.as_micros()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// The phone's clock at `ms`, from an arbitrary start.
    fn stamp(ms: u64) -> u64 {
        (0xE000_0000_u64 << 32) + ((u128::from(ms) << 32) / 1000) as u64
    }

    #[test]
    fn a_picture_that_took_longer_is_that_much_late() {
        let (mut lag, t) = (Lag::default(), Instant::now());
        for n in 0..150 {
            // 20 ms apart, 3 to 5 ms under way
            let said = lag.picture(t + MS(n * 20 + 3 + n % 3), stamp(n * 20));
            assert_eq!(said.is_some(), n * 20 >= 2000, "picture {n}: {said:?}");
            if let Some(l) = said {
                assert!(l <= MS(3), "{l:?}");
            }
        }
        // one that waited 700 ms, and the next one on time again
        let late = lag.picture(t + MS(3703), stamp(3000)).unwrap();
        assert!((695..=705).contains(&late.as_millis()), "{late:?}");
        let next = lag.picture(t + MS(3743), stamp(3740)).unwrap();
        assert!(next <= MS(3), "{next:?}");
    }

    #[test]
    fn a_growing_delay_is_followed() {
        let (mut lag, t) = (Lag::default(), Instant::now());
        let mut last = Duration::ZERO;
        for n in 0..1500u64 {
            let sent = n * 20;
            // on time for 5 s, then 10 ms more delay per picture
            let delay = sent.saturating_sub(5000) / 2;
            if let Some(l) = lag.picture(t + MS(sent + delay), stamp(sent)) {
                last = l;
            }
        }
        assert!((12_300..=12_500).contains(&last.as_millis()), "{last:?}");
    }

    #[test]
    fn a_still_screen_is_no_delay() {
        let (mut lag, t) = (Lag::default(), Instant::now());
        for ms in [0, 20, 2500, 2520, 60_000, 60_020, 1_800_000] {
            if let Some(l) = lag.picture(t + MS(ms + 4), stamp(ms)) {
                assert!(l <= MS(1), "at {ms}: {l:?}");
            }
        }
    }

    #[test]
    fn stamps_that_are_no_clock_say_nothing() {
        for unit in [0u64, 1, 1000, 1_000_000] {
            let (mut lag, t) = (Lag::default(), Instant::now());
            for n in 0..500 {
                // standing still, or counting ms, µs or ns
                assert_eq!(lag.picture(t + MS(n * 20), n * 20 * unit), None, "{unit}");
            }
        }
    }

    #[test]
    fn a_clock_that_is_set_starts_the_measurement_over() {
        let (mut lag, t) = (Lag::default(), Instant::now());
        for n in 0..200 {
            lag.picture(t + MS(n * 20), stamp(n * 20));
        }
        for n in 200..400 {
            // the phone's clock went back 30 s
            let said = lag.picture(t + MS(n * 20), stamp(n * 20).wrapping_sub(30 << 32));
            assert_eq!(said.is_some(), n >= 300, "picture {n}");
            assert!(said.is_none_or(|l| l <= MS(1)), "{said:?}");
        }
    }
}
