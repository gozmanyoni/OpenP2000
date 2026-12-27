// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The car's own messages (test build; the MCU's part of it has run on one car).
//!
//! A modified MCU application passes on the messages it is asked for by their
//! CAN id ([`WORDS`]; frames 16/C1 and 16/42), and the listener writes each as
//! it is:
//!
//! ```text
//! {"signal":"can","id":822,"cic":false,"part":0,"age":3,"d":[0,164,0,254,255,254,255,255]}
//! ```
//!
//! All of what they mean is here, so that a new use needs neither another MCU
//! application nor another kernel image. Nothing is ever sent to the car.
//!
//! * `31D` the flat tyre monitor, `31C` the pressures of cars with a sensor in
//!   each wheel: the phone, and a flat tyre the gauges' heading;
//! * `336` the instrument cluster's list of check control messages, up to three
//!   numbers a frame: the banner (`notice.rs`);
//! * `2FC` doors, bonnet and boot, `2FA` the front passenger's seat: the phone;
//! * `1D0` the fuel injected, `388` the car's type: the log (`engine.rs`);
//! * `34A` from the CIC, where the car is: the phone. Never in a log or a file.
//!
//! The layouts are those published by superwofy/E9X-M-CAN-Integration-Module and
//! mr-perfekt/bmw-cic-tpms. `336` was seen in a recording of an M3 (a list of
//! one); the rest is not checked on a car here. `2FC`'s first door is taken as
//! the driver's.

use std::collections::VecDeque;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use livi_core_proto::vss::paths as p;
use serde_json::{Map, Value, json};

use super::telemetry::Tyres;

/// What the MCU is asked to pass on (`p2000-mcu-ready --listen`): four hex
/// digits each, bit 15 from the CIC's side, bit 14 one part (bits 11-13) of a list.
const WORDS: &str = "031d,031c,4336,4b36,5336,02fc,02fa,834a,0388";
/// The same with the fuel, ten times a second: only while the engine's log wants
/// it, for the listener writes each one down.
const WORDS_FUEL: &str = "031d,031c,4336,4b36,5336,02fc,02fa,834a,0388,01d0";
const PARTS: usize = 3;

/// "Flat tyre" in the check control numbers.
const FLAT: u16 = 63;

#[derive(Clone, Copy)]
struct Message {
    d: [u8; 8],
    heard: Instant,
    age: Duration,
}

impl Message {
    fn fresh(&self, now: Instant, limit: u64) -> bool {
        self.age + now.saturating_duration_since(self.heard) < Duration::from_secs(limit)
    }
}

fn within(m: &Option<Message>, now: Instant, limit: u64) -> Option<[u8; 8]> {
    m.filter(|m| m.fresh(now, limit)).map(|m| m.d)
}

#[derive(Default)]
pub struct Relay {
    monitor: Option<Message>,
    pressures: Option<Message>,
    list: [Option<Message>; PARTS],
    doors: Option<Message>,
    seat: Option<Message>,
    track: Track,
}

impl Relay {
    /// Takes a listener line, if it is a message of the car.
    pub fn hear(&mut self, line: &Value, now: Instant) -> bool {
        if line["signal"] != "can" {
            return false;
        }
        let byte = |v: &Value| v.as_u64().and_then(|v| u8::try_from(v).ok());
        let (Some(id), Some(age), Some(bytes)) = (line["id"].as_u64(), line["age"].as_u64(), line["d"].as_array()) else {
            return true;
        };
        let bytes: Option<Vec<u8>> = bytes.iter().map(byte).collect();
        let Some(d) = bytes.and_then(|b| <[u8; 8]>::try_from(b).ok()) else {
            return true;
        };
        let message = Message { d, heard: now, age: Duration::from_secs(age) };
        match (id, line["cic"] == true) {
            (0x31d, false) => self.monitor = Some(message),
            (0x31c, false) => self.pressures = Some(message),
            (0x336, false) => {
                if let Some(slot) = self.list.get_mut(usize::from(d[0] & 15)) {
                    *slot = Some(message);
                }
            }
            (0x2fc, false) => self.doors = Some(message),
            (0x2fa, false) => self.seat = Some(message),
            (0x34a, true) => self.track.hear(d, age, now),
            _ => {}
        }
        true
    }

    fn monitor(&self, now: Instant) -> Option<u64> {
        within(&self.monitor, now, 15).map(|d| d[0].into())
    }

    /// Front left, front right, rear left, rear right, mbar.
    fn pressures(&self, now: Instant) -> [Option<u32>; 4] {
        let d = within(&self.pressures, now, 120);
        std::array::from_fn(|at| d.map(|d| d[2 + at]).filter(|v| *v != 0xff).map(|v| u32::from(v) * 25))
    }

