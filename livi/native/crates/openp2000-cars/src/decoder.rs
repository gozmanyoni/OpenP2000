// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Car data, whatever the car (format 2 of the separate openp2000-mcu project).
//!
//! A modified MCU application is a plain relay: it says what it can do (frame
//! 16/41) and passes on the messages it is asked for, as they are (16/C1, 16/42).
//! The listener writes both as lines:
//!
//! ```text
//! {"signal":"mcu","format":2,"minor":0,"build":4,"slots":32,"platform":"bmw-cic"}
//! {"signal":"can","bus":0,"id":822,"age":3,"d":[0,164,0,254,255]}
//! ```
//!
//! What they mean is the matter of a [`Decoder`], one for each family of cars,
//! which turns them into [`Readings`] in fixed units. All else in the UI knows
//! only those. So another car, or a scale that is wrong, needs neither another
//! MCU application nor another kernel image. Nothing is ever sent to the car.
//!
//! For another car: a folder like `bmw`, and a line in [`crate::by_platform`].

use std::time::{Duration, Instant};

use serde_json::{Map, Value};

/// The format this build speaks. An MCU with another one is not asked.
pub const FORMAT: u64 = 2;

// ------------------------------------------------------------------- the MCU

/// What the MCU says of the car's messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mcu {
    /// Nothing: the maker's own application, as far as is known.
    #[default]
    Silent,
    /// It passes them on in an older format than this build speaks.
    TooOld,
    /// In a newer one.
    TooNew,
    /// From a car this build cannot read.
    OtherCar,
    /// It could, but the driver has not accepted the notice about such an MCU
    /// (livi-ui-model, `first_setup::mcu_accepted`): nothing is asked of it.
    NotAccepted,
    /// It passes them on, and this build can read them.
    Ready,
}

/// The buttons the MCU application can keep from the original radio, or where that hears them
/// by itself ([`Offers::radio_hears`]) from the unit's own functions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Holds {
    #[default]
    None,
    /// Its minor number is 1 or 2.
    Wheel,
    /// 3: the controller's around the knob as well. Without it those cannot be used at
    /// all, as a press of one switches to the original radio's picture.
    Controller,
}

/// A button: a bit that is set in a message of the car's own bus while it is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button {
    pub id: u32,
    pub byte: u8,
    pub bit: u8,
}

impl Button {
    /// As its car's lists call it; any other goes by its place.
    pub fn name(self) -> String {
        let Self { id, byte, bit } = self;
        crate::bmw::button_name(self).or_else(|| crate::porsche::button_name(self)).unwrap_or_else(|| format!("Button {id:X}-{byte}-{bit:02X}"))
    }
}

// ------------------------------------------------------------------- the car

/// A value and when it is too old to be shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timed<T> {
    value: T,
    until: Instant,
}

/// What a car can tell. A value it does not have, or not now, is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Readings {
    /// Engine speed, 1/min. 0: the car says that the engine stands still.
    pub rpm: Option<Timed<f32>>,
    /// The pedal, %.
    pub throttle: Option<Timed<f32>>,
    /// Nm at the crankshaft, below 0 off the throttle.
    pub torque: Option<Timed<f32>>,
    /// °C, as the next two.
    pub coolant: Option<Timed<f32>>,
    pub oil: Option<Timed<f32>>,
    pub outside: Option<Timed<f32>>,
    /// The oil's, bar.
    pub pressure: Option<Timed<f32>>,
    pub gear: Option<Timed<Gear>>,
    /// V.
    pub battery: Option<Timed<f32>>,
    /// l.
    pub fuel: Option<Timed<f32>>,
    /// km.
    pub range: Option<Timed<f32>>,
    /// l/100 km and km since the engine was started.
    pub consumption: Option<Timed<f32>>,
    pub distance: Option<Timed<f32>>,
    /// A tyre is flat, by the car's own monitor.
    pub flat: Option<Timed<bool>>,
}

/// The selector lever, with the gear where the car says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gear {
    Park,
    Reverse,
    Neutral,
    Drive(Option<u8>),
    /// The driver changes the gears.
    Manual(Option<u8>),
    /// Not known: the car's own byte, so that it can be read off.
    Other(u8),
}

