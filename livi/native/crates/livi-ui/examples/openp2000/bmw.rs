// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the messages of a BMW of the E series with CIC mean (E60, E70, E81 to
//! E93). See `cardata.rs` for how they get here.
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
//! * `1D6` the steering wheel's buttons, only while the gauges are up: Source goes to
//!   their next page. The CIC hears the button as well and changes its source, unless
//!   the MCU can hold it back (openp2000-mcu, from build 05). Which bit it is comes from a public list, not from a car;
//! * `34A` from the CIC, where the car is: the phone. Never in a log or a file.
//!
//! The layouts are those published by superwofy/E9X-M-CAN-Integration-Module and
//! mr-perfekt/bmw-cic-tpms. Of the rest `336` was seen in a recording of an M3 (a
//! list of one) and `31D`, `2FC` and `2FA` came on a car; what they say is not
//! checked. `2FC`'s first door is taken as the driver's.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use livi_core_proto::vss::paths as p;
use serde_json::{Map, Value, json};

use super::cardata::{Button, Decoder, Entry, Message, News, Readings, at, of_car};
use super::engine::Engine;

/// The parts of the list of warnings that are listened for.
const PARTS: usize = 3;
/// "Flat tyre" in the check control numbers.
const FLAT: u16 = 63;
/// The flat tyre monitor's message comes every 5 s.
const MONITOR_LIFE: u64 = 15;

/// The steering wheel's Source button in `1D6`: which byte, and its bit there.
const SOURCE: (usize, u8) = (1, 0x40);
/// A press older than this is not acted on, and what was heard longer ago than
/// [`WHEEL_LIFE`] says nothing about now (the MCU says it again every 5 s).
const PRESS_LIFE: Duration = Duration::from_secs(2);
const WHEEL_LIFE: Duration = Duration::from_secs(12);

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
    /// Source is down, and when that was heard.
    source: Option<(bool, Instant)>,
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

    /// The wheel's buttons: Source has just gone down. One that was down when the
    /// first message came is not a press.
    fn pressed(&mut self, m: &Message, now: Instant) -> bool {
        let down = m.d[SOURCE.0] & SOURCE.1 != 0;
        let before = self.source.replace((down, now)).filter(|(_, at)| now.saturating_duration_since(*at) < WHEEL_LIFE);
        down && before.is_some_and(|(down, _)| !down) && now.saturating_duration_since(m.sent) < PRESS_LIFE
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

impl Decoder for Bmw {
    fn list(&self, gauges: bool, now: Instant) -> Vec<Entry> {
        let quick = if gauges { 2 } else { 10 };
        let fuel = if self.engine.wants(now) { 1 } else { 10 };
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
        // (at the end: the others keep their places when the gauges come and go)
        if gauges {
            list.push(of_car(0x1d6, 1));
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
            (0, 0x1d6) if m.len > SOURCE.0 && self.pressed(m, now) => return News::NextPage,
            (1, 0x34a) if m.len == 8 => self.track.hear(m, now),
            _ => return News::Nothing,
        }
        News::All
    }

    fn next_page(&self) -> Option<Button> {
        Some(Button { id: 0x1d6, byte: SOURCE.0 as u8, mask: SOURCE.1, rest: 0 })
    }

    fn readings(&self) -> Readings {
        self.readings
    }

    /// The check control messages; not known while not all of the list has come.
    /// An E90's with a six cylinder engine; an M3 has 63 l. Only for "low", which
    /// LIVI says below 10 %.
    fn tank(&self) -> f32 {
        61.0
    }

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
    // Howard Hinnant's civil_from_days, for days since 1970 (never before)
    let z = days + 719_468;
    let (era, of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let years = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * years + years / 4 - years / 100);
    let shifted = (5 * of_year + 2) / 153;
    let (day, month) = (of_year - (153 * shifted + 2) / 5 + 1, (shifted + 2) % 12 + 1);
    let year = years + era * 400 + i64::from(month <= 2);
    let s = of_day / 1000;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", s / 3600, s / 60 % 60, s % 60, of_day % 1000)
}

// ------------------------------------------------------------- where the car is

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
        let d = m.d;
        let degrees = |from: usize| {
            f64::from(i32::from_le_bytes([d[from], d[from + 1], d[from + 2], d[from + 3]])) * 180.0 / 2_147_483_648.0
        };
        let (lng, lat) = (degrees(0), degrees(4));
        // (nothing yet, or no satellites: zeros or ones)
        let known = lat.abs() <= 90.0 && (lat.abs() > 1e-3 || lng.abs() > 1e-3) && d != [0xff; 8];
        if !known || now.saturating_duration_since(m.sent) > Duration::from_secs(1) {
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

    use crate::cardata::tests::message;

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
    fn source_goes_to_the_next_page() {
        let (t, mut r) = start();
        let mut said = |hex, at: u64, age| {
            let now = t + Duration::from_millis(at);
            r.hear(&message(0, 0x1d6, age, hex, now), now)
        };
        assert_eq!(said("c04c", 0, 0), News::Nothing, "down before anything was heard");
        assert_eq!(said("c00c", 100, 0), News::Nothing);
        assert_eq!(said("c04c", 200, 0), News::NextPage);
        assert_eq!(said("c04c", 5200, 0), News::Nothing, "held, or said again");
        assert_eq!(said("c00c", 5300, 0), News::Nothing);
        for other in ["c80c", "c00c", "e00c", "c00c", "c01c", "c00d", "c10c", "c00c"] {
            assert_eq!(said(other, 5400, 0), News::Nothing, "{other}: another button");
        }
        assert_eq!(said("c04c", 5500, 0), News::NextPage);
        assert_eq!(said("c00c", 5600, 0), News::Nothing);
        assert_eq!(said("c04c", 5700, 3), News::Nothing, "long ago");
        assert_eq!(said("c00c", 5800, 0), News::Nothing);
        assert_eq!(said("c04c", 60_000, 0), News::Nothing, "nothing was heard for long");
        assert_eq!(said("c0", 60_100, 0), News::Nothing, "too short");
        // asked for only while the gauges are up, and the others keep their places
        let (with, without) = (r.list(true, t), r.list(false, t));
        assert!(!without.iter().any(|e| e.id == 0x1d6));
        assert_eq!(with.last().map(|e| (e.bus, e.id)), Some((0, 0x1d6)));
        assert_eq!(with.len(), without.len() + 1);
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
    fn what_is_asked_for() {
        let (t, mut r) = start();
        let every = |r: &Bmw, gauges: bool, id: u32| r.list(gauges, t).iter().find(|e| e.id == id).unwrap().every;
        assert!(r.list(true, t).len() <= 32, "as many as the MCU has room for");
        assert_eq!((every(&r, true, 0x0aa), every(&r, false, 0x0aa), every(&r, true, 0x1d0)), (2, 10, 10));
        r.hear(&message(0, 0x0a8, 0, "01800c0000000000", t), t);
        r.hear(&message(0, 0x0aa, 0, "010203fe70170000", t), t);
        assert_eq!(every(&r, true, 0x1d0), 1, "full throttle: the fuel is logged");
        assert!(!r.list(true, t).iter().any(|e| e.id == 0x380), "never the chassis number");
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
