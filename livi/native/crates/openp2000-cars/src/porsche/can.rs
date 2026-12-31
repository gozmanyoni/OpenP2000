// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the messages of a Porsche with PCM 3.0 mean (997.2, PDK). See `decoder.rs` for how
//! they get here; nothing is ever sent to the car. None of it goes to the phone.
//!
//! The bus is the one the PCM is on. Found on a 997.2 with PDK:
//!
//! * `311` the engine: byte 5 oil temperature + 60, byte 6 oil pressure in 0.04 bar.
//!   The layout of the drive bus's `441`, checked against the car's gauge;
//! * `301` the clock: bytes 4 to 6 hours, minutes, seconds. No date;
//! * `211` byte 6 the selector lever, bytes 4 and 5 a voltage: its upper twelve bits
//!   in 0.01 V. 7x is P and 8x R; N, D and the gear in the lower half are assumed;
//! * `512` the steering wheel: byte 0 its buttons, a bit each. Bytes 1 and 2 are its knobs,
//!   as numbers; the MCU makes the right one the PCM's own knob, and Back the PCM's Back;
//! * `372` byte 2, the coolant with the older 997's scale: a guess, and said to be one.
//!
//! The fuel in the tank is not found yet.

use std::time::Instant;

use crate::decoder::{Button, CarClock, Decoder, Entry, For, GAUGES, Gauge, GaugePage, Gear, Holds, Message, News, Offers, Readings, of_car};

/// What the MCU calls itself.
pub const PLATFORM: &str = "porsche-pcm30";

/// How long a value is good, in s: the MCU says each again within 5 s.
const LIFE: u64 = 10;

const OFFERS: Offers = Offers {
    pages: &[
        GaugePage { main: Gauge::Oil, others: &[Gauge::OilPressure, Gauge::Coolant, Gauge::Gear] },
        GaugePage { main: Gauge::OilPressure, others: &[Gauge::Oil, Gauge::Battery, Gauge::Gear] },
    ],
    guesses: &[Gauge::Coolant],
    oil: Some((80.0, 120.0)),
    buttons: true,
    radio_hears: true,
    ..GAUGES
};

const WHEEL: u32 = 0x512;

/// The steering wheel's buttons with a name.
pub fn button_name(button: Button) -> Option<String> {
    let name = match (button.id, button.byte, button.bit) {
        // (a diamond is on it; the driver gives it a function in the PCM)
        (WHEEL, 0, 0x01) => "Programmable button",
        (WHEEL, 0, 0x02) => "Accept call",
        (WHEEL, 0, 0x08) => "End call",
        _ => return None,
    };
    Some(name.into())
}

#[derive(Default)]
pub struct Porsche {
    readings: Readings,
    clock: Option<CarClock>,
}

impl Decoder for Porsche {
    fn offers(&self) -> &'static Offers {
        &OFFERS
    }

    fn list(&self, for_: For, _now: Instant) -> Vec<Entry> {
        let mut list = vec![of_car(0x311, 10), of_car(0x211, 5), of_car(0x301, 50), of_car(0x372, 20)];
        if for_.buttons != Holds::None {
            list.push(of_car(WHEEL, 1));
        }
        list
    }

    fn wheel(&self) -> &'static [u32] {
        &[WHEEL]
    }

    fn button_bits(&self, holds: Holds) -> &'static [Button] {
        // (not 04, Back: it goes back here as well)
        const ALL: &[Button] = &[Button { id: WHEEL, byte: 0, bit: 0x0b }];
        if holds == Holds::None { &[] } else { ALL }
    }

    fn hear(&mut self, m: &Message, _now: Instant) -> News {
        let (d, r) = (m.d, &mut self.readings);
        match (m.bus, m.id, m.len) {
            // (FF: no value)
            (0, 0x311, 8) => {
                r.oil = m.good(f32::from(d[5]) - 60.0, LIFE).filter(|_| d[5] != 0xff);
                r.pressure = m.good(f32::from(d[6]) * 0.04, LIFE).filter(|_| d[6] != 0xff);
            }
            (0, 0x211, 8) => {
                let raw = u16::from_be_bytes([d[4], d[5]]) >> 4;
                r.battery = m.good(f32::from(raw) / 100.0, LIFE).filter(|_| raw != 0xfff);
                r.gear = m.good(gear(d[6]), LIFE);
            }
            (0, 0x372, 8) => r.coolant = m.good(f32::from(d[2]) * 0.75 - 48.0, LIFE).filter(|_| d[2] != 0xff),
            (0, 0x301, 8) if d[4] < 24 && d[5] < 60 && d[6] < 60 => {
                self.clock = Some(CarClock::new(u64::from(d[4]) * 3600 + u64::from(d[5]) * 60 + u64::from(d[6]), m.sent));
            }
            _ => return News::Nothing,
        }
        News::Gauges
    }

    fn readings(&self) -> Readings {
        self.readings
    }

    fn clock(&self) -> Option<CarClock> {
        self.clock
    }
}