    pub fn tyres(&self, now: Instant) -> Tyres {
        Tyres { monitor: self.monitor(now) }
    }

    /// The numbers of the check control messages the car shows now; `None`
    /// while the list is not known, or not all of it has come.
    pub fn warnings(&self, now: Instant) -> Option<Vec<u16>> {
        let mut codes = self.listed(now);
        // (the monitor's own word, should the list not have it)
        if self.monitor(now) == Some(1) {
            let codes = codes.get_or_insert_default();
            if !codes.contains(&FLAT) {
                codes.push(FLAT);
            }
        }
        codes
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

    /// What the phone can use, as core's signals; null: not known.
    /// `clock`: the time in ms since 1970, if the phone has set it.
    pub fn phone(&self, now: Instant, clock: Option<i64>) -> Map<String, Value> {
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
                match self.monitor(now) {
                    Some(0) => json!(false),
                    Some(1) => json!(true),
                    _ => Value::Null,
                },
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

    fn hear(&mut self, d: [u8; 8], age: u64, now: Instant) {
        let degrees = |from: usize| {
            f64::from(i32::from_le_bytes([d[from], d[from + 1], d[from + 2], d[from + 3]])) * 180.0 / 2_147_483_648.0
        };
        let (lng, lat) = (degrees(0), degrees(4));
        // (nothing yet, or no satellites: zeros or ones)
        let known = lat.abs() <= 90.0 && (lat.abs() > 1e-3 || lng.abs() > 1e-3) && d != [0xff; 8];
        if !known || age > 1 {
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

// ----------------------------------------------------------- asking for it all

/// The MCU stops 30 s after it was last asked.
const ASK_EVERY: Duration = Duration::from_secs(10);

/// How it is asked: the time between two reports in 100 ms, five a second for
/// the gauges, one for the phone and the warnings; and whether it knows 16/C1.
type Ask = (bool, bool, bool);

/// Asks the MCU for car data over and over, on a thread of its own, once it has
/// said that it has any.
#[derive(Default)]
pub struct Asker {
    shared: Option<Arc<(Mutex<Ask>, Condvar)>>,
}

impl Asker {
    pub fn follow(&mut self, gauges: bool, relay: bool, fuel: bool) {
        let ask = (gauges, relay, fuel);
        let Some(shared) = &self.shared else {
            let shared = Arc::new((Mutex::new(ask), Condvar::new()));
            let theirs = shared.clone();
            match std::thread::Builder::new().name("car-data".into()).spawn(move || run(&theirs)) {
                Ok(_) => self.shared = Some(shared),
                Err(e) => println!("[telemetry] nobody asks for car data: {e}"),
            }
            return;
        };
        let mut now = shared.0.lock().unwrap_or_else(|e| e.into_inner());
        if *now != ask {
            *now = ask;
            shared.1.notify_one();
        }
    }
}

fn arguments((gauges, relay, fuel): Ask) -> Vec<&'static str> {
    let mut out = vec!["--car-data", if gauges { "2" } else { "10" }];
    if relay {
        out.extend(["--listen", if fuel { WORDS_FUEL } else { WORDS }]);
    }
    out.push("--send");
    out
}

fn run((ask, changed): &(Mutex<Ask>, Condvar)) {
    super::telemetry::lowest_priority();
    let tool = std::env::var_os("OPENP2000_MCU_READY")
        .unwrap_or_else(|| livi_ui_model::settings::car_setting::TOOL.into());
    loop {
        let said = *ask.lock().unwrap_or_else(|e| e.into_inner());
        match Command::new(&tool).args(arguments(said)).stdin(Stdio::null()).stdout(Stdio::null()).status() {
            Ok(status) if !status.success() => println!("[telemetry] asking for car data: {status}"),
            Err(e) => println!("[telemetry] cannot ask for car data: {e}"),
            Ok(_) => {}
        }
        let now = ask.lock().unwrap_or_else(|e| e.into_inner());
        drop(changed.wait_timeout_while(now, ASK_EVERY, |now| *now == said));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: u16, cic: bool, age: u32, hex: &str) -> Value {
        let mut d: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        d.resize(8, 0xff);
        json!({"signal": "can", "id": id, "cic": cic, "age": age, "d": d})
    }

    #[test]
    fn the_list_of_warnings() {
        let (t, mut r) = (Instant::now(), Relay::default());
        assert_eq!(r.warnings(t), None);
        assert!(r.hear(&line(0x336, false, 0, "000000feff feff".replace(' ', "").as_str()), t));
        assert_eq!(r.warnings(t), Some(vec![]));
        r.hear(&line(0x336, false, 0, "00a400feff"), t);
        assert_eq!(r.warnings(t), Some(vec![164]), "as recorded on an M3");
        r.hear(&line(0x336, false, 0, "10a20218003200"), t);
        assert_eq!(r.warnings(t), None, "the second part is still to come");
        r.hear(&line(0x336, false, 0, "112300fefffeff"), t);
        assert_eq!(r.warnings(t), Some(vec![674, 24, 50, 35]));
        // the monitor's word counts as well, once
        r.hear(&line(0x31d, false, 0, "01fe"), t);
        assert_eq!(r.warnings(t), Some(vec![674, 24, 50, 35, 63]));
        r.hear(&line(0x336, false, 0, "003f00feff"), t);
        assert_eq!(r.warnings(t), Some(vec![63]));
        let later = t + Duration::from_secs(61);
        assert_eq!(r.warnings(later), None, "too old");
        r.hear(&line(0x336, false, 255, "003f00feff"), later);
        assert_eq!(r.warnings(later), None, "said again, but long ago");
        // a longer list than is listened for, and parts out of range
        for part in ["500100020003 00", "510400050006 00", "520700080009 00", "530a000b000c00"] {
            r.hear(&line(0x336, false, 0, &part.replace(' ', "")), later);
        }
        assert_eq!(r.warnings(later), Some((1..=9).collect()));
    }

    #[test]
    fn what_is_not_a_message() {
        let (t, mut r) = (Instant::now(), Relay::default());
        assert!(!r.hear(&json!({"signal": "car", "rpm": 1}), t));
        for odd in [json!({"signal": "can"}), json!({"signal": "can", "id": 797, "age": 0, "d": [1, 2]}), json!({"signal": "can", "id": 797, "age": 0, "d": [1, 2, 3, 4, 5, 6, 7, 256]})] {
            assert!(r.hear(&odd, t));
        }
        // the right number from the wrong side
        r.hear(&line(0x31d, true, 0, "01fe"), t);
        r.hear(&line(0x34a, false, 0, "0102030405060708"), t);
        assert_eq!(r.monitor(t), None);
        assert!(r.phone(t, Some(1)).values().all(Value::is_null));
    }

    #[test]
    fn doors_seat_and_tyres_for_the_phone() {
        let (t, mut r) = (Instant::now(), Relay::default());
        r.hear(&line(0x2fc, false, 0, "81010 4ff".replace(' ', "").as_str()), t);
        r.hear(&line(0x2fa, false, 0, "d009ffffff"), t);
        r.hear(&line(0x31c, false, 0, "11225c5d5eff ff33".replace(' ', "").as_str()), t);
        r.hear(&line(0x31d, false, 0, "00fe"), t);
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
        r.hear(&line(0x2fa, false, 0, "fd09ffffff"), t);
        assert!(r.phone(t, None)["Vehicle.Cabin.Seat.Row1.PassengerSide.IsBelted"].is_null(), "not to be trusted");
    }

    #[test]
    fn where_the_car_is() {
        let step = |deg: f64| ((deg * 2_147_483_648.0 / 180.0).round() as i32).to_le_bytes();
        let at = |lat: f64, lng: f64| {
            let hex: String = step(lng).iter().chain(&step(lat)).map(|b| format!("{b:02x}")).collect();
            line(0x34a, true, 0, &hex)
        };
        let (t, mut r) = (Instant::now(), Relay::default());
        let clock = Some(1_798_340_645_678);
        r.hear(&line(0x34a, true, 0, "0000000000000000"), t);
        r.hear(&line(0x34a, true, 0, "ffffffffffffffff"), t);
        // 20 m/s to the north east, somewhere in the sea
        for s in 0..8u64 {
            let way = 20.0 * s as f64 / 2f64.sqrt() / 111_195.0;
            let now = t + Duration::from_secs(s);
            r.hear(&at(-40.0 + way, 100.0 + way / 40f64.to_radians().cos()), now);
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
        r.hear(&at(20.0, 20.0), now + Duration::from_secs(1));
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

    #[test]
    fn how_the_mcu_is_asked() {
        assert_eq!(arguments((true, false, false)), ["--car-data", "2", "--send"], "the first build knows no 16/C1");
        assert_eq!(arguments((false, true, false)), ["--car-data", "10", "--listen", WORDS, "--send"]);
        assert!(WORDS.split(',').all(|w| w.len() == 4 && u16::from_str_radix(w, 16).is_ok()) && WORDS.split(',').count() <= 16);
    }
}
