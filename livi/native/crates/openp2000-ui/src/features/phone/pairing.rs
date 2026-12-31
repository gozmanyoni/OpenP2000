// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! A phone asks to pair: the prompt of the P2000 UI.
//!
//! The helper's Bluetooth agent asks core (`AaHelperEvent::Pairing`), core
//! publishes the request as `state.interaction` and waits for
//! `Action::AnswerPairing`, as for LIVI's desktop UI
//! (`livi-ui/src/interaction_ui.rs`). Before this the P2000 UI drew none of
//! it, so every pairing request went unanswered and was declined when the
//! agent's wait ran out: no phone could pair from the screen, and a phone
//! that had to pair again (after the original system had run, 2026-12-17)
//! could not reconnect.
//!
//! The words, the code and the two choices are LIVI's own
//! (`livi_ui_model::interaction::view`), drawn by LIVI's page
//! (`ui/interaction.slint`). Nothing here draws or sends: the caller shows
//! the [`Prompt`] and sends the action an [`Outcome`] gives.
//!
//! The knob: turning (or tilting) moves between Decline and Pair, pushing
//! chooses, Back declines. Touch: the buttons.

use std::collections::BTreeSet;

use livi_core_proto::message::Action;
use livi_core_proto::state::Interaction;
use livi_ui_model::i18n::Strings;
use livi_ui_model::interaction::{Act, Ask, InteractionView, view};
use serde_json::Value;

use crate::setup::Key;

/// The top-level key of core's state that holds the request.
const KEY: &str = "interaction";

/// The pairing request in core's state, if one is open.
pub fn asked(state: &Value) -> Option<Interaction> {
    serde_json::from_value::<Option<Interaction>>(state.get(KEY)?.clone())
        .ok()
        .flatten()
        // The phone's web page alone asks for a restart, and the P2000 does not serve it.
        .filter(|ask| matches!(ask, Interaction::Pairing { .. }))
}

/// Whether a change of core's state (its changed top-level keys) can open
/// or close the request.
pub fn changed(keys: &BTreeSet<String>) -> bool {
    keys.contains(KEY)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Nothing,
    /// The focus moved: draw again.
    Moved,
    /// Send this to core; core closes the request.
    Answer(Action),
}

/// An open pairing request as the screen shows it.
#[derive(Debug, Clone)]
pub struct Prompt {
    pub id: u32,
    pub view: InteractionView,
    /// The knob's stop among the choices that can be chosen (0: Decline).
    pub focus: usize,
}

impl Prompt {
    pub fn new(ask: &Interaction) -> Self {
        let id = match ask {
            Interaction::Pairing { id, .. } => *id,
            Interaction::Restart { .. } => 0,
        };
        Self {
            id,
            view: view(&Ask::Request(ask.clone()), &Strings::new("en")),
            focus: 0,
        }
    }

    fn stops(&self) -> Vec<usize> {
        (0..self.view.choices.len())
            .filter(|&i| self.view.choices[i].enabled)
            .collect()
    }

    fn decline(&self) -> Outcome {
        Outcome::Answer(Action::AnswerPairing {
            id: self.id,
            accept: false,
        })
    }

    fn act(&self, choice: usize) -> Outcome {
        match self.view.choices.get(choice) {
            Some(c) if c.enabled => match &c.act {
                Act::Send(action) => Outcome::Answer(action.clone()),
                _ => Outcome::Nothing,
            },
            _ => Outcome::Nothing,
        }
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        let stops = self.stops();
        match key {
            Key::Prev | Key::Up if self.focus > 0 => {
                self.focus -= 1;
                Outcome::Moved
            }
            Key::Next | Key::Down if self.focus + 1 < stops.len() => {
                self.focus += 1;
                Outcome::Moved
            }
            Key::Push => stops
                .get(self.focus)
                .map_or(Outcome::Nothing, |&c| self.act(c)),
            Key::Back => self.decline(),
            _ => Outcome::Nothing,
        }
    }

    /// A touch on choice `i` (its place among all the choices drawn).
    pub fn touch(&self, i: usize) -> Outcome {
        self.act(i)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn request() -> Value {
        json!({"interaction": {"kind": "pairing", "id": 7, "name": "iPhone", "mac": "AA:BB", "passkey": 123456}})
    }

    fn answer(id: u32, accept: bool) -> Outcome {
        Outcome::Answer(Action::AnswerPairing { id, accept })
    }

    #[test]
    fn the_request_is_read_from_cores_state() {
        let ask = asked(&request()).expect("a request");
        let p = Prompt::new(&ask);
        assert_eq!(p.id, 7);
        let digits: String = p.view.code.chars().filter(char::is_ascii_digit).collect();
        assert_eq!(
            digits, "123456",
            "the code the phone shows: {}",
            p.view.code
        );
        assert!(p.view.message.contains("iPhone"), "{}", p.view.message);
        assert_eq!(p.view.choices.len(), 2);
        assert_eq!(asked(&json!({"interaction": null})), None);
        assert_eq!(asked(&json!({})), None);
        assert_eq!(
            asked(&json!({"interaction": {"kind": "something else"}})),
            None
        );
    }

    #[test]
    fn the_knob_moves_between_decline_and_pair_and_chooses() {
        let mut p = Prompt::new(&asked(&request()).unwrap());
        assert_eq!(p.focus, 0, "Decline first");
        assert_eq!(p.key(Key::Prev), Outcome::Nothing, "no stop before Decline");
        assert_eq!(p.key(Key::Push), answer(7, false));
        assert_eq!(p.key(Key::Next), Outcome::Moved);
        assert_eq!(p.key(Key::Next), Outcome::Nothing, "no stop after Pair");
        assert_eq!(p.key(Key::Push), answer(7, true));
        assert_eq!(p.key(Key::Up), Outcome::Moved);
        assert_eq!(p.focus, 0);
    }

    #[test]
    fn back_declines_and_touch_chooses_the_button() {
        let mut p = Prompt::new(&asked(&request()).unwrap());
        p.key(Key::Next);
        assert_eq!(
            p.key(Key::Back),
            answer(7, false),
            "Back declines wherever the focus is"
        );
        assert_eq!(p.touch(1), answer(7, true));
        assert_eq!(p.touch(0), answer(7, false));
        assert_eq!(p.touch(5), Outcome::Nothing);
    }
}
