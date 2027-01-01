// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only, test build): Settings > Car > Telemetry, gauges beside
// CarPlay, on the driver's side. The rows are there only once the MCU has said
// that it passes on the car's messages, in a way this build knows (`set_mcu`);
// with another format there is one row that says what to update. The vehicle
// maker's MCU application says nothing, and there is no row.
// OPENP2000_TELEMETRY_DEMO=1 (a computer, a test) shows it without, and the
// gauges then have made-up values.
//
// CarPlay is told the panel's room as a safe area of exactly the panel's width
// (`arrange`), and on a 1280x480 screen core asks for a picture without it
// (livi-core, projection/carplay.rs, `beside_panel`). It is told when it
// connects: a change makes core reconnect the phone.
//
//   /var/lib/openp2000/telemetry.conf   kept in the NAND state (NAND_STATE_COPY)
//     beside=left|right|none   where the panel's room is now; carplay-config.sh
//                              reads it at a start (always the narrower
//                              one; core makes it GLASS_WIDTH), the video layer
//                              (openp2000-arkfb) for each phone's picture
//     panel=glass              the phone's picture goes on below the panel, whose
//                              safe area is GLASS_WIDTH, a width core takes
//                              for a plain margin (core reads this line)
//     engine=KEY               the engine in the car (openp2000-cars); none: not chosen
//     blower=off|flat|rising   a supercharger, by how its boost follows the
//                              engine's speed: the boost tile, estimated; not
//                              used with an engine that has a turbo
//     boost=N                  its most, in psi
//     warnings=on|off          Car warnings, the banner over the phone's picture;
//                              without the line: on
//     frontfitted=yes|no       Front camera fitted: the car has one of its own;
//                              without the line: no, and nothing of it is offered
//     frontcamera=after-reverse|off   Front camera after reverse; without the
//                              line: off
//     button1= to button4=     the wheel's buttons (buttons.rs)
//     telemetry=on|off         the switch; without the file: off
//
// The file's path can be moved: OPENP2000_TELEMETRY_FILE.

use std::path::PathBuf;
use std::sync::Mutex;

use livi_core_proto::message::Action;
pub use openp2000_cars::decoder::Mcu;
use openp2000_cars::decoder::{ALL, Offers};
use serde_json::{Value, json};

use crate::settings::buttons::{self, Buttons};
use crate::settings::{car_setting, drives, engines};
use crate::settings::node::{Condition, Kind, Label, Node, text_choice};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/telemetry.conf";
pub const FILE_ENV: &str = "OPENP2000_TELEMETRY_FILE";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Telemetry";
const SHOWN: &str = "shown";
const PATH: &str = "openp2000Telemetry.shown";
pub const ENGINE: &str = "engine";
const ENGINE_PATH: &str = "openp2000Telemetry.engine";
/// The chosen engine's name, for the row that opens the lists.
const ENGINE_NAME: &str = "engineName";
const ENGINE_NAME_PATH: &str = "openp2000Telemetry.engineName";
/// Always empty: what a list shows that does not have the chosen engine.
/// "yes" with an engine that has boost of its own ([`engines::Engine::forced`]).
const FORCED: &str = "forced";
const NO_BLOWER: Condition = Condition::Matches(&[("openp2000Telemetry.forced", &["yes"])]);
const ELSEWHERE: &str = "elsewhere";
const ELSEWHERE_PATH: &str = "openp2000Telemetry.elsewhere";
pub const BLOWER: &str = "blower";
const BLOWER_PATH: &str = "openp2000Telemetry.blower";
pub const BOOST: &str = "boost";
const BOOST_PATH: &str = "openp2000Telemetry.boost";
/// The most a supercharger may give, in psi, as the driver can choose it.
const BOOSTS: [(u8, &str, &str); 8] = [
    (5, "5", "5 psi"),
    (6, "6", "6 psi"),
    (7, "7", "7 psi"),
    (8, "8", "8 psi"),
    (9, "9", "9 psi"),
    (10, "10", "10 psi"),
    (12, "12", "12 psi"),
    (15, "15", "15 psi"),
];
const USUAL_BOOST: u8 = 6;
const NOTE: &str = "note";
const NOTE_PATH: &str = "openp2000Telemetry.note";
const WARNINGS: &str = "warnings";
const WARNINGS_PATH: &str = "openp2000Telemetry.warnings";
const FRONT: &str = "frontAfterReverse";
const FRONT_PATH: &str = "openp2000Telemetry.frontAfterReverse";
const FITTED: &str = "frontFitted";
const FITTED_PATH: &str = "openp2000Telemetry.frontFitted";
/// The panel's width, and what earlier test builds asked CarPlay to leave free.
pub const WIDTH: u32 = 384;
/// What CarPlay leaves free. Any other than [`WIDTH`], or core asks for a
/// narrower picture that ends beside the panel.
pub const GLASS_WIDTH: u32 = 392;
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

