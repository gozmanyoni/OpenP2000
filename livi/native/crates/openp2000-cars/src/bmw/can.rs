// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the messages of a BMW of the E series with CIC mean (E60, E70, E81 to
//! E93). See `decoder.rs` for how they get here.
//!
//! * `0AA` engine speed and pedal, `0A8` torque, `1D0` coolant and oil, `3B4`
//!   battery, `330` fuel and range, `2CA` outside: the gauges, and a part of it the
//!   phone. Seen on an E90 M3 and in a recording of another;
//! * `31D` the flat tyre monitor, `31C` the pressures of cars with a sensor in
//!   each wheel: the phone, and a flat tyre the gauges' heading;
//! * `336` the instrument cluster's list of check control messages, up to three
//!   numbers a frame: the banner (`notice.rs`);
//! * `2FC` doors, bonnet and boot, `2FA` the front passenger's seat: the phone;
//! * `1D0` the fuel injected, `388` the car's type: the log (`engine.rs`);
//! * `1D6` the steering wheel's buttons, a bit each, while one has a purpose here or is
//!   to get one (`wheel.rs`). Seen on an E90 M3: at rest C0 0C;
//! * `1A0` the car's speed and acceleration, `2F8` its clock: only with the drive recorder on
//!   (`drives.rs`), which also counts `1D0`'s fuel. Read in a recording of an M3. The speed
//!   also closes the front camera (`camera_switch.rs`), as does Park in `1D2`, the lever of an
//!   automatic gearbox: the low half of its first byte, from public lists, not checked on a car;
//! * `34A` from the CIC, where the car is: the phone, and a recording the driver started
//!   (`drives.rs`). Never in a printed line.
//!
//! The layouts are those published by superwofy/E9X-M-CAN-Integration-Module and
//! mr-perfekt/bmw-cic-tpms. Of the rest `336` was seen in a recording of an M3 (a
//! list of one) and `31D`, `2FC` and `2FA` came on a car; what they say is not
//! checked. `2FC`'s first door is taken as the driver's.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use livi_core_proto::vss::paths as p;
use serde_json::{Map, Value, json};

use crate::decoder::{self, Button, Holds, Offers, Decoder, Entry, For, Knock, Message, Motion, News, Position, Readings, Told, at, of_car};
use crate::calendar::{date, days};
use super::engine_log::Engine;

/// The message with the controller's buttons.
pub const CONTROLLER: u32 = 0x267;

/// Names from public lists of the E series.
pub fn button_name(button: Button) -> Option<String> {
    Some(match (button.id, button.byte, button.bit) {
        (0x1d6, 0, 0x08) => "Volume up".into(),
        (0x1d6, 0, 0x04) => "Volume down".into(),
        (0x1d6, 0, 0x01) => "Phone".into(),
        (0x1d6, 1, 0x01) => "Voice".into(),
        // (which of them is Radio, CD, Tel or Option differs, and is not known for sure)
        (CONTROLLER, _, bit) => format!("Controller button {bit:02X}"),
        _ => return None,
    })
}

/// The parts of the list of warnings that are listened for.
const PARTS: usize = 3;
/// "Flat tyre" in the check control numbers.
const FLAT: u16 = 63;
/// The flat tyre monitor's message comes every 5 s.
const MONITOR_LIFE: u64 = 15;
/// `1A0`'s sideways acceleration goes up with the steering angle and the yaw rate, which are
/// taken to count to the left. Not checked on a car: one left turn tells.
const TO_THE_RIGHT: i16 = -1;


/// Its bytes, unless it was sent longer than `limit` seconds ago.
fn within(m: &Option<Message>, now: Instant, limit: u64) -> Option<[u8; 8]> {
    m.filter(|m| now.saturating_duration_since(m.sent) < Duration::from_secs(limit)).map(|m| m.d)
}

#[derive(Default)]
pub struct Bmw {
    readings: Readings,
    pressures: Option<Message>,
    list: [Option<Message>; PARTS],
    doors: Option<Message>,
    seat: Option<Message>,
    track: Track,
    engine: Engine,
}

