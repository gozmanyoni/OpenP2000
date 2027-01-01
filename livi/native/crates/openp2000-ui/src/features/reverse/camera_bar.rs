// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The reverse camera's picture set with the knob while reversing: a push opens a bar with
//! its brightness, further pushes go on to contrast and saturation and then close it, a turn
//! changes the one shown at once. It also closes by itself and with the end of reverse, and
//! only then is anything saved. (Back closes it too, but the MCU may leave the camera on it.)
//! Without the bar a turn is for the other camera (`camera_switch`), if there is one.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use livi_ui_model::settings::picture::{self, Picture};

/// How long the bar stays after the last push or turn.
const STAYS: Duration = Duration::from_secs(4);

/// What a key was to the reverse view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    /// Not the knob's, or a release whose press came before reverse: it goes its usual way.
    Pass,
    /// The knob's, and nothing came of it.
    Nothing,
    /// A turn, and Back, without the bar.
    Turn,
    Back,
    /// The bar opened, changed or closed.
    Bar,
    /// The picture to show, with the bar.
    Picture(Picture),
}

#[derive(Debug, Default)]
pub struct Bar {
    /// Which of the three is shown, and the last push or turn.
    open: Option<(usize, Instant)>,
    picture: Picture,
    changed: bool,
    /// Keys whose press was taken here: so is the release.
    down: HashSet<String>,
}

impl Bar {
    /// A key of the controller. `key`: what it is to the UI (`core_link::ui_key`); `live`: a
    /// camera picture is on the screen; `reversing`: the reverse view is up.
    pub fn key(&mut self, name: &str, key: Option<&str>, pressed: bool, reversing: bool, live: bool, now: Instant) -> Heard {
        if !pressed {
            return if self.down.remove(name) { Heard::Nothing } else { Heard::Pass };
        }
        let Some(key) = key.filter(|_| reversing) else {
            // (a release that never came is not to swallow a later one)
            self.down.remove(name);
            return Heard::Pass;
        };
        self.down.insert(name.to_string());
        match (key, self.open) {
            ("Enter", None) if live => {
                (self.picture, self.changed) = (picture::current(), false);
                self.open = Some((0, now));
                Heard::Bar
            }
            ("Enter", Some((at, _))) if at + 1 < picture::CAMERA_ROWS => {
                self.open = Some((at + 1, now));
                Heard::Bar
            }
            ("Left" | "Right", Some((at, _))) => {
                self.open = Some((at, now));
                if !self.picture.turn_camera(at, if key == "Left" { -1 } else { 1 }) {
                    return Heard::Nothing;
                }
                self.changed = true;
                Heard::Picture(self.picture)
            }
            ("Enter" | "Back", Some(_)) => {
                self.close();
                Heard::Bar
            }
            ("Left" | "Right", None) => Heard::Turn,
            ("Back", None) => Heard::Back,
            _ => Heard::Nothing,
        }
    }

    /// Its time is over, or there is no picture (any more) to set.
    pub fn is_due(&self, live: bool, now: Instant) -> bool {
        self.open.is_some_and(|(_, last)| !live || now.saturating_duration_since(last) >= STAYS)
    }

    /// Closes it and saves what was changed.
    pub fn close(&mut self) {
        self.open = None;
        if std::mem::take(&mut self.changed) {
            picture::save_camera(self.picture);
        }
    }

    /// What it shows: the name and the percentage.
    pub fn shown(&self) -> Option<(&'static str, i8)> {
        self.open.map(|(at, _)| self.picture.camera(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_knob_sets_the_camera_while_reversing() {
        // (nothing is saved here: `picture`'s file is the checks' matter)
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut bar = Bar::default();
        let mut push = |bar: &mut Bar, key: &str, at| {
            let heard = bar.key(key, Some(key), true, true, true, t + s(at));
            assert_eq!(bar.key(key, Some(key), false, true, true, t + s(at)), Heard::Nothing, "its release");
            heard
        };
        assert_eq!((push(&mut bar, "Right", 0), bar.shown()), (Heard::Turn, None), "a turn alone");
        assert_eq!((push(&mut bar, "Back", 0), bar.shown()), (Heard::Back, None));
        assert_eq!(push(&mut bar, "Home", 0), Heard::Nothing, "never the page's below, nor the phone's");
        assert_eq!((push(&mut bar, "Enter", 1), bar.shown()), (Heard::Bar, Some(("Brightness", 0))));
        assert!(matches!(push(&mut bar, "Right", 2), Heard::Picture(_)));
        assert!(matches!(push(&mut bar, "Right", 3), Heard::Picture(_)));
        assert_eq!(bar.shown(), Some(("Brightness", 10)));
        for _ in 0..30 {
            push(&mut bar, "Left", 4);
        }
        assert_eq!((push(&mut bar, "Left", 5), bar.shown()), (Heard::Nothing, Some(("Brightness", -50))), "the end");
        for name in ["Contrast", "Saturation"] {
            push(&mut bar, "Enter", 6);
            assert_eq!(bar.shown().map(|b| b.0), Some(name));
        }
        assert!(!bar.is_due(true, t + s(9)) && bar.is_due(true, t + s(10)) && bar.is_due(false, t + s(7)));
        assert!(bar.changed);
    }

    #[test]
    fn a_push_after_the_last_closes_it() {
        let t = Instant::now();
        let mut bar = Bar::default();
        let mut names = Vec::new();
        for _ in 0..5 {
            assert_eq!(bar.key("Push", Some("Enter"), true, true, true, t), Heard::Bar);
            names.push(bar.shown().map(|b| b.0));
        }
        assert_eq!(names, [Some("Brightness"), Some("Contrast"), Some("Saturation"), None, Some("Brightness")]);
    }

    #[test]
    fn keys_of_before_and_after_reverse_are_whole() {
        let t = Instant::now();
        let mut bar = Bar::default();
        let mut key = |name: &str, ui: Option<&str>, pressed, reversing, live| bar.key(name, ui, pressed, reversing, live, t);
        assert_eq!(key("Push", Some("Enter"), true, false, false), Heard::Pass);
        assert_eq!(key("Push", Some("Enter"), false, true, true), Heard::Pass, "its press went to the page");
        assert_eq!(key("Push", Some("Enter"), true, true, false), Heard::Nothing, "no camera picture");
        assert_eq!(key("Push", Some("Enter"), false, false, false), Heard::Nothing, "let go after reverse");
        assert_eq!(key("Voice", None, true, true, true), Heard::Pass, "the wheel's stay");
        assert_eq!(key("Voice", None, false, true, true), Heard::Pass);
    }
}