/// Why there are no gauges, for the row in their place.
fn why_not(mcu: Mcu) -> Option<&'static str> {
    match mcu {
        Mcu::Silent | Mcu::Ready => None,
        Mcu::TooOld => Some("Update the MCU"),
        Mcu::TooNew => Some("Update OpenP2000"),
        Mcu::OtherCar => Some("Not for this car yet"),
        Mcu::NotAccepted => Some("See System > Setup"),
    }
}

/// The edge of the screen the panel is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// How a supercharger's boost follows the engine's speed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blower {
    #[default]
    None,
    /// As much air a turn at any speed (Roots, twin screw: Harrop).
    Flat,
    /// With the square of the speed, the most at the redline (centrifugal: Vortech, ESS VT).
    Rising,
}

const BLOWERS: [(Blower, &str, &str); 3] = [
    (Blower::None, "off", "None"),
    (Blower::Flat, "flat", "Even boost (Harrop, twin screw)"),
    (Blower::Rising, "rising", "Rising with revs (ESS VT, Vortech)"),
];

impl Blower {
    fn key(self) -> &'static str {
        BLOWERS.iter().find(|b| b.0 == self).map_or("off", |b| b.1)
    }

    fn from_key(key: &str) -> Option<Self> {
        BLOWERS.iter().find(|b| b.1 == key).map(|b| b.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    /// The engine's key, `None` without a choice.
    engine: Option<&'static engines::Engine>,
    blower: Blower,
    /// The most it gives, in psi.
    boost: u8,
    /// The car's warnings are not wanted over the phone's picture.
    quiet: bool,
    /// The car has a front camera, as the driver says.
    fitted: bool,
    /// It is to show when the car leaves reverse.
    front: bool,
    /// The switch, as the driver left it.
    wish: bool,
    /// What the file says about the room.
    beside: Option<Side>,
    /// The file is an earlier build's: its room has another width.
    old: bool,
    buttons: Buttons,
    mcu: Mcu,
    /// The MCU can keep a button from the car's own radio.
    holds: buttons::Holds,
    /// It can show the front or the rear camera on request.
    cameras: bool,
    /// Asked of core and not yet in its configuration.
    asked: Option<Option<Side>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            engine: None,
            blower: Blower::None,
            boost: USUAL_BOOST,
            quiet: false,
            fitted: false,
            front: false,
            wish: false,
            beside: None,
            old: false,
            buttons: Buttons::default(),
            mcu: Mcu::Silent,
            holds: buttons::Holds::None,
            cameras: false,
            asked: None,
        }
    }
}

impl State {
    fn has_front(&self) -> bool {
        self.fitted && self.cameras
    }
}

/// As this process has it: the file is read once.
static CURRENT: Mutex<Option<State>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    f(current.get_or_insert_with(|| std::fs::read_to_string(file_path()).map_or_else(|_| State::default(), |t| parse(&t))))
}

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line of each key counts. The room of a file without
/// `panel=glass` is an earlier build's, so the file is written anew.
fn parse(text: &str) -> State {
    let mut state = State::default();
    if text.len() <= MAX_BYTES {
        for line in text.lines() {
            match line {
                "telemetry=on" => state.wish = true,
                "telemetry=off" => state.wish = false,
                "warnings=on" => state.quiet = false,
                "warnings=off" => state.quiet = true,
                "frontfitted=yes" => state.fitted = true,
                "frontfitted=no" => state.fitted = false,
                "frontcamera=after-reverse" => state.front = true,
                "frontcamera=off" => state.front = false,
                "beside=left" => state.beside = Some(Side::Left),
                "beside=right" => state.beside = Some(Side::Right),
                "beside=none" => state.beside = None,
                _ => {
                    state.buttons.read(line);
                    if let Some(psi) = line.strip_prefix("boost=").and_then(boost_from) {
                        state.boost = psi;
                    }
                    if let Some(engine) = line.strip_prefix("engine=") {
                        state.engine = engines::find(engine).or(state.engine);
                    }
                    if let Some(blower) = line.strip_prefix("blower=").and_then(Blower::from_key) {
                        state.blower = blower;
                    }
                }
            }
        }
        state.old = state.beside.is_some() && !text.lines().any(|line| line == "panel=glass");
    }
    state
}