impl std::fmt::Display for Gear {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Park => f.write_str("P"),
            Self::Reverse => f.write_str("R"),
            Self::Neutral => f.write_str("N"),
            Self::Drive(None) => f.write_str("D"),
            Self::Drive(Some(gear)) => write!(f, "D{gear}"),
            Self::Manual(None) => f.write_str("M"),
            Self::Manual(Some(gear)) => write!(f, "M{gear}"),
            Self::Other(byte) => write!(f, "x{byte:02X}"),
        }
    }
}

/// The time of day as the car said it once; it goes on by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarClock {
    of_day: Duration,
    then: Instant,
}

impl CarClock {
    /// `seconds` of the day at `then`.
    pub fn new(seconds: u64, then: Instant) -> Self {
        Self { of_day: Duration::from_secs(seconds), then }
    }

    fn at(self, now: Instant) -> Duration {
        self.of_day + now.saturating_duration_since(self.then)
    }

    /// "HH:MM"
    pub fn text(self, now: Instant) -> String {
        let of_day = self.at(now).as_secs() % 86_400;
        format!("{:02}:{:02}", of_day / 3600, of_day / 60 % 60)
    }

    /// Until its next minute, and a little more.
    pub fn next_minute(self, now: Instant) -> Duration {
        let into = self.at(now).as_millis() as u64 % 60_000;
        Duration::from_millis(60_000 - into + 20)
    }
}

/// The value, unless it is too old.
pub fn at<T: Copy>(value: Option<Timed<T>>, now: Instant) -> Option<T> {
    value.filter(|v| now < v.until).map(|v| v.value)
}

/// One message of the car.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Message {
    /// 0: the car's; 1: the head unit's.
    pub bus: u8,
    pub id: u32,
    /// Its bytes, FF where it has none.
    pub d: [u8; 8],
    pub len: usize,
    /// When the car sent it, to a second.
    pub sent: Instant,
    /// When it came here.
    pub heard: Instant,
}

impl Message {
    /// A listener line, if it is one: `None` for any other, `Some(None)` for one that is not whole.
    /// `now`: when the line came.
    pub fn read(line: &Value, now: Instant) -> Option<Option<Self>> {
        if line["signal"] != "can" {
            return None;
        }
        let read = || {
            // (no car here has the long ids; one is not taken for a short one)
            if line["ext"] == true {
                return None;
            }
            let bytes = line["d"].as_array().filter(|b| b.len() <= 8)?;
            let mut d = [0xff; 8];
            for (to, from) in d.iter_mut().zip(bytes) {
                *to = from.as_u64()?.try_into().ok()?;
            }
            let age = Duration::from_secs(line["age"].as_u64()?);
            Some(Self {
                bus: line["bus"].as_u64()?.try_into().ok()?,
                id: line["id"].as_u64()?.try_into().ok()?,
                d,
                len: bytes.len(),
                // (a machine that has run for less than that: as if it came now)
                sent: now.checked_sub(age).unwrap_or(now),
                heard: now,
            })
        };
        Some(read())
    }

    /// `value`, good for `life` seconds after the car sent it.
    pub fn good<T>(&self, value: T, life: u64) -> Option<Timed<T>> {
        Some(Timed { value, until: self.sent + Duration::from_secs(life) })
    }
}

/// A message the MCU shall pass on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub bus: u8,
    pub id: u32,
    /// The least time between two of them, in 0.1 s.
    pub every: u8,
    /// Only those whose first byte, masked, is this; mask 0: all.
    pub mask: u8,
    pub value: u8,
}

/// One of the car's own bus, every so many tenths of a second at most.
pub const fn of_car(id: u32, every: u8) -> Entry {
    Entry { bus: 0, id, every, mask: 0, value: 0 }
}

/// What a message changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    Nothing,
    /// Only what changes all the time and nobody but the gauges uses.
    Gauges,
    /// Something for the phone or the warnings as well.
    All,
}

