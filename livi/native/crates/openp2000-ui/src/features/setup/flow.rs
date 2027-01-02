// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The first-start setup of the P2000 UI: a welcome, the country the car is
//! driven in (its Wi-Fi band, from the in-car table), a note on the clock, what
//! the vehicle needs, done. Which steps a vehicle has is its [`plan`]; which of
//! them are shown now follows from what is known ([`Flow::wanted`]): the notice
//! about a modified MCU and the engine only with such an MCU. It may say so only
//! after the start, so these come last, and a unit whose setup is finished gets
//! them on their own ([`Kind::Vehicle`]). Shown over the UI at a start until it has been finished once
//! (`livi_ui_model::settings::first_setup`), and again from Settings >
//! System > Setup. Nothing here draws or writes: the caller shows the
//! [`View`] (`ui/setup.slint`), saves what the [`Outcome`]s say and applies
//! the Wi-Fi band.
//!
//! The knob: turning (Left/Right) moves between the stops, pushing chooses,
//! Back goes one step back. On the country list tilting (Up/Down) jumps to
//! the previous or next first letter, wrapping round, so that every country
//! of the long list is a few moves away. Touch: the buttons, the rows, the
//! letters beside the list and the back chevron do what the knob would.

use livi_core_proto::car::Car;
use openp2000_cars::profile;
use livi_ui_model::settings::engines::{self, Engine};
use livi_ui_model::settings::telemetry::{self, Mcu};
use livi_ui_model::settings::wifi_country::{self, Country, NOT_SET};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Country,
    Time,
    /// The notice about a modified MCU, to accept.
    Notice,
    /// The kinds of engine, then the engines of one.
    Engines,
    Engine,
    Supercharger,
    Boost,
    Done,
}

impl Step {
    /// It shows a list, not buttons.
    pub fn list(self) -> bool {
        matches!(self, Self::Country | Self::Engines | Self::Engine | Self::Supercharger | Self::Boost)
    }

    /// The first of the steps that count as one for the driver ("Setup 2 of 6").
    fn counted(self) -> Self {
        match self {
            Self::Engine => Self::Engines,
            Self::Boost => Self::Supercharger,
            other => other,
        }
    }
}

/// The steps a vehicle can have, in their order. For another vehicle: a line here.
/// The notice is in all: it is about the unit, whatever the car.
pub fn plan(car: Car) -> &'static [Step] {
    use Step::*;
    if profile::of(car).asks_engine {
        &[Welcome, Country, Time, Notice, Engines, Engine, Supercharger, Boost, Done]
    } else {
        &[Welcome, Country, Time, Notice, Done]
    }
}

/// Why the setup is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// At a start, until it has been finished once.
    First,
    /// From Settings: every step, on what is set.
    Again,
    /// The setup is finished, but not what the vehicle needs.
    Vehicle,
}

/// What is known of the vehicle when the setup opens.
#[derive(Debug, Clone, Copy)]
pub struct Vehicle {
    pub car: Car,
    /// What the MCU has said so far.
    pub mcu: Mcu,
    pub accepted: bool,
    /// The engine was asked for before, or set in Settings.
    pub engine_asked: bool,
    pub engine: Option<&'static Engine>,
    /// The keys of the supercharger and its boost.
    pub blower: &'static str,
    pub boost: &'static str,
    /// It can be asked for its fault codes (`Offers::faults`).
    pub faults: bool,
}

impl Vehicle {
    fn modified(&self) -> bool {
        self.mcu != Mcu::Silent
    }

    /// There is a step this unit has not been through.
    pub fn open_steps(&self) -> bool {
        self.modified() && (!self.accepted || (self.mcu == Mcu::Ready && profile::of(self.car).asks_engine && !self.engine_asked))
    }
}

/// The knob, as the UI's keys give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Prev,
    Next,
    Up,
    Down,
    Push,
    Back,
}

