// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Which camera is asked of the MCU, for one that can show the front or the rear camera
//! on request (openp2000-mcu, `16/C5`). The listener passes on what it says:
//!
//! ```text
//! {"signal":"camera","shown":2,"own":1,"round":1,"gear":1}
//! ```
//!
//! * A turn of the knob in the camera view shows the other camera. Reverse starts with the
//!   rear one each time: the MCU counts the rounds, and a wish of an earlier one is over.
//! * Out of reverse the front camera opens with its button, stays after the knob chose it in
//!   reverse, or comes by itself (Settings > Car > Front camera after reverse).
//! * There it closes with its button, with Back, in Park, above [`FAST`], and after [`BLIND`]
//!   while the car's speed is not known.
//!
//! Nothing here sends anything: `services/mcu.rs` repeats the wish, and the MCU goes back by
//! itself when that stops.

use std::time::{Duration, Instant};

use crate::mcu;

pub const REAR: u8 = 1;
pub const FRONT: u8 = 2;
const DRIVE: u8 = 2;
/// 0.1 km/h.
const FAST: u16 = 150;
/// How long it stays at most without the car's speed.
const BLIND: Duration = Duration::from_secs(20);
/// A speed is known for this long after the car said it.
const SPEED_LIFE: Duration = Duration::from_secs(3);
/// After reverse the lever is in Drive within this time, or the front camera does not come.
const TO_DRIVE: Duration = Duration::from_secs(5);
/// Turns closer together are one: a quick one has several steps.
const ONE_TURN: Duration = Duration::from_millis(400);

/// What the MCU says of its cameras.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Told {
    /// On the screen: 0 none, [`REAR`] or [`FRONT`].
    pub shown: u8,
    /// What it would show without a wish: [`REAR`] in reverse.
    pub own: u8,
    pub round: u8,
    /// 1 reverse, 2 drive, 0 another or not known.
    pub gear: u8,
}

impl Told {
    pub fn reverse(&self) -> bool {
        self.own == REAR
    }
}

#[derive(Debug, Default)]
pub struct Switch {
    able: bool,
    /// How often the MCU has said what it can do: each time it is asked anew.
    starts: u32,
    told: Option<Told>,
    wish: Option<u8>,
    /// Since when it is to be shown out of reverse.
    since: Option<Instant>,
    speed: Option<(u16, Instant)>,
    parked: bool,
    /// The gear was told once, so it can be waited for.
    geared: bool,
    /// Reverse ended just now, and the front camera comes with Drive.
    left: Option<Instant>,
    turned: Option<Instant>,
}

impl Switch {
    /// Whether there is a second camera to ask for.
    pub fn is_able(&self) -> bool {
        self.able
    }

    /// The MCU has said what it can do, or the driver whether the car has a front camera.
    pub fn able(&mut self, able: bool) {
        *self = Self { able, starts: self.starts.wrapping_add(1), speed: self.speed, parked: self.parked, ..Self::default() };
    }

    /// The MCU's word. `after`: the setting, the front camera after reverse.
    pub fn hear(&mut self, told: Told, after: bool, now: Instant) {
        let Some(before) = self.told.replace(told) else { return };
        self.geared |= told.gear != 0;
        if told.round != before.round {
            // (reverse was engaged, or a press of the controller left the camera)
            self.close();
            return;
        }
        if before.reverse() && !told.reverse() {
            self.since = self.wish.map(|_| now);
            if after && self.wish.is_none() {
                self.left = Some(now);
            }
        }
        self.follow_drive(now);
    }

    fn follow_drive(&mut self, now: Instant) {
        let (Some(left), Some(told)) = (self.left, self.told) else { return };
        if now.saturating_duration_since(left) >= TO_DRIVE || self.parked {
            self.left = None;
        } else if told.gear == DRIVE || !self.geared {
            self.open(now);
        }
    }

    /// The car's speed, 0.1 km/h, and when the car said it.
    pub fn drives(&mut self, speed: u16, sent: Instant) {
        self.speed = Some((speed, sent));
    }

    /// The lever is in Park, or not.
    pub fn parks(&mut self, parked: bool) {
        if parked && !self.parked && self.outside() {
            self.close();
        }
        self.parked = parked;
    }

    /// Its time is over, if it is. Whether that is news.
    pub fn tick(&mut self, now: Instant) -> bool {
        let due = self.is_due(now);
        if due {
            self.close();
        }
        due
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.outside() && (self.fast(now) || self.wait(now) == Some(Duration::ZERO))
    }