fn boost_from(text: &str) -> Option<u8> {
    BOOSTS.iter().find(|b| b.1 == text).map(|b| b.0)
}

fn render(state: &State) -> String {
    format!(
        "# Written by Settings > Car > Telemetry.\nbeside={}\npanel=glass\nengine={}\nblower={}\nboost={}\nwarnings={}\nfrontfitted={}\nfrontcamera={}\n{}telemetry={}\n",
        match state.beside {
            Some(Side::Left) => "left",
            Some(Side::Right) => "right",
            None => "none",
        },
        state.engine.map_or(engines::NONE, |e| e.key),
        state.blower.key(),
        state.boost,
        if state.quiet { "off" } else { "on" },
        if state.fitted { "yes" } else { "no" },
        if state.front { "after-reverse" } else { "off" },
        state.buttons.lines(),
        if state.wish { "on" } else { "off" }
    )
}

fn save(state: &State) {
    let (path, text) = (file_path(), render(state));
    match livi_base::fs::write_atomic(&path, text, livi_base::fs::SHARED) {
        Ok(()) => println!("[ui] telemetry: wrote {} ({state:?})", path.display()),
        Err(e) => println!("[ui] telemetry: cannot write {}: {e}", path.display()),
    }
}

/// Made-up values, and the row without an MCU that has any.
pub fn demo() -> bool {
    std::env::var_os("OPENP2000_TELEMETRY_DEMO").is_some_and(|v| v == "1")
}

/// The MCU's word. Whether that is news, and the rows change by it.
pub fn set_mcu(mcu: Mcu) -> bool {
    with(|s| std::mem::replace(&mut s.mcu, mcu) != mcu)
}

/// The car's messages may be asked for.
pub fn mcu_ready() -> bool {
    with(|s| s.mcu == Mcu::Ready)
}

/// What the car behind it has: the rows and pages follow from this.
static OFFERS: Mutex<&'static Offers> = Mutex::new(&ALL);

/// Said once the MCU has named its car.
pub fn set_offers(offers: &'static Offers) {
    *OFFERS.lock().unwrap_or_else(|e| e.into_inner()) = offers;
}

pub fn offers() -> &'static Offers {
    if demo() { &ALL } else { *OFFERS.lock().unwrap_or_else(|e| e.into_inner()) }
}

/// Which buttons it can keep from the radio; whether that is news.
pub fn set_holds(holds: buttons::Holds) -> bool {
    with(|s| std::mem::replace(&mut s.holds, holds) != holds)
}

/// Whether it can show the front or the rear camera on request; whether that is news.
pub fn set_cameras(cameras: bool) -> bool {
    with(|s| std::mem::replace(&mut s.cameras, cameras) != cameras)
}

/// Settings > Car > Front camera fitted, with an MCU that can show it. Without, the MCU is
/// asked for no camera: a turn of the knob would leave the driver with a black picture.
pub fn front_fitted() -> bool {
    with(|s| s.has_front())
}

/// Settings > Car > Front camera after reverse.
pub fn front_after_reverse() -> bool {
    with(|s| s.front && s.has_front())
}

/// That, or a button opens the front camera.
pub fn front_camera() -> bool {
    front_fitted() && (front_after_reverse() || wheel_buttons().slots.iter().any(|s| s.act == buttons::Act::FrontCamera && s.button.is_some()))
}

/// The wheel's buttons as the driver set them.
pub fn wheel_buttons() -> Buttons {
    let named = offers().named;
    with(|s| s.buttons.fitted(named))
}

/// The button that was pressed for the row that waits.
pub fn learned(button: buttons::Button) {
    with(|s| {
        s.buttons.learned(button);
        save(s);
    });
}

/// Whether the MCU is still to hold the buttons back for a row that waits; whether that is news.
pub fn settling(on: bool) -> bool {
    with(|s| std::mem::replace(&mut s.buttons.settling, on) != on)
}

/// No press came in time for the row that waits.
pub fn unheard() {
    with(|s| s.buttons.unheard());
}

/// The row's page was left without a press. Whether one waited.
pub fn stop_learning() -> bool {
    with(|s| s.buttons.stop_learning())
}

/// The car's warnings are to be shown over the phone's picture.
pub fn warnings() -> bool {
    with(|s| s.mcu == Mcu::Ready && !s.quiet)
}

