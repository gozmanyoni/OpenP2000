// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Vehicle > Fault codes, opened from Home. Each of the car's units
// keeps a list of faults; the page reads those lists and clears them, a unit's or
// all of them, never a single code. There only with an MCU application that can
// ask the car (openp2000-mcu, minor number 2). Nothing is read or cleared unless
// the driver says so here. The asking itself: the P2000 UI's, faults.rs.
//
// A code is shown as the car gives it, a number of four hex digits and a status of
// two, with what it means where that is known: fault_texts.tsv, from Klemme15 (its
// head says how far to trust it). The owner can put a list of their own on the unit,
// which goes first, read when the codes are:
//
//   /var/lib/openp2000/fault-texts.txt    (moved for tests: OPENP2000_FAULT_TEXTS)
//     29F4 What it means                  this code of any unit
//     12:29F4 What it means               this code of the unit at address 12
//
// The codes that were read are not kept in a file.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::Mutex;

use serde_json::{Map, Value, json};

use crate::settings::node::{Kind, Label, Node, text_choice};
use crate::settings::telemetry;
use crate::settings::view::Change;

/// The config object of the rows (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Faults";
const PREFIX: &str = "openp2000Faults.";
pub const VEHICLE: &str = "vehicle";
pub const ROUTE: &str = "faultCodes";
const READ_PATH: &str = "openp2000Faults.read";
const STATUS_PATH: &str = "openp2000Faults.status";
const CLEAR_PATH: &str = "openp2000Faults.clear";
const NOTE_PATH: &str = "openp2000Faults.note";
/// A line of text: no value.
const LINE_PATH: &str = "openp2000Faults.line";
const ROUTE_CODE: &str = "faultCode";
const NOW: &str = "now";
pub const TEXTS: &str = "/newroot/var/lib/openp2000/fault-texts.txt";
pub const TEXTS_ENV: &str = "OPENP2000_FAULT_TEXTS";
/// No more is read of that file, and no more shown of one text.
const TEXTS_BYTES: u64 = 2 << 20;
const TEXT_CHARS: usize = 200;
/// What one row of a page holds.
const LINE_CHARS: usize = 84;

/// The owner's texts: by unit, or for any, and code.
type Texts = BTreeMap<(Option<u8>, u16), String>;

fn parse_texts(file: &str) -> Texts {
    let line = |l: &str| {
        let (key, text) = l.trim().split_once(|c: char| c.is_whitespace())?;
        let (unit, code) = match key.split_once(':') {
            Some((unit, code)) => (Some(u8::from_str_radix(unit, 16).ok()?), code),
            None => (None, key),
        };
        let code = (code.len() == 4).then(|| u16::from_str_radix(code, 16).ok())??;
        let text: String = text.trim().chars().filter(|c| !c.is_control()).take(TEXT_CHARS).collect();
        (!text.is_empty()).then_some(((unit, code), text))
    };
    file.trim_start_matches('\u{feff}').lines().filter_map(line).collect()
}

/// What comes with this build.
struct Known {
    engines: Vec<&'static str>,
    text: &'static str,
    /// What to check; may be empty.
    hint: &'static str,
}

fn known() -> &'static BTreeMap<(u8, u16), Known> {
    static KNOWN: std::sync::OnceLock<BTreeMap<(u8, u16), Known>> = std::sync::OnceLock::new();
    let line = |l: &'static str| {
        let [unit, code, engines, text, hint] = l.split('\t').collect::<Vec<_>>().try_into().ok()?;
        let key = (u8::from_str_radix(unit, 16).ok()?, u16::from_str_radix(code, 16).ok()?);
        Some((key, Known { engines: engines.split(',').filter(|e| !e.is_empty()).collect(), text, hint }))
    };
    KNOWN.get_or_init(|| include_str!("fault_texts.tsv").lines().filter(|l| !l.starts_with('#')).filter_map(line).collect())
}

