// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The "Connecting to <phone>" overlay of the `--core` UI: when it shows,
//! how it spins and fades, and when it gives up. Nothing here draws.
//!
//! It needs no new message from core. A phone session that core reports
//! (`state.sessions.active`) but whose picture is not yet in front is
//! `core_link::Look::Connected`; the overlay shows for that, and ends when the
//! picture is there (`Streaming`), the session is gone (`None`: the phone
//! left, or the connection failed), the user presses Back, or `TIMEOUT` has
//! passed. A session that never gets its picture shows the overlay once, not
//! again until the next session.
//!
//! The simulator's animation clock only moves when a frame is drawn, so the
//! spinner is stepped here, `TICK` apart, and only while it is visible: the
//! loop is otherwise idle.

use std::time::{Duration, Instant};

use super::core_link::Look;

/// A session without a picture after this long is given up on.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// Spinner step: 10 frames a second, eight positions.
pub const TICK: Duration = Duration::from_millis(100);
/// Fade-out length in ticks.
const FADE: u8 = 4;

#[derive(Debug, Default)]
pub struct Connecting {
    /// When this session was first seen without a picture.
    since: Option<Instant>,
    /// Back was pressed: stays hidden for this session.
    done: bool,
    /// 0 hidden .. `FADE` fully shown.
    level: u8,
    frame: u32,
}

impl Connecting {
    /// Core's state changed: `look` is how the phone is now shown.
    pub fn follow(&mut self, look: Look, now: Instant) {
        match look {
            Look::Connected => {
                self.since.get_or_insert(now);
            }
            // The picture is there, or there is no session (any more).
            Look::Streaming | Look::None => {
                self.since = None;
                self.done = false;
            }
        }
        if self.wanted(now) {
            self.level = FADE;
        }
    }

    /// Back dismisses it; the key still goes where it would have.
    pub fn dismiss(&mut self) {
        if self.since.is_some() {
            self.done = true;
        }
    }

    fn wanted(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|s| !self.done && now.duration_since(s) < TIMEOUT)
    }

    /// One `TICK` has passed. Returns whether the overlay changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.wanted(now) {
            self.frame = (self.frame + 1) % 8;
            self.level = FADE;
            true
        } else if self.level > 0 {
            self.level -= 1;
            true
        } else {
            false
        }
    }

    /// Something to step: the caller waits `TICK` instead of for ever.
    pub fn active(&self) -> bool {
        self.level > 0
    }

    pub fn alpha(&self) -> f32 {
        f32::from(self.level) / f32::from(FADE)
    }

    pub fn frame(&self) -> i32 {
        self.frame as i32
    }
}

/// The text for the phone's name (empty: not known yet).
pub fn text(phone: &str) -> String {
    if phone.trim().is_empty() {
        "Connecting to CarPlay\u{2026}".into()
    } else {
        format!("Connecting to {}\u{2026}", phone.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn fade_out(c: &mut Connecting, now: Instant) {
        for _ in 0..FADE {
            c.tick(now);
        }
    }

    #[test]
    fn shows_for_a_session_without_a_picture_and_fades_when_it_arrives() {
        let b = Instant::now();
        let mut c = Connecting::default();
        assert!(!c.active());
        c.follow(Look::Connected, b);
        assert!((c.alpha() - 1.0).abs() < f32::EPSILON);
        assert!(c.tick(at(b, 100)) && c.frame() == 1);
        c.follow(Look::Streaming, at(b, 4000));
        let mut n = 0;
        while c.active() {
            assert!(c.tick(at(b, 4100)));
            n += 1;
        }
        assert_eq!(n, usize::from(FADE));
        assert!(!c.tick(at(b, 4900)));
        assert_eq!(c.alpha(), 0.0);
    }

    #[test]
    fn ends_on_failure_timeout_or_back_and_not_again_for_the_session() {
        let b = Instant::now();
        let mut c = Connecting::default();
        c.follow(Look::Connected, b);
        c.follow(Look::None, at(b, 1000)); // the phone left
        fade_out(&mut c, at(b, 1100));
        assert!(!c.active());

        let s = at(b, 2000);
        c.follow(Look::Connected, s);
        fade_out(&mut c, s + TIMEOUT); // gave up
        assert!(!c.active());
        c.follow(Look::Connected, s + TIMEOUT); // same session, still no picture
        assert!(!c.active(), "does not come back within the session");

        let mut d = Connecting::default();
        d.follow(Look::Connected, b);
        d.dismiss();
        fade_out(&mut d, at(b, 500));
        assert!(!d.active());
        d.follow(Look::Connected, at(b, 600));
        assert!(!d.active(), "back stays dismissed for the session");
        d.follow(Look::None, at(b, 700));
        d.follow(Look::Connected, at(b, 800));
        assert!(d.active(), "a new session shows it again");
    }

    #[test]
    fn names_the_phone() {
        assert_eq!(text("iPhone"), "Connecting to iPhone\u{2026}");
        assert_eq!(text(" "), "Connecting to CarPlay\u{2026}");
    }
}