/// The car says enough for the drive recorder.
pub fn drives_fitted() -> bool {
    with(|s| fitted(s)) && offers().drives
}

/// The gauges are a page of Vehicle: the screen has no room for them beside the phone, or
/// the car has pages of its own.
pub fn gauges_fitted() -> bool {
    with(|s| fitted(s)) && !panel()
}

/// The panel beside the phone is what shows the gauges.
fn panel() -> bool {
    !drives::gauges_page() && offers().pages.is_empty()
}

/// The engine in the car, if the driver chose one.
pub fn engine() -> Option<&'static engines::Engine> {
    with(|s| s.engine)
}

/// The supercharger and the most it gives, in psi, if there is one. None with an
/// engine that has a turbo; the choice made before stays in the file.
pub fn blower() -> Option<(Blower, u8)> {
    with(|s| (s.blower != Blower::None && !s.engine.is_some_and(|e| e.forced())).then_some((s.blower, s.boost)))
}

/// The kinds of supercharger, for the setup: key, name, examples.
pub const BLOWER_LIST: [(&str, &str, &str); 3] = [
    ("off", "None", ""),
    ("flat", "Even boost", "Harrop, twin screw"),
    ("rising", "Rising with revs", "ESS VT, Vortech"),
];

/// The choices of its most, for the setup: key, name.
pub fn boost_list() -> impl Iterator<Item = (&'static str, &'static str)> {
    BOOSTS.iter().map(|b| (b.1, b.2))
}

/// The supercharger as it was chosen, whatever the engine: the keys of both choices.
pub fn blower_keys() -> (&'static str, &'static str) {
    with(|s| (s.blower.key(), BOOSTS.iter().find(|b| b.0 == s.boost).map_or("6", |b| b.1)))
}

/// Takes one of the setup's choices ([`ENGINE`], [`BLOWER`], [`BOOST`]), as its row would.
pub fn choose(row: &str, key: &str) {
    take(vec![Change::Config(json!({ CONFIG_KEY: { row: key } }))]);
}

fn fitted(state: &State) -> bool {
    state.mcu == Mcu::Ready || demo()
}

/// The switch, whatever the MCU can do.
pub fn wished() -> bool {
    with(|s| s.wish)
}

/// The gauges are to be shown.
pub fn on() -> bool {
    with(|s| s.wish && fitted(s) && panel())
}

/// Where core's configuration has room for the panel.
pub fn room(config: &Value) -> Option<Side> {
    kept(config).map(|(side, _)| side)
}

/// The same with its width.
fn kept(config: &Value) -> Option<(Side, u32)> {
    let edge = |key: &str| [WIDTH, GLASS_WIDTH].into_iter().find(|w| config[key].as_u64() == Some((*w).into()));
    match (edge("projectionSafeAreaLeft"), edge("projectionSafeAreaRight")) {
        (Some(width), None) => Some((Side::Left, width)),
        (None, Some(width)) => Some((Side::Right, width)),
        _ => None,
    }
}

/// Brings core's configuration in line with the switch, the MCU and the
/// driving side: what to send, if anything. Asked once per change, so a core
/// that does not follow is not asked over and over.
pub fn arrange(config: &Value) -> Vec<Change> {
    if !config.is_object() {
        return Vec::new();
    }
    with(|s| {
        let want = (s.wish && fitted(s) && panel()).then(|| if config["hand"].as_u64() == Some(1) { Side::Right } else { Side::Left });
        if s.beside != want || s.old {
            (s.beside, s.old) = (want, false);
            save(s);
        }
        if kept(config) == want.map(|side| (side, GLASS_WIDTH)) {
            s.asked = None;
            return Vec::new();
        }
        if s.asked.replace(want) == Some(want) {
            return Vec::new();
        }
        for_core(want).into()
    })
}

/// The rows, for the Car section; none where this is not the unit or its MCU
/// says nothing of the car.
pub fn nodes() -> Vec<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    if cfg!(test) || !car_setting::available() {
        return Vec::new();
    }
    rows(&with(|s| *s))
}