/// What is said about one code.
#[derive(Debug, Default, PartialEq)]
struct Meaning {
    text: Option<String>,
    more: &'static str,
}

/// `engine`: the one chosen in Settings > Car, as its key ("s65"). The same number is
/// another fault on another engine, so without it such a one is not guessed.
fn meaning(unit: u8, code: u16, texts: &Texts, engine: Option<&str>) -> Meaning {
    if let Some(own) = [Some(unit), None].iter().find_map(|u| texts.get(&(*u, code))) {
        return Meaning { text: Some(own.clone()), more: "" };
    }
    let Some(known) = known().get(&(unit, code)) else {
        return Meaning { text: None, more: "There is no text for this code." };
    };
    match engine {
        _ if known.engines.is_empty() => {}
        // (a key is the family first: "n52b30", "s65b44")
        Some(engine) if known.engines.iter().any(|e| engine.starts_with(&e.to_ascii_lowercase())) => {}
        Some(_) => return Meaning { text: None, more: "There is no text for this code on the engine chosen in Settings > Car." },
        None => return Meaning { text: None, more: "What it means depends on the engine: choose it in Settings > Car." },
    }
    Meaning { text: Some(known.text.into()), more: known.hint }
}

/// Cut between words, for a page whose rows are one line each.
fn wrapped(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= LINE_CHARS => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.into()),
        }
    }
    lines
}

fn read_texts() -> Texts {
    let path = std::env::var_os(TEXTS_ENV).unwrap_or_else(|| TEXTS.into());
    let mut bytes = Vec::new();
    match std::fs::File::open(path).and_then(|f| f.take(TEXTS_BYTES).read_to_end(&mut bytes)) {
        Ok(_) => parse_texts(&String::from_utf8_lossy(&bytes)),
        Err(_) => Texts::new(),
    }
}

/// A unit of the car: its address, and whether it may be cleared from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    pub address: u8,
    pub name: &'static str,
    pub clears: bool,
}

const fn unit(address: u8, name: &'static str) -> Unit {
    Unit { address, name, clears: true }
}

/// Those of a BMW E9x that are looked for; one that the car does not have gives no
/// answer. Addresses from public recordings of the E series. The MCU refuses to
/// clear the airbags' whatever this says.
pub const UNITS: [Unit; 11] = [
    unit(0x12, "Engine"),
    unit(0x18, "Gearbox"),
    unit(0x29, "Stability control"),
    Unit { address: 0x01, name: "Airbags", clears: false },
    unit(0x40, "Car access"),
    unit(0x00, "Junction box"),
    unit(0x60, "Instrument cluster"),
    unit(0x72, "Footwell module"),
    unit(0x78, "Climate control"),
    unit(0x64, "Parking sensors"),
    unit(0x20, "Tyre pressure"),
];

/// One fault: the number, and the status byte as the unit gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: u16,
    pub status: u8,
}

/// What is known of one unit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Found {
    #[default]
    NotRead,
    /// It is not in the car, or not reached from here.
    NoAnswer,
    /// It said no, or something that is not understood.
    Unreadable,
    Codes(Vec<Fault>),
}

/// What the driver asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Read,
    /// One unit, by its place in [`UNITS`].
    Clear(usize),
    /// Every unit that has codes and may be cleared.
    ClearAll,
}

#[derive(Default)]
struct State {
    /// The MCU can ask the car.
    fitted: bool,
    busy: bool,
    status: String,
    found: [Found; UNITS.len()],
    texts: Texts,
    /// Which build of the rows: goes up with each that changes them.
    version: u32,
}

static CURRENT: Mutex<Option<State>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    f(current.get_or_insert_with(State::default))
}

/// Labels are `'static`: one that is made here is kept for good, each once. There are
/// few, those of the codes this car had.
fn keep(text: String) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(text) = kept.get(text.as_str()) {
        return text;
    }
    let text: &'static str = Box::leak(text.into_boxed_str());
    kept.insert(text);
    text
}

// ------------------------------------------------------ for the one that asks

