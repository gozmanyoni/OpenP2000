// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the messages of a Porsche with PCM 3.0 mean (997.2, PDK). See `decoder.rs` for how
//! they get here; nothing is ever sent to the car. None of it goes to the phone.
//!
//! The bus is the one the PCM is on. Found on a 997.2 with PDK, and on a drive checked against
//! its instruments (`docs/cars/porsche-997-can.md` has more). Numbers of two bytes have the low
//! one first:
//!
//! * `211` the engine: bytes 0 and 1 its speed in 1/4, 0 when it stands still; byte 2 the
//!   selector lever and the gear (see `gear`); byte 4 and the upper half of 5 the coolant,
//!   byte 4 alone in 0.75 °C from -48 on;
//! * `240` byte 2 the fuel in 0.5 l, byte 3 outside in 0.5 °C from -50 on;
//! * `300` byte 6 the battery in 0.1 V;
//! * `270` the clock with a date: hours, minutes, seconds, year less 2000, month, day. 2007-05-17 on
//!   2026-12-31 in the car this was found in, whose date was probably not set;
//! * `301` the clock: bytes 4 to 6 hours, minutes, seconds. No date;
//! * `311` byte 5 oil temperature + 60, byte 6 oil pressure in 0.04 bar;
//! * `512` the steering wheel: byte 0 its buttons, a bit each. Bytes 1 and 2 are its knobs,
//!   as numbers; the MCU makes the right one the PCM's own knob, and Back the PCM's Back;
//! * `66d` since the engine was started: the lower 14 bits of bytes 0 and 1 the consumption in
//!   0.01 l/100 km (all set: none yet), bytes 4 and 5 the way in 1/80 km.

use std::time::Instant;

use crate::calendar::days;
use crate::decoder::{Button, CarClock, Decoder, Entry, For, GAUGES, Gauge, GaugePage, Gear, Holds, Message, News, Offers, Readings, of_car};

/// What the MCU calls itself.
pub const PLATFORM: &str = "porsche-pcm30";

/// How long a value is good, in s: the MCU says each again within 5 s.
const LIFE: u64 = 10;
/// The same for what changes slowly.
const SLOW: u64 = 30;

const OFFERS: Offers = Offers {
    pages: &[
        GaugePage { main: Gauge::Oil, others: &[Gauge::OilPressure, Gauge::Coolant, Gauge::Gear] },
        GaugePage { main: Gauge::OilPressure, others: &[Gauge::Oil, Gauge::EngineSpeed, Gauge::Battery] },
        GaugePage { main: Gauge::Fuel, others: &[Gauge::Consumption, Gauge::Outside, Gauge::Distance] },
    ],
    oil: Some((80.0, 120.0)),
    // (with four-wheel drive, as the car this was found on; 64 without. Only for the bar)
    tank: 67.0,
    buttons: true,
    named: NAMED,
    calls: Some([ACCEPT, END]),
    radio_hears: true,
    ..GAUGES
};

const WHEEL: u32 = 0x512;

/// The steering wheel's buttons that can be given a purpose.
const NAMED: &[(Button, &str)] = &[
    // (a diamond is on it; the driver gives it a function in the PCM)
    (Button { id: WHEEL, byte: 0, bit: 0x01 }, "Programmable button"),
];

const ACCEPT: Button = Button { id: WHEEL, byte: 0, bit: 0x02 };
const END: Button = Button { id: WHEEL, byte: 0, bit: 0x08 };

pub fn button_name(button: Button) -> Option<String> {
    NAMED.iter().find(|(b, _)| *b == button).map(|(_, name)| (*name).into())
}

#[derive(Default)]
pub struct Porsche {
    readings: Readings,
    clock: Option<CarClock>,
    calendar: Option<(i64, Instant)>,
}