impl Bmw {
    /// The messages with values for the gauges. How long each is good: the car of
    /// the recording sends its battery every 5 s and its fuel every 10 s.
    fn gauges(&mut self, m: &Message, now: Instant) -> bool {
        let (d, r) = (m.d, &mut self.readings);
        let word = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
        match (m.id, m.len) {
            (0x0aa, 6..) => {
                r.rpm = m.good(f32::from(word(4)) / 4.0, 3);
                // The pedal byte's full scale is taken as 254; not checked on a car.
                r.throttle = m.good((f32::from(d[3]) / 2.54).min(100.0), 3);
            }
            // (the upper twelve bits, with a sign, in half Nm)
            (0x0a8, 3..) => r.torque = m.good(f32::from((word(1) as i16) >> 4) / 2.0, 3),
            (0x1d0, 2..) => {
                // (FF: an engine without the sensor)
                let warmth = |v: u8| m.good(f32::from(v) - 48.0, 3).filter(|_| v != 0xff);
                (r.coolant, r.oil) = (warmth(d[0]), warmth(d[1]));
            }
            (0x3b4, 2..) => r.battery = m.good(f32::from(word(0) & 0xfff) * 0.015, 12),
            (0x330, 8) => {
                r.fuel = m.good(f32::from(d[3]), 25);
                r.range = m.good((f32::from(word(6)) / 16.0).floor(), 25);
            }
            (0x2ca, 1..) => r.outside = m.good(f32::from(d[0]) / 2.0 - 40.0, 12),
            _ => return false,
        }
        if m.id == 0x0aa {
            self.engine.runs(at(r.rpm, now).zip(at(r.throttle, now)).zip(at(r.torque, now)).map(|((rpm, pedal), torque)| (rpm, pedal, torque)), now);
        }
        true
    }

    fn monitor(&self, now: Instant) -> Option<bool> {
        at(self.readings.flat, now)
    }
    /// Front left, front right, rear left, rear right, mbar.
    fn pressures(&self, now: Instant) -> [Option<u32>; 4] {
        let d = within(&self.pressures, now, 120);
        std::array::from_fn(|at| d.map(|d| d[2 + at]).filter(|v| *v != 0xff).map(|v| u32::from(v) * 25))
    }

    fn listed(&self, now: Instant) -> Option<Vec<u16>> {
        let first = within(&self.list[0], now, 60)?;
        let more = first[0] >> 4;
        let mut codes = Vec::new();
        // (a list longer than what is listened for: its beginning)
        for part in self.list.iter().take(usize::from(more) + 1) {
            let d = within(part, now, 60).filter(|d| d[0] >> 4 == more)?;
            for at in [1, 3, 5] {
                let code = u16::from_le_bytes([d[at], d[at + 1]]);
                if !matches!(code, 0 | 0xfffe | 0xffff) && !codes.contains(&code) {
                    codes.push(code);
                }
            }
        }
        Some(codes)
    }
}

/// The tank is an E90's with a six cylinder engine; an M3 has 63 l. Only for "low", which
/// LIVI says below 10 %.
const OFFERS: Offers = Offers { tank: 61.0, ..decoder::ALL };