/// Whether the MCU can do it; whether that is news.
pub fn set_fitted(fitted: bool) -> bool {
    with(|s| {
        s.version += u32::from(s.fitted != fitted);
        std::mem::replace(&mut s.fitted, fitted) != fitted
    })
}

/// Takes the turn, if nobody has it. [`end`] gives it back.
pub fn begin(status: &str) -> bool {
    let texts = read_texts();
    with(|s| {
        if s.busy || !s.fitted {
            return false;
        }
        (s.busy, s.status, s.texts) = (true, status.into(), texts);
        true
    })
}

pub fn say(status: String) {
    with(|s| s.status = status);
}

pub fn found(at: usize, found: Found) {
    with(|s| {
        s.found[at] = found;
        s.version += 1;
    });
}

pub fn get(at: usize) -> Found {
    with(|s| s.found[at].clone())
}

/// Done. `why`: it was given up.
pub fn end(why: Option<&str>) {
    with(|s| {
        s.busy = false;
        s.status = why.map_or_else(|| sum(&s.found), Into::into);
    });
}

/// The rows' build and the engine they are for: another, and the pages are to be made again.
pub fn version() -> (u32, &'static str) {
    (with(|s| s.version), telemetry::engine().map_or("", |e| e.key))
}

/// Those that [`Ask::ClearAll`] is for.
pub fn clearable() -> Vec<usize> {
    with(|s| (0..UNITS.len()).filter(|i| UNITS[*i].clears && has_codes(&s.found[*i])).collect())
}

// ----------------------------------------------------------------- the pages

fn has_codes(found: &Found) -> bool {
    matches!(found, Found::Codes(codes) if !codes.is_empty())
}

fn count(n: usize) -> String {
    match n {
        0 => "No faults".into(),
        1 => "1 fault".into(),
        n => format!("{n} faults"),
    }
}

/// How it stands with all of them.
fn sum(found: &[Found]) -> String {
    let answered: Vec<usize> = found.iter().filter_map(|f| if let Found::Codes(c) = f { Some(c.len()) } else { None }).collect();
    if found.iter().all(|f| *f == Found::NotRead) {
        return "Not read yet".into();
    }
    if answered.is_empty() {
        return "No unit answered".into();
    }
    let (all, of) = (count(answered.iter().sum()), answered.len());
    format!("{all}, {of} {} answered", if of == 1 { "unit" } else { "units" })
}

/// Home's Vehicle: what the car can be asked. A page of the settings' tree, so that it
/// is drawn and driven like them, but not one of their list.
pub fn vehicle() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    if cfg!(test) {
        return None;
    }
    let engine = telemetry::engine().map(|e| e.key);
    with(|s| s.fitted.then(|| Node::route(VEHICLE, Label::plain("Vehicle"), vec![page(s, engine)]).icon("car")))
}

pub fn is_vehicle(node: &Node) -> bool {
    node.route_key() == Some(VEHICLE)
}

/// Whether there is such a page.
pub fn fitted() -> bool {
    with(|s| s.fitted)
}

/// A value and nothing to choose.
fn shows(label: &'static str, path: &'static str) -> Node {
    Node::select(Label::plain(label), path, Vec::new()).icon("car").display_value()
}

/// A page that asks before it clears, so that one push too many does nothing.
fn clear_row(label: &'static str, now: &'static str, path: &'static str) -> Node {
    Node::select(Label::plain(label), path, vec![text_choice(now, NOW)]).icon("car").page(Label::plain(label))
}

fn page(state: &State, engine: Option<&str>) -> Node {
    let mut rows = vec![
        Node::select(Label::plain("Read fault codes"), READ_PATH, Vec::new()).icon("car"),
        shows("Result", STATUS_PATH),
    ];
    // (all of them once one was read, so that a row stays where it is while the rest come in)
    if state.found.iter().any(|f| *f != Found::NotRead) {
        rows.extend(UNITS.iter().zip(&state.found).map(|(unit, found)| unit_page(unit, found, &state.texts, engine)));
    }
    if UNITS.iter().zip(&state.found).any(|(u, f)| u.clears && has_codes(f)) {
        rows.push(clear_row("Clear all units", "Clear all units now", CLEAR_PATH));
    }
    let mut node = Node::route(ROUTE, Label::plain("Fault codes"), rows).icon("car").display_value();
    node.path = STATUS_PATH;
    node
}

