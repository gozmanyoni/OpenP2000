// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Asks the MCU for the car's messages (openp2000-cars says which). Nothing is sent to the car.

use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use openp2000_cars::decoder::{Button, Entry};

/// How long the MCU goes on after it was last asked, and how often it is.
const LEASE: &str = "30";
const ASK_EVERY: Duration = Duration::from_secs(10);
/// The same for buttons held back: short, so that they are the car's again soon
/// after this program stops for whatever reason.
const HOLD: &str = "6";
const HOLD_EVERY: Duration = Duration::from_secs(3);
/// A camera: the tool asks for 3 s.
const CAMERA_EVERY: Duration = Duration::from_secs(1);

/// The camera an MCU that can is asked for (`features/reverse/camera_switch.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Camera {
    /// Another number with each start of the MCU, which then has to be asked anew what it shows.
    pub start: u32,
    /// 1 rear or 2 front, and the round it is for; `None`: none, as the MCU has it itself.
    pub show: Option<(u8, u8)>,
}

/// What the MCU is asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wish {
    pub list: Vec<Entry>,
    /// Held back from the head unit now; only for an MCU that [`holds`].
    pub buttons: Vec<Button>,
    /// Only for an MCU that can show one.
    pub camera: Option<Camera>,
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
    /// How many messages the MCU can pass on, once it has said so.
    pub slots: Option<usize>,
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
        let wish = fitted(wish, self.slots);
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

/// No more than the MCU has room for: it would refuse all of it.
fn fitted(mut wish: Wish, slots: Option<usize>) -> Wish {
    wish.list.truncate(slots.unwrap_or(usize::MAX));
    wish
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
    shown: Option<(Camera, Instant)>,
}

impl Turn {
    /// The tool's arguments, a line for each call.
    fn due(&mut self, wish: &Wish, now: Instant) -> Vec<Vec<String>> {
        let line = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let mut out = Vec::new();
        let camera = if wish.quiet { None } else { wish.camera };
        match (camera, self.shown) {
            (Some(new), Some((old, at))) if new == old && (new.show.is_none() || now < at + CAMERA_EVERY) => {}
            (Some(new), _) => {
                out.push(match new.show {
                    Some((view, round)) => line(&["--camera", if view == 1 { "rear" } else { "front" }, "--round", &round.to_string(), "--send"]),
                    None => line(&["--camera", "off", "--send"]),
                });
                self.shown = Some((new, now));
            }
            (None, _) => {
                if self.shown.take().is_some_and(|(old, _)| old.show.is_some()) {
                    out.push(line(&["--camera", "off", "--send"]));
                }
            }
        }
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
        let camera = self.shown.filter(|(c, _)| c.show.is_some()).map(|(_, at)| at + CAMERA_EVERY);
        ask.into_iter().chain(hold).chain(camera).min().map_or(ASK_EVERY, |at| at.saturating_duration_since(now))
    }
}

fn run((ask, changed): &(Mutex<Wish>, Condvar), held: &Mutex<Vec<Button>>) {
    crate::telemetry::lowest_priority();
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
                crate::redraw_later()();
            }
        }
        let now = ask.lock().unwrap_or_else(|e| e.into_inner());
        drop(changed.wait_timeout_while(now, turn.rest(Instant::now()), |now| *now == said));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openp2000_cars::decoder::of_car;

    #[test]
    fn how_the_mcu_is_asked() {
        let part = Entry { bus: 0, id: 0x336, every: 1, mask: 0x0f, value: 2 };
        assert_eq!(words(&[of_car(0xaa, 2), part, Entry { bus: 1, ..of_car(0x34a, 10) }]), "000000aa020000,00000336010f02,2000034a0a0000");
        assert_eq!(words(&[]), "");
        let wish = Wish { list: (0..12).map(|id| of_car(id, 1)).collect(), ..Wish::default() };
        let length = |slots| fitted(wish.clone(), slots).list.len();
        assert_eq!([None, Some(9), Some(32)].map(length), [12, 9, 12], "a longer list would be refused as a whole");
    }

    #[test]
    fn a_camera_is_asked_for_every_second_and_let_go_at_once() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let wish = |start, show| Wish { camera: Some(Camera { start, show }), ..Wish::default() };
        let mut turn = Turn::default();
        let mut said = |wish: &Wish, at| {
            let lines = turn.due(wish, t + ms(at)).iter().map(|l| l.join(" ")).filter(|l| l.starts_with("--camera")).collect::<Vec<_>>();
            (lines.join("; "), turn.rest(t + ms(at)))
        };
        let (off, front) = ("--camera off --send", "--camera front --round 7 --send");
        assert_eq!(said(&Wish::default(), 0).0, "", "an MCU that cannot hears nothing of it");
        assert_eq!(said(&wish(1, None), 0), (off.into(), ASK_EVERY), "asked what it shows");
        assert_eq!(said(&wish(1, None), 5000).0, "", "once");
        assert_eq!(said(&wish(1, Some((2, 7))), 5100), (front.into(), CAMERA_EVERY));
        assert_eq!(said(&wish(1, Some((2, 7))), 5900), (String::new(), ms(200)));
        assert_eq!(said(&wish(1, Some((2, 7))), 6100).0, front);
        assert_eq!(said(&wish(1, Some((1, 7))), 6200).0, "--camera rear --round 7 --send");
        assert_eq!(said(&wish(1, None), 6300).0, off);
        assert_eq!(said(&wish(2, None), 6400).0, off, "the MCU started anew");
        said(&wish(2, Some((2, 1))), 6500);
        let quiet = Wish { quiet: true, ..wish(2, Some((2, 1))) };
        assert_eq!((said(&quiet, 6600).0, said(&quiet, 9000).0), (off.into(), String::new()), "withdrawn");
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
    }
}