impl Decoder for Bmw {
    fn offers(&self) -> &'static Offers {
        &OFFERS
    }

    fn list(&self, for_: For, now: Instant) -> Vec<Entry> {
        let quick = if for_.drives { 1 } else if for_.gauges { 2 } else { 10 };
        // (the MCU has room for 40 messages a second; the recorder needs 37)
        let fuel = if self.engine.wants(now) && !for_.drives { 1 } else { 10 };
        let mut list = vec![
            of_car(0x0aa, quick),
            of_car(0x0a8, quick),
            of_car(0x1d0, fuel),
            of_car(0x3b4, 10),
            of_car(0x330, 10),
            of_car(0x2ca, 10),
            of_car(0x31d, 1),
            of_car(0x31c, 10),
            of_car(0x2fc, 1),
            of_car(0x2fa, 1),
            of_car(0x388, 10),
            Entry { bus: 1, ..of_car(0x34a, 5) },
        ];
        list.extend((0..PARTS as u8).map(|part| Entry { mask: 0x0f, value: part, ..of_car(0x336, 1) }));
        // (at the end: the others keep their places)
        if for_.drives {
            list.extend([of_car(0x1a0, 1), of_car(0x2f8, 10)]);
        }
        if for_.camera {
            list.extend([of_car(0x1a0, 5), of_car(0x1d2, 10)].into_iter().skip(usize::from(for_.drives)));
        }
        if for_.buttons >= Holds::Wheel {
            list.extend(self.wheel().iter().map(|id| of_car(*id, 1)));
        }
        if for_.buttons == Holds::Controller {
            list.push(of_car(CONTROLLER, 1));
        }
        list
    }

    fn hear(&mut self, m: &Message, now: Instant) -> News {
        if m.bus == 0
            && let Some(said) = self.engine.hear(m, now)
        {
            println!("[car] {said}");
        }
        if m.bus == 0 && self.gauges(m, now) {
            return if matches!(m.id, 0x330 | 0x2ca) { News::All } else { News::Gauges };
        }
        match (m.bus, m.id) {
            (0, 0x31d) => {
                self.readings.flat = match m.d[0] {
                    0 => m.good(false, MONITOR_LIFE),
                    1 => m.good(true, MONITOR_LIFE),
                    _ => None,
                }
            }
            (0, 0x31c) => self.pressures = Some(*m),
            (0, 0x336) => {
                if let Some(slot) = self.list.get_mut(usize::from(m.d[0] & 15)) {
                    *slot = Some(*m);
                }
            }
            (0, 0x2fc) => self.doors = Some(*m),
            (0, 0x2fa) => self.seat = Some(*m),
            (1, 0x34a) if m.len == 8 => self.track.hear(m, now),
            _ => return News::Nothing,
        }
        News::All
    }

    fn drive(&self, m: &Message) -> Option<Told> {
        let d = m.d;
        match (m.bus, m.id, m.len) {
            (0, 0x1a0, 8) => {
                let all = u64::from_le_bytes(d);
                // (twelve bits with a sign)
                let signed = |at: u32| ((all >> at) as i16) << 4 >> 4;
                let direction = d[1] >> 4 & 7;
                // 0 standing, 1 forward, 2 backward, 3 moving, 7 not valid
                (direction < 4).then_some(Told::Motion(Motion {
                    speed: all as u16 & 0xfff,
                    along: signed(16),
                    across: signed(28) * TO_THE_RIGHT,
                    backwards: direction == 2,
                    count: d[6] >> 4,
                }))
            }
            (0, 0x1d0, 6..) => Some(Told::Fuel(u16::from_le_bytes([d[4], d[5]]))),
            (0, 0x2f8, 7..) => {
                let [hour, minute, second, day] = [d[0], d[1], d[2], d[3]].map(i64::from);
                let (month, year) = (i64::from(d[4] >> 4), i64::from(u16::from_le_bytes([d[5], d[6]]) & 0xfff));
                let set = hour < 24 && minute < 60 && second < 60 && (1..=31).contains(&day) && (1..=12).contains(&month) && (2024..2100).contains(&year);
                set.then(|| Told::Clock(days(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second))
            }
            (1, 0x34a, 8) => position(&d).filter(|_| m.sent == m.heard).map(|(lat, lng)| Told::Place(Position(lat, lng))),
            _ => None,
        }
    }

    fn parked(&self, m: &Message) -> Option<bool> {
        // (a bit each for P, R, N and D)
        ((m.bus, m.id) == (0, 0x1d2) && m.len > 0 && matches!(m.d[0] & 15, 1 | 2 | 4 | 8)).then_some(m.d[0] & 15 == 1)
    }

    fn wheel(&self) -> &'static [u32] {
        &[0x1d6]
    }

    fn button_bits(&self, holds: Holds) -> &'static [Button] {
        // (at rest C0 0C; the controller's: not Menu, which always leads to the original
        // radio's picture, nor Back)
        const ALL: &[Button] =
            &[Button { id: 0x1d6, byte: 0, bit: 0x3f }, Button { id: 0x1d6, byte: 1, bit: 0xf3 }, Button { id: CONTROLLER, byte: 5, bit: 0xfc }];
        match holds {
            Holds::None => &[],
            Holds::Wheel => &ALL[..2],
            Holds::Controller => ALL,
        }
    }

    fn controller(&self, m: &Message) -> Option<Knock> {
        if (m.bus, m.id) != (0, CONTROLLER) {
            return None;
        }
        // E1 FD, a counter, 1 as it is pressed, C0 for a button, and which
        let bit = m.d[5] & 0xfc;
        let button = m.len >= 6 && m.d[3] & 15 == 1 && m.d[4] == 0xc0 && bit.is_power_of_two();
        Some(Knock { button: button.then_some(Button { id: CONTROLLER, byte: 5, bit }), count: m.d[2] })
    }

    fn readings(&self) -> Readings {
        self.readings
    }

    /// The check control messages; not known while not all of the list has come.
    fn warnings(&self, now: Instant) -> Option<Vec<u16>> {
        let mut codes = self.listed(now);
        // (the monitor's own word, should the list not have it)
        if self.monitor(now) == Some(true) {
            let codes = codes.get_or_insert_default();
            if !codes.contains(&FLAT) {
                codes.push(FLAT);
            }
        }
        codes
    }

    fn phone(&self, now: Instant, clock: Option<i64>) -> Map<String, Value> {
        // two bits a door: 0 shut, 1 open
        let door = |byte: usize, shift: u8| match within(&self.doors, now, 30).map(|d| d[byte] >> shift & 3) {
            Some(0) => json!(false),
            Some(1) => json!(true),
            _ => Value::Null,
        };
        let seat = within(&self.seat, now, 30).filter(|d| d[0] != 0xfd && d[1] != 0xff).map(|d| d[1]);
        let kpa = self.pressures(now).map(|v| v.map_or(Value::Null, |mbar| json!((mbar + 5) / 10)));
        let [fl, fr, rl, rr] = kpa;
        let mut out: Map<String, Value> = [
            (p::Cabin::Door::Row1::DriverSide::IsOpen, door(1, 0)),
            (p::Cabin::Door::Row1::PassengerSide::IsOpen, door(1, 2)),
            (p::Cabin::Door::Row2::DriverSide::IsOpen, door(1, 4)),
            (p::Cabin::Door::Row2::PassengerSide::IsOpen, door(1, 6)),
            (p::Body::Trunk::Rear::IsOpen, door(2, 0)),
            (p::Body::Hood::IsOpen, door(2, 2)),
            (
                p::Cabin::Seat::Row1::PassengerSide::OccupancyStatus,
                seat.map_or(Value::Null, |s| json!(if s & 1 != 0 { "OCCUPIED" } else { "EMPTY" })),
            ),
            (p::Cabin::Seat::Row1::PassengerSide::IsBelted, seat.map_or(Value::Null, |s| json!(s & 8 != 0))),
            (p::Chassis::Axle::Row1::Wheel::Left::Tire::Pressure, fl),
            (p::Chassis::Axle::Row1::Wheel::Right::Tire::Pressure, fr),
            (p::Chassis::Axle::Row2::Wheel::Left::Tire::Pressure, rl),
            (p::Chassis::Axle::Row2::Wheel::Right::Tire::Pressure, rr),
            (
                p::Cabin::Telltale::TirePressure::IsOn,
                self.monitor(now).map_or(Value::Null, |flat| json!(flat)),
            ),
        ]
        .into_iter()
        .map(|(path, value)| (path.to_string(), value))
        .collect();
        let place = clock.and_then(|clock| Some((clock, self.track.place(now)?)));
        for (path, value) in [
            (p::CurrentLocation::Latitude, place.as_ref().map(|(_, at)| json!(at.lat))),
            (p::CurrentLocation::Longitude, place.as_ref().map(|(_, at)| json!(at.lng))),
            (p::CurrentLocation::Speed, place.as_ref().map(|(_, at)| json!(at.speed))),
            (p::CurrentLocation::Heading, place.as_ref().and_then(|(_, at)| Some(json!(at.heading?)))),
            (
                p::CurrentLocation::Timestamp,
                place.as_ref().map(|(clock, at)| {
                    json!(utc(*clock - now.saturating_duration_since(at.at).as_millis() as i64))
                }),
            ),
        ] {
            out.insert(path.into(), value.unwrap_or(Value::Null));
        }
        out
    }
}