/// One code: what it means, line by line, what to check, and the status, for which its
/// row has no room beside the text.
fn code_page(code: u16, label: &'static str, meaning: &Meaning, path: &'static str) -> Node {
    let line = |text: String| Node::select(Label::plain(keep(text)), LINE_PATH, Vec::new());
    let mut rows: Vec<Node> = meaning.text.iter().flat_map(|t| wrapped(t)).chain(wrapped(meaning.more)).map(line).collect();
    rows.push(shows("Status", path));
    let mut node = Node::route(ROUTE_CODE, Label::plain(label), rows).icon("car").page(Label::plain(keep(format!("Code {code:04X}"))));
    node.path = path;
    node
}

fn unit_page(unit: &Unit, found: &Found, texts: &Texts, engine: Option<&str>) -> Node {
    let at = |what: &str| keep(format!("{PREFIX}{what}{:02x}", unit.address));
    let mut rows = Vec::new();
    if let Found::Codes(codes) = found {
        rows.extend(codes.iter().enumerate().map(|(i, fault)| {
            // (the text on the left, where the row has room for it)
            let meaning = meaning(unit.address, fault.code, texts, engine);
            let label = match &meaning.text {
                Some(text) => format!("{:04X} {text}", fault.code),
                None => format!("Code {:04X}", fault.code),
            };
            code_page(fault.code, keep(label), &meaning, keep(format!("{PREFIX}code{:02x}x{i}", unit.address)))
        }));
    }
    if rows.is_empty() {
        rows.push(shows("Result", at("sum")));
    } else if unit.clears {
        rows.push(clear_row("Clear this unit", "Clear this unit now", at("clear")));
    } else {
        rows.push(shows("Clearing", NOTE_PATH));
    }
    let mut node = Node::route(at("unit"), Label::plain(unit.name), rows).icon("car").display_value();
    node.path = at("sum");
    node
}

/// What the rows read, under `config.<CONFIG_KEY>`.
pub fn value() -> Value {
    with(|s| value_of(s))
}

fn value_of(state: &State) -> Value {
    let mut out = Map::new();
    let status = if state.status.is_empty() { sum(&state.found) } else { state.status.clone() };
    out.insert("status".into(), json!(status));
    out.insert("note".into(), json!("Not from here"));
    for (unit, found) in UNITS.iter().zip(&state.found) {
        let sum = match found {
            Found::NotRead => "Not read".into(),
            Found::NoAnswer => "No answer".into(),
            Found::Unreadable => "Cannot be read".into(),
            Found::Codes(codes) => count(codes.len()),
        };
        out.insert(format!("sum{:02x}", unit.address), json!(sum));
        if let Found::Codes(codes) = found {
            for (i, fault) in codes.iter().enumerate() {
                out.insert(format!("code{:02x}x{i}", unit.address), json!(format!("{:02X}", fault.status)));
            }
        }
    }
    Value::Object(out)
}

/// Whether the node is one of the rows, or a page showing one: what needs the values.
pub fn is_page(node: &Node) -> bool {
    let ours = |n: &Node| n.path.starts_with(PREFIX);
    ours(node) || node.children().iter().any(ours)
}

/// A row that only says something: nothing opens.
pub fn is_info(node: &Node) -> bool {
    node.path.starts_with(PREFIX) && matches!(&node.kind, Kind::Select { options, .. } if options.is_empty()) && node.path != READ_PATH
}

/// What a push on the row does at once: only reading, which changes nothing.
pub fn press(node: &Node) -> Option<Change> {
    (node.path == READ_PATH).then(|| Change::Config(json!({ CONFIG_KEY: { "read": NOW } })))
}

