// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The MCU listener's touch lines as pointer events for the UI.
//!
//! `{"signal":"touch","pressed":true,"x":N,"y":N}` for a finger down or
//! moved, `{"signal":"touch","pressed":false}` when it is lifted. The PCM 3.x
//! MCU sends each axis as an 8-bit panel value times 255, so raw values run
//! from 0 to 65025.
//!
//! NOT PROVEN: found by static analysis of the MCU firmware, not yet seen on
//! a unit. Which way the axes run and how far a finger reaches on the glass is
//! left to the matrix: the saved calibration (`calibrate`,
//! `settings::touch_panel`), else `--touch-matrix`.
//!
//! A finger held still for `HOLD` anywhere opens the calibration: the way in
//! when nothing on the screen can be hit any more.

use std::time::{Duration, Instant};

use livi_core_proto::config::TOUCH_IDENTITY;
use serde_json::Value;
use slint::LogicalPosition;
use slint::platform::{PointerEventButton, WindowEvent};

/// The largest raw value of an axis (255 steps of 255).
pub const RAW_MAX: f64 = 255.0 * 255.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// A finger on the glass, in raw values.
    Down { x: u16, y: u16 },
    Up,
}

/// A listener line as a touch, or `None` for any other or malformed line.
pub fn signal(line: &Value) -> Option<Signal> {
    if line["signal"] != "touch" {
        return None;
    }
    if !line["pressed"].as_bool()? {
        return Some(Signal::Up);
    }
    let axis = |name: &str| u16::try_from(line[name].as_u64()?).ok();
    Some(Signal::Down {
        x: axis("x")?,
        y: axis("y")?,
    })
}

/// How long a finger has to rest to open the calibration.
pub const HOLD: Duration = Duration::from_secs(10);
/// How far it may move meanwhile (a fraction of the raw range).
const REST: f64 = 0.06;

/// A raw value as a fraction of the raw range.
fn fraction(x: u16, y: u16) -> (f64, f64) {
    (f64::from(x) / RAW_MAX, f64::from(y) / RAW_MAX)
}

/// Follows one finger and says what the UI's window is to be told.
#[derive(Debug)]
pub struct Touch {
    matrix: [f64; 6],
    /// Without a saved calibration, and after a Reset.
    default: [f64; 6],
    size: (f32, f32),
    /// Where the finger is, while the UI has its press.
    at: Option<LogicalPosition>,
    /// A press the UI was not given: nothing until the finger is lifted.
    ignored: bool,
    /// A finger is on the glass, whoever is told of it.
    pressed: bool,
    /// The finger on the glass is the calibration's (`raw`).
    raw: bool,
    /// Since when it has rested, and where.
    rest: Option<(Instant, (f64, f64))>,
}

impl Touch {
    pub fn new(matrix: Option<[f64; 6]>, (width, height): (u32, u32)) -> Self {
        let default = matrix.unwrap_or(TOUCH_IDENTITY);
        Self {
            matrix: default,
            default,
            size: (width as f32, height as f32),
            at: None,
            ignored: false,
            pressed: false,
            raw: false,
            rest: None,
        }
    }

    /// The calibration to use; `None`: the default.
    pub fn set_matrix(&mut self, matrix: Option<[f64; 6]>) {
        self.matrix = matrix.unwrap_or(self.default);
    }

    /// Follows a resting finger; for every line, before `heard` or `raw`.
    pub fn watch(&mut self, signal: Signal, now: Instant) {
        let Signal::Down { x, y } = signal else {
            self.pressed = false;
            self.rest = None;
            return;
        };
        let at = fraction(x, y);
        let moved = |from: (f64, f64)| (at.0 - from.0).abs().max((at.1 - from.1).abs()) > REST;
        // Only from its landing on: once it has opened the calibration, or
        // the calibration has it, it does not count again until it is lifted.
        if !self.pressed || self.rest.is_some_and(|(_, from)| moved(from)) {
            self.rest = Some((now, at));
        }
        self.pressed = true;
    }

    /// The time until a resting finger opens the calibration.
    pub fn hold_left(&self, now: Instant) -> Option<Duration> {
        self.rest.map(|(since, _)| (since + HOLD).saturating_duration_since(now))
    }

