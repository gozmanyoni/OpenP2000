// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the messages of a Porsche with PCM 3.0 mean (997.2, PDK), for the small
//! panel's Car page (`ui/car.slint`) and its clock. See `cardata.rs` for how they
//! get here; nothing is ever sent to the car. None of it goes to the phone.
//!
//! The bus is the one the PCM is on. Found on a 997.2 Carrera 4S:
//!
//! * `311` the engine: byte 5 oil temperature + 60, byte 6 oil pressure in 0.04 bar.
//!   The layout of the drive bus's `441`, checked against the car's gauge;
//! * `301` the clock: bytes 4 to 6 hours, minutes, seconds. No date;
//! * `211` byte 6 the selector lever, bytes 4 and 5 a voltage: its upper twelve bits
//!   in 0.01 V. 7x is P and 8x R; N, D and the gear in the lower half are assumed;
//! * `372` byte 2, the coolant with the older 997's scale: a guess, and said to be one.
//!
//! The fuel in the tank is not found yet.

use std::time::{Duration, Instant};

use serde_json::Value;

use super::cardata::{Entry, FORMAT, Message, Timed, at, of_car};

/// What the MCU calls itself.
pub const PLATFORM: &str = "porsche-pcm30";

/// The MCU says that it passes on this car's messages, in the format known here.
pub fn speaks(line: &Value) -> bool {
    line["signal"] == "mcu" && line["format"] == FORMAT && line["platform"] == PLATFORM
}

/// How long a value is good, in s: the MCU says each again within 5 s.
const LIFE: u64 = 10;
/// Below it the oil is called cold, °C.
const COLD: f32 = 80.0;
/// From here on its bar is red.
const HOT: f32 = 120.0;
const NONE: &str = "–";
const DAY: u64 = 86_400;

/// The messages it needs, and how often at most, in 0.1 s.
pub fn list() -> Vec<Entry> {
    vec![of_car(0x311, 10), of_car(0x211, 5), of_car(0x301, 50), of_car(0x372, 20)]
}

#[derive(Default)]
pub struct Porsche {
    oil: Option<Timed<f32>>,
    pressure: Option<Timed<f32>>,
    coolant: Option<Timed<f32>>,
    battery: Option<Timed<f32>>,
    lever: Option<Timed<u8>>,
    /// Seconds of the day, and when that was.
    clock: Option<(u64, Instant)>,
}

