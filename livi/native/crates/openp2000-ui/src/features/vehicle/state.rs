// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Home > Vehicle > Gauges: what is known, what can happen, and what follows from it. Only
//! [`State::reduce`] changes the state; it draws nothing and asks nobody. `view_model.rs` makes
//! of it what the page shows, `bind.rs` gives that to Slint, and control.rs carries out the
//! [`Effect`]s.

use std::time::{Duration, Instant};

use crate::cardata::{CarClock, Readings};
use crate::env::Env;
use crate::timers::Board;
use crate::view_model;

/// The gauges' page is drawn at most this often.
pub const GAUGES_STEP: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    /// What the car said last, and the drive recorder of it.
    pub heard: Option<(Readings, Board)>,
    pub clock: Option<CarClock>,
    /// The page that is up, or was: the gauges come back with it.
    pub page: usize,
    /// There is room for six values beside the large one.
    pub wide: bool,
    /// When it was drawn last.
    pub drawn: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The car's decoder has news.
    Heard { readings: Readings, board: Board, clock: Option<CarClock> },
    /// The page was opened, on a screen that is wide or not.
    Opened { wide: bool },
    /// They begin with the first page, or from the other end.
    From { first: bool },
    /// The next page or the one before, and past the ends away.
    Turned { on: bool },
    /// The next page, and after the last the first.
    Tapped,
    /// The knob is at a page's stop.
    At(usize),
    /// Something may have changed while the page is up.
    Due,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The knob goes to the page's stop, and the page is drawn.
    Page(usize),
    /// On to the phone.
    Leave,
    Draw,
}

impl State {
    pub fn pages(&self, env: &Env) -> usize {
        view_model::pages(self.wide, env).len()
    }

    pub fn reduce(&mut self, event: Event, env: &Env) -> Option<Effect> {
        let count = self.pages(env);
        match event {
            Event::Heard { readings, board, clock } => {
                self.heard = Some((readings, board));
                self.clock = clock.or(self.clock);
                None
            }
            Event::Opened { wide } => {
                self.wide = wide;
                self.page = self.page.min(self.pages(env).saturating_sub(1));
                None
            }
            Event::From { first } => self.turn_to(if first { 0 } else { count.saturating_sub(1) }),
            Event::Turned { on } => {
                let to = if on { Some(self.page + 1) } else { self.page.checked_sub(1) };
                to.filter(|to| *to < count).map_or(Some(Effect::Leave), |to| self.turn_to(to))
            }
            Event::Tapped => self.turn_to((self.page + 1) % count.max(1)),
            Event::At(page) => self.turn_to(page.min(count.saturating_sub(1))),
            Event::Due => {
                let due = self.drawn.is_none_or(|at| env.now.saturating_duration_since(at) >= GAUGES_STEP);
                due.then(|| {
                    self.drawn = Some(env.now);
                    Effect::Draw
                })
            }
        }
    }

    fn turn_to(&mut self, page: usize) -> Option<Effect> {
        self.page = page;
        Some(Effect::Page(page))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openp2000_cars::decoder::{ALL, Decoder};
    use openp2000_cars::porsche::Porsche;

    fn env(now: Instant) -> Env {
        Env { now, offers: &ALL, blower: None, red: None, made_up: None }
    }

    #[test]
    fn through_the_pages_and_away() {
        let (mut s, env) = (State::default(), env(Instant::now()));
        let mut step = |event| s.reduce(event, &env);
        assert_eq!([(); 3].map(|()| step(Event::Turned { on: true })), [Some(Effect::Page(1)), Some(Effect::Page(2)), Some(Effect::Leave)]);
        assert_eq!(step(Event::Tapped), Some(Effect::Page(0)), "round");
        assert_eq!(step(Event::Turned { on: false }), Some(Effect::Leave));
        assert_eq!(step(Event::From { first: false }), Some(Effect::Page(2)));
        assert_eq!((step(Event::Opened { wide: true }), s.page), (None, 1), "a wide screen has two");
    }

    #[test]
    fn as_many_pages_as_the_car_has() {
        let env = Env { offers: Porsche::default().offers(), ..env(Instant::now()) };
        let mut s = State::default();
        assert_eq!(s.pages(&env), 3);
        assert_eq!(s.reduce(Event::At(7), &env), Some(Effect::Page(2)));
        assert_eq!(s.reduce(Event::Turned { on: true }, &env), Some(Effect::Leave));
    }

    #[test]
    fn drawn_ten_times_a_second_at_most() {
        let (mut s, t) = (State::default(), Instant::now());
        let mut due = |ms| s.reduce(Event::Due, &env(t + Duration::from_millis(ms))).is_some();
        assert_eq!([0, 99, 100, 150, 200].map(&mut due), [true, false, true, false, true]);
    }

    #[test]
    fn the_clock_stays_when_a_message_has_none() {
        let (mut s, env) = (State::default(), env(Instant::now()));
        let clock = Some(CarClock::new(60, env.now));
        for clock in [clock, None] {
            s.reduce(Event::Heard { readings: Readings::default(), board: Board::default(), clock }, &env);
        }
        assert_eq!(s.clock, clock);
    }
}
