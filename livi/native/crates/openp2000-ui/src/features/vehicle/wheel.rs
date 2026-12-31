// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Settings > Car > Wheel (and controller) buttons: hears the presses. The decoder of the car says
//! which messages have buttons; what each does is the driver's choice.

use std::time::{Duration, Instant};

use livi_ui_model::settings::buttons::{Act, Button, Buttons, CONTROLLER, Holds, Slot};

use crate::cardata::{Knock, Message};

/// A press that is older when it gets here is not one any more.
const PRESS_LIFE: Duration = Duration::from_secs(2);
/// The car repeats the message at rest. After a longer silence it is not known what
/// was down before, so what is down then is not a press.
const SILENCE: Duration = Duration::from_secs(12);
/// The end of a press of the controller's is not heard: as long as one may take.
const LET_GO: Duration = Duration::from_secs(3);

/// What a message of the wheel is to this program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    Nothing,
    /// The row that waits for a button has it.
    Learned(Button),
    Press(Act),
    /// The button for calls that accepts, or the one that ends.
    Call { end: bool },
}

#[derive(Default)]
pub struct Wheel {
    /// The last of each, and when it was heard: the MCU says again what stays as it
    /// is, with the age of what the car sent.
    last: Vec<(Message, Instant)>,
    /// The button a row was just given, until it is let go.
    learned: Option<(Button, Instant)>,
    /// Settings > Car > Wheel buttons or a page of it is open: what a row will wait for is
    /// asked for and held back before one waits, as that takes the MCU up to a second.
    pub open: bool,
    /// The buttons that accept and end a call (`Offers::calls`), if the MCU can hold them back:
    /// else its own code has a use for the first, and the two would act together.
    pub calls: Option<[Button; 2]>,
    /// The controller's last message, and when it was sent.
    knock: Option<(Knock, Instant)>,
}

impl Wheel {
    /// `all`: the decoder's, every bit that is a button. The messages are asked for only
    /// once a row waits, so the first one may be the press itself: while one waits it is
    /// taken as one, with those bits as if none was down before.
    pub fn hear(&mut self, m: &Message, chosen: &Buttons, all: &[Button], now: Instant) -> Heard {
        let known = match self.last.iter_mut().find(|b| b.0.id == m.id) {
            Some(b) => Some(std::mem::replace(b, (*m, now))),
            None => {
                self.last.push((*m, now));
                None
            }
        };
        let at_rest = || {
            let mut rest = *m;
            for b in all.iter().filter(|b| b.id == m.id && b.byte < m.len as u8) {
                rest.d[usize::from(b.byte)] &= !b.bit;
            }
            (rest, now)
        };
        let known = known.filter(|(_, heard)| !chosen.learning() || now.saturating_duration_since(*heard) < SILENCE);
        let Some((before, heard)) = known.or_else(|| chosen.learning().then(at_rest)) else {
            return Heard::Nothing;
        };
        if self.learned.is_some_and(|(b, _)| b.id == m.id && m.d[usize::from(b.byte)] & b.bit == 0) {
            self.learned = None;
        }
        let since = |at: Instant| now.saturating_duration_since(at);
        if since(heard) >= SILENCE || since(m.sent) >= PRESS_LIFE || before.len != m.len {
            return Heard::Nothing;
        }
        // (a byte the message does not have is FF in both)
        let gone_down = |byte: usize| m.d[byte] & !before.d[byte];
        if chosen.learning() {
            // (a knob in the same message is none)
            let can = |byte: usize| all.iter().filter(|b| b.id == m.id && usize::from(b.byte) == byte).fold(0, |bits, b| bits | b.bit);
            let new = |byte: usize| gone_down(byte) & can(byte);
            let bits: u32 = (0..8).map(|byte| new(byte).count_ones()).sum();
            let byte = (0..8).find(|byte| new(*byte) != 0);
            return match byte {
                Some(byte) if bits == 1 => {
                    let button = Button { id: m.id, byte: byte as u8, bit: new(byte) };
                    self.learned = Some((button, now));
                    Heard::Learned(button)
                }
                _ => Heard::Nothing,
            };
        }
        let pressed = |b: Button| b.id == m.id && gone_down(usize::from(b.byte)) & b.bit != 0;
        match self.calls.and_then(|calls| calls.into_iter().position(pressed)) {
            Some(which) => Heard::Call { end: which == 1 },
            None => does(chosen, pressed),
        }
    }

