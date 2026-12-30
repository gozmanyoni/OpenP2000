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
//! For another car: a file like `bmw.rs`, and a line in [`decoder`].

use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use livi_ui_model::settings::buttons::{Button, Holds};
use livi_ui_model::settings::telemetry::Mcu;
use serde_json::{Map, Value};

/// The format this build speaks. An MCU with another one is not asked.
pub const FORMAT: u64 = 2;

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
    /// V.
    pub battery: Option<Timed<f32>>,
    /// l.
    pub fuel: Option<Timed<f32>>,
    /// km.
    pub range: Option<Timed<f32>>,
    /// A tyre is flat, by the car's own monitor.
    pub flat: Option<Timed<bool>>,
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
}

/// What the messages of one family of cars mean.
pub trait Decoder {
    /// Which messages it needs now, [`Mcu`]'s slots at most.
    fn list(&self, for_: For, now: Instant) -> Vec<Entry>;
    fn hear(&mut self, message: &Message, now: Instant) -> News;
    /// What the drive recorder uses of it, after [`Decoder::hear`].
    fn drive(&self, message: &Message) -> Option<Told>;
    /// The messages with the steering wheel's buttons, a bit each that is set while
    /// it is down, on the car's own bus and without a checksum (`wheel.rs`).
    fn wheel(&self) -> &'static [u32];
    /// Every bit of those that can be a button: all that are not set at rest. With an
    /// MCU that can hold the controller's back ([`Holds::Controller`]) those as well.
    fn button_bits(&self, holds: Holds) -> &'static [Button];
    /// What a message of the controller says; `None`: it is another message.
    fn controller(&self, message: &Message) -> Option<Knock>;
    fn readings(&self) -> Readings;
    /// How much fuel the tank holds, in l.
    fn tank(&self) -> f32;
    /// The numbers of the warnings the car shows now; `None` while that is not known.
    fn warnings(&self, now: Instant) -> Option<Vec<u16>>;
    /// What the phone can use besides the readings, as core's signals; null: not
    /// known. `clock`: the time in ms since 1970, if the phone has set it.
    fn phone(&self, now: Instant, clock: Option<i64>) -> Map<String, Value>;
}

/// By the name the MCU gives itself: maker, then head unit.
fn decoder(platform: &str) -> Option<Box<dyn Decoder>> {
    match platform.split_once('-')?.0 {
        "bmw" => Some(Box::new(super::bmw::Bmw::default())),
        _ => None,
    }
}