    /// Whether the finger has rested long enough; true once per touch.
    pub fn held(&mut self, now: Instant) -> bool {
        let held = self.hold_left(now) == Some(Duration::ZERO);
        if held {
            self.rest = None;
        }
        held
    }

    /// Takes the finger away from the UI without a click; what is left of
    /// this touch is for nobody.
    pub fn cancel(&mut self) -> Vec<WindowEvent> {
        if self.at.take().is_none() {
            return Vec::new();
        }
        self.ignored = true;
        vec![WindowEvent::PointerExited]
    }

    /// The finger for the calibration, without the matrix: where it is, or
    /// `Some(None)` when it is lifted; `None` for a touch that is not for it.
    pub fn raw(&mut self, signal: Signal, covered: bool) -> Option<Option<(f64, f64)>> {
        self.rest = None;
        match signal {
            Signal::Down { x, y } => {
                self.ignored |= covered && !self.raw;
                self.raw = !self.ignored;
                self.raw.then(|| Some(fraction(x, y)))
            }
            Signal::Up => {
                self.ignored = false;
                std::mem::take(&mut self.raw).then_some(None)
            }
        }
    }

    fn position(&self, x: u16, y: u16) -> LogicalPosition {
        let (x, y) = fraction(x, y);
        let [a, b, c, d, e, f] = self.matrix;
        // Inside the last pixel: an edge touch still hits what is there.
        let place = |v: f64, size: f32| (v as f32 * size).clamp(0.0, size - 1.0);
        LogicalPosition::new(
            place(a * x + b * y + c, self.size.0),
            place(d * x + e * y + f, self.size.1),
        )
    }