impl Key {
    /// The simulator's key codes (`key_code` in the simulator).
    pub fn of(code: &str) -> Option<Self> {
        Some(match code {
            "ArrowLeft" => Self::Prev,
            "ArrowRight" => Self::Next,
            "ArrowUp" => Self::Up,
            "ArrowDown" => Self::Down,
            "Enter" => Self::Push,
            "Escape" => Self::Back,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing changed.
    Nothing,
    /// The focus or the step changed: draw again.
    Moved,
    /// A country was chosen (the caller saves it); the flow moved on.
    Chosen(String),
    /// The last step was reached: the caller records the setup as done and
    /// applies the Wi-Fi band.
    Finished,
    /// "Done": the setup ends.
    Close,
    /// "Later": the setup ends for this start, not recorded.
    Later,
    /// The notice about the modified MCU was accepted, or not; the flow moved on.
    Accepted,
    Declined,
    /// A choice for Settings > Car (its row and key there); the flow moved on.
    Picked(&'static str, &'static str),
}

/// One row of the country list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub code: String,
    pub name: String,
    /// "Wi-Fi 5 GHz"
    pub detail: String,
    /// The table's note for the row.
    pub note: String,
    /// The first letter, the group the tilt jumps between ('\0' for "Other").
    pub letter: char,
}

/// One row of any list, as it is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub detail: String,
}

fn list_row(name: &str, detail: &str) -> Row {
    Row { name: name.into(), detail: detail.into() }
}

/// The last row of the kinds of engine.
pub const SKIP: &str = "Skip";

pub const OTHER: &str = "Other / not listed";

/// The list: the table's countries by name, then "Other / not listed" (the
/// worldwide row 00, the band allowed in a car everywhere checked).
pub fn entries(table: &[Country]) -> Vec<Entry> {
    let entry = |c: &Country, name: &str, letter| Entry {
        code: c.code.clone(),
        name: name.to_string(),
        detail: format!("Wi-Fi {}", c.band.text()),
        note: c.note.clone(),
        letter,
    };
    let mut out: Vec<Entry> = table
        .iter()
        .filter(|c| c.code != NOT_SET)
        .map(|c| {
            entry(
                c,
                &c.name,
                c.name.chars().next().unwrap_or('?').to_ascii_uppercase(),
            )
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    if let Some(world) = table.iter().find(|c| c.code == NOT_SET) {
        out.push(entry(world, OTHER, '\0'));
    }
    out
}

/// What the screen shows.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub step: Step,
    /// "Step 2 of 4"
    pub step_text: String,
    pub title: String,
    pub lines: Vec<String>,
    pub note: String,
    pub buttons: Vec<String>,
    /// The back chevron (every step but the first).
    pub can_back: bool,
    /// The letters beside the list, and the row each one jumps to.
    pub letters: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct Flow {
    kind: Kind,
    plan: &'static [Step],
    step: Step,
    /// The focused stop: a button, or a row of the list.
    pub focus: usize,
    pub entries: Vec<Entry>,
    /// The code saved when the flow started, or chosen since.
    pub country: String,
    /// The country step is part of this run.
    ask_country: bool,
    pub vehicle: Vehicle,
    /// The notice and the engine are part of this run.
    ask_mcu: bool,
    ask_engine: bool,
    /// The notice was not accepted, the engine skipped, in this run.
    declined: bool,
    skipped: bool,
    /// The kind of engine whose list is open.
    pub group: usize,
    /// What the done step says about the Wi-Fi (set by the caller).
    pub wifi: String,
    /// CarPlay has the screen: the setup waits behind it, where it was.
    pub hidden: bool,
}

impl Flow {
    /// `saved`: the choice already made (`00`: none). At the first start the
    /// country step is left out when a country is already set (from the web
    /// interface); run again from Settings it is always there. Without a
    /// table there is no country step. The vehicle's steps likewise.
    pub fn new(table: &[Country], saved: &str, kind: Kind, vehicle: Vehicle) -> Self {
        let again = kind == Kind::Again;
        let entries = entries(table);
        let mut flow = Self {
            kind,
            plan: plan(vehicle.car),
            step: Step::Done,
            focus: 0,
            ask_country: !entries.is_empty() && (again || saved == NOT_SET),
            entries,
            country: saved.to_string(),
            ask_mcu: again || !vehicle.accepted,
            ask_engine: again || !vehicle.engine_asked,
            vehicle,
            declined: false,
            skipped: false,
            group: 0,
            wifi: String::new(),
            hidden: false,
        };
        flow.step = flow.steps()[0];
        flow.focus = flow.opening_focus();
        flow
    }

    pub fn step(&self) -> Step {
        self.step
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The MCU has said what it can do: its steps are there from now on.
    /// `accepted`: for a build not heard before, whether the notice was for it.
    pub fn heard(&mut self, mcu: Mcu, accepted: Option<bool>) {
        self.vehicle.mcu = mcu;
        if let Some(accepted) = accepted {
            self.vehicle.accepted = accepted;
            self.ask_mcu = self.kind == Kind::Again || !accepted;
        }
    }

    /// Whether the step is one of this run, by what is known now.
    fn wanted(&self, step: Step) -> bool {
        if !self.plan.contains(&step) {
            return false;
        }
        let start = self.kind != Kind::Vehicle;
        let engine = self.ask_engine && self.vehicle.mcu == Mcu::Ready && !self.declined && (self.ask_mcu || self.vehicle.accepted);
        match step {
            Step::Welcome | Step::Time => start,
            Step::Country => start && self.ask_country,
            Step::Notice => self.ask_mcu && self.vehicle.modified(),
            Step::Engines => engine,
            Step::Engine => engine && !self.skipped,
            Step::Supercharger => engine && !self.skipped && !self.vehicle.engine.is_some_and(Engine::forced),
            Step::Boost => self.wanted(Step::Supercharger) && self.vehicle.blower != telemetry::BLOWER_LIST[0].0,
            Step::Done => true,
        }
    }

    pub fn steps(&self) -> Vec<Step> {
        self.plan.iter().copied().filter(|s| *s == self.step || self.wanted(*s)).collect()
    }

    /// The engine was part of this run and its steps are behind.
    pub fn engine_done(&self) -> bool {
        self.step == Step::Done && self.wanted(Step::Engines)
    }

    /// The knob stops of the step.
    pub fn stops(&self) -> usize {
        match self.step {
            Step::Welcome | Step::Notice => 2,
            Step::Time | Step::Done => 1,
            _ => self.rows().len(),
        }
    }

    /// The rows of the step's list.
    pub fn rows(&self) -> Vec<Row> {
        match self.step {
            Step::Country => self.entries.iter().map(|e| list_row(&e.name, &e.detail)).collect(),
            Step::Engines => {
                let kinds = engines::of(self.vehicle.car).iter().map(|g| list_row(g.0, ""));
                kinds.chain([list_row(SKIP, "")]).collect()
            }
            Step::Engine => self.engines().iter().map(|e| list_row(e.name, "")).collect(),
            Step::Supercharger => telemetry::BLOWER_LIST.iter().map(|b| list_row(b.1, b.2)).collect(),
            Step::Boost => telemetry::boost_list().map(|b| list_row(b.1, "")).collect(),
            Step::Welcome | Step::Time | Step::Notice | Step::Done => Vec::new(),
        }
    }

    /// The engines of the open list.
    fn engines(&self) -> &'static [Engine] {
        engines::of(self.vehicle.car).get(self.group).map_or(&[], |g| g.1)
    }

    /// The stop a step opens on: what is set, else the first.
    fn opening_focus(&self) -> usize {
        let has = |list: &[Engine]| self.vehicle.engine.and_then(|e| list.iter().position(|o| o.key == e.key));
        match self.step {
            Step::Country => self.country_focus(),
            Step::Engines if self.vehicle.engine.is_some() => {
                engines::of(self.vehicle.car).iter().position(|g| has(g.1).is_some()).unwrap_or(0)
            }
            Step::Engines => self.group,
            Step::Engine => has(self.engines()).unwrap_or(0),
            Step::Supercharger => telemetry::BLOWER_LIST.iter().position(|b| b.0 == self.vehicle.blower).unwrap_or(0),
            Step::Boost => telemetry::boost_list().position(|b| b.0 == self.vehicle.boost).unwrap_or(0),
            Step::Welcome | Step::Time | Step::Notice | Step::Done => 0,
        }
    }

    /// The row the country list opens on: the saved country, else the first.
    fn country_focus(&self) -> usize {
        self.entries
            .iter()
            .position(|e| e.code == self.country && self.country != NOT_SET)
            .unwrap_or(0)
    }

    fn go(&mut self, to: Step) -> Outcome {
        self.step = to;
        self.focus = self.opening_focus();
        if to == Step::Done { Outcome::Finished } else { Outcome::Moved }
    }

    fn forward(&mut self) -> Outcome {
        let later = self.plan.iter().copied().skip_while(|s| *s != self.step).skip(1);
        let next = later.into_iter().find(|s| self.wanted(*s));
        self.go(next.unwrap_or(Step::Done))
    }

    /// The step before this one, if there is one.
    fn before(&self) -> Option<Step> {
        self.plan.iter().copied().take_while(|s| *s != self.step).filter(|s| self.wanted(*s)).last()
    }

    /// A choice: kept here and told, and the next step.
    fn pick(&mut self) -> Outcome {
        let at = self.focus;
        let (row, key) = match self.step {
            Step::Engine => {
                let Some(engine) = self.engines().get(at) else {
                    return Outcome::Nothing;
                };
                self.vehicle.engine = Some(engine);
                (telemetry::ENGINE, engine.key)
            }
            Step::Supercharger => {
                self.vehicle.blower = telemetry::BLOWER_LIST[at.min(2)].0;
                (telemetry::BLOWER, self.vehicle.blower)
            }
            Step::Boost => {
                self.vehicle.boost = telemetry::boost_list().nth(at).map_or(self.vehicle.boost, |b| b.0);
                (telemetry::BOOST, self.vehicle.boost)
            }
            _ => return Outcome::Nothing,
        };
        self.forward();
        Outcome::Picked(row, key)
    }

    /// The first row of the letter group before or after the focused row's,
    /// wrapping round ("Other" is a group of its own, the last).
    fn jump(&self, down: bool) -> usize {
        let starts: Vec<usize> = (0..self.entries.len())
            .filter(|&i| i == 0 || self.entries[i].letter != self.entries[i - 1].letter)
            .collect();
        let Some(group) = starts.iter().rposition(|&s| s <= self.focus) else {
            return 0;
        };
        let n = starts.len();
        let to = if down {
            (group + 1) % n
        } else if starts[group] < self.focus {
            group
        } else {
            (group + n - 1) % n
        };
        starts[to]
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        let last = self.stops().saturating_sub(1);
        let step = self.step;
        let moved = |flow: &mut Self, to: usize| {
            if flow.focus == to {
                Outcome::Nothing
            } else {
                flow.focus = to;
                Outcome::Moved
            }
        };
        match (step, key) {
            (_, Key::Back) => self.before().map_or(Outcome::Nothing, |to| self.go(to)),
            (Step::Country, Key::Up | Key::Down) => {
                let to = self.jump(key == Key::Down);
                moved(self, to)
            }
            (_, Key::Prev | Key::Up) => moved(self, self.focus.saturating_sub(1)),
            (_, Key::Next | Key::Down) => moved(self, (self.focus + 1).min(last)),
            (Step::Welcome, Key::Push) if self.focus == 1 => Outcome::Later,
            (Step::Welcome | Step::Time, Key::Push) => self.forward(),
            (Step::Country, Key::Push) => {
                let Some(code) = self.entries.get(self.focus).map(|e| e.code.clone()) else {
                    return Outcome::Nothing;
                };
                self.country = code.clone();
                self.forward();
                Outcome::Chosen(code)
            }
            (Step::Notice, Key::Push) => {
                self.declined = self.focus == 1;
                self.vehicle.accepted = !self.declined;
                // (on its own the notice is all there is: asked again at the next start)
                if !(self.declined && self.kind == Kind::Vehicle) {
                    self.forward();
                }
                if self.declined { Outcome::Declined } else { Outcome::Accepted }
            }
            (Step::Engines, Key::Push) => {
                self.skipped = self.focus + 1 >= self.stops();
                if !self.skipped {
                    self.group = self.focus;
                }
                self.forward()
            }
            (Step::Engine | Step::Supercharger | Step::Boost, Key::Push) => self.pick(),
            (Step::Done, Key::Push) => Outcome::Close,
        }
    }

    /// A touch on a button or a row: the focus goes there and it is pushed.
    pub fn touch(&mut self, index: usize) -> Outcome {
        if index >= self.stops() {
            return Outcome::Nothing;
        }
        self.focus = index;
        self.key(Key::Push)
    }

    /// A touch on a letter beside the list: its first row gets the focus.
    pub fn touch_letter(&mut self, index: usize) -> Outcome {
        match self.view(None).letters.get(index) {
            Some(&(_, row)) if self.step == Step::Country && row != self.focus => {
                self.focus = row;
                Outcome::Moved
            }
            _ => Outcome::Nothing,
        }
    }

    /// What the done step says about the country.
    fn country_line(&self) -> String {
        match self.entries.iter().find(|e| e.code == self.country) {
            Some(e) if self.country != NOT_SET => format!("Wi-Fi country: {}", e.name),
            _ => format!("Wi-Fi country: not chosen ({OTHER})"),
        }
    }

    /// "Setup 2 of 6": the lists of one question count as one.
    fn step_text(&self) -> String {
        let mut counted: Vec<Step> = self.steps().into_iter().map(Step::counted).collect();
        counted.dedup();
        let at = counted.iter().position(|s| *s == self.step.counted()).unwrap_or(0);
        format!("Setup {} of {}", at + 1, counted.len())
    }

    /// `clock`: the time to show on the clock step, if the phone has set it.
    pub fn view(&self, clock: Option<&str>) -> View {
        let step = self.step;
        let mut view = View {
            step,
            step_text: self.step_text(),
            title: String::new(),
            lines: Vec::new(),
            note: String::new(),
            buttons: Vec::new(),
            can_back: self.before().is_some(),
            letters: Vec::new(),
        };
        match step {
            Step::Welcome => {
                view.title = "Welcome to OpenP2000".into();
                view.lines = vec![
                    "OpenP2000 is experimental, open source software for this unit.".into(),
                    "In the car, you are the driver: keep your attention on the road, and do this while parked."
                        .into(),
                    "The reverse view and the parking sensors are aids. They can be wrong, late or missing."
                        .into(),
                ];
                view.note = "Later: this shows again at the next start.".into();
                view.buttons = vec!["Continue".into(), "Later".into()];
            }
            Step::Country => {
                view.title = "Where is the car driven?".into();
                view.lines = vec![
                    "This sets the Wi-Fi band for wireless CarPlay, as that country allows it in a car.".into(),
                ];
                if let Some(e) = self.entries.get(self.focus) {
                    view.lines.push(format!("{}: {}", e.name, e.note));
                }
                view.note =
                    "Turn to move, tilt up or down to jump a letter, push to choose.".into();
                for (i, e) in self.entries.iter().enumerate() {
                    if e.letter != '\0' && (i == 0 || self.entries[i - 1].letter != e.letter) {
                        view.letters.push((e.letter.to_string(), i));
                    }
                }
            }
            Step::Time => {
                view.title = "Clock".into();
                view.lines = vec![
                    "The clock is set from your iPhone each time CarPlay connects.".into(),
                    "This unit keeps no time while the car is off: the clock stays blank until CarPlay connects."
                        .into(),
                ];
                if let Some(now) = clock {
                    view.lines.push(format!("Now {now}, from your iPhone."));
                }
                view.buttons = vec!["Continue".into()];
            }
            Step::Notice => {
                view.title = "Modified MCU software".into();
                view.lines = vec![
                    "The MCU in this unit, which is connected to the car, runs modified software. It is experimental and not the unit maker's."
                        .into(),
                    "What it shows can be wrong or late: the car's own displays and warnings count.".into(),
                ];
                // (only where it is true; the small panel has no room for it either)
                if self.vehicle.faults {
                    view.lines.push("Newer versions can also ask the car for its fault codes and clear them, only when you choose it.".into());
                }
                view.lines.push("You use it at your own risk.".into());
                view.note = "Not now: its functions stay off, and this shows again at the next start.".into();
                view.buttons = vec!["I accept".into(), "Not now".into()];
            }
            Step::Engines => {
                view.title = "Which engine is in the car?".into();
                view.lines = vec!["The gauges take their scale from it. Choose the engine that is in the car now, if it was changed.".into()];
                view.note = "Turn to move, push to choose. Settings > Car changes it later.".into();
            }
            Step::Engine => {
                view.title = engines::of(self.vehicle.car).get(self.group).map_or("", |g| g.0).into();
                view.lines = vec!["Choose the engine.".into()];
                view.note = "Back shows the other kinds.".into();
            }
            Step::Supercharger => {
                view.title = "Is there a supercharger?".into();
                view.lines = vec!["One that was added to the engine. The gauges then show its boost, estimated and not measured.".into()];
            }
            Step::Boost => {
                view.title = "Maximum boost".into();
                view.lines = vec!["The most the supercharger gives. The estimate goes up to it.".into()];
            }
            Step::Done => {
                view.title = "All set".into();
                if self.wanted(Step::Notice) && self.declined {
                    view.lines.push("The modified MCU's functions stay off.".into());
                }
                if self.wanted(Step::Engines) {
                    view.lines.push(format!("Engine: {}", self.vehicle.engine.map_or("not chosen", |e| e.name)));
                    view.lines.push("Settings > Car > Telemetry switches the gauges on.".into());
                }
                if self.kind != Kind::Vehicle && !self.entries.is_empty() {
                    view.lines.push(self.country_line());
                }
                if !self.wifi.is_empty() {
                    view.lines.push(self.wifi.clone());
                }
                view.lines
                    .push("Settings > System > Setup runs this again.".into());
                view.buttons = vec!["Done".into()];
            }
        }
        view
    }
}

/// The band a code gets (its row, else the worldwide one), for the Wi-Fi line.
pub fn band_of(table: &[Country], code: &str) -> Option<(wifi_country::Band, u8)> {
    wifi_country::row(table, code).map(|c| (c.band, c.channel))
}

#[cfg(test)]
mod tests {
    use livi_ui_model::settings::wifi_country::parse_table;

    use super::*;

    const TAB: &str = "00|Not set (worldwide)|2.4|6|-|No country chosen: 2.4 GHz channel 6.|s\n\
        AU|Australia|5|36|-|5 GHz channel 36 is allowed in a car.|s\n\
        NZ|New Zealand|5|36|-|5 GHz channel 36 is allowed in a car.|s\n\
        US|United States|5|36|-|5 GHz channel 36 is allowed in a car.|s\n\
        CA|Canada|2.4|6|-|Indoor only.|s\n\
        AT|Austria|2.4|6|-|40 mW.|s\n\
        DE|Germany|2.4|6|-|40 mW.|s\n\
        GB|United Kingdom|2.4|6|-|40 mW.|s\n";

    const STOCK: Vehicle = Vehicle {
        car: Car::Cic,
        mcu: Mcu::Silent,
        accepted: false,
        engine_asked: false,
        engine: None,
        blower: "off",
        boost: "6",
        faults: true,
    };
    const MODIFIED: Vehicle = Vehicle { mcu: Mcu::Ready, ..STOCK };

    fn flow(saved: &str, again: bool) -> Flow {
        Flow::new(&parse_table(TAB), saved, if again { Kind::Again } else { Kind::First }, STOCK)
    }

    fn on(kind: Kind, vehicle: Vehicle) -> Flow {
        Flow::new(&parse_table(TAB), "DE", kind, vehicle)
    }

    fn names(f: &Flow) -> Vec<&str> {
        f.entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn the_list_is_by_name_with_other_last() {
        let f = flow("00", false);
        assert_eq!(
            names(&f),
            [
                "Australia",
                "Austria",
                "Canada",
                "Germany",
                "New Zealand",
                "United Kingdom",
                "United States",
                OTHER
            ]
        );
        assert_eq!(f.entries[0].detail, "Wi-Fi 5 GHz");
        assert_eq!(f.entries[7].code, "00");
        assert_eq!(f.entries[7].detail, "Wi-Fi 2.4 GHz");
    }

    #[test]
    fn the_first_start_asks_for_the_country_unless_one_is_set() {
        assert_eq!(
            flow("00", false).steps(),
            [Step::Welcome, Step::Country, Step::Time, Step::Done]
        );
        assert_eq!(
            flow("DE", false).steps(),
            [Step::Welcome, Step::Time, Step::Done],
            "set on the web page"
        );
        assert_eq!(
            flow("DE", true).steps(),
            [Step::Welcome, Step::Country, Step::Time, Step::Done],
            "run again"
        );
        assert_eq!(
            Flow::new(&[], "00", Kind::First, STOCK).steps(),
            [Step::Welcome, Step::Time, Step::Done],
            "no table"
        );
    }

    #[test]
    fn the_knob_goes_through_the_steps() {
        let mut f = flow("00", false);
        assert_eq!(f.view(None).step_text, "Setup 1 of 4");
        assert!(!f.view(None).can_back);
        assert_eq!(f.key(Key::Next), Outcome::Moved);
        assert_eq!(f.key(Key::Next), Outcome::Nothing, "stops at Later");
        assert_eq!(f.key(Key::Prev), Outcome::Moved);
        assert_eq!(
            f.key(Key::Back),
            Outcome::Nothing,
            "nothing before the welcome"
        );
        assert_eq!(f.key(Key::Push), Outcome::Moved);
        assert_eq!((f.step(), f.focus), (Step::Country, 0));
        f.key(Key::Next);
        assert_eq!(
            f.view(None).lines[1],
            "Austria: 40 mW.",
            "the focused country's note"
        );
        assert_eq!(f.key(Key::Push), Outcome::Chosen("AT".into()));
        assert_eq!((f.step(), f.country.as_str()), (Step::Time, "AT"));
        assert_eq!(f.key(Key::Push), Outcome::Finished);
        assert_eq!(f.step(), Step::Done);
        assert_eq!(f.view(None).lines[0], "Wi-Fi country: Austria");
        assert_eq!(f.key(Key::Back), Outcome::Moved);
        assert_eq!(f.step(), Step::Time);
        assert_eq!(f.key(Key::Push), Outcome::Finished);
        assert_eq!(f.key(Key::Push), Outcome::Close);
    }

    #[test]
    fn later_ends_the_setup_unrecorded() {
        let mut f = flow("00", false);
        f.key(Key::Down);
        assert_eq!(f.key(Key::Push), Outcome::Later);
    }

    #[test]
    fn tilting_jumps_between_letters_and_wraps() {
        let mut f = flow("00", false);
        f.key(Key::Push);
        let at = |f: &Flow| f.entries[f.focus].name.clone();
        assert_eq!(at(&f), "Australia");
        f.key(Key::Down);
        assert_eq!(at(&f), "Canada", "A -> C");
        f.key(Key::Down);
        assert_eq!(at(&f), "Germany");
        f.key(Key::Next);
        f.key(Key::Next);
        assert_eq!(at(&f), "United Kingdom");
        f.key(Key::Next);
        assert_eq!(at(&f), "United States");
        f.key(Key::Up);
        assert_eq!(at(&f), "United Kingdom", "inside a group: to its first row");
        f.key(Key::Up);
        assert_eq!(at(&f), "New Zealand");
        f.key(Key::Down);
        f.key(Key::Down);
        assert_eq!(at(&f), OTHER, "Other is the last group");
        f.key(Key::Down);
        assert_eq!(at(&f), "Australia", "and wraps to the first");
        f.key(Key::Up);
        assert_eq!(at(&f), OTHER, "and back");
        f.key(Key::Up);
        assert_eq!(
            at(&f),
            "United Kingdom",
            "the United States are two tilts from the start"
        );
        f.key(Key::Next);
        f.key(Key::Next);
        assert_eq!(at(&f), OTHER, "turning stops at the end");
        f.key(Key::Next);
        assert_eq!(at(&f), OTHER);
    }

    #[test]
    fn run_again_opens_on_the_saved_country() {
        let mut f = flow("NZ", true);
        f.key(Key::Push);
        assert_eq!(f.entries[f.focus].code, "NZ");
        assert_eq!(f.key(Key::Push), Outcome::Chosen("NZ".into()));
    }

    #[test]
    fn touch_does_what_the_knob_does() {
        let mut f = flow("00", false);
        assert_eq!(f.touch(5), Outcome::Nothing, "no such button");
        assert_eq!(f.touch(0), Outcome::Moved);
        let letters = f.view(None).letters;
        assert_eq!(
            letters,
            [
                ("A".into(), 0),
                ("C".into(), 2),
                ("G".into(), 3),
                ("N".into(), 4),
                ("U".into(), 5)
            ],
            "Other has no letter"
        );
        assert_eq!(f.touch_letter(3), Outcome::Moved);
        assert_eq!(f.entries[f.focus].name, "New Zealand");
        assert_eq!(f.touch(7), Outcome::Chosen("00".into()));
        assert_eq!(f.step(), Step::Time);
        assert_eq!(f.touch(0), Outcome::Finished);
        assert_eq!(
            f.view(None).lines[0],
            format!("Wi-Fi country: not chosen ({OTHER})")
        );
        assert_eq!(f.touch(0), Outcome::Close);
        let mut g = flow("00", false);
        assert_eq!(g.touch(1), Outcome::Later);
    }

    #[test]
    fn the_clock_step_shows_the_time_once_the_phone_has_set_it() {
        let mut f = flow("DE", false);
        f.key(Key::Push);
        assert_eq!(f.step(), Step::Time);
        assert_eq!(f.view(None).lines.len(), 2);
        assert_eq!(
            f.view(Some("14:32")).lines[2],
            "Now 14:32, from your iPhone."
        );
    }

    #[test]
    fn the_band_of_a_code_falls_back_to_the_worldwide_row() {
        let t = parse_table(TAB);
        assert_eq!(band_of(&t, "AU"), Some((wifi_country::Band::Ghz5, 36)));
        assert_eq!(band_of(&t, "ZZ"), Some((wifi_country::Band::Ghz24, 6)));
    }

    #[test]
    fn a_modified_mcu_adds_the_notice_and_the_engine() {
        use Step::*;
        let mut f = on(Kind::First, STOCK);
        assert_eq!(f.steps(), [Welcome, Time, Done], "the maker's MCU software: nothing of it");
        f.key(Key::Push);
        f.heard(Mcu::Ready, Some(false));
        assert_eq!(f.steps(), [Welcome, Time, Notice, Engines, Engine, Supercharger, Done], "it spoke while the setup was open");
        assert_eq!(f.view(None).step_text, "Setup 2 of 6");
        assert_eq!(f.key(Key::Push), Outcome::Moved);
        assert_eq!((f.step(), f.view(None).buttons.len()), (Notice, 2));
        assert_eq!(f.key(Key::Push), Outcome::Accepted);
        assert_eq!((f.step(), f.stops()), (Engines, 5), "four kinds and Skip");
        f.focus = 2;
        assert_eq!(f.key(Key::Push), Outcome::Moved);
        assert_eq!((f.step(), f.view(None).title.as_str()), (Engine, "Petrol, V8 and V10"));
        assert_eq!(f.view(None).step_text, "Setup 4 of 6", "both lists are one question");
        f.focus = 3;
        assert_eq!(f.key(Key::Push), Outcome::Picked("engine", "s65"));
        assert_eq!(f.step(), Supercharger);
        f.key(Key::Next);
        assert_eq!(f.key(Key::Push), Outcome::Picked("blower", "flat"));
        assert_eq!((f.step(), f.focus), (Boost, 1), "on the usual 6 psi");
        assert_eq!(f.key(Key::Back), Outcome::Moved);
        assert_eq!((f.step(), f.focus), (Supercharger, 1));
        f.key(Key::Push);
        f.key(Key::Next);
        assert_eq!(f.key(Key::Push), Outcome::Picked("boost", "7"));
        assert!(f.step() == Done && f.engine_done());
        assert_eq!(f.view(None).lines[0], "Engine: S65 4.0 V8 (M3)");
    }

    #[test]
    fn the_notice_follows_the_build_that_speaks() {
        use Step::*;
        let mut f = on(Kind::First, STOCK);
        f.heard(Mcu::Ready, Some(true));
        assert!(!f.steps().contains(&Notice), "accepted for this one before");
        f.heard(Mcu::Ready, None);
        assert!(!f.steps().contains(&Notice), "it says it again");
        f.heard(Mcu::Ready, Some(false));
        assert!(f.steps().contains(&Notice), "another one");
        let known = Vehicle { engine_asked: true, ..MODIFIED };
        assert!(known.open_steps());
        assert_eq!(on(Kind::Vehicle, known).steps(), [Notice, Done], "the engine is not asked for again");
    }

    #[test]
    fn a_turbo_engine_is_not_asked_for_a_supercharger() {
        let mut f = on(Kind::Vehicle, Vehicle { accepted: true, ..MODIFIED });
        assert_eq!(f.step(), Step::Engines, "accepted before: only the engine");
        assert!(!f.view(None).can_back);
        f.focus = 3;
        f.key(Key::Push);
        assert_eq!(f.key(Key::Push), Outcome::Picked("engine", "m47"));
        assert_eq!(f.step(), Step::Done);
    }

    #[test]
    fn skipping_the_engine_ends_its_steps() {
        let mut f = on(Kind::Vehicle, MODIFIED);
        f.key(Key::Push);
        f.focus = 4;
        assert_eq!(f.key(Key::Push), Outcome::Finished);
        assert!(f.engine_done());
        assert_eq!(f.view(None).lines[0], "Engine: not chosen");
        assert!(f.view(None).lines.iter().all(|l| !l.contains("Wi-Fi")));
        f.key(Key::Back);
        assert_eq!(f.step(), Step::Engines, "and back");
    }

    #[test]
    fn without_accepting_there_is_no_engine_step() {
        let mut f = on(Kind::Again, Vehicle { accepted: true, ..MODIFIED });
        f.key(Key::Push);
        f.key(Key::Push);
        f.key(Key::Push);
        assert_eq!(f.step(), Step::Notice, "run again shows it too");
        f.key(Key::Next);
        assert_eq!(f.key(Key::Push), Outcome::Declined);
        assert!(f.step() == Step::Done && !f.engine_done() && !f.vehicle.accepted);
        assert_eq!(f.view(None).lines[0], "The modified MCU's functions stay off.");
        let mut f = on(Kind::Vehicle, MODIFIED);
        f.key(Key::Next);
        assert_eq!(f.key(Key::Push), Outcome::Declined);
        assert_eq!(f.step(), Step::Notice, "on its own it goes nowhere: the caller closes it");
    }

    #[test]
    fn what_a_vehicle_has_is_its_plan() {
        use Step::*;
        let pcm = Vehicle { car: Car::Pcm30, mcu: Mcu::OtherCar, ..STOCK };
        assert_eq!(on(Kind::First, Vehicle { mcu: Mcu::Silent, ..pcm }).steps(), [Welcome, Time, Done]);
        assert_eq!(on(Kind::First, pcm).steps(), [Welcome, Time, Notice, Done]);
        assert_eq!(on(Kind::Again, Vehicle { mcu: Mcu::Ready, ..pcm }).steps(), [Welcome, Country, Time, Notice, Done], "no gauges: no engine");
        assert_eq!(on(Kind::First, Vehicle { mcu: Mcu::TooOld, ..STOCK }).steps(), [Welcome, Time, Notice, Done], "it cannot be read");
        let mut f = on(Kind::Vehicle, Vehicle { mcu: Mcu::Ready, ..pcm });
        assert_eq!(f.key(Key::Push), Outcome::Accepted);
        assert!(f.step() == Done && !f.engine_done());
        assert_eq!(f.view(None).lines, ["Settings > System > Setup runs this again."], "nor a word of them");
        for car in [Car::Cic, Car::Pcm30] {
            assert!(plan(car).first() == Some(&Welcome) && plan(car).last() == Some(&Done));
        }
    }

    #[test]
    fn the_notice_names_fault_codes_only_where_there_are_any() {
        let lines = |faults| on(Kind::Vehicle, Vehicle { faults, ..MODIFIED }).view(None).lines;
        let (with, without) = (lines(true), lines(false));
        assert!(with.len() == 4 && with[2].contains("fault codes"));
        assert!(without.len() == 3 && without.iter().all(|l| !l.contains("fault codes")));
        assert_eq!((&with[..2], with.last()), (&without[..2], without.last()), "the rest is the same");
    }

    #[test]
    fn what_is_still_open_on_a_finished_unit() {
        assert!(!STOCK.open_steps());
        assert!(MODIFIED.open_steps());
        assert!(Vehicle { mcu: Mcu::TooOld, ..STOCK }.open_steps(), "the notice");
        assert!(!Vehicle { mcu: Mcu::TooOld, accepted: true, ..STOCK }.open_steps());
        assert!(Vehicle { accepted: true, ..MODIFIED }.open_steps(), "the engine");
        assert!(!Vehicle { accepted: true, engine_asked: true, ..MODIFIED }.open_steps());
        assert!(!Vehicle { accepted: true, car: Car::Pcm30, ..MODIFIED }.open_steps());
    }
}
