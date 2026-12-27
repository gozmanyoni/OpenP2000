// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Two of the car's messages (`relay.rs`) that nothing on the screen uses yet:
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

use serde_json::Value;

/// Pedal, of 254.
const FULL: u64 = 200;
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
    now: Option<(u64, u64, f64)>,
    /// When the pedal was last down.
    down: Option<Instant>,
    lines: u32,
    kind: Option<[u8; 7]>,
}

impl Engine {
    /// A line of car data: what the engine did meanwhile.
    pub fn car(&mut self, line: &Value, at: Instant) {
        self.now = match (line["rpm"].as_u64(), line["pedal"].as_u64(), line["torque"].as_f64()) {
            (Some(rpm), Some(pedal), Some(torque)) => Some((rpm, pedal, torque)),
            _ => None,
        };
        if self.now.is_some_and(|n| n.1 >= FULL) {
            self.down = Some(at);
        }
    }

    /// Whether the fuel is to be asked for.
    pub fn wants(&self, at: Instant) -> bool {
        self.lines < LINES && self.down.is_some_and(|down| at.saturating_duration_since(down) < HOLD)
    }

    /// Whether the line is one of the two messages, and what to log.
    pub fn hear(&mut self, line: &Value, at: Instant) -> Option<Option<String>> {
        if line["signal"] != "can" || line["cic"] == true {
            return None;
        }
        let d = |i: usize| line["d"][i].as_u64().and_then(|v| u8::try_from(v).ok());
        match line["id"].as_u64() {
            Some(0x1d0) => Some(self.fuel(d(2)? % 16, u16::from_le_bytes([d(4)?, d(5)?]), 598 + 2 * u32::from(d(3)?), at)),
            Some(0x388) => {
                let kind = [d(0)?, d(1)?, d(2)?, d(3)?, d(4)?, d(5)?, d(6)?];
                Some((self.kind.replace(kind) != Some(kind)).then(|| told(kind)))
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
        Some(format!("full throttle: {rpm} rpm, pedal {pedal}/254, {torque} Nm, {ul} ul of fuel in {tenths}/10 s, {hpa} hPa outside"))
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
    use serde_json::json;

    fn message(count: u8, fuel: u16) -> Value {
        let [a, b] = fuel.to_le_bytes();
        json!({"signal": "can", "id": 0x1d0, "cic": false, "part": 0, "age": 0, "d": [120, 110, 0x60 | count, 211, a, b, 13, 0x9c]})
    }

    #[test]
    fn full_throttle_is_logged_once_a_second() {
        let (t, mut e) = (Instant::now(), Engine::default());
        let mut run = |pedal: u64, from: u32, gap: u64| -> Vec<String> {
            e.car(&json!({"signal": "car", "rpm": 6000, "pedal": pedal, "torque": 390.5}), t);
            (from..from + 40)
                .step_by(2) // (every second one is lost)
                .filter_map(|n| e.hear(&message((n % 15) as u8, (n * 3000) as u16), t + Duration::from_millis(u64::from(n) * gap)).unwrap())
                .collect()
        };
        assert!(run(40, 0, 100).is_empty(), "not at part throttle");
        let lines = run(254, 40, 100);
        assert_eq!(lines.len(), 4);
        assert!(lines.iter().all(|l| l == "full throttle: 6000 rpm, pedal 254/254, 390.5 Nm, 30000 ul of fuel in 10/10 s, 1020 hPa outside"), "{lines:?}");
        assert!(run(254, 80, 900).is_empty(), "too far apart");
        assert!(e.wants(t) && e.wants(t + HOLD / 2) && !e.wants(t + HOLD) && !Engine::default().wants(t));
    }

    #[test]
    fn the_car_says_what_it_is_once() {
        let (t, mut e) = (Instant::now(), Engine::default());
        let line = json!({"signal": "can", "id": 0x388, "cic": false, "part": 0, "age": 1, "d": [8, 1, 0x78, 0x25, 0xe4, 6, 40, 0]});
        let said = e.hear(&line, t).unwrap().unwrap();
        assert!(said.starts_with("the car says: E90, 8 cylinders, petrol, 4000 cc, power class 14, right-hand drive"), "{said}");
        assert_eq!(e.hear(&line, t), Some(None));
        for other in [json!({"signal": "can", "id": 0x31d, "cic": false, "d": [0, 254, 0, 0, 0, 0, 0, 0]}), json!({"signal": "car"}), json!({"signal": "can", "id": 0x1d0, "d": [1]})] {
            assert_eq!(e.hear(&other, t), None, "not ours, or not whole");
        }
    }
}
