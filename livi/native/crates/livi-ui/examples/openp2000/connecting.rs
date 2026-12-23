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
//!
//! OpenP2000: the spinner's position is the time since it began, not a count
//! of ticks, and the loop waits for the next step's time ([`Connecting::wait`])
//! rather than for `TICK` after the last message. The overlay is shown while
//! the unit's one core is at its busiest (everything starts at once): a late
//! tick used to slow the spinner down, and messages from core less than
//! `TICK` apart held it still. A late step now lands where the spinner should
//! be. When core puts the phone's picture in front the overlay goes at once,
//! in the frame that opens the projection page: its fade drew the card four
//! more times (and the whole screen once more) while the first pictures were
//! being decoded.

use std::time::{Duration, Instant};

use super::core_link::Look;

/// A session without a picture after this long is given up on.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// Spinner step: 16 frames a second (OpenP2000: a line in place of dots, which
/// shows larger jumps).
pub const TICK: Duration = Duration::from_millis(60);
/// Spinner positions (one turn is `STEPS` x `TICK`).
pub const STEPS: u32 = 16;
/// Fade-out length in ticks.
const FADE: u8 = 4;

#[derive(Debug, Default)]
pub struct Connecting {
    /// When this session was first seen without a picture.
    since: Option<Instant>,
    /// Back was pressed: stays hidden for this session.
    done: bool,
    /// When the spinner began to turn: its position is the time since.
    spin: Option<Instant>,
    /// When the fade-out began.
    fade: Option<Instant>,
    /// 0 hidden .. `FADE` fully shown.
    level: u8,
    frame: u32,
}

/// Whole `TICK`s from `from` to `now`.
fn ticks(from: Instant, now: Instant) -> u128 {
    now.saturating_duration_since(from).as_millis() / TICK.as_millis()
}

impl Connecting {
    /// Core's state changed: `look` is how the phone is now shown.
    pub fn follow(&mut self, look: Look, now: Instant) {
        match look {
            Look::Connected => {
                self.since.get_or_insert(now);
            }
            // The picture is in front: no fade over the starting video.
            Look::Streaming => {
                self.since = None;
                self.done = false;
                self.level = 0;
                self.spin = None;
                self.fade = None;
            }
            // No session (any more): it fades.
            Look::None => {
                self.since = None;
                self.done = false;
            }
        }
        self.tick(now);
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

    /// Brings the overlay to `now` (call it on every pass, whatever woke the
    /// loop). Returns whether the overlay changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let before = (self.level, self.frame);
        if self.wanted(now) {
            let from = *self.spin.get_or_insert(now);
            self.frame = (ticks(from, now) % u128::from(STEPS)) as u32;
            self.level = FADE;
            self.fade = None;
        } else if self.level > 0 {
            let from = *self.fade.get_or_insert(now);
            let gone = ticks(from, now).saturating_add(1);
            self.level = u8::try_from(u128::from(FADE).saturating_sub(gone)).unwrap_or(0);
            if self.level == 0 {
                self.spin = None;
                self.fade = None;
            }
        }
        (self.level, self.frame) != before
    }

    /// Something to step: the caller waits `TICK` instead of for ever.
    pub fn active(&self) -> bool {
        self.level > 0
    }

    /// How long the loop may wait before the next step is due (at most
    /// `TICK`, at least 1 ms).
    pub fn wait(&self, now: Instant) -> Duration {
        let Some(from) = self.fade.or(self.spin) else {
            return TICK;
        };
        let into = now.saturating_duration_since(from).as_micros() % TICK.as_micros();
        let left = TICK.as_micros() - into;
        Duration::from_micros(left as u64).max(Duration::from_millis(1))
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

    /// Steps until hidden; returns the last time stepped.
    fn fade_out(c: &mut Connecting, mut now: Instant) -> Instant {
        while c.active() {
            now += c.wait(now);
            c.tick(now);
        }
        now
    }

    #[test]
    fn shows_for_a_session_without_a_picture_and_goes_at_once_when_it_arrives() {
        let b = Instant::now();
        let mut c = Connecting::default();
        assert!(!c.active());
        c.follow(Look::Connected, b);
        assert!((c.alpha() - 1.0).abs() < f32::EPSILON);
        assert!(c.tick(b + TICK) && c.frame() == 1);
        // The picture is in front: hidden in the same pass, nothing to step.
        c.follow(Look::Streaming, at(b, 4000));
        assert!(!c.active());
        assert_eq!(c.alpha(), 0.0);
        assert!(!c.tick(at(b, 4100)));
    }

    #[test]
    fn the_spinner_follows_the_clock_not_the_ticks() {
        let b = Instant::now();
        let mut c = Connecting::default();
        c.follow(Look::Connected, b);
        assert_eq!(c.frame(), 0);
        // A pass inside the same step changes nothing (no frame owed).
        assert!(!c.tick(b + TICK / 2));
        // The loop was late by two steps and a half: the spinner is where it should be.
        assert!(c.tick(b + TICK * 7 / 2));
        assert_eq!(c.frame(), 3);
        // It wraps after STEPS.
        c.tick(b + TICK * (STEPS + 1) + TICK / 5);
        assert_eq!(c.frame(), 1);
    }

    #[test]
    fn the_wait_ends_at_the_next_step_whatever_woke_the_loop() {
        let b = Instant::now();
        let mut c = Connecting::default();
        assert_eq!(c.wait(b), TICK);
        c.follow(Look::Connected, b);
        assert_eq!(c.wait(b), TICK);
        // Messages at 20 and 50 ms do not push the step back.
        assert_eq!(c.wait(at(b, 20)), Duration::from_millis(40));
        assert_eq!(c.wait(at(b, 50)), Duration::from_millis(10));
        assert_eq!(c.wait(at(b, 80)), Duration::from_millis(40));
        // Never 0 (a busy loop) on a step's edge.
        assert!(c.wait(b + TICK * 2) >= Duration::from_millis(1));
        // Under a steady stream of messages 40 ms apart the spinner still turns.
        let mut steps = 0;
        let mut now = b;
        for _ in 0..25 {
            now += Duration::from_millis(40);
            if c.tick(now) {
                steps += 1;
            }
        }
        assert!(steps >= 15, "{steps} steps in 1 s");
    }

    #[test]
    fn ends_on_failure_timeout_or_back_and_not_again_for_the_session() {
        let b = Instant::now();
        let mut c = Connecting::default();
        c.follow(Look::Connected, b);
        c.follow(Look::None, at(b, 1000)); // the phone left: it fades
        assert!(c.active() && c.alpha() < 1.0);
        let end = fade_out(&mut c, at(b, 1000));
        assert!(
            end <= at(b, 1000) + TICK * u32::from(FADE),
            "fades in FADE ticks"
        );
        assert!(!c.active());

        let s = at(b, 2000);
        c.follow(Look::Connected, s);
        c.tick(s + TIMEOUT); // gave up
        fade_out(&mut c, s + TIMEOUT);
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
        assert_eq!(d.frame(), 0, "and its spinner starts from the top");
    }

    #[test]
    fn names_the_phone() {
        assert_eq!(text("iPhone"), "Connecting to iPhone\u{2026}");
        assert_eq!(text(" "), "Connecting to CarPlay\u{2026}");
    }
}