/// A row with a bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub label: &'static str,
    /// Beside the label, or empty.
    pub note: &'static str,
    pub value: String,
    /// 0 to 1.
    pub level: f32,
    pub hot: bool,
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub bars: [Bar; 3],
    /// Label and value.
    pub values: [(&'static str, String); 3],
}

impl Porsche {
    pub fn hear(&mut self, m: &Message) {
        let d = m.d;
        match (m.bus, m.id, m.len) {
            // (FF: no value)
            (0, 0x311, 8) => {
                self.oil = m.good(f32::from(d[5]) - 60.0, LIFE).filter(|_| d[5] != 0xff);
                self.pressure = m.good(f32::from(d[6]) * 0.04, LIFE).filter(|_| d[6] != 0xff);
            }
            (0, 0x211, 8) => {
                let raw = u16::from_be_bytes([d[4], d[5]]) >> 4;
                self.battery = m.good(f32::from(raw) / 100.0, LIFE).filter(|_| raw != 0xfff);
                self.lever = m.good(d[6], LIFE);
            }
            (0, 0x372, 8) => self.coolant = m.good(f32::from(d[2]) * 0.75 - 48.0, LIFE).filter(|_| d[2] != 0xff),
            (0, 0x301, 8) if d[4] < 24 && d[5] < 60 && d[6] < 60 => {
                self.clock = Some((u64::from(d[4]) * 3600 + u64::from(d[5]) * 60 + u64::from(d[6]), m.sent));
            }
            _ => {}
        }
    }

    /// The car's time, "HH:MM", once it has said it; it goes on by itself.
    pub fn clock(&self, now: Instant) -> Option<String> {
        let of_day = self.of_day(now)?.as_secs() % DAY;
        Some(format!("{:02}:{:02}", of_day / 3600, of_day / 60 % 60))
    }

    /// Until the car's next minute, and a little more.
    pub fn next_minute(&self, now: Instant) -> Option<Duration> {
        let into = self.of_day(now)?.as_millis() as u64 % 60_000;
        Some(Duration::from_millis(60_000 - into + 20))
    }

    fn of_day(&self, now: Instant) -> Option<Duration> {
        self.clock.map(|(seconds, then)| Duration::from_secs(seconds) + now.saturating_duration_since(then))
    }

    pub fn page(&self, now: Instant) -> Page {
        let bar = |label, value: Option<f32>, unit: &str, places: usize, full: f32| {
            let shown = value.map(|v| format!("{v:.places$}")).map(|v| if v == "-0" { "0".into() } else { v });
            Bar {
                label,
                // (as exact as the number beside it: no frame for less)
                level: shown.as_deref().and_then(|v| v.parse::<f32>().ok()).map_or(0.0, |v| (v / full).clamp(0.0, 1.0)),
                value: shown.map_or(NONE.into(), |v| format!("{v} {unit}")),
                ..Bar::default()
            }
        };
        let oil = at(self.oil, now);
        let coolant = at(self.coolant, now);
        Page {
            bars: [
                Bar {
                    note: if oil.is_some_and(|c| c < COLD) { "Cold" } else { "" },
                    hot: oil.is_some_and(|c| c >= HOT),
                    ..bar("Oil temperature", oil, "°C", 0, 150.0)
                },
                bar("Oil pressure", at(self.pressure, now), "bar", 1, 5.0),
                Bar { note: if coolant.is_some() { "Guess" } else { "" }, ..bar("Coolant", coolant, "°C", 0, 130.0) },
            ],
            values: [
                ("Gear", at(self.lever, now).map_or(NONE.into(), gear)),
                ("Fuel", NONE.into()),
                ("Battery", at(self.battery, now).map_or(NONE.into(), |v| format!("{v:.1} V"))),
            ],
        }
    }
}

/// The lever's byte; one not known as it is, so that it can be read off.
fn gear(lever: u8) -> String {
    match (lever >> 4, lever & 15) {
        (7, _) => "P".into(),
        (8, _) => "R".into(),
        (9, _) => "N".into(),
        (0xa, 0) => "D".into(),
        (0xa, n @ 1..=7) => format!("D{n}"),
        _ => format!("x{lever:02X}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cardata::tests::message;
    use serde_json::json;

    fn car(lines: &[(u32, &str)], now: Instant) -> Porsche {
        let mut car = Porsche::default();
        lines.iter().for_each(|(id, hex)| car.hear(&message(0, *id, 0, hex, now)));
        car
    }

    #[test]
    fn the_recorded_start_of_a_car() {
        let t = Instant::now() + Duration::from_secs(1000);
        let page = car(&[(0x311, "00 80 71 80 00 49 37 28"), (0x211, "bc 10 80 00 5c 50 70 00"), (0x372, "00 00 59 77 00 00 00 00")], t).page(t);
        let said: Vec<_> = page.bars.iter().map(|b| (b.label, b.note, b.value.as_str(), b.hot)).collect();
        assert_eq!(said, [("Oil temperature", "Cold", "13 °C", false), ("Oil pressure", "", "2.2 bar", false), ("Coolant", "Guess", "19 °C", false)]);
        assert_eq!(page.values, [("Gear", "P".into()), ("Fuel", "–".into()), ("Battery", "14.8 V".into())]);
        assert!((page.bars[1].level - 0.44).abs() < 0.001);
    }

    #[test]
    fn nothing_heard_or_too_old_is_a_dash() {
        let t = Instant::now() + Duration::from_secs(1000);
        let none = Porsche::default().page(t);
        assert!(none.bars.iter().all(|b| b.value == "–" && b.note.is_empty() && b.level == 0.0 && !b.hot));
        let car = car(&[(0x311, "00 80 71 80 00 49 37 28"), (0x211, "bc 10 80 00 5c 50 70 00"), (0x372, "00 00 59 77 00 00 00 00")], t);
        assert_ne!(car.page(t + Duration::from_secs(LIFE - 1)), none);
        assert_eq!(car.page(t + Duration::from_secs(LIFE)), none);
    }

    #[test]
    fn a_message_that_is_not_the_cars_or_not_whole_says_nothing() {
        let t = Instant::now() + Duration::from_secs(1000);
        let mut car = Porsche::default();
        car.hear(&message(1, 0x311, 0, "00 80 71 80 00 49 37 28", t));
        car.hear(&message(0, 0x311, 0, "00 80 71 80 00 49", t));
        car.hear(&message(0, 0x311, 0, "00 80 71 80 00 ff ff 28", t));
        car.hear(&message(0, 0x301, 0, "96 03 00 00 18 00 00 00", t));
        assert_eq!((car.page(t), car.clock(t)), (Porsche::default().page(t), None));
    }

    #[test]
    fn warm_and_hot_oil_and_a_bar_that_ends() {
        let t = Instant::now() + Duration::from_secs(1000);
        let oil = |c: u8| car(&[(0x311, &format!("00 80 00 00 00 {:02x} fe 28", c + 60))], t).page(t).bars;
        assert_eq!([79, 80, 119, 120].map(|c| (oil(c)[0].note, oil(c)[0].hot)), [("Cold", false), ("", false), ("", false), ("", true)]);
        assert_eq!((oil(170)[0].level, oil(90)[1].level), (1.0, 1.0));
    }

    #[test]
    fn only_this_cars_mcu_speaks() {
        let line = |format: u8, platform: &str| json!({"signal": "mcu", "format": format, "minor": 0, "build": 2, "slots": 9, "platform": platform});
        assert!(speaks(&line(2, "porsche-pcm30")));
        assert!(!speaks(&line(2, "porsche-pcm31")) && !speaks(&line(3, "porsche-pcm30")) && !speaks(&line(2, "bmw-cic")));
        assert!(list().len() <= 9, "the MCU's places");
    }

    #[test]
    fn the_lever() {
        let said = [0x70, 0x80, 0x90, 0xa0, 0xa3, 0xa9, 0xb1].map(gear);
        assert_eq!(said, ["P", "R", "N", "D", "D3", "xA9", "xB1"]);
    }

    #[test]
    fn the_clock_goes_on_by_itself() {
        let t = Instant::now() + Duration::from_secs(1000);
        let car = car(&[(0x301, "96 03 00 00 17 3b 0a 00")], t);
        assert_eq!(car.clock(t).as_deref(), Some("23:59"));
        assert_eq!(car.next_minute(t), Some(Duration::from_millis(50_020)));
        assert_eq!(car.clock(t + Duration::from_secs(50)).as_deref(), Some("00:00"));
        assert_eq!(Porsche::default().next_minute(t), None);
    }
}