/// Takes the rows' changes out of `changes`: what the driver asked for.
pub fn take(changes: Vec<Change>) -> (Vec<Change>, Option<Ask>) {
    let mut ask = None;
    let rest = changes
        .into_iter()
        .filter(|change| {
            let Change::Config(patch) = change else { return true };
            let Some(ours) = patch.get(CONFIG_KEY) else { return true };
            let now = |key: &str| ours.get(key).and_then(Value::as_str) == Some(NOW);
            let one = UNITS.iter().position(|u| u.clears && now(&format!("clear{:02x}", u.address)));
            ask = match one {
                Some(at) => Some(Ask::Clear(at)),
                None if now("clear") => Some(Ask::ClearAll),
                None if now("read") => Some(Ask::Read),
                None => ask,
            };
            false
        })
        .collect();
    (rest, ask)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(engine: Found, airbags: Found) -> State {
        let mut s = State { fitted: true, ..State::default() };
        (s.found[0], s.found[3]) = (engine, airbags);
        s
    }

    fn labels(node: &Node) -> Vec<&'static str> {
        node.children().iter().map(|n| n.label.text).collect()
    }

    const FAULT: Fault = Fault { code: 0x29f4, status: 0x24 };

    #[test]
    fn the_page_shows_what_was_read() {
        let before = state(Found::NotRead, Found::NotRead);
        assert_eq!(labels(&page(&before, None)), ["Read fault codes", "Result"]);
        assert_eq!(value_of(&before)["status"], "Not read yet");
        let s = state(Found::Codes(vec![FAULT, Fault { code: 0x1a, status: 0 }]), Found::Codes(vec![FAULT]));
        let all = page(&s, None);
        assert_eq!((labels(&all).len(), labels(&all)[2], *labels(&all).last().unwrap()), (UNITS.len() + 3, "Engine", "Clear all units"));
        assert_eq!(labels(&all.children()[2]), ["Code 29F4", "Code 001A", "Clear this unit"]);
        assert_eq!(labels(&all.children()[5]), ["Code 29F4", "Clearing"], "the airbags are only read");
        let v = value_of(&s);
        assert_eq!((v["status"].as_str(), v["sum12"].as_str(), v["code12x0"].as_str()), (Some("3 faults, 2 units answered"), Some("2 faults"), Some("24")));
        // every row's value is there
        for node in all.children().iter().chain(all.children().iter().flat_map(|n| n.children())) {
            let key = node.path.strip_prefix(PREFIX).unwrap();
            assert!(is_page(node) && (key.starts_with("read") || key.starts_with("clear") || v[key].is_string()), "{key}");
        }
    }

    #[test]
    fn the_owners_texts() {
        let texts = parse_texts("\u{feff}# mine\n29F4 Catalyst, bank 1\r\n12:001a\tOf the engine\n001A  Of any\nP0420 no\n29F Short\n12:zz9 no\n2A87\n2A87   \n");
        assert_eq!(texts.len(), 3, "{texts:?}");
        let faults = || Found::Codes(vec![FAULT, Fault { code: 0x1a, status: 0 }, Fault { code: 0x2a87, status: 0x60 }]);
        let all = page(&State { texts, ..state(faults(), faults()) }, None);
        assert_eq!(labels(&all.children()[2])[..3], ["29F4 Catalyst, bank 1", "001A Of the engine", "Code 2A87"]);
        assert_eq!(labels(&all.children()[5])[..3], ["29F4 Catalyst, bank 1", "001A Of any", "Code 2A87"]);
        assert_eq!(parse_texts(&format!("29F4 {}", "é".repeat(500)))[&(None, 0x29f4)].chars().count(), TEXT_CHARS);
    }

    #[test]
    fn what_a_code_means() {
        let none = Texts::new();
        assert_eq!(known().len(), include_str!("fault_texts.tsv").lines().filter(|l| !l.starts_with('#')).count(), "every line is whole, none twice");
        assert!(known().iter().all(|((unit, _), k)| !k.text.is_empty() && UNITS.iter().any(|u| u.address == *unit)));
        // the engines' names are those of Settings > Car, or not in its list at all
        let (&(unit, code), one) = known().iter().find(|(_, k)| k.engines == ["S65"]).unwrap();
        for key in ["s65", "s65b44"] {
            assert_eq!(meaning(unit, code, &none, Some(key)).text.as_deref(), Some(one.text));
        }
        for engine in [None, Some("n54")] {
            let other = meaning(unit, code, &none, engine);
            assert!(other.text.is_none() && other.more.contains("Settings > Car"), "{other:?}");
        }
        assert!(meaning(0x29, 0x5d90, &none, None).text.is_some_and(|t| t.contains("wheel speed")), "not the engine's: no choice needed");
        assert!(meaning(0x12, 0x5d90, &none, None).text.is_none(), "another unit's code");
        let own = parse_texts("5D90 Mine");
        assert_eq!(meaning(0x29, 0x5d90, &own, None).text.as_deref(), Some("Mine"), "the owner's goes first");
        let lines = wrapped(&"word ".repeat(100));
        assert!(lines.len() > 5 && lines.iter().all(|l| l.len() <= LINE_CHARS) && lines.join(" ") == "word ".repeat(100).trim());
        // its page
        let s = state(Found::Codes(vec![Fault { code, status: 0x24 }]), Found::NotRead);
        let all = page(&s, Some("s65"));
        let code_page = &all.children()[2].children()[0];
        assert!(labels(code_page).len() >= 2 && labels(code_page).last() == Some(&"Status") && is_page(code_page));
        assert!(code_page.children().iter().all(|n| is_info(n) && press(n).is_none()) && !is_info(code_page) && !is_info(&all.children()[0]));
    }

    #[test]
    fn nothing_to_clear_is_no_row() {
        let clear = |s: &State| labels(&page(s, None)).contains(&"Clear all units");
        assert!(!clear(&state(Found::Codes(Vec::new()), Found::Codes(vec![FAULT]))), "only the airbags have one");
        assert!(clear(&state(Found::Codes(vec![FAULT]), Found::NoAnswer)));
        let none = state(Found::NoAnswer, Found::Unreadable);
        assert_eq!(value_of(&none)["status"], "No unit answered");
        assert_eq!(labels(&page(&none, None).children()[2]), ["Result"]);
        assert_eq!(value_of(&state(Found::Codes(Vec::new()), Found::NotRead))["status"], "No faults, 1 unit answered");
    }

    #[test]
    fn what_the_driver_asks_for() {
        let ours = |v: Value| Change::Config(json!({ CONFIG_KEY: v }));
        let other = Change::Config(json!({"hand": 0}));
        assert_eq!(take(vec![other.clone(), ours(json!({"read": "now"}))]), (vec![other], Some(Ask::Read)));
        assert_eq!(take(vec![ours(json!({"clear": "now"}))]).1, Some(Ask::ClearAll));
        assert_eq!(take(vec![ours(json!({"clear29": "now"}))]).1, Some(Ask::Clear(2)));
        for no in [json!({"clear01": "now"}), json!({"clear29": "maybe"}), json!({"clear99": "now"}), json!({"clear": true})] {
            assert_eq!(take(vec![ours(no.clone())]), (Vec::new(), None), "{no}");
        }
        let all = page(&state(Found::Codes(vec![FAULT]), Found::NotRead), None);
        let at_once: Vec<_> = all.children().iter().chain(all.children()[2].children()).filter(|n| press(n).is_some()).map(|n| n.label.text).collect();
        assert_eq!(at_once, ["Read fault codes"], "clearing asks first");
        assert!(UNITS.iter().enumerate().all(|(i, u)| UNITS[..i].iter().all(|o| o.address != u.address)));
    }
}