/// One message of the controller. Such an MCU passes on presses only, and only those
/// made while our picture is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knock {
    /// Pressed just now, if it is one that can be used here.
    pub button: Option<Button>,
    /// Another number than before: not the same press said once more.
    pub count: u8,
}

/// The car's motion as it says so itself, ten times a second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// 0.1 km/h
    pub speed: u16,
    /// 0.025 m/s²: getting faster, and to the right in a right turn.
    pub along: i16,
    pub across: i16,
    pub backwards: bool,
    /// The message's own count, 0 to 14 (`timers::Steps`).
    pub count: u8,
}

/// Latitude and longitude, 180/2^31 degrees.
#[derive(Clone, Copy, PartialEq)]
pub struct Position(pub i32, pub i32);

/// Not where: that is not to end up in a printed line.
impl std::fmt::Debug for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a position")
    }
}

/// What only the drive recorder uses (`drives.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Told {
    Motion(Motion),
    /// The fuel injected so far, µl; it goes round.
    Fuel(u16),
    /// The car's clock, s since 1970 as if its local time were UTC.
    Clock(i64),
    Place(Position),
}

/// Who listens now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct For {
    /// The gauges are to be seen.
    pub gauges: bool,
    /// The buttons that have a purpose here: the steering wheel's, or the controller's too.
    pub buttons: Holds,
    /// The drive recorder records, or one of its live pages is open.
    pub drives: bool,
    /// The front camera shows or may open: speed and Park close it.
    pub camera: bool,
}

/// A value of the gauges' pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gauge {
    Oil,
    OilPressure,
    Coolant,
    Gear,
    Battery,
    Outside,
    Power,
    Torque,
    Pedal,
    /// Estimated; only with a supercharger.
    Boost,
    Range,
    Fuel,
    EngineSpeed,
    /// Since the engine was started, as the next.
    Consumption,
    Distance,
}

/// One large value with a bar, the others beside it: three, or six on a wide screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GaugePage {
    pub main: Gauge,
    pub others: &'static [Gauge],
}

/// What a car has of what the interface can show: its pages and rows follow from this.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offers {
    /// The gauges' pages; empty: the interface's own, which need nearly all [`Readings`].
    pub pages: &'static [GaugePage],
    /// The oil is called cold below the first, hot from the second on, °C.
    pub oil: Option<(f32, f32)>,
    /// How much fuel the tank holds, in l.
    pub tank: f32,
    /// Engine speed, torque and pedal: the engine and a supercharger can be chosen.
    pub engine: bool,
    /// Its motion: drive recorder and timers.
    pub drives: bool,
    /// It can be asked for its fault codes, and this build knows them.
    pub faults: bool,
    pub warnings: bool,
    /// The steering wheel's buttons, or the controller's.
    pub buttons: bool,
    /// Those that are the same in each of these cars, by name: the settings have a row for each.
    /// Empty: they differ, and the driver presses the one that is meant.
    pub named: &'static [(Button, &'static str)],
    /// The buttons that accept and end a call, where the wheel has one for each. What they do is
    /// not up to the driver: calls and the phone's assistant, see core's `call_button`.
    pub calls: Option<[Button; 2]>,
    /// The original radio hears all of them by itself: the MCU only keeps them from the unit's
    /// own functions, and what the radio does with one it does too.
    pub radio_hears: bool,
    /// Its values may go to the phone.
    pub phone: bool,
    /// Its MCU application may be one that shows the front or the rear camera on request.
    pub camera: bool,
}

/// All there is.
pub const ALL: Offers =
    Offers { pages: &[], oil: None, tank: f32::INFINITY, engine: true, drives: true, faults: true, warnings: true, buttons: true, named: &[], calls: None, radio_hears: false, phone: true, camera: true };

/// Gauges and no more: a car names what it has besides.
pub const GAUGES: Offers = Offers { engine: false, drives: false, faults: false, warnings: false, buttons: false, phone: false, camera: false, ..ALL };