impl Decoder for Porsche {
    fn offers(&self) -> &'static Offers {
        &OFFERS
    }

    fn list(&self, for_: For, _now: Instant) -> Vec<Entry> {
        let mut list = Vec::new();
        if for_.buttons != Holds::None {
            list.push(of_car(WHEEL, 1));
        }
        list.extend([of_car(0x211, 3), of_car(0x311, 10), of_car(0x300, 20), of_car(0x240, 50), of_car(0x66d, 50), of_car(0x301, 50), of_car(0x270, 50)]);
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
                let (rpm, coolant) = (word(d[0], d[1]), u16::from_be_bytes([d[4], d[5]]) >> 4);
                r.rpm = m.good(f32::from(rpm) / 4.0, LIFE).filter(|_| rpm != 0xffff);
                r.coolant = m.good(f32::from(coolant) * 0.75 / 16.0 - 48.0, LIFE).filter(|_| coolant != 0xfff);
                r.gear = m.good(gear(d[2]), LIFE);
            }
            (0, 0x240, 8) => {
                r.fuel = m.good(f32::from(d[2]) / 2.0, SLOW).filter(|_| d[2] != 0xff);
                r.outside = m.good(f32::from(d[3]) / 2.0 - 50.0, SLOW).filter(|_| d[3] != 0xff);
            }
            (0, 0x300, 8) => r.battery = m.good(f32::from(d[6]) / 10.0, LIFE).filter(|_| d[6] != 0xff),
            (0, 0x66d, 8) => {
                let (consumption, way) = (word(d[0], d[1]) & 0x3fff, word(d[4], d[5]));
                r.consumption = m.good(f32::from(consumption) / 100.0, SLOW).filter(|_| consumption != 0x3fff);
                r.distance = m.good(f32::from(way) / 80.0, SLOW).filter(|_| way != 0xffff);
            }
            (0, 0x301, 8) if d[4] < 24 && d[5] < 60 && d[6] < 60 => {
                self.clock = Some(CarClock::new(u64::from(d[4]) * 3600 + u64::from(d[5]) * 60 + u64::from(d[6]), m.sent));
            }
            (0, 0x270, 8) if d[0] < 24 && d[1] < 60 && d[2] < 60 && (1..=12).contains(&d[4]) && (1..=31).contains(&d[5]) => {
                let [hour, minute, second, year, month, day] = [d[0], d[1], d[2], d[3], d[4], d[5]].map(i64::from);
                self.calendar = Some((days(2000 + year, month, day) * 86_400 + hour * 3600 + minute * 60 + second, m.sent));
                return News::Nothing;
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

    fn calendar(&self) -> Option<(i64, Instant)> {
        self.calendar
    }
}

fn word(low: u8, high: u8) -> u16 {
    u16::from_le_bytes([low, high])
}