    /// Until [`Self::tick`] may have something to do.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let since = self.since.filter(|_| self.outside())?;
        // (a car that stands in Park may say its speed for as long as it likes)
        let known = self.speed.filter(|_| !self.parked).map_or(since, |(_, at)| at.max(since));
        Some((known + BLIND).saturating_duration_since(now))
    }

    fn fast(&self, now: Instant) -> bool {
        self.speed.is_some_and(|(speed, at)| speed > FAST && now.saturating_duration_since(at) < SPEED_LIFE)
    }

    /// Its button: opens the front camera, or closes what it or the knob opened. Nothing in reverse.
    pub fn button(&mut self, now: Instant) {
        if self.told.is_none_or(|t| t.reverse()) {
            return;
        }
        if self.wish.is_some() { self.close() } else { self.open(now) }
    }

    fn open(&mut self, now: Instant) {
        self.left = None;
        if !self.fast(now) {
            (self.wish, self.since) = (Some(FRONT), Some(now));
        }
    }

    /// The knob was turned in the camera view: the other camera. Whether it is one that can.
    pub fn turn(&mut self, now: Instant) -> bool {
        let Some(told) = self.told.filter(|t| self.able && t.shown != 0) else { return false };
        let last = self.turned.replace(now);
        if last.is_some_and(|at| now.saturating_duration_since(at) < ONE_TURN) {
            return true;
        }
        let other = match self.wish.unwrap_or(told.own) {
            // (it closes just now)
            0 => return true,
            FRONT => REAR,
            _ => FRONT,
        };
        // (the MCU's own needs no wish)
        self.wish = Some(other).filter(|view| *view != told.own);
        if !told.reverse() && self.wish.is_some() {
            self.since.get_or_insert(now);
        }
        true
    }

    /// Back was pressed, or nothing is to be asked any more.
    pub fn close(&mut self) {
        (self.wish, self.since, self.left) = (None, None, None);
    }

    /// It is asked for and the car is not in reverse.
    fn outside(&self) -> bool {
        self.wish.is_some() && self.told.is_some_and(|t| !t.reverse())
    }

    /// The speed and Park are needed, now or as soon as it opens. `chosen`: a button or the
    /// setting can open it.
    pub fn listens(&self, chosen: bool) -> bool {
        self.able && (chosen || self.wish.is_some() || self.told.is_some_and(|t| t.shown != 0))
    }

    /// What the MCU is to be asked; `None`: it is not one that can.
    pub fn asks(&self) -> Option<mcu::Camera> {
        let show = self.wish.zip(self.told).map(|(view, told)| (view, told.round));
        self.able.then_some(mcu::Camera { start: self.starts, show })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    fn told(shown: u8, own: u8, round: u8, gear: u8) -> Told {
        Told { shown, own, round, gear }
    }

    /// One that can, and has said that nothing shows.
    fn fitted(t: Instant) -> Switch {
        let mut s = Switch::default();
        s.able(true);
        s.hear(told(0, 0, 0, 0), false, t);
        s
    }

    fn shows(s: &Switch) -> Option<(u8, u8)> {
        s.asks().and_then(|a| a.show)
    }

    #[test]
    fn an_mcu_that_cannot_is_asked_nothing() {
        let t = Instant::now();
        let mut s = Switch::default();
        s.button(t);
        assert!(!s.turn(t) && s.asks().is_none() && !s.listens(true));
        s.able(true);
        s.button(t);
        assert_eq!(s.asks().map(|a| a.show), Some(None), "it is asked what shows, and nothing opens before it has said so");
        s.able(false);
        assert!(s.asks().is_none());
    }

    #[test]
    fn the_knob_swaps_in_reverse_and_each_reverse_starts_with_the_rear() {
        let t = Instant::now();
        let mut s = fitted(t);
        assert!(!s.turn(t), "no camera is up");
        s.hear(told(1, 1, 1, 1), false, t);
        assert!(s.turn(t + S(1)));
        assert_eq!(shows(&s), Some((FRONT, 1)));
        assert!(s.turn(t + S(1) + ONE_TURN / 2));
        assert_eq!(shows(&s), Some((FRONT, 1)), "the same turn");
        s.hear(told(2, 1, 1, 1), false, t + S(2));
        assert!(!s.is_due(t + S(600)), "in reverse it stays");
        s.turn(t + S(3));
        assert_eq!(shows(&s), None, "the rear camera is the MCU's own");
        s.hear(told(1, 1, 1, 1), false, t + S(3));
        s.turn(t + S(4));
        s.hear(told(1, 1, 2, 1), false, t + S(5));
        assert_eq!(shows(&s), None, "engaged anew");
    }

    #[test]
    fn what_the_knob_chose_stays_into_drive() {
        let t = Instant::now();
        let mut s = fitted(t);
        s.hear(told(1, 1, 1, 1), false, t);
        s.turn(t);
        s.hear(told(2, 1, 1, 1), false, t);
        s.hear(told(2, 0, 1, 0), false, t + S(10));
        s.hear(told(2, 0, 1, 2), false, t + S(11));
        assert_eq!(shows(&s), Some((FRONT, 1)));
        s.drives(100, t + S(12));
        assert!(!s.tick(t + S(12)) && shows(&s).is_some());
        s.drives(151, t + S(13));
        assert!(s.tick(t + S(13)));
        assert_eq!(shows(&s), None);
        s.drives(20, t + S(20));
        s.tick(t + S(20));
        assert_eq!(shows(&s), None, "it does not come back");
        // The rear camera does not stay.
        s.hear(told(1, 1, 2, 1), false, t + S(30));
        s.hear(told(0, 0, 2, 2), false, t + S(31));
        assert_eq!(shows(&s), None);
    }

    #[test]
    fn its_button_opens_and_closes() {
        let t = Instant::now();
        let mut s = fitted(t);
        s.button(t);
        assert_eq!(shows(&s), Some((FRONT, 0)));
        s.button(t + S(1));
        assert_eq!(shows(&s), None);
        s.button(t + S(2));
        s.hear(told(2, 0, 0, 0), false, t + S(2));
        s.turn(t + S(3));
        assert_eq!(shows(&s), Some((REAR, 0)), "out of reverse too");
        s.close();
        s.hear(told(1, 1, 1, 1), false, t + S(4));
        s.button(t + S(5));
        assert_eq!(shows(&s), None, "not in reverse");
        s.hear(told(0, 0, 1, 2), false, t + S(6));
        s.drives(500, t + S(7));
        s.button(t + S(7));
        assert_eq!(shows(&s), None, "not at speed");
        // A press that made the MCU leave it: another round.
        s.button(t + S(20));
        assert!(shows(&s).is_some());
        s.hear(told(0, 0, 2, 2), false, t + S(21));
        assert_eq!(shows(&s), None);
    }

    #[test]
    fn it_closes_in_park_and_without_a_speed() {
        let t = Instant::now();
        let mut s = fitted(t);
        s.button(t);
        assert_eq!(s.wait(t + S(5)), Some(S(15)));
        assert!(!s.tick(t + S(19)) && s.tick(t + S(20)) && !s.tick(t + S(21)));
        assert_eq!(shows(&s), None);
        // With a speed it stays, and the time begins with the last.
        s.button(t + S(30));
        s.drives(0, t + S(60));
        assert!(!s.tick(t + S(79)) && s.tick(t + S(80)));
        s.button(t + S(100));
        s.parks(false);
        assert!(shows(&s).is_some());
        s.parks(true);
        assert_eq!(shows(&s), None);
        // Opened in Park: for the same time.
        s.button(t + S(200));
        s.parks(true);
        s.drives(0, t + S(210));
        assert!(!s.is_due(t + S(219)) && s.is_due(t + S(220)));
    }

    #[test]
    fn after_reverse_it_comes_with_drive_if_wished() {
        let t = Instant::now();
        for (after, gear, later, comes) in [(false, 2, 1, false), (true, 2, 1, true), (true, 0, 1, false), (true, 2, 6, false)] {
            let mut s = fitted(t);
            s.hear(told(1, 1, 1, 1), after, t);
            s.hear(told(0, 0, 1, 0), after, t + S(10));
            assert_eq!(shows(&s), None, "the lever is on its way");
            s.hear(told(0, 0, 1, gear), after, t + S(10 + later));
            assert_eq!(shows(&s).is_some(), comes, "{after} {gear} {later}");
        }
        // Back in reverse: the driver wants no camera.
        let mut s = fitted(t);
        s.hear(told(1, 1, 1, 1), true, t);
        s.hear(told(0, 0, 2, 1), true, t + S(1));
        s.hear(told(0, 0, 2, 2), true, t + S(2));
        assert_eq!(shows(&s), None);
        // To Park.
        let mut s = fitted(t);
        s.hear(told(1, 1, 1, 1), true, t);
        s.hear(told(0, 0, 1, 0), true, t + S(1));
        s.parks(true);
        s.parks(false);
        s.hear(told(0, 0, 1, 2), true, t + S(3));
        assert!(shows(&s).is_some(), "on again at once");
        // A car whose gear the MCU never knew.
        let mut s = fitted(t);
        s.hear(told(1, 1, 1, 0), true, t);
        s.hear(told(0, 0, 1, 0), true, t + S(1));
        assert_eq!(shows(&s), Some((FRONT, 1)));
    }
}