/// What the messages of one family of cars mean. A car has to say what it offers, what it
/// needs and what it reads; the rest it leaves out if it does not have it.
pub trait Decoder {
    fn offers(&self) -> &'static Offers;
    /// Which messages it needs now, those first that matter most: an MCU with fewer slots gets no more.
    fn list(&self, for_: For, now: Instant) -> Vec<Entry>;
    fn hear(&mut self, message: &Message, now: Instant) -> News;
    /// What the drive recorder uses of it, after [`Decoder::hear`].
    fn drive(&self, _message: &Message) -> Option<Told> {
        None
    }
    /// Whether the lever is in Park; `None`: another message, or not known.
    fn parked(&self, _message: &Message) -> Option<bool> {
        None
    }
    /// The messages with the steering wheel's buttons, a bit each that is set while
    /// it is down, on the car's own bus and without a checksum (`wheel.rs`).
    fn wheel(&self) -> &'static [u32] {
        &[]
    }
    /// Every bit of those that can be a button; no other is taken for one. With an
    /// MCU that can hold the controller's back ([`Holds::Controller`]) those as well.
    fn button_bits(&self, _holds: Holds) -> &'static [Button] {
        &[]
    }
    /// What a message of the controller says; `None`: it is another message.
    fn controller(&self, _message: &Message) -> Option<Knock> {
        None
    }
    fn readings(&self) -> Readings;
    /// The time of day, once the car has said it.
    fn clock(&self) -> Option<CarClock> {
        None
    }
    /// Its date and time as it counts them, in s since 1970 there, and when it said so.
    /// In the car's own zone, and the date may never have been set.
    fn calendar(&self) -> Option<(i64, Instant)> {
        None
    }
    /// The numbers of the warnings the car shows now; `None` while that is not known.
    fn warnings(&self, _now: Instant) -> Option<Vec<u16>> {
        None
    }
    /// What the phone can use besides the readings, as core's signals; null: not
    /// known. `clock`: the time in ms since 1970, if the phone has set it.
    fn phone(&self, _now: Instant, _clock: Option<i64>) -> Map<String, Value> {
        Map::new()
    }
}

/// What the MCU says it can do, if the line is that.
pub fn mcu(line: &Value) -> Option<(Mcu, Option<Box<dyn Decoder>>)> {
    if line["signal"] != "mcu" {
        return None;
    }
    Some(match line["format"].as_u64() {
        Some(FORMAT) => match line["platform"].as_str().and_then(crate::by_platform) {
            Some(decoder) => (Mcu::Ready, Some(decoder)),
            None => (Mcu::OtherCar, None),
        },
        Some(newer) if newer > FORMAT => (Mcu::TooNew, None),
        _ => (Mcu::TooOld, None),
    })
}

/// Which build of an MCU the line is from ("bmw-cic 2.1.5": platform, format,
/// minor number, build), to tell it from another; what it does not say is a "?".
pub fn build(line: &Value) -> String {
    let number = |key: &str| line[key].as_u64().map_or("?".into(), |n| n.to_string());
    // (it goes on one line of a file)
    let plain = |c: &char| c.is_ascii_alphanumeric() || *c == '-';
    let platform: String = line["platform"].as_str().unwrap_or("?").chars().filter(plain).collect();
    format!("{platform} {}.{}.{}", number("format"), number("minor"), number("build"))
}

/// How many messages the MCU of the line above can pass on. It refuses a longer list as a whole.
pub fn slots(line: &Value) -> Option<usize> {
    line["slots"].as_u64().map(|n| n as usize)
}

/// The buttons the MCU of the line above can hold back, by its minor number.
pub fn holds(line: &Value) -> Holds {
    match line["minor"].as_u64() {
        None | Some(0) => Holds::None,
        Some(1 | 2) => Holds::Wheel,
        Some(_) => Holds::Controller,
    }
}