fn gear(lever: u8) -> Gear {
    match (lever >> 4, lever & 15) {
        (7, _) => Gear::Park,
        (8, _) => Gear::Reverse,
        (9, _) => Gear::Neutral,
        (0xa, 0) => Gear::Drive(None),
        (0xa, n @ 1..=7) => Gear::Drive(Some(n)),
        _ => Gear::Other(lever),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::at;
    use crate::testing::message;
    use std::time::Duration;

    const START: [(u32, &str); 3] = [(0x311, "00 80 71 80 00 49 37 28"), (0x211, "bc 10 80 00 5c 50 70 00"), (0x372, "00 00 59 77 00 00 00 00")];

    fn car(lines: &[(u32, &str)], now: Instant) -> Porsche {
        let mut car = Porsche::default();
        lines.iter().for_each(|(id, hex)| assert_eq!(car.hear(&message(0, *id, 0, hex, now), now), News::Gauges));
        car
    }

    /// Oil temperature and pressure, coolant, battery, lever.
    fn said(car: &Porsche, now: Instant) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>, Option<String>) {
        let r = car.readings();
        let short = |v| at(v, now).map(|v: f32| (v * 100.0).round() / 100.0);
        (short(r.oil), short(r.pressure), short(r.coolant), short(r.battery), at(r.gear, now).map(|g| g.to_string()))
    }

    #[test]
    fn the_recorded_start_of_a_car() {
        let t = Instant::now() + Duration::from_secs(1000);
        assert_eq!(said(&car(&START, t), t), (Some(13.0), Some(2.2), Some(18.75), Some(14.77), Some("P".into())));
    }

    #[test]
    fn nothing_heard_or_too_old_is_not_known() {
        let t = Instant::now() + Duration::from_secs(1000);
        let car = car(&START, t);
        assert!(said(&car, t + Duration::from_secs(LIFE - 1)).0.is_some());
        assert_eq!(said(&car, t + Duration::from_secs(LIFE)), (None, None, None, None, None));
        assert_eq!(Porsche::default().readings(), Readings::default());
    }

    #[test]
    fn a_message_that_is_not_the_cars_or_not_whole_says_nothing() {
        let t = Instant::now() + Duration::from_secs(1000);
        let mut car = Porsche::default();
        for (bus, id, hex) in [(1, 0x311, START[0].1), (0, 0x311, "00 80 71 80 00 49"), (0, 0x301, "96 03 00 00 18 00 00 00"), (0, 0x312, START[0].1)] {
            assert_eq!(car.hear(&message(bus, id, 0, hex, t), t), News::Nothing);
        }
        car.hear(&message(0, 0x311, 0, "00 80 71 80 00 ff ff 28", t), t);
        assert_eq!((car.readings(), car.clock()), (Readings::default(), None));
    }

    #[test]
    fn the_lever() {
        let said = [0x70, 0x80, 0x90, 0xa0, 0xa3, 0xa9, 0xb1].map(|lever| gear(lever).to_string());
        assert_eq!(said, ["P", "R", "N", "D", "D3", "xA9", "xB1"]);
    }

    #[test]
    fn the_clock_goes_on_by_itself() {
        let t = Instant::now() + Duration::from_secs(1000);
        let clock = car(&[(0x301, "96 03 00 00 17 3b 0a 00")], t).clock().unwrap();
        assert_eq!((clock.text(t).as_str(), clock.next_minute(t)), ("23:59", Duration::from_millis(50_020)));
        assert_eq!(clock.text(t + Duration::from_secs(50)), "00:00");
    }

    #[test]
    fn the_wheels_buttons() {
        let (t, car) = (Instant::now(), Porsche::default());
        let of = |buttons| car.list(For { buttons, ..For::default() }, t);
        assert!(of(Holds::Wheel)[..4] == of(Holds::None)[..], "the others keep their places");
        assert_eq!(of(Holds::Wheel).last().map(|e| (e.bus, e.id, e.every)), Some((0, WHEEL, 1)));
        assert!(of(Holds::Controller).len() <= 9, "the MCU's places");
        assert!(car.button_bits(Holds::None).is_empty() && car.button_bits(Holds::Wheel).iter().all(|b| b.bit & 0x04 == 0), "never Back");
        let name = |bit| Button { id: WHEEL, byte: 0, bit }.name();
        assert_eq!([0x01, 0x02, 0x08, 0x10].map(name), ["Programmable button", "Accept call", "End call", "Button 512-0-10"]);
    }

    /// Gauges and buttons only: nothing for the phone, no warnings, and room in the MCU.
    #[test]
    fn what_it_does_not_have() {
        let t = Instant::now() + Duration::from_secs(1000);
        let car = car(&START, t);
        assert!(!car.offers().phone && car.phone(t, Some(0)).is_empty());
        assert!(car.controller(&message(0, WHEEL, 0, "01000000", t)).is_none() && car.warnings(t).is_none());
        assert!(car.list(For::default(), t).len() <= 9, "the MCU's places");
        assert!(car.offers().pages.iter().all(|p| p.others.len() == 3), "the small panel's room");
    }
}