/// The lever in the upper half, the gear in the lower. The gateway copies the byte from the drive
/// bus (`440` byte 1), so its numbers hold here too: 6 is N, 13 a shift by hand for a short time
/// (lever in D), 14 the lever in manual. Not seen yet: 6 and 14.
fn gear(byte: u8) -> Gear {
    let gear = match byte & 15 {
        n @ 1..=5 => Some(n),
        8 => Some(6),
        9 => Some(7),
        _ => None,
    };
    match byte >> 4 {
        5 => Gear::Drive(gear),
        6 => Gear::Neutral,
        7 => Gear::Reverse,
        8 => Gear::Park,
        0xd | 0xe => Gear::Manual(gear),
        _ => Gear::Other(byte),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::at;
    use crate::testing::message;
    use std::time::Duration;

    /// Just after a cold start.
    const START: [(u32, &str); 5] = [
        (0x311, "00 80 71 80 00 49 37 28"),
        (0x211, "bc 10 80 00 5c 50 70 00"),
        (0x240, "fe 4f 66 7f 00 00 0f 00"),
        (0x300, "75 00 79 65 35 18 94 00"),
        (0x66d, "ff bf 10 00 00 00 f0 1f"),
    ];
    /// After half an hour's drive.
    const WARM: [(u32, &str); 5] = [
        (0x311, "00 80 71 80 00 8b 26 28"),
        (0x211, "a0 0a 51 00 b0 00 a0 00"),
        (0x240, "1c 46 60 71 b4 00 03 00"),
        (0x300, "75 00 79 65 35 18 93 00"),
        (0x66d, "41 44 06 00 18 0a d0 04"),
    ];

    fn car(lines: &[(u32, &str)], now: Instant) -> Porsche {
        let mut car = Porsche::default();
        lines.iter().for_each(|(id, hex)| assert_eq!(car.hear(&message(0, *id, 0, hex, now), now), News::Gauges));
        car
    }

    /// Engine speed, oil temperature and pressure, coolant, battery, fuel, outside, consumption,
    /// way; and the gear.
    fn said(car: &Porsche, now: Instant) -> ([Option<f32>; 9], Option<String>) {
        let r = car.readings();
        let all = [r.rpm, r.oil, r.pressure, r.coolant, r.battery, r.fuel, r.outside, r.consumption, r.distance];
        (all.map(|v| at(v, now).map(|v: f32| (v * 100.0).round() / 100.0)), at(r.gear, now).map(|g| g.to_string()))
    }

    #[test]
    fn a_recorded_start_and_the_end_of_a_drive() {
        let t = Instant::now() + Duration::from_secs(1000);
        let (values, gear) = said(&car(&START, t), t);
        assert_eq!(values, [Some(1071.0), Some(13.0), Some(2.2), Some(21.23), Some(14.8), Some(51.0), Some(13.5), None, Some(0.0)]);
        assert_eq!(gear.as_deref(), Some("P"));
        let (values, gear) = said(&car(&WARM, t), t);
        assert_eq!(values, [Some(680.0), Some(79.0), Some(1.52), Some(84.0), Some(14.7), Some(48.0), Some(6.5), Some(10.89), Some(32.3)]);
        assert_eq!(gear.as_deref(), Some("D1"));
    }

    #[test]
    fn the_engine_stands_still() {
        let t = Instant::now() + Duration::from_secs(1000);
        let r = car(&[(0x211, "00 00 80 c0 51 90 70 00")], t).readings();
        assert_eq!((at(r.rpm, t), at(r.gear, t)), (Some(0.0), Some(Gear::Park)));
    }

    #[test]
    fn nothing_heard_or_too_old_is_not_known() {
        let t = Instant::now() + Duration::from_secs(1000);
        let car = car(&START, t);
        let known = |after| said(&car, t + Duration::from_secs(after)).0.map(|v| v.is_some());
        assert_eq!(known(LIFE - 1), [true, true, true, true, true, true, true, false, true]);
        assert_eq!(known(LIFE), [false, false, false, false, false, true, true, false, true]);
        assert_eq!(said(&car, t + Duration::from_secs(SLOW)), ([None; 9], None));
        assert_eq!(Porsche::default().readings(), Readings::default());
    }

    #[test]
    fn a_message_that_is_not_the_cars_or_not_whole_says_nothing() {
        let t = Instant::now() + Duration::from_secs(1000);
        let mut car = Porsche::default();
        for (bus, id, hex) in [(1, 0x311, START[0].1), (0, 0x311, "00 80 71 80 00 49"), (0, 0x301, "96 03 00 00 18 00 00 00"), (0, 0x312, START[0].1)] {
            assert_eq!(car.hear(&message(bus, id, 0, hex, t), t), News::Nothing);
        }
        for id in [0x311, 0x240, 0x300, 0x66d] {
            car.hear(&message(0, id, 0, "ff ff ff ff ff ff ff ff", t), t);
        }
        assert_eq!((car.readings(), car.clock()), (Readings::default(), None));
    }

    #[test]
    fn the_lever_and_the_gear() {
        let said = [0x80, 0x77, 0x60, 0x50, 0x53, 0x58, 0x59, 0xd5, 0xd0, 0xe3, 0xf0].map(|byte| gear(byte).to_string());
        assert_eq!(said, ["P", "R", "N", "D", "D3", "D6", "D7", "M5", "M", "M3", "xF0"]);
    }

    #[test]
    fn the_clock_goes_on_by_itself() {
        let t = Instant::now() + Duration::from_secs(1000);
        let clock = car(&[(0x301, "96 03 00 00 17 3b 0a 00")], t).clock().unwrap();
        assert_eq!((clock.text(t).as_str(), clock.next_minute(t)), ("23:59", Duration::from_millis(50_020)));
        assert_eq!(clock.text(t + Duration::from_secs(50)), "00:00");
    }

    #[test]
    fn the_date_it_counts() {
        let t = Instant::now() + Duration::from_secs(1000);
        let mut car = Porsche::default();
        assert_eq!(car.hear(&message(0, 0x270, 0, "10 13 20 07 05 11 10 ff", t), t), News::Nothing);
        assert_eq!(car.calendar(), Some((1_179_418_772, t)), "2007-05-17 16:19:32, recorded on 2026-12-31");
        for bad in ["18 13 20 07 05 11 10 ff", "10 13 20 07 00 11 10 ff", "ff ff ff ff ff ff ff ff"] {
            let mut car = Porsche::default();
            car.hear(&message(0, 0x270, 0, bad, t), t);
            assert_eq!(car.calendar(), None, "{bad}");
        }
    }

    #[test]
    fn the_wheels_buttons() {
        let (t, car) = (Instant::now(), Porsche::default());
        let of = |buttons| car.list(For { buttons, ..For::default() }, t);
        assert!(of(Holds::Wheel).ends_with(&of(Holds::None)));
        assert_eq!(of(Holds::Wheel).first().map(|e| (e.bus, e.id, e.every)), Some((0, WHEEL, 1)), "never what is cut off");
        assert!(of(Holds::Controller).len() <= 9, "the MCU's places");
        assert!(car.button_bits(Holds::None).is_empty() && car.button_bits(Holds::Wheel).iter().all(|b| b.bit & 0x04 == 0), "never Back");
        let has = car.offers();
        let bits = has.named.iter().map(|(b, _)| b).chain(has.calls.iter().flatten()).fold(0, |bits, b| bits | b.bit);
        assert_eq!(bits, car.button_bits(Holds::Wheel)[0].bit, "each that can be a button has a row or is one for calls");
        let name = |bit| Button { id: WHEEL, byte: 0, bit }.name();
        assert_eq!([0x01, 0x10].map(name), ["Programmable button", "Button 512-0-10"]);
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