    /// The controller's messages are presses, so there is nothing to compare one with;
    /// the car sends each more than once.
    pub fn knocked(&mut self, k: Knock, sent: Instant, chosen: &Buttons, now: Instant) -> Heard {
        let again = self.knock.is_some_and(|(b, at)| b == k && sent.saturating_duration_since(at) < PRESS_LIFE);
        self.knock = Some((k, sent));
        let Some(button) = k.button.filter(|_| !again && now.saturating_duration_since(sent) < PRESS_LIFE) else {
            return Heard::Nothing;
        };
        if chosen.learning() {
            self.learned = Some((button, now));
            return Heard::Learned(button);
        }
        does(chosen, |b| b == button)
    }

    /// The messages with the buttons that are needed: [`wanted`], and those for calls always.
    pub fn wanted(&self, chosen: &Buttons, holds: Holds) -> Holds {
        match wanted(chosen, self.open, holds) {
            Holds::None if self.calls.is_some() => Holds::Wheel,
            needed => needed,
        }
    }

    /// The buttons' pages are open, a row waits for a button, or the one it was given is still down.
    fn listens(&self, chosen: &Buttons, now: Instant) -> bool {
        let end = |b: Button| if b.id == CONTROLLER { LET_GO } else { SILENCE };
        self.open || chosen.learning() || self.learned.is_some_and(|(b, at)| now.saturating_duration_since(at) < end(b))
    }

    /// Those the original radio does not get while our picture is up (the MCU sees to that):
    /// all that have a purpose here, also while it has nothing to do, as a page without
    /// gauges. The radio would switch to its own picture, and a list that changes lets go
    /// of every button for a moment. While a row waits it gets none (`all`, the decoder's),
    /// or the press that is to be learned would switch to the radio; also not the rest of
    /// that press.
    /// Those that are not among `all` the MCU cannot hold.
    pub fn held(&self, chosen: &Buttons, all: &[Button], now: Instant) -> Vec<Button> {
        if self.listens(chosen, now) {
            return all.to_vec();
        }
        let used = |s: &&Slot| s.act != Act::Nothing;
        let can = |b: &Button| all.iter().any(|a| a.id == b.id);
        let driver = chosen.slots.iter().filter(used).filter_map(|s| s.button);
        driver.chain(self.calls.into_iter().flatten()).filter(can).collect()
    }
}

/// What the button that is meant does here.
fn does(chosen: &Buttons, meant: impl Fn(Button) -> bool) -> Heard {
    let pressed = |s: &&Slot| s.act != Act::Nothing && s.button.is_some_and(&meant);
    chosen.slots.iter().find(pressed).map_or(Heard::Nothing, |s| Heard::Press(s.act))
}

