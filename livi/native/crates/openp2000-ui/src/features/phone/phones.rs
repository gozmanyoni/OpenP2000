// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Settings > Phones on the P2000 UI: the phones the unit knows, each with
//! its "Forget", and "Forget all phones", each asked first.
//!
//! Before this the unit could not forget a phone: a phone that had
//! forgotten the car stayed in core's list and kept its Bluetooth bond, so
//! the unit kept paging it and re-pairing failed (2026-12-21). Core and
//! LIVI already forget a phone (`Action::ForgetDevice`: the list entry, the
//! session, the bond); LIVI's desktop UI offers it as the row's "Delete
//! device" tool, which this UI did not draw. Core's
//! `Action::ForgetAllDevices` (OpenP2000) forgets every phone and also
//! removes phone bonds core's list never had.
//!
//! The list is LIVI's own device rows (`custom::devices`, the same state
//! publish), each drawn as a button row with "Forget" on it: a push or a
//! touch anywhere on the row asks "Forget <name>?" at once. A page per phone
//! (fixtest1) hid Forget one level down, and its rows looked like plain
//! text, so the owner did not find it (2026-12-21). The one other thing
//! that page had, CarPlay "Show" for the phone in a session, is a row of the
//! list while that phone is connected. The confirmation is LIVI's
//! interaction page, as for a pairing request: the knob moves between
//! Cancel (first) and Forget, Back cancels, touch takes the buttons.
//! Forgetting the phone in a CarPlay session ends that session (core does
//! it, as LIVI does); the confirmation says so.
//!
//! Nothing here draws or sends: the caller shows rows and the [`Confirm`],
//! and sends the actions an [`Outcome`] gives.

use livi_core_proto::message::Action;
use livi_core_proto::state::{DeviceStatus, DeviceView};
use livi_ui_model::interaction::{Act, Choice, InteractionView};
use livi_ui_model::settings::view::{Row, RowKind};
use serde_json::Value;

use crate::setup::Key;

/// The settings route of the page (LIVI's Devices page, named Phones on the P2000).
pub const ROUTE: &str = "devices";
pub const EMPTY: &str = "No phones yet. Pair from your phone's Bluetooth settings.";
pub const CONNECTED: &str = "Connected";
pub const FORGET: &str = "Forget";
pub const FORGET_ALL: &str = "Forget all phones";
pub const SHOW: &str = "Show";

/// The phones core publishes, in its order.
pub fn listed(state: &Value) -> Vec<DeviceView> {
    serde_json::from_value(state["devices"].clone()).unwrap_or_default()
}

/// How a phone is named (as LIVI's row and the home page name it).
pub fn name(d: &DeviceView) -> String {
    [&d.name, &d.model]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| d.id.clone())
}

/// The phone a LIVI device row stands for (its "Delete device" tool names it).
fn id_of(row: &Row) -> Option<&str> {
    row.tools.iter().find_map(|t| match &t.action {
        Action::ForgetDevice { id } => Some(id.as_str()),
        _ => None,
    })
}

fn button(label: &str, text: &str) -> Row {
    Row {
        kind: RowKind::Button,
        label: label.into(),
        button: text.into(),
        outlined: true,
        enabled: true,
        ..Row::default()
    }
}

/// The CarPlay row of the phone in a session.
pub fn carplay_label(d: &DeviceView) -> String {
    format!("CarPlay on {}", name(d))
}

fn info(label: &str, value: &str) -> Row {
    Row {
        kind: RowKind::Info,
        label: label.into(),
        value: value.into(),
        enabled: true,
        ..Row::default()
    }
}

/// What a push or a touch on a row of the page leads to.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Nothing,
    /// The confirmation.
    Ask(Confirm),
    /// The phone's CarPlay session in front (`SelectDevice`, then the projection page).
    Show(String),
}

/// What each row of the list stands for, in order: the phones, CarPlay of
/// the phone in a session (the first, if several), "Forget all phones".
#[derive(Debug, Clone, PartialEq)]
enum Entry {
    Phone(usize),
    Show(usize),
    ForgetAll,
}