fn rows(state: &State) -> Vec<Node> {
    if !fitted(state) {
        return why_not(state.mcu).map(|_| note_row()).into_iter().collect();
    }
    let (has, ready) = (offers(), state.mcu == Mcu::Ready);
    let mut out = Vec::new();
    // (the switch is for the panel beside the phone; elsewhere the gauges are a page)
    if panel() {
        out.push(row());
    }
    if has.engine {
        out.extend([engine_row(), blower_row(), boost_row()]);
    }
    // (where the radio hears them by itself, an MCU without rules for them has its own use for them)
    if ready && has.buttons && (state.holds != buttons::Holds::None || !has.radio_hears) {
        out.push(buttons::node(state.holds, &Offers { camera: state.has_front(), ..*has }));
    }
    if ready && has.warnings {
        out.push(warnings_row());
    }
    if ready && state.cameras {
        out.push(fitted_row());
    }
    if ready && state.has_front() {
        out.push(front_row());
    }
    out
}

/// A value only: why there are no gauges.
fn note_row() -> Node {
    Node::select(Label::plain("Telemetry"), NOTE_PATH, Vec::new()).icon("telemetry").display_value()
}

fn warnings_row() -> Node {
    Node::toggle(Label::plain("Car warnings"), WARNINGS_PATH).icon("telemetry")
}

fn fitted_row() -> Node {
    Node::toggle(Label::plain("Front camera fitted"), FITTED_PATH).icon("carCameraFormat")
}

fn front_row() -> Node {
    Node::toggle(Label::plain("Front camera after reverse"), FRONT_PATH).icon("carCameraFormat")
}

/// The engines of this head unit's cars, a list for each kind.
fn engine_row() -> Node {
    let lists = engines::groups().iter().map(|&(title, list)| {
        let mut choices = vec![text_choice("Not chosen", engines::NONE)];
        choices.extend(list.iter().map(|e| text_choice(e.name, e.key)));
        let mut node = Node::select(Label::plain(title), ENGINE_PATH, choices).icon("telemetry").display_value().page(Label::plain(title));
        if let Kind::Select { label_path, .. } = &mut node.kind {
            *label_path = Some(ELSEWHERE_PATH);
        }
        node
    });
    let mut node = Node::route("telemetryEngine", Label::plain("Engine"), lists.collect()).icon("telemetry").display_value();
    node.path = ENGINE_NAME_PATH;
    node
}

fn blower_row() -> Node {
    let choices = BLOWERS.iter().map(|b| text_choice(b.2, b.1)).collect();
    Node::select(Label::plain("Supercharger"), BLOWER_PATH, choices)
        .icon("telemetry")
        .display_value()
        .page(Label::plain("Supercharger"))
        .hidden(NO_BLOWER)
}

fn boost_row() -> Node {
    let choices = BOOSTS.iter().map(|b| text_choice(b.2, b.1)).collect();
    Node::select(Label::plain("Maximum boost"), BOOST_PATH, choices)
        .icon("telemetry")
        .display_value()
        .page(Label::plain("Maximum boost"))
        .hidden(NO_BLOWER)
}

/// Whether the node is one of the choices, or a page showing one: what needs the values.
pub fn is_page(node: &Node) -> bool {
    let ours = |path: &str| [ENGINE_PATH, ENGINE_NAME_PATH, BLOWER_PATH, BOOST_PATH, NOTE_PATH].contains(&path);
    buttons::is_page(node) || ours(node.path) || node.children().iter().any(|c| ours(c.path))
}

fn row() -> Node {
    Node::toggle(Label::plain(if demo() { "Telemetry (demo)" } else { "Telemetry" }), PATH).icon("telemetry")
}

pub fn is_row(node: &Node) -> bool {
    node.path == PATH || node.path == WARNINGS_PATH || node.path == FITTED_PATH || node.path == FRONT_PATH
}

/// What the row reads, under `config.<CONFIG_KEY>`.
pub fn value() -> Value {
    let state = with(|s| *s);
    json!({
        SHOWN: on(),
        ENGINE: state.engine.map_or(engines::NONE, |e| e.key),
        ENGINE_NAME: state.engine.map_or("Not chosen", |e| e.name),
        ELSEWHERE: "",
        FORCED: if state.engine.is_some_and(|e| e.forced()) { "yes" } else { "no" },
        BLOWER: state.blower.key(),
        BOOST: state.boost.to_string(),
        WARNINGS: warnings(),
        FITTED: state.fitted,
        FRONT: state.front,
        NOTE: why_not(state.mcu).unwrap_or(""),
    })
}

/// What the buttons' rows read, under `config.<buttons::CONFIG_KEY>`.
pub fn buttons_value() -> Value {
    let has = offers();
    with(|s| s.buttons.fitted(has.named).value(s.holds, has.radio_hears))
}