/// The messages with the buttons that are needed: of the controller's only with an MCU
/// that can hold them back.
fn wanted(chosen: &Buttons, open: bool, holds: Holds) -> Holds {
    let all = open || chosen.learning();
    let used = |s: &Slot| s.act != Act::Nothing && s.button.is_some();
    if !all && !chosen.slots.iter().any(used) {
        return Holds::None;
    }
    let knob = all || chosen.slots.iter().any(|s| used(s) && s.button.is_some_and(|b| b.id == CONTROLLER));
    if knob && holds == Holds::Controller { Holds::Controller } else { Holds::Wheel }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openp2000_cars::testing::message;

    const ALL: &[Button] = &[Button { id: 0x1d6, byte: 0, bit: 0x3f }, Button { id: 0x1d6, byte: 1, bit: 0xf3 }];

    fn chosen(lines: &[&str]) -> Buttons {
        let mut out = Buttons::default();
        lines.iter().for_each(|l| out.read(l));
        out
    }

    #[test]
    fn a_press_is_heard_once() {
        let t = Instant::now() + Duration::from_secs(1000);
        let all = chosen(&["button1=1d6:1:10:next-page", "button3=1d6:0:01:nothing", "button4=1d6:1:40:home"]);
        let mut wheel = Wheel::default();
        let mut said = |hex, at: u64, age| {
            let now = t + Duration::from_millis(at);
            wheel.hear(&message(0, 0x1d6, age, hex, now), &all, ALL, now)
        };
        assert_eq!(said("c01c", 0, 0), Heard::Nothing, "down before anything was heard");
        assert_eq!(said("c00c", 100, 0), Heard::Nothing);
        assert_eq!(said("c01c", 200, 0), Heard::Press(Act::NextPage));
        assert_eq!(said("c01c", 5200, 0), Heard::Nothing, "held, or said again");
        assert_eq!(said("c81c", 5250, 0), Heard::Nothing, "another one meanwhile");
        assert_eq!(said("c00c", 5300, 0), Heard::Nothing);
        for other in ["c80c", "c00c", "e00c", "c00c", "c00d", "c10c", "c00c"] {
            assert_eq!(said(other, 5400, 0), Heard::Nothing, "{other}: no purpose here");
        }
        assert_eq!(said("c04c", 5500, 0), Heard::Press(Act::Home));
        assert_eq!(said("c00c", 5600, 0), Heard::Nothing);
        assert_eq!(said("c01c", 5700, 3), Heard::Nothing, "long ago");
        assert_eq!(said("c00c", 5800, 0), Heard::Nothing);
        assert_eq!(said("c01c", 60_000, 0), Heard::Nothing, "nothing was heard for long");
        assert_eq!(said("c0", 60_100, 0), Heard::Nothing, "too short");
        assert_eq!(said("c00c", 60_200, 200), Heard::Nothing, "at rest for minutes, said again");
        assert_eq!(said("c01c", 61_000, 0), Heard::Press(Act::NextPage));
    }

    #[test]
    fn the_row_that_waits_gets_the_button() {
        let t = Instant::now() + Duration::from_secs(1000);
        let mut all = chosen(&["button1=1d6:1:10:home"]);
        all.change(&serde_json::json!({"button2": "learn"}));
        let mut wheel = Wheel::default();
        let mut said = |hex| wheel.hear(&message(0, 0x1d6, 0, hex, t), &all, ALL, t);
        assert_eq!(said("c94c"), Heard::Nothing, "two held as the row was opened");
        assert_eq!(said("c00c"), Heard::Nothing, "let go");
        assert_eq!(said("c90c"), Heard::Nothing, "two at once");
        assert_eq!(said("c00c"), Heard::Nothing);
        assert_eq!(said("c01c"), Heard::Learned(Button { id: 0x1d6, byte: 1, bit: 0x10 }), "not what it did before");
    }

    #[test]
    fn the_first_press_is_enough() {
        let t = Instant::now() + Duration::from_secs(1000);
        let mut all = Buttons::default();
        all.change(&serde_json::json!({"button1": "learn"}));
        let button = Heard::Learned(Button { id: 0x1d6, byte: 1, bit: 0x10 });
        let mut wheel = Wheel::default();
        let mut said = |hex, at, age| {
            let now = t + Duration::from_secs(at);
            wheel.hear(&message(0, 0x1d6, age, hex, now), &all, ALL, now)
        };
        assert_eq!(said("c01c", 0, 0), button, "nothing was heard before");
        assert_eq!(said("c00c", 1, 0), Heard::Nothing);
        assert_eq!(said("c01c", 60, 0), button, "nor for long");
        assert_eq!(said("c01c", 120, 5), Heard::Nothing, "an old one, said again");
        for (hex, what) in [("c00c", "at rest"), ("c0", "short"), ("", "empty"), ("c81c", "two")] {
            assert_eq!(Wheel::default().hear(&message(0, 0x1d6, 0, hex, t), &all, ALL, t), Heard::Nothing, "{what}");
        }
    }

    /// The Porsche's: buttons in the first byte, knobs as numbers in the next two.
    #[test]
    fn a_knob_or_back_is_not_learned() {
        const PORSCHE: &[Button] = &[Button { id: 0x512, byte: 0, bit: 0x0b }];
        let t = Instant::now() + Duration::from_secs(1000);
        let mut all = Buttons::default();
        all.change(&serde_json::json!({"button1": "learn"}));
        let mut wheel = Wheel::default();
        let mut said = |hex| wheel.hear(&message(0, 0x512, 0, hex, t), &all, PORSCHE, t);
        for other in ["00040000", "00000000", "00000100", "00000000", "04000000", "00000000"] {
            assert_eq!(said(other), Heard::Nothing, "{other}");
        }
        assert_eq!(said("01000000"), Heard::Learned(Button { id: 0x512, byte: 0, bit: 0x01 }));
        let all = chosen(&["button1=512:0:01:next-track"]);
        assert_eq!(wheel.hear(&message(0, 0x512, 0, "00000000", t), &all, PORSCHE, t), Heard::Nothing);
        assert_eq!(wheel.hear(&message(0, 0x512, 0, "01000000", t), &all, PORSCHE, t), Heard::Press(Act::NextTrack));
        assert_eq!(wheel.held(&all, PORSCHE, t), [Button { id: 0x512, byte: 0, bit: 0x01 }]);
    }

    /// The Porsche's two for calls: always theirs, whatever is chosen for the third.
    #[test]
    fn the_buttons_for_calls() {
        const PORSCHE: &[Button] = &[Button { id: 0x512, byte: 0, bit: 0x0b }];
        let button = |bit| Button { id: 0x512, byte: 0, bit };
        let t = Instant::now() + Duration::from_secs(1000);
        let all = chosen(&["button1=512:0:01:next-track", "button2=512:0:08:home"]);
        let mut wheel = Wheel { calls: Some([button(2), button(8)]), ..Wheel::default() };
        let mut said = |hex| wheel.hear(&message(0, 0x512, 0, hex, t), &all, PORSCHE, t);
        let (accept, end) = (Heard::Call { end: false }, Heard::Call { end: true });
        assert_eq!(["00000000", "02000000", "02000000", "00000000"].map(&mut said), [Heard::Nothing, accept, Heard::Nothing, Heard::Nothing]);
        assert_eq!(["08000000", "00000000", "01000000", "00000000"].map(&mut said), [end, Heard::Nothing, Heard::Press(Act::NextTrack), Heard::Nothing]);
        let none = Buttons::default();
        assert_eq!(wheel.held(&none, PORSCHE, t), [button(2), button(8)], "also with nothing chosen");
        assert_eq!(wheel.wanted(&none, Holds::Wheel), Holds::Wheel);
        wheel.calls = None;
        assert!(wheel.held(&none, PORSCHE, t).is_empty() && wheel.wanted(&none, Holds::None) == Holds::None, "an MCU that cannot");
        assert_eq!(wheel.hear(&message(0, 0x512, 0, "02000000", t), &none, PORSCHE, t), Heard::Nothing);
    }

    #[test]
    fn all_with_a_purpose_are_held() {
        let all = chosen(&["button1=1d6:1:10:next-page", "button2=1d6:1:40:next-track", "button3=1d6:0:08:nothing", "button4=1d6:0:04:lap"]);
        let t = Instant::now() + Duration::from_secs(1000);
        let mut wheel = Wheel::default();
        let held = |chosen: &Buttons| wheel.held(chosen, ALL, t);
        let bits = |b: Vec<Button>| b.iter().map(|b| b.bit).collect::<Vec<_>>();
        assert_eq!(bits(held(&all)), [0x10, 0x40, 0x04], "a page and a lap too, whatever is up");
        let needs = |lines: &[&str]| wanted(&chosen(lines), false, Holds::Controller);
        assert_eq!((wanted(&all, false, Holds::Controller), needs(&[]), needs(&["button3=1d6:0:08:nothing"])), (Holds::Wheel, Holds::None, Holds::None));
        let mut learning = all;
        learning.change(&serde_json::json!({"button4": "learn"}));
        assert!(held(&learning) == ALL && wanted(&learning, false, Holds::None) == Holds::Wheel);
        // the press that is learned is held back to its end, though the row waits no more
        wheel.hear(&message(0, 0x1d6, 0, "c00c", t), &learning, ALL, t);
        assert!(matches!(wheel.hear(&message(0, 0x1d6, 0, "c01c", t), &learning, ALL, t), Heard::Learned(_)));
        assert_eq!(wheel.held(&all, ALL, t), ALL);
        assert_eq!(wheel.held(&all, ALL, t + SILENCE).len(), 3, "its end was never heard");
        wheel.hear(&message(0, 0x1d6, 0, "c00c", t), &all, ALL, t);
        assert_eq!(wheel.held(&all, ALL, t).len(), 3);
    }

    #[test]
    fn all_are_held_as_long_as_the_pages_are_open() {
        let t = Instant::now();
        let none = Buttons::default();
        let mut wheel = Wheel { open: true, ..Wheel::default() };
        assert_eq!(wheel.held(&none, ALL, t), ALL, "before a row waits, and while an action is chosen");
        assert_eq!([Holds::Wheel, Holds::Controller].map(|h| wanted(&none, true, h)), [Holds::Wheel, Holds::Controller]);
        wheel.open = false;
        assert!(wheel.held(&none, ALL, t).is_empty() && wanted(&none, false, Holds::Controller) == Holds::None);
    }

    #[test]
    fn a_press_of_the_controller() {
        let t = Instant::now() + Duration::from_secs(1000);
        let button = |bit| Button { id: CONTROLLER, byte: 5, bit };
        let mut all = chosen(&["button1=267:5:08:call", "button2=1d6:1:10:home"]);
        let mut wheel = Wheel::default();
        let ms = Duration::from_millis;
        let knock = |bit: u8, count| Knock { button: (bit != 0).then(|| button(bit)), count };
        let mut said = |k, sent, at| wheel.knocked(k, t + ms(sent), &all, t + ms(at));
        assert_eq!(said(knock(8, 1), 0, 10), Heard::Press(Act::Call), "the first message is a press already");
        assert_eq!(said(knock(8, 1), 60, 70), Heard::Nothing, "the car says it twice");
        assert_eq!(said(knock(8, 1), 0, 5000), Heard::Nothing, "the MCU says it again");
        assert_eq!(said(knock(8, 4), 5500, 5510), Heard::Press(Act::Call));
        assert_eq!(said(knock(0x20, 7), 6000, 6010), Heard::Nothing, "no purpose here");
        assert_eq!(said(knock(0, 8), 6100, 6110), Heard::Nothing);
        assert_eq!(said(knock(8, 9), 7000, 12_000), Heard::Nothing, "long ago");
        let with = [ALL, &[button(0xfc)]].concat();
        let held = |wheel: &Wheel, chosen: &Buttons, all: &[Button], at| wheel.held(chosen, all, t + ms(at));
        assert_eq!(held(&wheel, &all, &with, 0).len(), 2);
        assert_eq!(held(&wheel, &all, ALL, 0).len(), 1, "an MCU that would drop the whole list for it is not asked");
        assert_eq!([Holds::Controller, Holds::Wheel].map(|h| wanted(&all, false, h)), [Holds::Controller, Holds::Wheel]);
        all.change(&serde_json::json!({"button3": "learn"}));
        assert_eq!(wheel.knocked(knock(0x10, 20), t + ms(20_000), &all, t + ms(20_010)), Heard::Learned(button(0x10)));
        all.stop_learning();
        assert_eq!(held(&wheel, &all, &with, 21_000), with, "to the end of the press");
        assert_eq!(held(&wheel, &all, &with, 24_000).len(), 2);
    }
}