fn entries(phones: &[DeviceView]) -> Vec<Entry> {
    if phones.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Entry> = (0..phones.len()).map(Entry::Phone).collect();
    out.extend(
        phones
            .iter()
            .position(|d| d.session.is_some())
            .map(Entry::Show),
    );
    out.push(Entry::ForgetAll);
    out
}

/// Settings > Phones: one page, no state of its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Phones;

impl Phones {
    /// The title and rows for this state. LIVI's `title` and device rows
    /// `model` make the list.
    pub fn screen(&self, title: String, model: Vec<Row>, state: &Value) -> (String, Vec<Row>) {
        (title, list_rows(model, &listed(state)))
    }

    /// A push or touch on row `index` of the rows `screen` gave: a phone's
    /// row asks to forget it, the CarPlay row shows it, the last row asks
    /// to forget them all.
    pub fn step(&self, index: usize, state: &Value) -> Step {
        let phones = listed(state);
        match entries(&phones).get(index) {
            Some(Entry::Phone(i)) => Step::Ask(Confirm::one(&phones[*i])),
            Some(Entry::Show(i)) => Step::Show(phones[*i].id.clone()),
            Some(Entry::ForgetAll) => Step::Ask(Confirm::all(&phones)),
            None => Step::Nothing,
        }
    }
}

/// The list: LIVI's row for each phone (its icon and look) as a button row
/// with "Forget", its name marked "Connected" while it has a session; "CarPlay on
/// <name>" with "Show" while one has; then "Forget all phones". Without
/// phones, how to pair one.
pub fn list_rows(model: Vec<Row>, phones: &[DeviceView]) -> Vec<Row> {
    if phones.is_empty() {
        return vec![info(EMPTY, "")];
    }
    entries(phones)
        .into_iter()
        .map(|entry| match entry {
            Entry::Phone(i) => phone_row(&model, &phones[i]),
            Entry::Show(i) => button(&carplay_label(&phones[i]), SHOW),
            Entry::ForgetAll => button(FORGET_ALL, "Forget all"),
        })
        .collect()
}

fn phone_row(model: &[Row], d: &DeviceView) -> Row {
    let from_livi = model
        .iter()
        .find(|r| r.kind == RowKind::Device && id_of(r) == Some(d.id.as_str()));
    let mut row = from_livi.cloned().unwrap_or_else(|| Row {
        label: name(d),
        ..Row::default()
    });
    row.kind = RowKind::Button;
    row.button = FORGET.into();
    row.outlined = true;
    row.enabled = true;
    row.action = None;
    row.local = None;
    row.tools.clear();
    // "Connected" goes with the name: as the row's value it would sit to the
    // right of the button and push it out of line with the others.
    row.label = phone_label(d);
    row.value = String::new();
    row
}