/// `state` with the row's value.
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    if !out["config"].is_object() {
        out["config"] = json!({});
    }
    out["config"][CONFIG_KEY] = value();
    out["config"][drives::CONFIG_KEY] = drives::value();
    out
}

/// Takes the row's change out of `changes` and saves it. Core hears of it
/// through [`arrange`].
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, picked) = split(changes);
    if picked != Picked::default() {
        let named = offers().named;
        with(|s| {
            if !picked.buttons.is_empty() {
                s.buttons = s.buttons.fitted(named);
            }
            let pressed = picked.buttons.iter().fold(false, |new, change| s.buttons.change(change) || new);
            if !pressed && picked.only_buttons() {
                return; // (one waits for its press)
            }
            s.wish = picked.shown.unwrap_or(s.wish);
            s.engine = picked.engine.unwrap_or(s.engine);
            s.blower = picked.blower.unwrap_or(s.blower);
            s.boost = picked.boost.unwrap_or(s.boost);
            s.fitted = picked.fitted.unwrap_or(s.fitted);
            s.front = picked.front.unwrap_or(s.front);
            s.quiet = picked.warnings.map_or(s.quiet, |on| !on);
            save(s);
        });
    }
    rest
}

fn for_core(want: Option<Side>) -> [Change; 2] {
    let at = |side| if want == Some(side) { GLASS_WIDTH } else { 0 };
    [
        Change::Config(json!({
            "projectionSafeAreaLeft": at(Side::Left),
            "projectionSafeAreaRight": at(Side::Right),
        })),
        Change::Act(Action::ApplySettings),
    ]
}

#[derive(Debug, Default, PartialEq)]
struct Picked {
    shown: Option<bool>,
    engine: Option<Option<&'static engines::Engine>>,
    blower: Option<Blower>,
    boost: Option<u8>,
    warnings: Option<bool>,
    fitted: Option<bool>,
    front: Option<bool>,
    buttons: Vec<Value>,
}

impl Picked {
    fn only_buttons(&self) -> bool {
        Self { buttons: self.buttons.clone(), ..Self::default() } == *self
    }
}