    /// The window events for one touch line. `covered`: the reverse view is
    /// over the UI, so a new press is not for the page under it. A press the
    /// UI already has still moves and ends, to stay paired.
    pub fn heard(&mut self, signal: Signal, covered: bool) -> Vec<WindowEvent> {
        let button = PointerEventButton::Left;
        match signal {
            Signal::Down { x, y } => {
                let position = self.position(x, y);
                if self.at.is_some() {
                    self.at = Some(position);
                    return vec![WindowEvent::PointerMoved { position }];
                }
                // (the calibration closed with the finger still down: nothing
                // under it gets that touch)
                self.ignored |= covered || self.raw;
                if self.ignored {
                    return Vec::new();
                }
                self.at = Some(position);
                vec![WindowEvent::PointerPressed { position, button }]
            }
            Signal::Up => {
                self.ignored = false;
                self.raw = false;
                match self.at.take() {
                    // A lifted finger points at nothing: no hover stays behind.
                    Some(position) => vec![
                        WindowEvent::PointerReleased { position, button },
                        WindowEvent::PointerExited,
                    ],
                    None => Vec::new(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MAX: u16 = RAW_MAX as u16;

    fn down(x: u16, y: u16) -> Signal {
        Signal::Down { x, y }
    }

    fn pcm30() -> Touch {
        Touch::new(None, (400, 240))
    }

    #[test]
    fn listener_lines_are_read_and_others_are_not() {
        let line = json!({"signal":"touch","pressed":true,"x":32640,"y":65025});
        assert_eq!(signal(&line), Some(down(32640, 65025)));
        assert_eq!(signal(&json!({"signal":"touch","pressed":false})), Some(Signal::Up));
        for other in [
            json!({"signal":"reverse","on":true}),
            json!({"key":"Right","pressed":true}),
            json!({"signal":"touch"}),
            json!({"signal":"touch","pressed":true,"x":1}),
            json!({"signal":"touch","pressed":true,"x":-1,"y":1}),
            json!({"signal":"touch","pressed":true,"x":65536,"y":1}),
        ] {
            assert_eq!(signal(&other), None, "{other}");
        }
    }

    #[test]
    fn a_touch_is_one_press_its_moves_and_one_release() {
        let mut t = pcm30();
        let centre = LogicalPosition::new(200.0, 120.0);
        let button = PointerEventButton::Left;
        let events = t.heard(Signal::Down { x: MAX / 2 + 1, y: MAX / 2 + 1 }, false);
        let [WindowEvent::PointerPressed { position, .. }] = events[..] else {
            panic!("{events:?}")
        };
        assert!((position.x - centre.x).abs() < 0.1 && (position.y - centre.y).abs() < 0.1);
        let corner = LogicalPosition::new(399.0, 239.0);
        assert_eq!(
            t.heard(down(MAX, MAX), false),
            [WindowEvent::PointerMoved { position: corner }]
        );
        assert_eq!(
            t.heard(Signal::Up, false),
            [
                WindowEvent::PointerReleased { position: corner, button },
                WindowEvent::PointerExited
            ]
        );
        assert!(t.heard(Signal::Up, false).is_empty());
    }

    #[test]
    fn a_press_on_the_reverse_view_never_reaches_the_page_under_it() {
        let mut t = pcm30();
        assert!(t.heard(down(1, 1), true).is_empty());
        // Reverse ends with the finger still down: not a press either.
        assert!(t.heard(down(2, 2), false).is_empty());
        assert!(t.heard(Signal::Up, false).is_empty());
        assert_eq!(t.heard(down(1, 1), false).len(), 1);
        // Reverse begins with the finger down: the press still ends.
        assert_eq!(t.heard(Signal::Up, true).len(), 2);
    }

    #[test]
    fn a_matrix_turns_the_axes() {
        let pressed = |t: &mut Touch| {
            let events = t.heard(down(MAX, MAX), false);
            t.heard(Signal::Up, false);
            match events[..] {
                [WindowEvent::PointerPressed { position, .. }] => (position.x, position.y),
                _ => panic!("{events:?}"),
            }
        };
        // Both axes the other way round.
        let mut t = Touch::new(Some([-1.0, 0.0, 1.0, 0.0, -1.0, 1.0]), (400, 240));
        assert_eq!(pressed(&mut t), (0.0, 0.0));
        // A saved calibration instead, and the default again.
        t.set_matrix(Some([1.0, 0.0, 0.0, 0.0, -1.0, 1.0]));
        assert_eq!(pressed(&mut t), (399.0, 0.0));
        t.set_matrix(None);
        assert_eq!(pressed(&mut t), (0.0, 0.0));
    }

    #[test]
    fn a_resting_finger_counts_once_and_a_moving_one_never() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut t = pcm30();
        assert_eq!(t.hold_left(start), None);
        t.watch(down(20000, 20000), start);
        // The panel's last bit flickers.
        t.watch(down(20255, 19745), at(5));
        assert_eq!(t.hold_left(at(6)), Some(Duration::from_secs(4)));
        assert!(!t.held(at(9)) && t.held(at(10)));
        t.watch(down(20000, 20000), at(11));
        assert!(!t.held(at(40)), "not again before it is lifted");
        t.watch(Signal::Up, at(40));
        // A list drawn along: the time starts anew with every bit of the way.
        for s in 0..30 {
            t.watch(down(1000 + s * 2000, 20000), at(50 + u64::from(s) * 3));
            assert!(!t.held(at(50 + u64::from(s) * 3)));
        }
        t.watch(Signal::Up, at(150));
        assert!(!t.held(at(200)));
    }

    #[test]
    fn the_calibration_gets_the_finger_raw_and_the_page_nothing_of_it() {
        let mut t = Touch::new(Some([0.0; 6]), (400, 240));
        // The finger that opened it: taken from the page, not a cross.
        t.heard(down(1, 1), false);
        assert_eq!(t.cancel(), [WindowEvent::PointerExited]);
        assert!(t.cancel().is_empty());
        assert_eq!(t.raw(down(1, 1), false), None);
        assert_eq!(t.raw(Signal::Up, false), None);
        // The next one, whatever the matrix.
        assert_eq!(t.raw(down(MAX, 0), false), Some(Some((1.0, 0.0))));
        // Reverse begins: it still ends here.
        assert_eq!(t.raw(down(MAX, 0), true), Some(Some((1.0, 0.0))));
        assert_eq!(t.raw(Signal::Up, true), Some(None));
        assert_eq!(t.raw(down(1, 1), true), None, "under the reverse view");
        assert_eq!(t.raw(Signal::Up, false), None);
        // Closed with the finger down: the page under it gets no press.
        t.raw(down(1, 1), false);
        assert!(t.heard(down(1, 1), false).is_empty());
        assert!(t.heard(Signal::Up, false).is_empty());
        assert_eq!(t.heard(down(1, 1), false).len(), 1);
    }
}