/// "2026-12-27T03:04:05.678Z"
fn utc(ms: i64) -> String {
    let (days, of_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (year, month, day) = date(days);
    let s = of_day / 1000;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", s / 3600, s / 60 % 60, s % 60, of_day % 1000)
}

// ------------------------------------------------------------- where the car is

fn degrees(raw: i32) -> f64 {
    f64::from(raw) * 180.0 / 2_147_483_648.0
}

/// Latitude and longitude of `34A`; `None`: nothing yet, or no satellites, zeros or ones.
fn position(d: &[u8; 8]) -> Option<(i32, i32)> {
    let word = |i: usize| i32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
    let (lng, lat) = (word(0), word(4));
    let known = degrees(lat).abs() <= 90.0 && (degrees(lat).abs() > 1e-3 || degrees(lng).abs() > 1e-3) && *d != [0xff; 8];
    known.then_some((lat, lng))
}

/// No `Debug`: a position is not to end up in a log.
#[derive(Clone, Copy)]
struct Place {
    at: Instant,
    lat: f64,
    lng: f64,
    /// m/s and degrees, from the way since the oldest place kept.
    speed: f64,
    heading: Option<f64>,
}

/// The last few seconds of places. `34A` has no speed, and to say none would
/// be told to the phone as standing still.
#[derive(Default)]
struct Track {
    places: VecDeque<Place>,
}

impl Track {
    const SPAN: Duration = Duration::from_secs(4);
    const GAP: Duration = Duration::from_secs(12);
    /// Less than this between two places says nothing of the speed.
    const LEAST: Duration = Duration::from_millis(1500);
    const OLD: Duration = Duration::from_secs(12);

    fn hear(&mut self, m: &Message, now: Instant) {
        let Some(raw) = position(&m.d) else { return };
        let (lat, lng) = (degrees(raw.0), degrees(raw.1));
        if now.saturating_duration_since(m.sent) > Duration::from_secs(1) {
            return;
        }
        if self.places.back().is_some_and(|last| now.saturating_duration_since(last.at) > Self::GAP) {
            self.places.clear();
        }
        while self.places.len() > 1 && now.saturating_duration_since(self.places[1].at) >= Self::SPAN {
            self.places.pop_front();
        }
        let mut place = Place { at: now, lat, lng, speed: 0.0, heading: self.places.back().and_then(|l| l.heading) };
        if let Some(from) = self.places.front() {
            let north = (lat - from.lat) * 111_195.0;
            let east = (lng - from.lng) * 111_195.0 * lat.to_radians().cos();
            let (way, took) = (north.hypot(east), now.saturating_duration_since(from.at).as_secs_f64());
            place.speed = if took > 0.0 { way / took } else { 0.0 };
            // A jump is not a drive: the phone gets nothing until it holds.
            if place.speed > 100.0 {
                self.places.clear();
                place.speed = 0.0;
            } else if way > 8.0 {
                place.heading = Some(east.atan2(north).to_degrees().rem_euclid(360.0));
            }
        }
        self.places.push_back(place);
    }

    fn place(&self, now: Instant) -> Option<Place> {
        let (first, last) = (self.places.front()?, self.places.back()?);
        (last.at - first.at >= Self::LEAST && now.saturating_duration_since(last.at) < Self::OLD).then_some(*last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::message;

    /// Longer ago than any age in these tests, whenever the machine started.
    fn start() -> (Instant, Bmw) {
        (Instant::now() + Duration::from_secs(1000), Bmw::default())
    }

    #[test]
    fn the_list_of_warnings() {
        let (t, mut r) = start();
        assert_eq!(r.warnings(t), None);
        assert_eq!(r.hear(&message(0, 0x336, 0, "000000feff feff", t), t), News::All);
        assert_eq!(r.warnings(t), Some(vec![]));
        r.hear(&message(0, 0x336, 0, "00a400feff", t), t);
        assert_eq!(r.warnings(t), Some(vec![164]), "as recorded on an M3");
        r.hear(&message(0, 0x336, 0, "10a20218003200", t), t);
        assert_eq!(r.warnings(t), None, "the second part is still to come");
        r.hear(&message(0, 0x336, 0, "112300fefffeff", t), t);
        assert_eq!(r.warnings(t), Some(vec![674, 24, 50, 35]));
        // the monitor's word counts as well, once
        r.hear(&message(0, 0x31d, 0, "01fe", t), t);
        assert_eq!(r.warnings(t), Some(vec![674, 24, 50, 35, 63]));
        r.hear(&message(0, 0x336, 0, "003f00feff", t), t);
        assert_eq!(r.warnings(t), Some(vec![63]));
        let later = t + Duration::from_secs(61);
        assert_eq!(r.warnings(later), None, "too old");
        r.hear(&message(0, 0x336, 255, "003f00feff", later), later);
        assert_eq!(r.warnings(later), None, "said again, but long ago");
        // a longer list than is listened for, and parts out of range
        for part in ["500100020003 00", "510400050006 00", "520700080009 00", "530a000b000c00"] {
            r.hear(&message(0, 0x336, 0, part, later), later);
        }
        assert_eq!(r.warnings(later), Some((1..=9).collect()));
    }

    #[test]
    fn the_wheel_is_asked_for_only_when_wanted() {
        let (t, r) = start();
        let gauges = For { gauges: true, ..For::default() };
        let (with, without) = (r.list(For { buttons: Holds::Wheel, ..gauges }, t), r.list(gauges, t));
        assert!(!without.iter().any(|e| e.id == 0x1d6));
        assert_eq!(with.last().map(|e| (e.bus, e.id, e.every)), Some((0, 0x1d6, 1)));
        assert_eq!(with[..without.len()], without[..], "the others keep their places");
        let all = r.list(For { buttons: Holds::Controller, ..gauges }, t);
        assert_eq!((all[..with.len()] == with[..], all.last().map(|e| e.id)), (true, Some(0x267)));
        assert!(all.len() <= 32, "the MCU's slots");
    }

    #[test]
    fn the_controllers_buttons() {
        let (t, r) = start();
        let said = |bus, id, hex| r.controller(&message(bus, id, 0, hex, t)).map(|k| k.button.map(|b| (b.byte, b.bit)));
        assert_eq!(said(0, 0x267, "e1fd0701c008"), Some(Some((5, 0x08))));
        for other in ["e1fd0700c008", "e1fd0702c008", "e1fd0701c001", "e1fd0701c002", "e1fd0701de00", "e1fd0711dd00", "e1fd0701c0"] {
            assert_eq!(said(0, 0x267, other), Some(None), "{other}: let go, held, Menu, Back, the knob, too short");
        }
        assert_eq!((said(1, 0x267, "e1fd0701c008"), said(0, 0x1d6, "c00c")), (None, None));
        assert_eq!([Holds::None, Holds::Wheel, Holds::Controller].map(|h| r.button_bits(h).len()), [0, 2, 3]);
    }

    /// The recorder has to fit the MCU's 40 messages a second and 32 slots.
    #[test]
    fn the_recorder_is_not_too_much() {
        let (t, mut r) = start();
        r.hear(&message(0, 0x0a8, 0, "01800c", t), t);
        r.hear(&message(0, 0x0aa, 0, "010203fe70170000", t), t);
        assert!(r.engine.wants(t), "full throttle");
        let all = r.list(For { gauges: true, buttons: Holds::Controller, drives: true, camera: true }, t);
        let every = |id: u32| all.iter().find(|e| e.id == id).unwrap().every;
        assert_eq!([0x1a0, 0x0aa, 0x0a8, 0x1d0, 0x2f8].map(every), [1, 1, 1, 10, 10]);
        // (the slow ones: what the car sends, at least every 5 s by the MCU)
        let fast: f32 = [0x1a0, 0x0aa, 0x0a8, 0x1d0, 0x2ca, 0x34a, 0x1d6, 0x267].iter().map(|id| 10.0 / f32::from(every(*id).max(if matches!(*id, 0x1d6 | 0x267) { 10 } else { 1 }))).sum();
        assert!(all.iter().filter(|e| e.id == 0x1a0).count() == 1 && all.len() <= 20 && fast + 0.2 * (all.len() - 8) as f32 <= 40.0, "{} {fast}", all.len());
        assert!(!r.list(For { gauges: true, buttons: Holds::Controller, drives: false, camera: false }, t).iter().any(|e| matches!(e.id, 0x1a0 | 0x2f8)), "not when it is off");
    }

    #[test]
    fn what_the_recorder_hears() {
        let (t, r) = start();
        let told = |id, hex| r.drive(&message(0, id, 0, hex, t));
        // from the recording, standing
        let still = Motion { speed: 0, along: 0, across: 8, backwards: false, count: 11 };
        assert_eq!(told(0x1a0, "00800080ff16b069"), Some(Told::Motion(still)));
        // 100.5 km/h, 0.4 g and to the left (made up)
        let word = 1005u64 | 1 << 12 | 157 << 16 | 40 << 28 | 14 << 52;
        let hex: String = word.to_le_bytes().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(told(0x1a0, &hex), Some(Told::Motion(Motion { speed: 1005, along: 157, across: -40, backwards: false, count: 14 })));
        assert_eq!(told(0x1a0, "1420000000000000").map(|m| matches!(m, Told::Motion(m) if m.backwards)), Some(true));
        assert_eq!((told(0x1a0, "0070000000000000"), told(0x1a0, "0000")), (None, None));
        assert_eq!(told(0x1d0, "8898000060ea0000"), Some(Told::Fuel(60_000)));
        assert_eq!(told(0x2f8, "110213056fea07fd"), Some(Told::Clock(days(2026, 6, 5) * 86_400 + 17 * 3600 + 2 * 60 + 19)), "as recorded");
        let nowhere = [("0000000000000000", 0), ("ffffffffffffffff", 0), ("00000020000000f0", 1)];
        assert!(nowhere.iter().all(|(hex, age)| r.drive(&message(1, 0x34a, *age, hex, t)).is_none()));
        let here = r.drive(&message(1, 0x34a, 0, "00000020000000f0", t));
        assert_eq!(here, Some(Told::Place(Position(-(1 << 28), 1 << 29))));
        assert!(!format!("{here:?}").contains(|c: char| c.is_ascii_digit()), "a position is not printed");
        assert_eq!((told(0x2f8, "ffffffffffffffff"), told(0x2f8, "0c0000011fda07fd")), (None, None), "never set");
    }

    #[test]
    fn the_gauges_values() {
        let (t, mut r) = start();
        let now = |r: &Bmw, t: Instant| {
            let v = r.readings();
            [v.rpm, v.throttle, v.torque, v.coolant, v.oil, v.battery, v.fuel, v.range, v.outside].map(|v| at(v, t))
        };
        assert_eq!(now(&r, t), [None; 9]);
        for (id, hex, news) in [
            (0x0aa, "0102037f70170000", News::Gauges),
            (0x0a8, "01800c0000000000", News::Gauges),
            (0x1d0, "808a00cd00000000", News::Gauges),
            (0x3b4, "acf3", News::Gauges),
            (0x330, "102701361b1b201a", News::All),
            (0x2ca, "7500", News::All),
        ] {
            assert_eq!(r.hear(&message(0, id, 0, hex, t), t), news, "{id:x}");
            assert_eq!(r.hear(&message(1, id, 0, "0000000000000000", t), t), News::Nothing, "{id:x} from the other bus");
        }
        let all = [1500.0, 50.0, 100.0, 80.0, 90.0, 14.1, 54.0, 418.0, 18.5].map(Some);
        assert!(now(&r, t).iter().zip(all).all(|(a, b)| (a.unwrap() - b.unwrap()).abs() < 0.001), "{:?}", now(&r, t));
        let left = |s: u64| now(&r, t + Duration::from_secs(s)).map(|v| v.is_some());
        assert_eq!(left(3), [false, false, false, false, false, true, true, true, true]);
        assert_eq!((left(12), left(25)), ([false, false, false, false, false, false, true, true, false], [false; 9]));
        // below zero, a sensor that is not there, and messages too short to have the value
        r.hear(&message(0, 0x0a8, 0, "0170f8", t), t);
        r.hear(&message(0, 0x1d0, 0, "23ff", t), t);
        r.hear(&message(0, 0x2ca, 0, "37", t), t);
        for (id, hex) in [(0x0aa, "0000000000"), (0x330, "10270136"), (0x3b4, "00"), (0x2ca, "")] {
            r.hear(&message(0, id, 0, hex, t), t);
        }
        let v = now(&r, t);
        assert_eq!((v[2], v[3], v[4], v[8]), (Some(-60.5), Some(-13.0), None, Some(-12.5)));
        assert_eq!((v[0], v[5].is_some(), v[6]), (Some(1500.0), true, Some(54.0)));
    }

    #[test]
    fn speed_and_park_for_the_front_camera() {
        let (t, r) = start();
        let ids: Vec<_> = r.list(For { camera: true, ..For::default() }, t).iter().skip(r.list(For::default(), t).len()).map(|e| (e.id, e.every)).collect();
        assert_eq!(ids, [(0x1a0, 5), (0x1d2, 10)]);
        let lever = |first: &str| r.parked(&message(0, 0x1d2, 0, &format!("{first}0CFFFF"), t));
        assert_eq!(["E1", "D2", "B4", "78", "FF"].map(lever), [Some(true), Some(false), Some(false), Some(false), None]);
        assert_eq!(r.parked(&message(0, 0x1a0, 0, "01", t)), None);
    }

    #[test]
    fn what_is_asked_for() {
        let (t, mut r) = start();
        let every = |r: &Bmw, gauges: bool, id: u32| r.list(For { gauges, buttons: Holds::Controller, drives: false, camera: false }, t).iter().find(|e| e.id == id).unwrap().every;
        assert!(r.list(For { gauges: true, buttons: Holds::Controller, drives: true, camera: true }, t).len() <= 32, "as many as the MCU has room for");
        assert_eq!((every(&r, true, 0x0aa), every(&r, false, 0x0aa), every(&r, true, 0x1d0)), (2, 10, 10));
        r.hear(&message(0, 0x0a8, 0, "01800c0000000000", t), t);
        r.hear(&message(0, 0x0aa, 0, "010203fe70170000", t), t);
        assert_eq!(every(&r, true, 0x1d0), 1, "full throttle: the fuel is logged");
        assert!(!r.list(For { gauges: true, buttons: Holds::Controller, drives: true, camera: true }, t).iter().any(|e| e.id == 0x380), "never the chassis number");
    }

    #[test]
    fn from_the_wrong_side() {
        let (t, mut r) = start();
        r.hear(&message(1, 0x31d, 0, "01fe", t), t);
        r.hear(&message(0, 0x34a, 0, "0102030405060708", t), t);
        assert_eq!((r.monitor(t), r.hear(&message(0, 0x7ff, 0, "01", t), t)), (None, News::Nothing));
        assert!(r.phone(t, Some(1)).values().all(Value::is_null));
    }

    #[test]
    fn doors_seat_and_tyres_for_the_phone() {
        let (t, mut r) = start();
        r.hear(&message(0, 0x2fc, 0, "810104ff", t), t);
        r.hear(&message(0, 0x2fa, 0, "d009ffffff", t), t);
        r.hear(&message(0, 0x31c, 0, "11225c5d5effff33", t), t);
        r.hear(&message(0, 0x31d, 0, "00fe", t), t);
        let phone = r.phone(t, None);
        for (path, value) in [
            ("Vehicle.Cabin.Door.Row1.DriverSide.IsOpen", json!(true)),
            ("Vehicle.Cabin.Door.Row1.PassengerSide.IsOpen", json!(false)),
            ("Vehicle.Cabin.Door.Row2.PassengerSide.IsOpen", json!(false)),
            ("Vehicle.Body.Hood.IsOpen", json!(true)),
            ("Vehicle.Body.Trunk.Rear.IsOpen", json!(false)),
            ("Vehicle.Cabin.Seat.Row1.PassengerSide.OccupancyStatus", json!("OCCUPIED")),
            ("Vehicle.Cabin.Seat.Row1.PassengerSide.IsBelted", json!(true)),
            ("Vehicle.Chassis.Axle.Row1.Wheel.Left.Tire.Pressure", json!(230)),
            ("Vehicle.Chassis.Axle.Row2.Wheel.Right.Tire.Pressure", Value::Null),
            ("Vehicle.Cabin.Telltale.TirePressure.IsOn", json!(false)),
            ("Vehicle.CurrentLocation.Latitude", Value::Null),
        ] {
            assert_eq!(phone[path], value, "{path}");
        }
        for (path, value) in &phone {
            assert!(livi_core_proto::vss::check(path, value).is_ok(), "{path}: {value}");
        }
        assert!(r.phone(t + Duration::from_secs(200), None).values().all(Value::is_null), "all of it grows old");
        r.hear(&message(0, 0x2fa, 0, "fd09ffffff", t), t);
        assert!(r.phone(t, None)["Vehicle.Cabin.Seat.Row1.PassengerSide.IsBelted"].is_null(), "not to be trusted");
    }

    #[test]
    fn where_the_car_is() {
        let step = |deg: f64| ((deg * 2_147_483_648.0 / 180.0).round() as i32).to_le_bytes();
        let at = |lat: f64, lng: f64, now: Instant| {
            let hex: String = step(lng).iter().chain(&step(lat)).map(|b| format!("{b:02x}")).collect();
            message(1, 0x34a, 0, &hex, now)
        };
        let (t, mut r) = start();
        let clock = Some(1_798_340_645_678);
        r.hear(&message(1, 0x34a, 0, "0000000000000000", t), t);
        r.hear(&message(1, 0x34a, 0, "ffffffffffffffff", t), t);
        // 20 m/s to the north east, somewhere in the sea
        for s in 0..8u64 {
            let way = 20.0 * s as f64 / 2f64.sqrt() / 111_195.0;
            let now = t + Duration::from_secs(s);
            r.hear(&at(-40.0 + way, 100.0 + way / 40f64.to_radians().cos(), now), now);
            let phone = r.phone(now, clock);
            assert_eq!(phone["Vehicle.CurrentLocation.Latitude"].is_null(), s < 2, "{s}");
            if s >= 2 {
                let of = |name: &str| phone[&format!("Vehicle.CurrentLocation.{name}")].as_f64().unwrap();
                assert!((of("Speed") - 20.0).abs() < 0.3 && (of("Heading") - 45.0).abs() < 1.0, "{s}");
                assert!((of("Latitude") + 40.0 - way).abs() < 1e-5);
                assert_eq!(phone["Vehicle.CurrentLocation.Timestamp"], "2026-12-27T03:04:05.678Z");
                for (path, value) in &phone {
                    assert!(livi_core_proto::vss::check(path, value).is_ok(), "{path}");
                }
            }
        }
        let now = t + Duration::from_secs(7);
        assert!(r.phone(now, None)["Vehicle.CurrentLocation.Latitude"].is_null(), "no time, no place");
        r.hear(&at(20.0, 20.0, now + Duration::from_secs(1)), now + Duration::from_secs(1));
        assert!(r.phone(now + Duration::from_secs(1), clock)["Vehicle.CurrentLocation.Latitude"].is_null(), "a jump");
        assert!(r.phone(now + Duration::from_secs(60), clock)["Vehicle.CurrentLocation.Latitude"].is_null(), "old");
    }

    #[test]
    fn the_time_is_written_right() {
        for (ms, text) in [(0, "1970-01-01T00:00:00.000Z"), (951_782_400_000, "2000-02-29T00:00:00.000Z"), (1_798_761_599_999, "2026-12-31T23:59:59.999Z"), (1_798_761_600_000, "2027-01-01T00:00:00.000Z")] {
            assert_eq!(utc(ms), text);
            assert_eq!(livi_core_proto::signals::unix_ms(text), Some(ms as u64));
        }
    }
}