fn split(changes: Vec<Change>) -> (Vec<Change>, Picked) {
    let mut picked = Picked::default();
    let rest = changes
        .into_iter()
        .filter(|change| {
            let Change::Config(patch) = change else {
                return true;
            };
            if let Some(ours) = patch.get(buttons::CONFIG_KEY) {
                picked.buttons.push(ours.clone());
                return false;
            }
            if let Some(ours) = patch.get(drives::CONFIG_KEY) {
                drives::take(ours);
                return false;
            }
            let Some(ours) = patch.get(CONFIG_KEY) else {
                return true;
            };
            let flag = |name: &str| ours.get(name).and_then(Value::as_bool);
            picked.shown = flag(SHOWN).or(picked.shown);
            picked.engine = match ours.get(ENGINE).and_then(Value::as_str) {
                Some(engines::NONE) => Some(None),
                Some(key) => engines::find(key).map(Some).or(picked.engine),
                None => picked.engine,
            };
            picked.blower = ours.get(BLOWER).and_then(Value::as_str).and_then(Blower::from_key).or(picked.blower);
            picked.boost = ours.get(BOOST).and_then(Value::as_str).and_then(boost_from).or(picked.boost);
            picked.warnings = flag(WARNINGS).or(picked.warnings);
            picked.fitted = flag(FITTED).or(picked.fitted);
            picked.front = flag(FRONT).or(picked.front);
            false
        })
        .collect();
    (rest, picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_says_what_was_saved() {
        for wish in [true, false] {
            for beside in [None, Some(Side::Left), Some(Side::Right)] {
                for (engine, (blower, ..)) in [None, engines::find("s65"), engines::find("n54")].into_iter().zip(BLOWERS) {
                    for boost in BOOSTS.map(|b| b.0) {
                        for quiet in [true, false] {
                            let state = State { wish, beside, engine, blower, boost, quiet, fitted: !quiet, front: quiet, ..State::default() };
                            assert_eq!(parse(&render(&state)), state);
                        }
                    }
                }
            }
        }
        assert_eq!(parse(""), State::default());
        assert!(parse("telemetry=off\ntelemetry=on\ntelemetry=maybe\n").wish);
        assert_eq!(parse("telemetry=on\n").beside, None, "the first test build's file");
        let old = parse("beside=right\nview=tyres\npanel=solid\nwarnings=off\ntelemetry=on\n");
        assert_eq!(old, State { wish: true, quiet: true, beside: Some(Side::Right), old: true, ..State::default() }, "telemetry5's file");
        assert_eq!(parse("boost=7\nboost=3\nboost=99\nboost=x\n").boost, 7);
        assert_eq!(parse("engine=s65\nengine=v12\nblower=rising\nblower=x\n"), State { engine: engines::find("s65"), blower: Blower::Rising, ..State::default() });
        assert!(!parse(&format!("telemetry=on\n{}", "#".repeat(MAX_BYTES))).wish);
    }

    #[test]
    fn the_change_is_not_passed_on_as_it_is() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = Change::Config(json!({ CONFIG_KEY: { SHOWN: true } }));
        assert_eq!(split(vec![other.clone(), ours]), (vec![other.clone()], Picked { shown: Some(true), ..Picked::default() }));
        let page = Change::Config(json!({ CONFIG_KEY: { BOOST: "6" } }));
        assert_eq!(split(vec![page, other.clone()]), (vec![other], Picked { boost: Some(6), ..Picked::default() }));
        assert!(is_page(&boost_row()) && is_page(&blower_row()) && is_page(&engine_row()) && !is_page(&row()) && !is_row(&boost_row()));
        assert!(is_row(&row()) && is_row(&warnings_row()) && !is_page(&warnings_row()));
    }

    /// The one test that touches the process's state.
    #[test]
    fn the_room_follows_the_switch_the_mcu_and_the_driving_side() {
        let dir = std::env::temp_dir().join(format!("telemetry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("telemetry.conf");
        // SAFETY: no other test of this crate reads or sets this variable.
        unsafe { std::env::set_var(FILE_ENV, &path) };
        let config = |hand: u32, left: u32, right: u32| json!({"hand": hand, "projectionSafeAreaLeft": left, "projectionSafeAreaRight": right});
        let areas = |c: Vec<Change>| match c.as_slice() {
            [] => None,
            [Change::Config(p), Change::Act(Action::ApplySettings)] => {
                Some((p["projectionSafeAreaLeft"].as_u64().unwrap(), p["projectionSafeAreaRight"].as_u64().unwrap()))
            }
            other => panic!("{other:?}"),
        };
        let switch = |on: bool| assert!(take(vec![Change::Config(json!({ CONFIG_KEY: { SHOWN: on } }))]).is_empty());
        // Switched on earlier, but this MCU has no car data: no room, no gauges.
        std::fs::write(&path, "beside=right\ntelemetry=on\n").unwrap();
        *CURRENT.lock().unwrap() = None; // (another test's look may have come first)
        assert!(wished() && !on());
        assert_eq!(areas(arrange(&config(1, 0, 384))), Some((0, 0)));
        assert_eq!(areas(arrange(&config(1, 0, 384))), None, "asked once");
        assert_eq!(areas(arrange(&config(1, 0, 0))), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), render(&State { wish: true, ..State::default() }), "the switch is kept");
        // It has: the driver's side, and the other when that changes.
        let labels = || rows(&with(|s| *s)).iter().map(|n| n.path).collect::<Vec<_>>();
        assert!(labels().is_empty(), "the maker's own application");
        for (mcu, note) in [(Mcu::TooOld, "Update the MCU"), (Mcu::TooNew, "Update OpenP2000"), (Mcu::OtherCar, "Not for this car yet"), (Mcu::NotAccepted, "See System > Setup")] {
            assert!(set_mcu(mcu) && !set_mcu(mcu) && !on() && !warnings());
            assert_eq!((labels(), super::value()[NOTE].as_str()), (vec![NOTE_PATH], Some(note)));
            assert_eq!(areas(arrange(&config(1, 0, 0))), None, "no room either");
        }
        assert!(set_mcu(Mcu::Ready) && !set_mcu(Mcu::Ready));
        assert_eq!(labels(), [PATH, ENGINE_NAME_PATH, BLOWER_PATH, BOOST_PATH, "", WARNINGS_PATH]);
        assert!(on());
        assert_eq!(areas(arrange(&config(1, 0, 384))), Some((0, 392)), "an earlier build's room is not enough");
        assert_eq!(areas(arrange(&config(1, 0, 392))), None);
        assert_eq!(areas(arrange(&config(0, 0, 392))), Some((392, 0)));
        assert_eq!(parse(&std::fs::read_to_string(&path).unwrap()).beside, Some(Side::Left));
        assert_eq!(areas(arrange(&config(0, 392, 0))), None);
        assert_eq!(room(&config(0, 392, 0)), Some(Side::Left));
        assert_eq!(room(&config(0, 384, 0)), Some(Side::Left), "an earlier build's");
        // The engine and its supercharger: kept, and no matter for core.
        assert_eq!((engine(), blower()), (None, None));
        for (key, value) in [(ENGINE, "s65"), (BLOWER, "flat"), (BOOST, "7")] {
            assert!(take(vec![Change::Config(json!({ CONFIG_KEY: { key: value } }))]).is_empty());
            assert_eq!(super::value()[key], value);
        }
        assert_eq!((engine().unwrap().key, blower()), ("s65", Some((Blower::Flat, 7))));
        let kept = parse(&std::fs::read_to_string(&path).unwrap());
        assert_eq!((kept.engine, kept.blower, kept.boost), (engine(), Blower::Flat, 7));
        // A turbo engine: no supercharger, until the engine is another again.
        for (key, there) in [("n54", false), ("n57", false), ("n52b30", true)] {
            assert!(take(vec![Change::Config(json!({ CONFIG_KEY: { ENGINE: key } }))]).is_empty());
            assert_eq!((blower().is_some(), super::value()[FORCED] == "no", super::value()[BLOWER].as_str()), (there, there, Some("flat")), "{key}");
        }
        assert!(take(vec![Change::Config(json!({ CONFIG_KEY: { ENGINE: engines::NONE, ELSEWHERE: "S65" } }))]).is_empty());
        assert_eq!((engine(), super::value()[ENGINE_NAME].as_str()), (None, Some("Not chosen")));
        assert!(warnings(), "on without a choice");
        for on in [false, true] {
            assert!(take(vec![Change::Config(json!({ CONFIG_KEY: { WARNINGS: on } }))]).is_empty());
            assert_eq!((warnings(), parse(&std::fs::read_to_string(&path).unwrap()).quiet, blower()), (on, !on, Some((Blower::Flat, 7))));
        }
        // The front camera: one row only with an MCU that can switch, the other with a camera too.
        let says = |key: &str, on: bool| assert!(take(vec![Change::Config(json!({ CONFIG_KEY: { key: on } }))]).is_empty());
        assert!(!labels().contains(&FITTED_PATH) && set_cameras(true) && !set_cameras(true) && labels().ends_with(&[WARNINGS_PATH, FITTED_PATH]));
        assert!(!front_fitted(), "none without the driver's word");
        says(FITTED, true);
        assert!(labels().ends_with(&[FITTED_PATH, FRONT_PATH]) && front_fitted() && parse(&std::fs::read_to_string(&path).unwrap()).fitted);
        assert!(!front_after_reverse() && !front_camera());
        assert!(take(vec![Change::Config(json!({ CONFIG_KEY: { FRONT: true } }))]).is_empty());
        assert!(front_after_reverse() && front_camera() && parse(&std::fs::read_to_string(&path).unwrap()).front);
        says(FITTED, false);
        assert!(!front_after_reverse() && !front_camera() && super::value()[FRONT] == true, "kept, and without effect");
        says(FITTED, true);
        assert!(set_cameras(false) && !front_after_reverse() && !front_fitted(), "another MCU");
        // A wheel button: written once it was pressed, and by its rows.
        let text = || std::fs::read_to_string(&path).unwrap();
        let pick = |key: &str, value: &str| assert!(take(vec![Change::Config(json!({ buttons::CONFIG_KEY: { key: value } }))]).is_empty());
        pick("button1", "learn");
        assert!(wheel_buttons().learning() && !text().contains("button"));
        learned(buttons::Button { id: 0x1d6, byte: 1, bit: 0x10 });
        pick("act1", "next-page");
        assert!(text().contains("button1=1d6:1:10:next-page\n"), "{}", text());
        assert_eq!(parse(&text()).buttons, wheel_buttons());
        assert!(set_holds(buttons::Holds::Wheel) && !set_holds(buttons::Holds::Wheel) && set_holds(buttons::Holds::None));
        assert_eq!(areas(arrange(&config(0, 392, 0))), None);
        switch(false);
        assert_eq!(areas(arrange(&config(0, 392, 0))), Some((0, 0)));
        assert_eq!(areas(arrange(&config(0, 0, 0))), None);
        // Margins of another size are not ours.
        assert_eq!(areas(arrange(&config(0, 4, 3))), None);
        assert_eq!(areas(arrange(&Value::Null)), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