/// It can show the front or the rear camera on request: bit 2 of its flags.
pub fn cameras(line: &Value) -> bool {
    line["flags"].as_u64().is_some_and(|flags| flags & 4 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::message;
    use serde_json::json;

    #[test]
    fn what_is_a_message() {
        let t = Instant::now() + Duration::from_secs(1000);
        let m = message(1, 0x34a, 3, "0102", t);
        assert_eq!((m.bus, m.id, m.len, m.d), (1, 0x34a, 2, [1, 2, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]));
        assert_eq!(m.sent, t - Duration::from_secs(3));
        assert_eq!(message(0, 1, 0, "", t).len, 0);
        assert_eq!(Message::read(&json!({"signal": "car", "rpm": 1}), t), None);
        for odd in [
            json!({"signal": "can"}),
            json!({"signal": "can", "bus": 0, "id": 797, "age": 0}),
            json!({"signal": "can", "bus": 0, "id": 797, "age": 0, "d": [1, 2, 3, 4, 5, 6, 7, 256]}),
            json!({"signal": "can", "bus": 0, "id": 797, "age": 0, "d": [0, 0, 0, 0, 0, 0, 0, 0, 0]}),
            json!({"signal": "can", "bus": 0, "id": 797, "ext": true, "age": 0, "d": [1]}),
            json!({"signal": "can", "id": 797, "cic": false, "age": 0, "d": [1]}),
        ] {
            assert_eq!(Message::read(&odd, t), Some(None), "{odd}");
        }
    }

    #[test]
    fn values_grow_old_by_themselves() {
        let t = Instant::now() + Duration::from_secs(1000);
        let v = message(0, 1, 2, "", t).good(5.0, 10);
        assert_eq!((at(v, t), at(v, t + Duration::from_secs(7)), at(v, t + Duration::from_secs(8))), (Some(5.0), Some(5.0), None));
        assert_eq!(at::<f32>(None, t), None);
    }

    #[test]
    fn what_the_mcu_can_do() {
        let said = |line: Value| mcu(&line).map(|(mcu, decoder)| (mcu, decoder.is_some()));
        assert_eq!(said(json!({"signal": "mcu", "format": 2, "minor": 7, "build": 4, "slots": 32, "platform": "bmw-cic"})), Some((Mcu::Ready, true)));
        assert_eq!(said(json!({"signal": "mcu", "format": 2, "platform": "porsche-pcm31"})), Some((Mcu::OtherCar, false)));
        assert_eq!(said(json!({"signal": "mcu", "format": 2, "minor": 1, "build": 4, "slots": 9, "platform": "porsche-pcm30"})), Some((Mcu::Ready, true)));
        assert_eq!(said(json!({"signal": "mcu", "format": 2})), Some((Mcu::OtherCar, false)));
        assert_eq!(said(json!({"signal": "mcu", "format": 1})), Some((Mcu::TooOld, false)));
        assert_eq!(said(json!({"signal": "mcu", "car": 255, "relay": true})), Some((Mcu::TooOld, false)), "an earlier kernel image");
        assert_eq!(said(json!({"signal": "mcu", "format": 3, "platform": "bmw-cic"})), Some((Mcu::TooNew, false)));
        assert_eq!(said(json!({"signal": "reverse", "on": true})), None);
    }

    #[test]
    fn each_build_of_an_mcu_has_its_name() {
        let line = |minor, build| json!({"signal": "mcu", "format": 2, "minor": minor, "build": build, "slots": 32, "platform": "bmw-cic"});
        assert_eq!(build(&line(1, 5)), "bmw-cic 2.1.5");
        assert_ne!(build(&line(0, 4)), build(&line(1, 5)));
        assert_eq!(build(&json!({"signal": "mcu", "platform": "a\nmcu=1"})), "amcu1 ?.?.?");
        assert!(!build(&json!({"signal": "mcu"})).is_empty());
    }

    #[test]
    fn which_buttons_an_mcu_can_hold_back() {
        let of = |minor| holds(&json!({"signal": "mcu", "format": 2, "minor": minor}));
        assert_eq!([0, 1, 2, 3, 9].map(of), [Holds::None, Holds::Wheel, Holds::Wheel, Holds::Controller, Holds::Controller]);
        assert_eq!(holds(&json!({"signal": "mcu", "format": 2})), Holds::None);
        assert_eq!((slots(&json!({"slots": 9})), slots(&json!({}))), (Some(9), None));
    }
}
