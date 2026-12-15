// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The first-start setup of the P2000 UI: a welcome, the country the car is
//! driven in (its Wi-Fi band, from the in-car table), a note on the clock,
//! done. Shown over the UI at a start until it has been finished once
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

use livi_ui_model::settings::wifi_country::{self, Country, NOT_SET};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Country,
    Time,
    Done,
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
    steps: Vec<Step>,
    at: usize,
    /// The focused stop: a button, or a row of the list.
    pub focus: usize,
    pub entries: Vec<Entry>,
    /// The code saved when the flow started, or chosen since.
    pub country: String,
    /// What the done step says about the Wi-Fi (set by the caller).
    pub wifi: String,
    /// CarPlay has the screen: the setup waits behind it, where it was.
    pub hidden: bool,
    /// Started from Settings (not at the start).
    pub again: bool,
}

impl Flow {
    /// `saved`: the choice already made (`00`: none). At the first start the
    /// country step is left out when a country is already set (from the web
    /// interface); run again from Settings it is always there. Without a
    /// table there is no country step.
    pub fn new(table: &[Country], saved: &str, again: bool) -> Self {
        let entries = entries(table);
        let mut steps = vec![Step::Welcome];
        if !entries.is_empty() && (again || saved == NOT_SET) {
            steps.push(Step::Country);
        }
        steps.extend([Step::Time, Step::Done]);
        Self {
            steps,
            at: 0,
            focus: 0,
            entries,
            country: saved.to_string(),
            wifi: String::new(),
            hidden: false,
            again,
        }
    }

    pub fn step(&self) -> Step {
        self.steps[self.at]
    }

    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The knob stops of the step.
    pub fn stops(&self) -> usize {
        match self.step() {
            Step::Welcome => 2,
            Step::Country => self.entries.len(),
            Step::Time | Step::Done => 1,
        }
    }

    /// The row the country list opens on: the saved country, else the first.
    fn country_focus(&self) -> usize {
        self.entries
            .iter()
            .position(|e| e.code == self.country && self.country != NOT_SET)
            .unwrap_or(0)
    }

    fn go(&mut self, to: usize) -> Outcome {
        self.at = to;
        self.focus = if self.step() == Step::Country {
            self.country_focus()
        } else {
            0
        };
        if self.step() == Step::Done {
            Outcome::Finished
        } else {
            Outcome::Moved
        }
    }

    fn forward(&mut self) -> Outcome {
        self.go((self.at + 1).min(self.steps.len() - 1))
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
        let step = self.step();
        let moved = |flow: &mut Self, to: usize| {
            if flow.focus == to {
                Outcome::Nothing
            } else {
                flow.focus = to;
                Outcome::Moved
            }
        };
        match (step, key) {
            (_, Key::Back) if self.at > 0 => self.go(self.at - 1),
            (_, Key::Back) => Outcome::Nothing,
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
            Some(&(_, row)) if self.step() == Step::Country && row != self.focus => {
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

    /// `clock`: the time to show on the clock step, if the phone has set it.
    pub fn view(&self, clock: Option<&str>) -> View {
        let step = self.step();
        let mut view = View {
            step,
            step_text: format!("Setup {} of {}", self.at + 1, self.steps.len()),
            title: String::new(),
            lines: Vec::new(),
            note: String::new(),
            buttons: Vec::new(),
            can_back: self.at > 0,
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
            Step::Done => {
                view.title = "All set".into();
                if !self.entries.is_empty() {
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

    fn flow(saved: &str, again: bool) -> Flow {
        Flow::new(&parse_table(TAB), saved, again)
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
            Flow::new(&[], "00", false).steps(),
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
}
