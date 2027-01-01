// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The top bar's clock on the P2000 (`--core`).
//!
//! The unit has no clock that runs while the car is off: the kernel has no
//! RTC driver and nothing saves the time, so every start begins at the Unix
//! epoch. The time comes from the iPhone at each CarPlay start: the helper
//! steps the system clock to the phone's UTC time (`livi-helper-stack`
//! `clock.rs`, iAP2 DeviceTimeUpdate), and core publishes the phone's offset
//! from UTC as `system.utcOffsetMinutes` (no zone is set on the unit: there
//! is no `livi-set-time.sh`). This UI used to show a fixed "11:05".
//!
//! A car that says its date and time sets the system clock too, until an iPhone
//! does ([`from_car`]): as the car has them, right or wrong, and in its own zone.
//!
//! Shown: the phone's local time (UTC plus that offset), once the system
//! clock is plausible and an offset is known; until then nothing, rather than
//! a wrong time. The text changes once a minute; the caller wakes for it at
//! [`until_next_minute`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 2026-01-01T00:00:00Z: a system clock before this has not been set.
pub const PLAUSIBLE: i64 = 1_767_225_600;

/// "HH:MM" for `now` (Unix seconds) at `offset` minutes from UTC.
pub fn text(now: i64, offset: Option<i32>) -> Option<String> {
    let offset = offset.filter(|m| m.abs() <= 18 * 60)?;
    if now < PLAUSIBLE {
        return None;
    }
    let day = (now + i64::from(offset) * 60).rem_euclid(86_400);
    Some(format!("{:02}:{:02}", day / 3600, day % 3600 / 60))
}

/// The wait until the next minute starts (a few milliseconds after it).
pub fn until_next_minute(now_ms: i64) -> Duration {
    let into = now_ms.rem_euclid(60_000);
    Duration::from_millis((60_000 - into) as u64 + 20)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The offset in core's state (`system.utcOffsetMinutes`), if there is one.
pub fn offset_of(state: &serde_json::Value) -> Option<i32> {
    state["system"]["utcOffsetMinutes"]
        .as_i64()
        .and_then(|m| i32::try_from(m).ok())
}

/// Sets a system clock that nobody has set to the car's date and time (`Decoder::calendar`):
/// `said`, in s since 1970 by the car's own calendar, at an instant. Once a start: what an
/// iPhone sets afterwards stays.
pub fn from_car(said: (i64, Instant)) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::Relaxed) || now_ms() / 1000 >= PLAUSIBLE {
        return;
    }
    let set = livi_base::time::set_clock(said.0 + said.1.elapsed().as_secs() as i64);
    println!("[ui] the system clock from the car's: {set:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-15T03:04:05Z
    const T: i64 = 1_765_767_845 + 365 * 86_400;

    #[test]
    fn the_phones_local_time_is_shown() {
        assert_eq!(text(T, Some(0)).as_deref(), Some("03:04"));
        assert_eq!(
            text(T, Some(600)).as_deref(),
            Some("13:04"),
            "Sydney, standard time"
        );
        assert_eq!(
            text(T, Some(660)).as_deref(),
            Some("14:04"),
            "Sydney, summer time"
        );
        assert_eq!(
            text(T, Some(-300)).as_deref(),
            Some("22:04"),
            "the day before in New York"
        );
        assert_eq!(text(T, Some(345)).as_deref(), Some("08:49"), "Nepal");
    }

    #[test]
    fn nothing_without_a_set_clock_or_an_offset() {
        assert_eq!(
            text(T, None),
            None,
            "no offset yet: UTC would be wrong almost everywhere"
        );
        assert_eq!(
            text(12, Some(600)),
            None,
            "the clock at the epoch after a start"
        );
        assert_eq!(text(PLAUSIBLE - 1, Some(0)), None);
        assert_eq!(text(T, Some(24 * 60)), None, "not an offset");
    }

    #[test]
    fn the_wait_ends_just_after_the_minute() {
        assert_eq!(until_next_minute(T * 1000), Duration::from_millis(55_020));
        assert_eq!(until_next_minute(60_000), Duration::from_millis(60_020));
    }

    #[test]
    fn the_offset_comes_from_cores_system_state() {
        assert_eq!(
            offset_of(&serde_json::json!({"system": {"utcOffsetMinutes": 600}})),
            Some(600)
        );
        assert_eq!(
            offset_of(&serde_json::json!({"system": {"utcOffsetMinutes": null}})),
            None
        );
        assert_eq!(offset_of(&serde_json::json!({})), None);
    }
}