/// A phone's row label: its name, with "· Connected" while it has a session or is reachable
/// (a phone on Bluetooth whose CarPlay or Android Auto has not started yet).
pub fn phone_label(d: &DeviceView) -> String {
    if d.session.is_some() || d.status != DeviceStatus::Offline {
        format!("{} · {CONNECTED}", name(d))
    } else {
        name(d)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Forget {
    One(String),
    All,
    /// No phone: Settings > System > Restart System, asked the same way.
    Restart,
}

/// "Forget …?" as the screen shows it; Cancel has the focus first.
#[derive(Debug, Clone, PartialEq)]
pub struct Confirm {
    pub forget: Forget,
    pub view: InteractionView,
    /// 0: Cancel, 1: Forget.
    pub focus: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Nothing,
    /// The focus moved: draw again.
    Moved,
    /// Nothing is forgotten; back to the page.
    Cancel,
    /// Send this to core (a Forget, or the restart).
    Forget(Action),
}

impl Confirm {
    fn new(forget: Forget, title: &str, message: String, detail: &str, ends_session: bool) -> Self {
        let action = match &forget {
            Forget::One(id) => Action::ForgetDevice { id: id.clone() },
            Forget::All => Action::ForgetAllDevices,
            Forget::Restart => Action::Restart,
        };
        let go = if forget == Forget::Restart { "Restart" } else { "Forget" };
        let choice = |label: &str, outlined, act| Choice {
            label: label.into(),
            outlined,
            enabled: true,
            act,
        };
        Self {
            forget,
            view: InteractionView {
                title: title.into(),
                message,
                detail: detail.into(),
                hint: if ends_session {
                    "CarPlay ends now.".into()
                } else {
                    String::new()
                },
                alert: ends_session,
                choices: vec![
                    choice("Cancel", true, Act::Dismiss),
                    choice(go, false, Act::Send(action)),
                ],
                ..InteractionView::default()
            },
            focus: 0,
        }
    }

    pub fn one(d: &DeviceView) -> Self {
        Self::new(
            Forget::One(d.id.clone()),
            "Forget phone",
            format!("Forget {}?", name(d)),
            "It must pair again to use CarPlay.",
            d.session.is_some(),
        )
    }

    pub fn all(phones: &[DeviceView]) -> Self {
        Self::new(
            Forget::All,
            FORGET_ALL,
            format!("Forget all {} phones?", phones.len()).replace("all 1 phones", "the one phone"),
            "Each phone must pair again to use CarPlay.",
            phones.iter().any(|d| d.session.is_some()),
        )
    }

    /// The unit starts again (without the restart tool only core and its helper do).
    pub fn restart() -> Self {
        Self::new(
            Forget::Restart,
            "Restart System",
            "Restart OpenP2000?".into(),
            "It takes about half a minute.",
            false,
        )
    }

    /// After Restart, until the screen goes dark: nothing to choose any more.
    pub fn restarting() -> Self {
        let mut c = Self::restart();
        c.view.message = "Restarting…".into();
        c.view.choices.clear();
        c
    }

    fn choose(&self, i: usize) -> Outcome {
        match self.view.choices.get(i).map(|c| &c.act) {
            Some(Act::Send(action)) => Outcome::Forget(action.clone()),
            Some(_) => Outcome::Cancel,
            None => Outcome::Nothing,
        }
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        match key {
            Key::Prev | Key::Up if self.focus > 0 => {
                self.focus -= 1;
                Outcome::Moved
            }
            Key::Next | Key::Down if self.focus + 1 < self.view.choices.len() => {
                self.focus += 1;
                Outcome::Moved
            }
            Key::Push => self.choose(self.focus),
            Key::Back => Outcome::Cancel,
            _ => Outcome::Nothing,
        }
    }

    /// A touch on button `i`.
    pub fn touch(&self, i: usize) -> Outcome {
        self.choose(i)
    }
}

#[cfg(test)]
mod tests {
    use livi_ui_model::i18n::Strings;
    use livi_ui_model::settings::custom::devices;
    use serde_json::json;

    use super::*;

    // Invented phones.
    fn state() -> Value {
        json!({"devices": [
            {"id": "aa:00:00:00:00:01", "name": "Test Phone One", "protocol": "carplay", "status": "active", "session": 1},
            {"id": "aa:00:00:00:00:02", "name": "Test Phone Two", "protocol": "carplay", "status": "offline"}
        ]})
    }

    fn list(state: &Value) -> Vec<Row> {
        Phones
            .screen("Phones".into(), devices(state, &Strings::new("en")), state)
            .1
    }

    #[test]
    fn each_phone_row_offers_forget_and_the_list_ends_with_forget_all() {
        let rows = list(&state());
        let shown: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.kind,
                    r.label.as_str(),
                    r.button.as_str(),
                    r.value.as_str(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (RowKind::Button, "Test Phone One · Connected", FORGET, ""),
                (RowKind::Button, "Test Phone Two", FORGET, ""),
                (RowKind::Button, "CarPlay on Test Phone One", SHOW, ""),
                (RowKind::Button, FORGET_ALL, "Forget all", ""),
            ]
        );
        assert!(rows.iter().all(|r| r.enabled), "an offline phone too");
        assert!(rows[1].dimmed, "LIVI's look for an offline phone stays");
        assert!(
            rows[0].device.is_some(),
            "LIVI's phone icon and status stay"
        );
        assert!(
            rows.iter()
                .all(|r| r.action.is_none() && r.tools.is_empty()),
            "no row sends anything by itself"
        );
    }

    #[test]
    fn without_phones_the_page_says_how_to_pair() {
        let empty = json!({"devices": []});
        let rows = list(&empty);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].kind, rows[0].label.as_str()),
            (RowKind::Info, EMPTY)
        );
        assert_eq!(
            Phones.step(0, &empty),
            Step::Nothing,
            "no Forget all without phones"
        );
    }

    #[test]
    fn a_phone_row_asks_to_forget_it_at_once() {
        let s = state();
        let Step::Ask(confirm) = Phones.step(0, &s) else {
            panic!("Forget asks first")
        };
        assert_eq!(confirm.forget, Forget::One("aa:00:00:00:00:01".into()));
        assert_eq!(confirm.view.message, "Forget Test Phone One?");
        assert_eq!(
            confirm.view.hint, "CarPlay ends now.",
            "the session it ends is named"
        );
        assert_eq!(confirm.focus, 0, "Cancel first");
        let Step::Ask(confirm) = Phones.step(1, &s) else {
            panic!()
        };
        assert_eq!(confirm.forget, Forget::One("aa:00:00:00:00:02".into()));
        assert!(confirm.view.hint.is_empty(), "no session to end");
        assert_eq!(Phones.step(2, &s), Step::Show("aa:00:00:00:00:01".into()));
        assert_eq!(Phones.step(9, &s), Step::Nothing);
    }

    #[test]
    fn without_a_session_there_is_no_carplay_row() {
        let s = json!({"devices": [
            {"id": "aa:00:00:00:00:02", "name": "Test Phone Two", "status": "offline"}
        ]});
        let labels: Vec<_> = list(&s).into_iter().map(|r| r.label).collect();
        assert_eq!(labels, ["Test Phone Two", FORGET_ALL]);
        let Step::Ask(confirm) = Phones.step(1, &s) else {
            panic!()
        };
        assert_eq!(confirm.forget, Forget::All);
    }

    #[test]
    fn forget_all_asks_about_every_phone() {
        let s = state();
        let Step::Ask(confirm) = Phones.step(3, &s) else {
            panic!()
        };
        assert_eq!(confirm.forget, Forget::All);
        assert_eq!(confirm.view.message, "Forget all 2 phones?");
        assert_eq!(confirm.view.hint, "CarPlay ends now.");
        let one =
            json!({"devices": [{"id": "x", "name": "Test Phone Three", "status": "offline"}]});
        let Step::Ask(confirm) = Phones.step(1, &one) else {
            panic!()
        };
        assert_eq!(confirm.view.message, "Forget the one phone?");
    }

    #[test]
    fn the_confirmation_starts_on_cancel_and_back_cancels() {
        let d = &listed(&state())[1];
        let mut c = Confirm::one(d);
        assert_eq!(c.focus, 0, "Cancel first");
        assert_eq!(c.view.choices[0].label, "Cancel");
        assert_eq!(c.key(Key::Push), Outcome::Cancel);
        assert_eq!(c.key(Key::Prev), Outcome::Nothing);
        assert_eq!(c.key(Key::Next), Outcome::Moved);
        assert_eq!(c.key(Key::Next), Outcome::Nothing, "no stop after Forget");
        assert_eq!(
            c.key(Key::Back),
            Outcome::Cancel,
            "Back cancels wherever the focus is"
        );
        assert_eq!(
            c.key(Key::Push),
            Outcome::Forget(Action::ForgetDevice { id: d.id.clone() })
        );
        assert_eq!(c.touch(0), Outcome::Cancel);
        assert_eq!(
            c.touch(1),
            Outcome::Forget(Action::ForgetDevice { id: d.id.clone() })
        );
        assert_eq!(c.touch(7), Outcome::Nothing);
        assert_eq!(
            Confirm::all(&listed(&state())).touch(1),
            Outcome::Forget(Action::ForgetAllDevices)
        );
    }
}