/// What the MCU says it can do, if the line is that.
pub fn mcu(line: &Value) -> Option<(Mcu, Option<Box<dyn Decoder>>)> {
    if line["signal"] != "mcu" {
        return None;
    }
    Some(match line["format"].as_u64() {
        Some(FORMAT) => match line["platform"].as_str().and_then(decoder) {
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

/// The buttons the MCU of the line above can hold back, by its minor number.
pub fn holds(line: &Value) -> Holds {
    match line["minor"].as_u64() {
        None | Some(0) => Holds::None,
        Some(1 | 2) => Holds::Wheel,
        Some(_) => Holds::Controller,
    }
}

// ----------------------------------------------------------- asking for it all

/// How long the MCU goes on after it was last asked, and how often it is.
const LEASE: &str = "30";
const ASK_EVERY: Duration = Duration::from_secs(10);
/// The same for buttons held back: short, so that they are the car's again soon
/// after this program stops for whatever reason.
const HOLD: &str = "6";
const HOLD_EVERY: Duration = Duration::from_secs(3);

/// What the MCU is asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wish {
    pub list: Vec<Entry>,
    /// Held back from the head unit now; only for an MCU that [`holds`].
    pub buttons: Vec<Button>,
    /// Nothing is to be asked (any more): the driver withdrew it. What the MCU
    /// still passes on ends with its lease; buttons are let go at once.
    pub quiet: bool,
}

/// Asks the MCU for the car's messages over and over, on a thread of its own.
#[derive(Default)]
pub struct Asker {
    shared: Option<Arc<(Mutex<Wish>, Condvar)>>,
    /// The buttons the MCU was last told to hold back.
    held: Arc<Mutex<Vec<Button>>>,
}

impl Asker {
    /// Asks for nothing more, if it ever did.
    pub fn stop(&mut self) {
        if self.shared.is_some() {
            self.follow(Wish { quiet: true, ..Wish::default() });
        }
    }

    /// The MCU was told to hold back just these.
    pub fn holds(&self, buttons: &[Button]) -> bool {
        *self.held.lock().unwrap_or_else(|e| e.into_inner()) == buttons
    }

    pub fn follow(&mut self, wish: Wish) {
        let Some(shared) = &self.shared else {
            let shared = Arc::new((Mutex::new(wish), Condvar::new()));
            let theirs = shared.clone();
            let held = self.held.clone();
            match std::thread::Builder::new().name("car-data".into()).spawn(move || run(&theirs, &held)) {
                Ok(_) => self.shared = Some(shared),
                Err(e) => println!("[telemetry] nobody asks for car data: {e}"),
            }
            return;
        };
        let mut now = shared.0.lock().unwrap_or_else(|e| e.into_inner());
        if *now != wish {
            *now = wish;
            shared.1.notify_one();
        }
    }
}

/// The list as `p2000-mcu-ready --listen` takes it.
fn words(list: &[Entry]) -> String {
    let word = |e: &Entry| format!("{:08x}{:02x}{:02x}{:02x}", u32::from(e.bus) << 29 | e.id, e.every, e.mask, e.value);
    list.iter().map(word).collect::<Vec<_>>().join(",")
}

/// The buttons as `--rules` takes them, with the mark to hold them back.
fn rules(buttons: &[Button]) -> String {
    let rule = |b: &Button| format!("{:08x}{:02x}{:02x}00", b.id, 0x80 | b.byte, b.bit);
    buttons.iter().map(rule).collect::<Vec<_>>().join(",")
}

/// What is to be sent next, and when after that at the latest.
#[derive(Default)]
struct Turn {
    asked: Option<(Vec<Entry>, Instant)>,
    held: Option<(Vec<Button>, Instant)>,
}

impl Turn {
    /// The tool's arguments, a line for each call.
    fn due(&mut self, wish: &Wish, now: Instant) -> Vec<Vec<String>> {
        let line = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let mut out = Vec::new();
        if wish.quiet {
            self.asked = None;
            if self.held.take().is_some() {
                out.push(line(&["--hold", "0", "--send"]));
            }
            return out;
        }
        // (others, or none: the ones before are let go first)
        if self.held.as_ref().is_some_and(|(buttons, _)| wish.buttons != *buttons) {
            out.push(line(&["--hold", "0", "--send"]));
            self.held = None;
        }
        if !wish.buttons.is_empty() && !self.held.as_ref().is_some_and(|(_, at)| now < *at + HOLD_EVERY) {
            out.push(line(&["--hold", HOLD, "--rules", &rules(&wish.buttons), "--send"]));
            self.held = Some((wish.buttons.clone(), now));
        }
        if !self.asked.as_ref().is_some_and(|(list, at)| *list == wish.list && now < *at + ASK_EVERY) {
            out.push(line(&["--car-data", LEASE, "--listen", &words(&wish.list), "--send"]));
            self.asked = Some((wish.list.clone(), now));
        }
        out
    }

    fn rest(&self, now: Instant) -> Duration {
        let ask = self.asked.as_ref().map(|(_, at)| *at + ASK_EVERY);
        let hold = self.held.as_ref().map(|(_, at)| *at + HOLD_EVERY);
        ask.into_iter().chain(hold).min().map_or(ASK_EVERY, |at| at.saturating_duration_since(now))
    }
}

fn run((ask, changed): &(Mutex<Wish>, Condvar), held: &Mutex<Vec<Button>>) {
    super::telemetry::lowest_priority();
    let tool = std::env::var_os("OPENP2000_MCU_READY")
        .unwrap_or_else(|| livi_ui_model::settings::car_setting::TOOL.into());
    let mut turn = Turn::default();
    loop {
        let said = ask.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut told = None;
        for arguments in turn.due(&said, Instant::now()) {
            let of_buttons = arguments[0] == "--hold";
            match Command::new(&tool).args(&arguments).stdin(Stdio::null()).stdout(Stdio::null()).status() {
                Ok(status) if !status.success() => println!("[telemetry] asking the MCU ({}): {status}", arguments[0]),
                Err(e) => println!("[telemetry] cannot ask the MCU: {e}"),
                Ok(_) if of_buttons && arguments[1] == "0" => told = Some(Vec::new()),
                Ok(_) if of_buttons => told = Some(said.buttons.clone()),
                Ok(_) => {}
            }
        }
        // Only after the whole turn: the MCU is to report the buttons too before a row
        // asks for a press.
        if let Some(told) = told {
            let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
            if *held != told {
                *held = told;
                drop(held);
                super::redraw_later()();
            }
        }
        let now = ask.lock().unwrap_or_else(|e| e.into_inner());
        drop(changed.wait_timeout_while(now, turn.rest(Instant::now()), |now| *now == said));
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// A message as if the listener had written it, `age` seconds old.
    pub fn message(bus: u8, id: u32, age: u64, hex: &str, now: Instant) -> Message {
        let hex = hex.replace(' ', "");
        let d: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        Message::read(&json!({"signal": "can", "bus": bus, "id": id, "age": age, "d": d}), now).unwrap().unwrap()
    }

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
    fn how_the_mcu_is_asked() {
        let part = Entry { bus: 0, id: 0x336, every: 1, mask: 0x0f, value: 2 };
        assert_eq!(words(&[of_car(0xaa, 2), part, Entry { bus: 1, ..of_car(0x34a, 10) }]), "000000aa020000,00000336010f02,2000034a0a0000");
        assert_eq!(words(&[]), "");
    }

    #[test]
    fn a_button_is_held_back_only_as_long_as_it_is_wished() {
        let (t, s) = (Instant::now(), Duration::from_secs);
        let button = Button { id: 0x1d6, byte: 1, bit: 0x40 };
        assert_eq!(rules(&[button, Button { byte: 0, bit: 8, ..button }]), "000001d6814000,000001d6800800");
        let (off, on) = (Wish::default(), Wish { buttons: vec![button], ..Wish::default() });
        let mut turn = Turn::default();
        let mut said = |wish: &Wish, at| turn.due(wish, t + at).iter().map(|l| l[..2].join(" ")).collect::<Vec<_>>();
        assert_eq!(said(&off, s(0)), ["--car-data 30"], "an MCU that cannot is never told of buttons");
        assert_eq!(said(&on, s(1)), ["--hold 6"]);
        assert_eq!(said(&on, s(3)), [""; 0]);
        assert_eq!(said(&on, s(4)), ["--hold 6"], "well before it ends");
        assert_eq!(said(&off, s(5)), ["--hold 0"], "at once");
        assert_eq!(said(&off, s(9)), [""; 0]);
        assert_eq!(said(&on, s(10)), ["--hold 6", "--car-data 30"], "the buttons first: a press may be next");
        let other = Wish { buttons: vec![Button { bit: 0x10, ..button }], ..Wish::default() };
        assert_eq!(said(&other, s(11)), ["--hold 0", "--hold 6"]);
        assert_eq!(turn.rest(t + s(12)), s(2));
        let quiet = Wish { quiet: true, ..Wish::default() };
        let mut said = |wish: &Wish, at| turn.due(wish, t + at).iter().map(|l| l[..2].join(" ")).collect::<Vec<_>>();
        assert_eq!(said(&quiet, s(13)), ["--hold 0"], "withdrawn: let go");
        assert_eq!(said(&quiet, s(60)), [""; 0], "and nothing more is asked");
        assert_eq!(said(&off, s(61)), ["--car-data 30"], "until it is accepted again");
        let of = |minor| holds(&json!({"signal": "mcu", "format": 2, "minor": minor}));
        assert_eq!([0, 1, 2, 3, 9].map(of), [Holds::None, Holds::Wheel, Holds::Wheel, Holds::Controller, Holds::Controller]);
        assert_eq!(holds(&json!({"signal": "mcu", "format": 2})), Holds::None);
    }
}
