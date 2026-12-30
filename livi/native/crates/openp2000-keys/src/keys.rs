// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! FIFO line parsing and the iDrive-name -> core key-code mapping.
//!
//! The MCU listener (`p2000-mculisten`) writes one JSON object per line,
//! `{"key":"<Name>","pressed":true|false}`, where `<Name>` comes from its
//! `map=CODE:Name,...` argument. Core does not take names: it takes a winit
//! physical-key code string (`"ArrowLeft"`, `"Enter"`, ...) and looks it up in
//! the user's key bindings (`livi-core/src/projection.rs: bound`). So this
//! module turns a name into the code that the *live* bindings assign to the
//! matching action.

use std::collections::HashMap;

use serde_json::Value;

/// What an iDrive event means for the CarPlay knob.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Name {
    /// Directional tilt (also what a folded `Left` means): knob x deflection.
    Left,
    Right,
    Up,
    Down,
    /// Rotation by one detent: knob wheel -1 / +1.
    RotateLeft,
    RotateRight,
    /// Push: knob select.
    Select,
    Back,
    Home,
    /// Steering wheel: next / previous track (CarPlay media button).
    Next,
    Previous,
    /// Steering wheel voice button: Siri (voice assistant).
    Voice,
}

pub fn parse_name(s: &str) -> Option<Name> {
    Some(match s.to_ascii_lowercase().as_str() {
        "left" | "tiltleft" => Name::Left,
        "right" | "tiltright" => Name::Right,
        "up" | "tiltup" => Name::Up,
        "down" | "tiltdown" => Name::Down,
        "rotateleft" | "knobleft" => Name::RotateLeft,
        "rotateright" | "knobright" => Name::RotateRight,
        "enter" | "select" | "push" => Name::Select,
        "back" | "escape" => Name::Back,
        "home" => Name::Home,
        "next" | "nexttrack" => Name::Next,
        "previous" | "prev" | "prevtrack" => Name::Previous,
        "voice" | "siri" => Name::Voice,
        _ => return None,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub pressed: bool,
}

/// A car signal line, `{"signal":"<name>","on":true|false}`, which the listener
/// writes next to the key lines. `None` for any other line.
pub fn parse_signal(line: &str) -> Option<(String, bool)> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    Some((
        v.get("signal")?.as_str()?.to_string(),
        v.get("on")?.as_bool()?,
    ))
}

/// Parse one FIFO line. `Ok(None)` is a blank line.
pub fn parse_line(line: &str) -> Result<Option<Line>, String> {
    let line = line.trim();
    if line.is_empty() {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON ({e})"))?;
    let name = v
        .get("key")
        .and_then(Value::as_str)
        .ok_or("no \"key\" string")?;
    // The listener always writes "pressed"; like the simulator, a missing one
    // means a press.
    let pressed = v.get("pressed").and_then(Value::as_bool).unwrap_or(true);
    Ok(Some(Line {
        name: name.to_string(),
        pressed,
    }))
}

/// The binding strings of core's config (`config.bindings`) we use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bindings {
    pub left: String,
    pub right: String,
    pub up: String,
    pub down: String,
    pub select_down: String,
    pub back: String,
    pub home: String,
    pub next: String,
    pub prev: String,
    pub voice_assistant: String,
    pub knob_left: String,
    pub knob_right: String,
}

impl Default for Bindings {
    /// Core's `default_bindings()` (livi-core-proto/src/config.rs), used until
    /// the welcome message delivers the real ones.
    fn default() -> Self {
        let s = |v: &str| v.to_string();
        Bindings {
            left: s("ArrowLeft"),
            right: s("ArrowRight"),
            up: s("ArrowUp"),
            down: s("ArrowDown"),
            select_down: s("Enter"),
            back: s("Backspace"),
            home: s("KeyH"),
            next: s("KeyN"),
            prev: s("KeyB"),
            voice_assistant: s("KeyV"),
            knob_left: s(""),
            knob_right: s(""),
        }
    }
}

impl Bindings {
    /// From core's state `config` object (camelCase, as the UI reads it).
    pub fn from_config(config: &Value) -> Bindings {
        let b = &config["bindings"];
        let get = |n: &str| b[n].as_str().unwrap_or("").to_string();
        Bindings {
            left: get("left"),
            right: get("right"),
            up: get("up"),
            down: get("down"),
            select_down: get("selectDown"),
            back: get("back"),
            home: get("home"),
            next: get("next"),
            prev: get("prev"),
            voice_assistant: get("voiceAssistant"),
            knob_left: get("knobLeft"),
            knob_right: get("knobRight"),
        }
    }

    pub fn knob_unbound(&self) -> bool {
        self.knob_left.is_empty() || self.knob_right.is_empty()
    }

    /// The key code to send for `name`, or `None` when the action is unbound.
    /// Rotation falls back to the directional binding when the wheel is not
    /// bound (it is not by default): the focus still moves one step.
    pub fn code(&self, name: Name) -> Option<&str> {
        fn pick(c: &str) -> Option<&str> {
            (!c.is_empty()).then_some(c)
        }
        match name {
            Name::Left => pick(&self.left),
            Name::Right => pick(&self.right),
            Name::Up => pick(&self.up),
            Name::Down => pick(&self.down),
            Name::Select => pick(&self.select_down),
            Name::Back => pick(&self.back),
            Name::Home => pick(&self.home),
            Name::Next => pick(&self.next),
            Name::Previous => pick(&self.prev),
            Name::Voice => pick(&self.voice_assistant),
            Name::RotateLeft => pick(&self.knob_left).or_else(|| pick(&self.left)),
            Name::RotateRight => pick(&self.knob_right).or_else(|| pick(&self.right)),
        }
    }
}

/// Press/release bookkeeping, so a release always matches the code its press
/// sent (even if the bindings changed in between) and a stray release is
/// dropped.
#[derive(Default)]
pub struct Held(HashMap<Name, String>);

impl Held {
    /// A press is always forwarded, also when the key is already down: a
    /// rotation detent is one event each, and core ignores releases for the
    /// momentary CarPlay knob, so nothing can stick.
    pub fn press(&mut self, name: Name, code: &str) -> (String, bool) {
        self.0.insert(name, code.to_string());
        (code.to_string(), true)
    }

    pub fn release(&mut self, name: Name) -> Option<(String, bool)> {
        self.0.remove(&name).map(|c| (c, false))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_signal_line_is_told_apart_from_a_key_line() {
        assert_eq!(
            parse_signal(r#"{"signal":"headlight","on":true}"#),
            Some(("headlight".to_string(), true))
        );
        assert_eq!(parse_signal(r#"{"key":"Left","pressed":true}"#), None);
        assert_eq!(parse_signal("not json"), None);
    }

    #[test]
    fn parses_the_listener_line_format() {
        assert_eq!(
            parse_line("{\"key\":\"Left\",\"pressed\":true}\n"),
            Ok(Some(Line {
                name: "Left".into(),
                pressed: true
            }))
        );
        assert_eq!(
            parse_line("{\"key\":\"Back\",\"pressed\":false}\n"),
            Ok(Some(Line {
                name: "Back".into(),
                pressed: false
            }))
        );
    }

    #[test]
    fn missing_pressed_means_press_blank_is_none_junk_is_error() {
        assert_eq!(
            parse_line("{\"key\":\"Up\"}").unwrap().unwrap().pressed,
            true
        );
        assert_eq!(parse_line("  \r\n"), Ok(None));
        assert!(parse_line("Left").is_err());
        assert!(parse_line("{\"pressed\":true}").is_err());
        assert!(parse_line("{\"key\":5}").is_err());
    }

    #[test]
    fn names_are_case_insensitive_and_unknown_ones_rejected() {
        assert_eq!(parse_name("enter"), Some(Name::Select));
        assert_eq!(parse_name("RotateLeft"), Some(Name::RotateLeft));
        assert_eq!(parse_name("TiltRight"), Some(Name::Right));
        assert_eq!(parse_name("Right"), Some(Name::Right));
        assert_eq!(parse_name("Back"), Some(Name::Back));
        assert_eq!(parse_name("Volume"), None);
    }

    #[test]
    fn default_bindings_map_the_default_listener_names() {
        let b = Bindings::default();
        assert_eq!(b.code(Name::Left), Some("ArrowLeft"));
        assert_eq!(b.code(Name::Right), Some("ArrowRight"));
        assert_eq!(b.code(Name::Up), Some("ArrowUp"));
        assert_eq!(b.code(Name::Down), Some("ArrowDown"));
        assert_eq!(b.code(Name::Select), Some("Enter"));
        assert_eq!(b.code(Name::Back), Some("Backspace"));
        assert_eq!(b.code(Name::Next), Some("KeyN"));
        assert_eq!(b.code(Name::Previous), Some("KeyB"));
        assert_eq!(b.code(Name::Voice), Some("KeyV"));
    }

    #[test]
    fn steering_wheel_names_and_bindings_from_config() {
        assert_eq!(parse_name("Next"), Some(Name::Next));
        assert_eq!(parse_name("previous"), Some(Name::Previous));
        assert_eq!(parse_name("Voice"), Some(Name::Voice));
        let b = Bindings::from_config(
            &json!({"bindings": {"next": "KeyX", "prev": "", "voiceAssistant": "KeyZ"}}),
        );
        assert_eq!(b.code(Name::Next), Some("KeyX"));
        assert_eq!(b.code(Name::Previous), None);
        assert_eq!(b.code(Name::Voice), Some("KeyZ"));
    }

    #[test]
    fn voice_press_and_release_are_forwarded_separately() {
        let mut h = Held::default();
        assert_eq!(h.press(Name::Voice, "KeyV"), ("KeyV".into(), true));
        assert_eq!(h.release(Name::Voice), Some(("KeyV".into(), false)));
    }

    #[test]
    fn rotation_uses_the_wheel_binding_else_falls_back_to_direction() {
        let mut b = Bindings::default();
        assert!(b.knob_unbound());
        assert_eq!(b.code(Name::RotateLeft), Some("ArrowLeft"));
        assert_eq!(b.code(Name::RotateRight), Some("ArrowRight"));
        b.knob_left = "BracketLeft".into();
        b.knob_right = "BracketRight".into();
        assert!(!b.knob_unbound());
        assert_eq!(b.code(Name::RotateLeft), Some("BracketLeft"));
        assert_eq!(b.code(Name::RotateRight), Some("BracketRight"));
        assert_eq!(b.code(Name::Left), Some("ArrowLeft"));
    }

    #[test]
    fn bindings_come_from_the_config_and_empty_means_unbound() {
        let b = Bindings::from_config(&json!({"bindings": {
            "left": "KeyJ", "right": "", "up": "ArrowUp", "down": "ArrowDown",
            "selectDown": "Space", "back": "Escape", "home": "KeyH",
            "knobLeft": "KeyQ", "knobRight": "KeyE"}}));
        assert_eq!(b.code(Name::Left), Some("KeyJ"));
        assert_eq!(b.code(Name::Right), None);
        assert_eq!(b.code(Name::Select), Some("Space"));
        assert_eq!(b.code(Name::RotateLeft), Some("KeyQ"));
        assert_eq!(b.code(Name::RotateRight), Some("KeyE"));
        assert_eq!(Bindings::from_config(&json!({})).code(Name::Back), None);
    }

    #[test]
    fn release_matches_its_press_and_stray_releases_are_dropped() {
        let mut h = Held::default();
        assert_eq!(h.release(Name::Select), None);
        assert_eq!(h.press(Name::Select, "Enter"), ("Enter".into(), true));
        assert_eq!(h.release(Name::Select), Some(("Enter".into(), false)));
        assert_eq!(h.release(Name::Select), None);
    }

    #[test]
    fn every_press_is_forwarded_even_when_already_down() {
        let mut h = Held::default();
        assert_eq!(h.press(Name::RotateLeft, "KeyQ").1, true);
        assert_eq!(h.press(Name::RotateLeft, "KeyQ").1, true);
        // One release closes it; the second is stray.
        assert!(h.release(Name::RotateLeft).is_some());
        assert!(h.release(Name::RotateLeft).is_none());
    }

    #[test]
    fn clear_forgets_held_keys() {
        let mut h = Held::default();
        h.press(Name::Up, "ArrowUp");
        h.clear();
        assert_eq!(h.release(Name::Up), None);
    }
}
