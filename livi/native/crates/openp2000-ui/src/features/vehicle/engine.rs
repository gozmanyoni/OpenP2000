// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Two of the car's messages (`bmw.rs`) that nothing on the screen uses yet:
//! they are written to the log, for a boost figure from what the engine burns
//! and for telling cars apart (test build).
//!
//! * `1D0`, every 0.1 s: a count of the fuel injected, in microlitres, and the
//!   air pressure outside. Fuel a turn, with the size of the engine, is how full
//!   its cylinders are: a recorded M3 gives about 22 % at a warm idle. Nobody has
//!   checked it at full throttle, so that is what is logged ([`FULL`]), a line a
//!   second and [`LINES`] at most. It is asked for only then ([`Engine::wants`]).
//! * `388`, the car's type: model, body, cylinders, fuel, size. Logged when it
//!   comes or changes. (The chassis number is `380`, which is not asked for.)
//!
//! The layouts are those published by superwofy/E9X-M-CAN-Integration-Module.

use std::time::{Duration, Instant};

use crate::cardata::Message;

/// Pedal, %.
const FULL: f32 = 78.0;
const LINES: u32 = 300;
/// The fuel is asked for this long after the pedal was last down: a gear change.
const HOLD: Duration = Duration::from_secs(3);
/// The message's count of itself goes from 0 to 14.
const COUNT: u8 = 15;
/// Longer without the message, and either count may have gone round.
const GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Engine {
    /// The last `1D0`: when, its count, the fuel.
    last: Option<(Instant, u8, u16)>,
    /// Since the last line: tenths of a second, microlitres.
    burnt: (u32, u32),
    /// Engine speed, pedal, torque.
    now: Option<(f32, f32, f32)>,
    /// When the pedal was last down.
    down: Option<Instant>,
    lines: u32,
    kind: Option<[u8; 7]>,
}

impl Engine {
    /// Engine speed, pedal and torque, if all are known: what the engine does.
    pub fn runs(&mut self, now: Option<(f32, f32, f32)>, at: Instant) {
        self.now = now;
        if self.now.is_some_and(|n| n.1 >= FULL) {
            self.down = Some(at);
        }
    }

    /// Whether the fuel is to be asked for.
    pub fn wants(&self, at: Instant) -> bool {
        self.lines < LINES && self.down.is_some_and(|down| at.saturating_duration_since(down) < HOLD)
    }

    /// What to log of a message.
    pub fn hear(&mut self, m: &Message, at: Instant) -> Option<String> {
        let d = m.d;
        match (m.id, m.len) {
            (0x1d0, 6..) => self.fuel(d[2] % 16, u16::from_le_bytes([d[4], d[5]]), 598 + 2 * u32::from(d[3]), at),
            (0x388, 7..) => {
                let kind = [d[0], d[1], d[2], d[3], d[4], d[5], d[6]];
                (self.kind.replace(kind) != Some(kind)).then(|| told(kind))
            }
            _ => None,
        }
    }

    fn fuel(&mut self, count: u8, fuel: u16, hpa: u32, at: Instant) -> Option<String> {
        let before = self.last.replace((at, count, fuel));
        let (rpm, pedal, torque) = self.now.filter(|n| n.1 >= FULL).or_else(|| {
            self.burnt = (0, 0);
            None
        })?;
        let Some((_, c, f)) = before.filter(|b| at.saturating_duration_since(b.0) < GAP && b.1 < COUNT && count < COUNT) else {
            self.burnt = (0, 0);
            return None;
        };
        self.burnt.0 += u32::from((count + COUNT - c) % COUNT);
        self.burnt.1 += u32::from(fuel.wrapping_sub(f));
        if self.burnt.0 < 10 || self.lines == LINES {
            return None;
        }
        self.lines += 1;
        let (tenths, ul) = std::mem::take(&mut self.burnt);
        Some(format!("full throttle: {rpm} rpm, pedal {pedal:.0} %, {torque} Nm, {ul} ul of fuel in {tenths}/10 s, {hpa} hPa outside"))
    }
}

fn told(d: [u8; 7]) -> String {
    let model = match d[0] {
        4 => "E60",
        5 => "E61",
        8 => "E90",
        10 => "E81",
        11 => "E82",
        12 => "E87",
        13 => "E91",
        14 => "E92",
        15 => "E93",
        16 => "E70",
        17 => "E71",
        18 => "E88",
        22 => "E89",
        40 => "E84",
        _ => "another model",
    };
    let fuel = match d[3] & 15 {
        4 | 5 => "petrol",
        6 | 7 => "diesel",
        _ => "another fuel",
    };
    let side = match d[3] >> 4 {
        1 => "left",
        2 => "right",
        _ => "unknown",
    };
    format!("the car says: {model}, {} cylinders, {fuel}, {} cc, power class {}, {side}-hand drive ({d:02x?})", d[2] & 15, u32::from(d[6]) * 100, d[4] >> 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cardata::tests::message;

    fn burnt(count: u8, fuel: u16, at: Instant) -> Message {
        let [a, b] = fuel.to_le_bytes();
        message(0, 0x1d0, 0, &format!("786e{:02x}d3{a:02x}{b:02x}0d9c", 0x60 | count), at)
    }

    #[test]
    fn full_throttle_is_logged_once_a_second() {
        let (t, mut e) = (Instant::now(), Engine::default());
        let mut run = |pedal: f32, from: u32, gap: u64| -> Vec<String> {
            e.runs(Some((6000.0, pedal, 390.5)), t);
            (from..from + 40)
                .step_by(2) // (every second one is lost)
                .filter_map(|n| {
                    let at = t + Duration::from_millis(u64::from(n) * gap);
                    e.hear(&burnt((n % 15) as u8, (n * 3000) as u16, at), at)
                })
                .collect()
        };
        assert!(run(40.0, 0, 100).is_empty(), "not at part throttle");
        let lines = run(100.0, 40, 100);
        assert_eq!(lines.len(), 4);
        assert!(lines.iter().all(|l| l == "full throttle: 6000 rpm, pedal 100 %, 390.5 Nm, 30000 ul of fuel in 10/10 s, 1020 hPa outside"), "{lines:?}");
        assert!(run(100.0, 80, 900).is_empty(), "too far apart");
        assert!(e.wants(t) && e.wants(t + HOLD / 2) && !e.wants(t + HOLD) && !Engine::default().wants(t));
    }

    #[test]
    fn the_car_says_what_it_is_once() {
        let (t, mut e) = (Instant::now(), Engine::default());
        let kind = message(0, 0x388, 0, "08017825e4062800", t);
        let said = e.hear(&kind, t).unwrap();
        assert!(said.starts_with("the car says: E90, 8 cylinders, petrol, 4000 cc, power class 14, right-hand drive"), "{said}");
        assert_eq!(e.hear(&kind, t), None);
        for (id, hex) in [(0x31d, "00fe"), (0x1d0, "01"), (0x388, "0801")] {
            assert_eq!(e.hear(&message(0, id, 0, hex, t), t), None, "not ours, or not whole");
        }
    }
}
