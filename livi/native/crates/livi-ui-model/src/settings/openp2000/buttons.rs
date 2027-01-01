// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Car > Wheel buttons, with an MCU application
// that knows the controller's too "Wheel and controller buttons". Which buttons a car
// has, and which its original radio has no use for, differs from car to car. So
// none is built in: an empty row's page waits for a press as it opens, then the
// driver chooses what it does here. With a button set, a push on it waits for another. A button that does something here is taken from the
// original radio, or that would do its own thing with the press in the background.
// Only an MCU application that can hold a button back does so (openp2000-mcu,
// [`Holds`]), and only while our picture is on the screen; with another the
// page says that the radio gets it too, as it does in a car whose radio hears the wheel
// by itself (the Porsche). No other part of the car is kept from it.
// Where the buttons are the same in every such car ([`Offers::named`], the Porsche again) the
// page has a row for each, by its name, and nothing is learned.
//
// A line for each in the telemetry settings' file (telemetry.rs):
//
//   button1=1d6:1:10:next-page    message, byte, the button's bit there (hex),
//                                 action; `:pass` or `:hold` after it is a test
//                                 build's and says nothing now

pub use openp2000_cars::bmw::CONTROLLER;
pub use openp2000_cars::decoder::{Button, Holds, Offers};
use serde_json::{Map, Value, json};

use crate::settings::node::{Condition, Label, Node, text_choice};
use crate::settings::view::Change;

/// The config object of the rows (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Buttons";
pub const ROUTE: &str = "wheelButtons";
/// As many as there are rows; the MCU takes 8.
pub const SLOTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Nothing,
    NextPage,
    PreviousPage,
    PlayPause,
    NextTrack,
    PreviousTrack,
    Home,
    /// On the phone: CarPlay's home screen or Android Auto's, and its apps.
    PhoneHome,
    Maps,
    Phone,
    Music,
    Call,
    /// Of the drive recorder, while it records.
    Lap,
    /// Shows and closes it; only with an MCU that can switch ([`Offers::camera`]).
    FrontCamera,
}

const ACTS: [(Act, &str, &str); 14] = [
    (Act::Nothing, "nothing", "Nothing"),
    (Act::NextPage, "next-page", "Next telemetry page"),
    (Act::PreviousPage, "previous-page", "Previous telemetry page"),
    (Act::PlayPause, "play-pause", "Play or pause"),
    (Act::NextTrack, "next-track", "Next track"),
    (Act::PreviousTrack, "previous-track", "Previous track"),
    (Act::Home, "home", "Home screen"),
    (Act::PhoneHome, "phone-home", "CarPlay home"),
    (Act::Maps, "maps", "Maps app"),
    (Act::Phone, "phone", "Phone app"),
    (Act::Music, "music", "Music app"),
    (Act::Call, "call", "Answer or end call"),
    (Act::Lap, "lap", "Lap, while recording"),
    (Act::FrontCamera, "front-camera", "Front camera"),
];

impl Act {
    fn key(self) -> &'static str {
        ACTS.iter().find(|a| a.0 == self).map_or("nothing", |a| a.1)
    }

    fn name(self) -> &'static str {
        ACTS.iter().find(|a| a.0 == self).map_or("Nothing", |a| a.2)
    }

    fn from_key(key: &str) -> Option<Self> {
        ACTS.iter().find(|a| a.1 == key).map(|a| a.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub button: Option<Button>,
    pub act: Act,
}

pub const EMPTY: Slot = Slot { button: None, act: Act::Nothing };

/// The driver's choices, and the row that waits for a press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buttons {
    pub slots: [Slot; SLOTS],
    learning: Option<usize>,
    /// The row that waited in vain.
    unheard: Option<usize>,
    /// The MCU does not hold the buttons back yet: a press now would be the radio's too.
    pub settling: bool,
}

impl Default for Buttons {
    fn default() -> Self {
        Self { slots: [EMPTY; SLOTS], learning: None, unheard: None, settling: false }
    }
}

