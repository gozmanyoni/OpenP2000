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
//! left to the matrix (`--touch-matrix`), in the form LIVI's own touch
//! calibration computes (`settings::custom::touch::solve`).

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

/// `a,b,c,d,e,f`: screen x = a*x + b*y + c and y = d*x + e*y + f, all as
/// fractions (0 to 1) of the raw range and of the screen.
pub fn parse_matrix(text: &str) -> Option<[f64; 6]> {
    let values: Vec<f64> = text
        .split(',')
        .map(|v| v.trim().parse().ok().filter(|v: &f64| v.is_finite()))
        .collect::<Option<_>>()?;
    values.try_into().ok()
}

/// Follows one finger and says what the UI's window is to be told.
#[derive(Debug)]
pub struct Touch {
    matrix: [f64; 6],
    size: (f32, f32),
    /// Where the finger is, while the UI has its press.
    at: Option<LogicalPosition>,
    /// A press the UI was not given: nothing until the finger is lifted.
    ignored: bool,
}

impl Touch {
    pub fn new(matrix: Option<[f64; 6]>, (width, height): (u32, u32)) -> Self {
        Self {
            matrix: matrix.unwrap_or(TOUCH_IDENTITY),
            size: (width as f32, height as f32),
            at: None,
            ignored: false,
        }
    }

    fn position(&self, x: u16, y: u16) -> LogicalPosition {
        let (x, y) = (f64::from(x) / RAW_MAX, f64::from(y) / RAW_MAX);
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
                self.ignored |= covered;
                if self.ignored {
                    return Vec::new();
                }
                self.at = Some(position);
                vec![WindowEvent::PointerPressed { position, button }]
            }
            Signal::Up => {
                self.ignored = false;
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
        assert_eq!(parse_matrix("1,0,0,0,1,0"), Some(TOUCH_IDENTITY));
        for bad in ["", "1,0,0,0,1", "1,0,0,0,1,0,0", "1,0,x,0,1,0", "1,0,NaN,0,1,0"] {
            assert_eq!(parse_matrix(bad), None, "{bad}");
        }
        // Both axes the other way round.
        let mut t = Touch::new(parse_matrix("-1,0,1,0,-1,1"), (400, 240));
        assert_eq!(
            t.heard(down(MAX, MAX), false),
            [WindowEvent::PointerPressed {
                position: LogicalPosition::new(0.0, 0.0),
                button: PointerEventButton::Left
            }]
        );
    }
}
