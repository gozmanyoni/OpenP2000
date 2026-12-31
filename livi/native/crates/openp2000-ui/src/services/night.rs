// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The car's headlights as core's `nightMode`, for the framebuffer UI as a
//! core client (`--core`).
//!
//! The MCU listener writes `{"signal":"headlight","on":bool}` lines to the
//! FIFO the keys come from. `openp2000-keys --headlight-night` turned them into
//! core's `nightMode`; that bridge does not run beside this UI (a FIFO has
//! one reader), so the UI does it, with the same message to core
//! (`openp2000-keys/src/night.rs`).

use serde_json::Value;

/// The headlight state in a listener line, if it is that signal.
pub fn headlight(line: &Value) -> Option<bool> {
    (line["signal"] == "headlight")
        .then(|| line["on"].as_bool())
        .flatten()
}

/// What the lights were last heard to be, and what core is to be told.
#[derive(Debug, Default)]
pub struct Night {
    /// Off with `--no-headlight-night`.
    wanted: bool,
    heard: Option<bool>,
}

impl Night {
    pub fn new(wanted: bool) -> Self {
        Self {
            wanted,
            heard: None,
        }
    }

    /// The listener said the lights are on or off. It repeats the state;
    /// only a change is passed on.
    pub fn heard(&mut self, on: bool) -> Option<bool> {
        (self.heard.replace(on) != Some(on) && self.wanted).then_some(on)
    }

    /// Core is there (again) and may not know: say it again.
    pub fn core_is_back(&self) -> Option<bool> {
        self.heard.filter(|_| self.wanted)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_headlight_signal_is_told_apart_from_keys_and_other_signals() {
        assert_eq!(
            headlight(&json!({"signal": "headlight", "on": true})),
            Some(true)
        );
        assert_eq!(
            headlight(&json!({"signal": "headlight", "on": false})),
            Some(false)
        );
        assert_eq!(headlight(&json!({"signal": "reverse", "on": true})), None);
        assert_eq!(headlight(&json!({"signal": "headlight"})), None);
        assert_eq!(headlight(&json!({"key": "Left", "pressed": true})), None);
    }

    #[test]
    fn only_changes_are_passed_on_and_again_when_core_is_back() {
        let mut night = Night::new(true);
        assert_eq!(night.core_is_back(), None, "nothing heard yet");
        assert_eq!(night.heard(true), Some(true));
        assert_eq!(night.heard(true), None);
        assert_eq!(night.core_is_back(), Some(true));
        assert_eq!(night.heard(false), Some(false));
        assert_eq!(night.heard(false), None);
        assert_eq!(night.heard(true), Some(true));

        // Switched off: the signal is heard and goes nowhere.
        let mut off = Night::default();
        assert_eq!(off.heard(true), None);
        assert_eq!(off.core_is_back(), None);
    }
}