/// The rows' keys and paths, a set for each.
struct Keys {
    route: &'static str,
    title: &'static str,
    sum: [&'static str; 2],
    button: [&'static str; 2],
    act: [&'static str; 2],
    radio: [&'static str; 2],
    /// "no" with nothing to clear: the row is not there.
    clear: [&'static str; 2],
    /// What to look at when no press came; empty else, and the row is not there.
    check: [&'static str; 2],
    heard: Condition,
    nothing: Condition,
}

macro_rules! keys {
    ($n:literal) => {
        Keys {
            route: concat!("wheelButton", $n),
            title: concat!("Button ", $n),
            sum: [concat!("sum", $n), concat!("openp2000Buttons.sum", $n)],
            button: [concat!("button", $n), concat!("openp2000Buttons.button", $n)],
            act: [concat!("act", $n), concat!("openp2000Buttons.act", $n)],
            radio: [concat!("radio", $n), concat!("openp2000Buttons.radio", $n)],
            clear: [concat!("clear", $n), concat!("openp2000Buttons.clear", $n)],
            check: [concat!("check", $n), concat!("openp2000Buttons.check", $n)],
            heard: Condition::Matches(&[(concat!("openp2000Buttons.check", $n), &[""])]),
            nothing: Condition::Matches(&[(concat!("openp2000Buttons.clear", $n), &["no"])]),
        }
    };
}

const KEYS: [Keys; SLOTS] = [keys!("1"), keys!("2"), keys!("3"), keys!("4"), keys!("5"), keys!("6"), keys!("7"), keys!("8")];
const CLEAR_ALL: &str = "clearAll";
const CLEAR_ALL_PATH: &str = "openp2000Buttons.clearAll";
const NOTHING_SET: Condition = Condition::Matches(&[(CLEAR_ALL_PATH, &["no"])]);
/// What the rows that clear read with something to clear, and send.
const YES: &str = "yes";
const NOW: &str = "now";
const LEARN: &str = "learn";

impl Buttons {
    /// Takes a line of the file, if it is one of ours and whole.
    pub fn read(&mut self, line: &str) {
        let parse = || {
            let (n, rest) = line.strip_prefix("button")?.split_once('=')?;
            let slot = KEYS.iter().position(|k| k.button[0].strip_prefix("button") == Some(n))?;
            let parts: Vec<&str> = rest.split(':').collect();
            let ([id, byte, bit, act] | [id, byte, bit, act, "pass" | "hold"]) = parts[..] else { return None };
            let button = Button {
                id: u32::from_str_radix(id, 16).ok().filter(|id| *id < 0x800)?,
                byte: byte.parse().ok().filter(|b| *b < 8)?,
                bit: u8::from_str_radix(bit, 16).ok().filter(|b| b.is_power_of_two())?,
            };
            Some((slot, Slot { button: Some(button), act: Act::from_key(act)? }))
        };
        if let Some((slot, read)) = parse() {
            self.slots[slot] = read;
        }
    }

    /// The same with a slot for each of the car's own buttons, in their order, if it names them.
    pub fn fitted(mut self, named: &[(Button, &str)]) -> Self {
        if !named.is_empty() {
            let had = std::mem::replace(&mut self.slots, [EMPTY; SLOTS]);
            for (slot, (button, _)) in self.slots.iter_mut().zip(named) {
                let act = had.iter().find(|s| s.button == Some(*button)).map_or(Act::Nothing, |s| s.act);
                *slot = Slot { button: Some(*button), act };
            }
        }
        self
    }

    /// The lines of the file.
    pub fn lines(&self) -> String {
        let line = |(keys, slot): (&Keys, &Slot)| {
            let b = slot.button?;
            Some(format!("{}={:x}:{}:{:02x}:{}\n", keys.button[0], b.id, b.byte, b.bit, slot.act.key()))
        };
        KEYS.iter().zip(&self.slots).filter_map(line).collect()
    }

    pub fn learning(&self) -> bool {
        self.learning.is_some()
    }

    pub fn stop_learning(&mut self) -> bool {
        self.unheard = None;
        self.learning.take().is_some()
    }

    /// No press came: the row says so, and waits no more.
    pub fn unheard(&mut self) {
        self.unheard = self.learning.take();
    }

    /// The button the driver pressed. One that another row had moves here.
    pub fn learned(&mut self, button: Button) {
        let Some(slot) = self.learning.take() else { return };
        for (i, other) in self.slots.iter_mut().enumerate() {
            if i != slot && other.button == Some(button) {
                *other = EMPTY;
            }
        }
        self.slots[slot].button = Some(button);
    }

    /// What the rows read. `holds`: what the MCU can keep from the radio. `hears`: the radio
    /// hears them by itself all the same (`Offers::radio_hears`).
    pub fn value(&self, holds: Holds, hears: bool) -> Value {
        let radio = match holds {
            Holds::None => "Gets it too (needs a newer MCU)",
            _ if hears => "Gets it too",
            _ => "",
        };
        let mut out = Map::new();
        for (i, (keys, slot)) in KEYS.iter().zip(&self.slots).enumerate() {
            let waits = self.learning == Some(i);
            let name = match slot.button {
                _ if waits && self.settling => "One moment...".to_string(),
                _ if waits => "Press the button now...".to_string(),
                _ if self.unheard == Some(i) => "None heard, push to retry".to_string(),
                Some(button) if button.id == CONTROLLER && holds < Holds::Controller => {
                    format!("{} (needs a newer MCU)", button.name())
                }
                Some(button) => button.name(),
                None => "Not set".into(),
            };
            let sum = match slot.button {
                None => "Not set",
                Some(_) => slot.act.name(),
            };
            out.insert(keys.sum[0].into(), json!(sum));
            out.insert(keys.button[0].into(), json!(name));
            out.insert(keys.clear[0].into(), json!(if slot.button.is_some() { YES } else { "no" }));
            out.insert(keys.check[0].into(), json!(if self.unheard == Some(i) { "Ignition on? Another button?" } else { "" }));
            out.insert(keys.act[0].into(), json!(slot.act.key()));
            out.insert(keys.radio[0].into(), json!(radio));
        }
        out.insert(CLEAR_ALL.into(), json!(if self.slots == [EMPTY; SLOTS] { "no" } else { YES }));
        Value::Object(out)
    }

    /// Takes what the rows changed; whether that is for the file.
    pub fn change(&mut self, ours: &Value) -> bool {
        let before = self.slots;
        for (i, keys) in KEYS.iter().enumerate() {
            let text = |key: &str| ours.get(key).and_then(Value::as_str);
            if text(keys.button[0]) == Some(LEARN) {
                (self.learning, self.unheard) = (Some(i), None);
            }
            if [keys.clear[0], CLEAR_ALL].iter().any(|key| text(key) == Some(NOW)) {
                (self.learning, self.unheard) = (None, None);
                self.slots[i] = EMPTY;
            }
            let slot = &mut self.slots[i];
            slot.act = text(keys.act[0]).and_then(Act::from_key).unwrap_or(slot.act);
        }
        before != self.slots
    }
}

/// The page. `holds`: as for [`Buttons::value`].
pub fn node(holds: Holds, has: &Offers) -> Node {
    let hears = has.radio_hears;
    let row = |title, path, choices| {
        Node::select(Label::plain(title), path, choices).icon("steering").display_value().page(Label::plain(title))
    };
    let title = if holds == Holds::Controller { "Wheel and controller buttons" } else { "Wheel buttons" };
    if !has.named.is_empty() {
        // (without an action the unit does with it what it did before)
        let acts = || {
            let there = ACTS.iter().filter(|a| (a.0 != Act::Lap || has.drives) && (a.0 != Act::FrontCamera || has.camera));
            there.map(|a| text_choice(if a.0 == Act::Nothing { "Original function" } else { a.2 }, a.1)).collect()
        };
        let mut rows: Vec<Node> = KEYS.iter().zip(has.named).map(|(keys, (_, name))| row(name, keys.act[1], acts())).collect();
        if hears {
            rows.push(row("Original radio", KEYS[0].radio[1], Vec::new()));
        }
        return Node::route(ROUTE, Label::plain(title), rows).icon("steering");
    }
    let page = |keys: &Keys| {
        // (without choices: a push on it waits for the press, see `press`)
        let button = Node::select(Label::plain("Button"), keys.button[1], Vec::new()).icon("steering").display_value();
        let acts = ACTS.iter().filter(|a| a.0 != Act::FrontCamera || has.camera).map(|a| text_choice(a.2, a.1)).collect();
        let clear = Node::select(Label::plain("Clear this button"), keys.clear[1], Vec::new()).icon("steering").hidden(keys.nothing);
        let mut rows = vec![button, row("Action", keys.act[1], acts)];
        if holds == Holds::None || hears {
            // (without choices: it only says so)
            rows.push(row("Original radio", keys.radio[1], Vec::new()));
        }
        rows.push(Node::select(Label::plain("What to check"), keys.check[1], Vec::new()).icon("steering").display_value().hidden(keys.heard));
        rows.push(clear);
        let mut node = Node::route(keys.route, Label::plain(keys.title), rows).icon("steering").display_value();
        node.path = keys.sum[1];
        node
    };
    // (a page of its own, so that one push too many does not clear them)
    let all = Node::select(Label::plain("Clear all buttons"), CLEAR_ALL_PATH, vec![text_choice("Clear all buttons now", NOW)])
        .icon("steering")
        .page(Label::plain("Clear all buttons"))
        .hidden(NOTHING_SET);
    Node::route(ROUTE, Label::plain(title), KEYS.iter().map(page).chain([all]).collect()).icon("steering")
}

/// What a push on the row does at once: a button's waits for its press, one that clears it does.
pub fn press(node: &Node) -> Option<Change> {
    if let Some(keys) = KEYS.iter().find(|k| k.button[1] == node.path) {
        return Some(learn(keys));
    }
    let keys = KEYS.iter().find(|k| k.clear[1] == node.path)?;
    Some(Change::Config(json!({ CONFIG_KEY: { keys.clear[0]: NOW } })))
}

/// Whether the row waits for a press when pushed, not one that clears.
pub fn learns(node: &Node) -> bool {
    KEYS.iter().any(|k| k.button[1] == node.path)
}

fn learn(keys: &Keys) -> Change {
    Change::Config(json!({ CONFIG_KEY: { keys.button[0]: LEARN } }))
}

/// What opening the page does: one of a button that is not set waits for its press.
pub fn opened(node: &Node, buttons: &Buttons) -> Option<Change> {
    let slot = KEYS.iter().position(|k| k.sum[1] == node.path)?;
    buttons.slots[slot].button.is_none().then(|| learn(&KEYS[slot]))
}

/// The row to go on with on a button's page once it has its button: its action, if it has none.
pub fn next(node: &Node, buttons: &Buttons) -> Option<usize> {
    let slot = KEYS.iter().position(|k| k.sum[1] == node.path)?;
    let Slot { button: Some(_), act: Act::Nothing } = buttons.slots[slot] else { return None };
    node.children().iter().position(|c| c.path == KEYS[slot].act[1])
}

/// Whether the node is one button's page or a row's on it: where a press can be waited for.
pub fn of_one(node: &Node) -> bool {
    node.path.starts_with("openp2000Buttons.")
}

/// The page with all of them or one below it (not the page that lists it).
pub fn is_own_page(node: &Node) -> bool {
    of_one(node) || node.route_key() == Some(ROUTE)
}

/// The same, or the page with all of them: what needs the values.
pub fn is_page(node: &Node) -> bool {
    of_one(node) || node.children().iter().any(of_one)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(holds: Holds, hears: bool) -> Node {
        super::node(holds, &Offers { radio_hears: hears, ..openp2000_cars::decoder::ALL })
    }

    const RECIRCULATE: Button = Button { id: 0x1d6, byte: 1, bit: 0x10 };

    fn read(text: &str) -> Buttons {
        let mut out = Buttons::default();
        text.lines().for_each(|l| out.read(l));
        out
    }

    #[test]
    fn the_file_says_what_was_chosen() {
        for (act, ..) in ACTS {
            let mut all = Buttons::default();
            all.slots[0] = Slot { button: Some(RECIRCULATE), act };
            all.slots[3] = Slot { button: Some(Button { byte: 0, bit: 0x80, ..RECIRCULATE }), act };
            assert_eq!(read(&all.lines()), all);
        }
        for old in ["", ":pass", ":hold"] {
            assert_eq!(read(&format!("button1=1d6:1:10:next-page{old}")).lines(), "button1=1d6:1:10:next-page\n");
        }
        for bad in [
            "button1=", "button0=1d6:1:10:home:hold", "button9=1d6:1:10:home:hold", "button1=800:1:10:home:hold", "button1=1d6:8:10:home:hold",
            "button1=1d6:1:30:home:hold", "button1=1d6:1:00:home:hold", "button1=1d6:1:10:fly:hold", "button1=1d6:1:10:home:maybe", "button1=1d6:1:10",
        ] {
            assert_eq!(read(bad), Buttons::default(), "{bad}");
        }
        // The rows an older version did not have come after its own.
        let old = "button1=1d6:1:10:home\nbutton4=267:5:08:call\n";
        assert_eq!(read(&format!("{old}button8=267:5:20:maps")).lines(), format!("{old}button8=267:5:20:maps\n"));
        // The file as long as it can be, with the telemetry's own lines, is still read.
        let long = "button1=7ff:7:80:previous-track\n".repeat(SLOTS);
        assert!(long.len() < 1024 - 300);
    }

    #[test]
    fn a_button_is_learned() {
        let mut b = Buttons::default();
        b.learned(RECIRCULATE);
        assert_eq!(b, Buttons::default(), "nobody asked");
        assert!(!b.change(&json!({"button2": "learn"})) && b.learning(), "not for the file yet");
        assert_eq!(b.value(Holds::Wheel, false)["button2"], "Press the button now...");
        b.learned(RECIRCULATE);
        assert!(!b.learning());
        assert!(b.change(&json!({"act2": "next-page"})));
        assert_eq!(b.lines(), "button2=1d6:1:10:next-page\n");
        let v = b.value(Holds::Wheel, false);
        assert_eq!((v["sum2"].as_str(), v["button2"].as_str()), (Some("Next telemetry page"), Some("Button 1D6-1-10")));
        assert_eq!(b.value(Holds::None, false)["radio2"], "Gets it too (needs a newer MCU)");
        // Another button for the same row keeps the row's choices; the same one elsewhere moves.
        b.change(&json!({"button1": "learn"}));
        b.learned(RECIRCULATE);
        assert_eq!((b.slots[0].button, b.slots[1]), (Some(RECIRCULATE), EMPTY));
        b.change(&json!({"button1": "learn"}));
        assert!(b.stop_learning() && !b.stop_learning() && b.slots[0].button.is_some(), "given up: as it was");
    }

    #[test]
    fn an_empty_buttons_page_waits_at_once_and_goes_on_with_the_action() {
        let page = node(Holds::Wheel, false);
        let first = &page.children()[0];
        let mut b = Buttons::default();
        let Some(Change::Config(one)) = opened(first, &b) else { panic!("does not wait") };
        assert!(opened(&page, &b).is_none() && next(first, &b).is_none());
        b.change(&one[CONFIG_KEY]);
        assert!(b.learning());
        b.settling = true;
        assert_eq!(b.value(Holds::Wheel, false)["button1"], "One moment...");
        b.settling = false;
        // In vain: it says so until it is pushed again or left.
        b.unheard();
        let says = |b: &Buttons| [b.value(Holds::Wheel, false)["button1"].clone(), b.value(Holds::Wheel, false)["check1"].clone()];
        assert!(!b.learning());
        assert_eq!(says(&b), ["None heard, push to retry", "Ignition on? Another button?"]);
        let Some(Change::Config(again)) = press(&first.children()[0]) else { panic!("no row that waits") };
        b.change(&again[CONFIG_KEY]);
        assert_eq!((b.learning(), says(&b)), (true, [json!("Press the button now..."), json!("")]));
        b.learned(RECIRCULATE);
        assert_eq!(next(first, &b).map(|i| first.children()[i].path), Some("openp2000Buttons.act1"));
        b.change(&json!({"act1": "home"}));
        assert!(next(first, &b).is_none() && opened(first, &b).is_none(), "one that is set waits for a push");
        b.change(&json!({"button1": "learn"}));
        b.learned(RECIRCULATE);
        assert_eq!(b.slots[0].act, Act::Home, "the same one again keeps its action");
    }

    #[test]
    fn the_controllers_buttons_need_an_mcu_that_knows_them() {
        let b = read("button1=267:5:08:call");
        assert_eq!(b.lines(), "button1=267:5:08:call\n");
        assert_eq!(b.slots[0].act, Act::Call);
        let said = |holds| b.value(holds, false)["button1"].as_str().unwrap().to_string();
        assert_eq!(said(Holds::Controller), "Controller button 08");
        assert_eq!(said(Holds::Wheel), "Controller button 08 (needs a newer MCU)");
        assert_eq!(b.value(Holds::Controller, false)["sum1"], "Answer or end call");
    }

    #[test]
    fn buttons_are_cleared() {
        let set = read("button1=1d6:1:10:next-page\nbutton3=1d6:1:40:home");
        let shown = |b: &Buttons| ["clear1", "clear2", "clear3", "clearAll"].map(|k| b.value(Holds::Wheel, false)[k] == "yes");
        assert_eq!((shown(&set), shown(&Buttons::default())), ([true, false, true, true], [false; 4]));
        // What the rows read is not what they send.
        let mut b = set;
        assert!(!b.change(&set.value(Holds::Wheel, false)) && b == set);
        let page = node(Holds::Wheel, false);
        let Some(Change::Config(one)) = press(&page.children()[0].children()[3]) else { panic!("no row that clears") };
        assert!(b.change(&one[CONFIG_KEY]));
        assert_eq!(b.lines(), "button3=1d6:1:40:home\n");
        b.change(&json!({"button2": "learn"}));
        assert!(b.change(&json!({"clearAll": "now"})));
        assert_eq!(b, Buttons::default(), "none waits either");
        assert!(page.children().iter().all(|c| press(c).is_none()), "all of them only on their page");
    }

    #[test]
    fn a_car_that_names_its_buttons_has_a_row_for_each() {
        use openp2000_cars::decoder::Decoder;
        let car = openp2000_cars::porsche::Porsche::default();
        let has = car.offers();
        let page = super::node(Holds::Wheel, has);
        assert_eq!(page.children().iter().map(|c| c.path).collect::<Vec<_>>(), [KEYS[0].act[1], KEYS[1].act[1], KEYS[2].act[1], KEYS[0].radio[1]]);
        assert!(page.children().iter().all(|c| press(c).is_none() && !learns(c) && opened(c, &Buttons::default()).is_none()), "none waits for a press");
        // What a file of the four rows says goes to its button; what is not this car's goes.
        let mut b = read("button1=1d6:1:10:home\nbutton4=512:0:08:next-track").fitted(has.named);
        assert_eq!(["act1", "act2", "act3"].map(|k| b.value(Holds::Wheel, true)[k].clone()), ["nothing", "nothing", "next-track"]);
        assert!(b.change(&json!({"act1": "play-pause", "act3": "nothing"})));
        assert_eq!(b.lines(), "button1=512:0:01:play-pause\nbutton2=512:0:02:nothing\nbutton3=512:0:08:nothing\n");
        assert_eq!(read(&b.lines()).fitted(has.named), b);
        assert_eq!(b.fitted(&[]), b, "any other car's stay as they are");
    }

    #[test]
    fn the_page_has_a_row_for_each() {
        let page = node(Holds::Controller, false);
        assert_eq!(page.children().len(), SLOTS + 1, "and the one that clears them all");
        assert_eq!([Holds::Controller, Holds::Wheel, Holds::None].map(|holds| node(holds, false).children()[0].children().len()), [4, 4, 5], "what an MCU without it cannot do is said");
        assert_eq!(node(Holds::Wheel, true).children()[0].children().len(), 5, "a radio that hears them by itself is named");
        let radio = |holds, hears| Buttons::default().value(holds, hears)["radio1"].clone();
        assert_eq!([radio(Holds::Wheel, false), radio(Holds::Wheel, true)], ["", "Gets it too"]);
        assert!(is_page(&page) && !of_one(&page) && page.children().iter().all(|c| is_page(c) && c.children().iter().all(is_page)));
    }
}
