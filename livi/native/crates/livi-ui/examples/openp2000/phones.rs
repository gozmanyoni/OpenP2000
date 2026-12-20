// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Settings > Phones on the P2000 UI: the phones the unit knows, a page
//! for each, "Forget" and "Forget all phones", each asked first.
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
//! publish), each row opening the phone's page. The confirmation is LIVI's
//! interaction page, as for a pairing request: the knob moves between
//! Cancel (first) and Forget, Back cancels, touch takes the buttons.
//! Forgetting the phone in a CarPlay session ends that session (core does
//! it, as LIVI does); the confirmation says so.
//!
//! Nothing here draws or sends: the caller shows rows and the [`Confirm`],
//! and sends the actions an [`Outcome`] gives.

use livi_core_proto::message::Action;
use livi_core_proto::state::DeviceView;
use livi_ui_model::interaction::{Act, Choice, InteractionView};
use livi_ui_model::settings::view::{Row, RowKind};
use serde_json::Value;

use super::setup::Key;

/// The settings route of the page (LIVI's Devices page, named Phones on the P2000).
pub const ROUTE: &str = "devices";
pub const EMPTY: &str = "No phones yet. Pair from your phone's Bluetooth settings.";
pub const CONNECTED: &str = "Connected";
pub const NOT_CONNECTED: &str = "Not connected";
pub const FORGET_ALL: &str = "Forget all phones";
pub const FORGET_THIS: &str = "Forget this phone";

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
    /// The phone's page.
    Open(String),
    /// The confirmation.
    Ask(Confirm),
    /// The phone's CarPlay session in front (`SelectDevice`, then the projection page).
    Show(String),
}

/// Where the user is on the page: the list, or a phone's page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Phones {
    /// The phone whose page is open.
    pub open: Option<String>,
}

impl Phones {
    /// The title and rows for this state. LIVI's `title` and device rows
    /// `model` make the list; a phone gone from the state closes its page.
    pub fn screen(&mut self, title: String, model: Vec<Row>, state: &Value) -> (String, Vec<Row>) {
        let phones = listed(state);
        if let Some(id) = &self.open {
            match phones.iter().find(|d| &d.id == id) {
                Some(d) => return (name(d), phone_rows(d)),
                None => self.open = None,
            }
        }
        (title, list_rows(model, &phones))
    }

    /// A push or touch on row `index` of the rows `screen` gave.
    pub fn step(&self, index: usize, state: &Value) -> Step {
        let phones = listed(state);
        match &self.open {
            Some(id) => {
                let Some(d) = phones.iter().find(|d| &d.id == id) else {
                    return Step::Nothing;
                };
                let rows = phone_rows(d);
                match rows.get(index).map(|r| r.label.as_str()) {
                    Some(FORGET_THIS) => Step::Ask(Confirm::one(d)),
                    Some("CarPlay") => Step::Show(d.id.clone()),
                    _ => Step::Nothing,
                }
            }
            None if index < phones.len() => Step::Open(phones[index].id.clone()),
            None if index == phones.len() && !phones.is_empty() => Step::Ask(Confirm::all(&phones)),
            None => Step::Nothing,
        }
    }

    /// Back on a phone's page: the list, with the focus on that phone's row
    /// (its index). `None`: Back leaves the list as on any page.
    pub fn back(&mut self, state: &Value) -> Option<usize> {
        let id = self.open.take()?;
        Some(listed(state).iter().position(|d| d.id == id).unwrap_or(0))
    }
}

/// The list: LIVI's row for each phone (icon, battery, the status dot),
/// marked "Connected" while it has a session, each opening its page; then
/// "Forget all phones". Without phones, how to pair one.
pub fn list_rows(model: Vec<Row>, phones: &[DeviceView]) -> Vec<Row> {
    if phones.is_empty() {
        return vec![info(EMPTY, "")];
    }
    let mut rows: Vec<Row> = phones
        .iter()
        .map(|d| {
            let from_livi = model
                .iter()
                .find(|r| r.kind == RowKind::Device && id_of(r) == Some(d.id.as_str()));
            let mut row = from_livi.cloned().unwrap_or_else(|| Row {
                kind: RowKind::Device,
                label: name(d),
                ..Row::default()
            });
            row.enabled = true;
            row.action = None;
            row.local = None;
            row.tools.clear();
            row.value = if d.session.is_some() {
                CONNECTED.into()
            } else {
                String::new()
            };
            row
        })
        .collect();
    rows.push(button(FORGET_ALL, "Forget all"));
    rows
}

/// A phone's page: whether it is connected, its CarPlay (while it has a
/// session), and Forget.
fn phone_rows(d: &DeviceView) -> Vec<Row> {
    let connected = d.session.is_some();
    let mut rows = vec![info(
        "Status",
        if connected { CONNECTED } else { NOT_CONNECTED },
    )];
    if connected {
        rows.push(button("CarPlay", "Show"));
    }
    rows.push(button(FORGET_THIS, "Forget"));
    rows
}

#[derive(Debug, Clone, PartialEq)]
pub enum Forget {
    One(String),
    All,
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
    /// Send this to core.
    Forget(Action),
}

impl Confirm {
    fn new(forget: Forget, title: &str, message: String, detail: &str, ends_session: bool) -> Self {
        let action = match &forget {
            Forget::One(id) => Action::ForgetDevice { id: id.clone() },
            Forget::All => Action::ForgetAllDevices,
        };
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
                    choice("Forget", false, Act::Send(action)),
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
        let mut p = Phones::default();
        p.screen("Phones".into(), devices(state, &Strings::new("en")), state)
            .1
    }

    #[test]
    fn the_list_names_each_phone_marks_the_connected_one_and_ends_with_forget_all() {
        let rows = list(&state());
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r.kind, r.label.as_str(), r.value.as_str(), r.enabled))
            .collect();
        assert_eq!(
            shown,
            [
                (RowKind::Device, "Test Phone One", CONNECTED, true),
                (RowKind::Device, "Test Phone Two", "", true),
                (RowKind::Button, FORGET_ALL, "", true),
            ],
            "an offline phone can be opened too"
        );
        assert!(rows[1].dimmed, "LIVI's look for an offline phone stays");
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
            Phones::default().step(0, &empty),
            Step::Nothing,
            "no Forget all without phones"
        );
    }

    #[test]
    fn a_row_opens_its_phone_and_the_phone_page_offers_carplay_and_forget() {
        let s = state();
        let mut p = Phones::default();
        assert_eq!(p.step(1, &s), Step::Open("aa:00:00:00:00:02".into()));
        p.open = Some("aa:00:00:00:00:01".into());
        let (title, rows) = p.screen("Phones".into(), Vec::new(), &s);
        assert_eq!(title, "Test Phone One");
        let labels: Vec<_> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Status", "CarPlay", FORGET_THIS]);
        assert_eq!(rows[0].value, CONNECTED);
        assert_eq!(p.step(1, &s), Step::Show("aa:00:00:00:00:01".into()));
        let Step::Ask(confirm) = p.step(2, &s) else {
            panic!("Forget asks first")
        };
        assert_eq!(confirm.forget, Forget::One("aa:00:00:00:00:01".into()));
        assert_eq!(confirm.view.message, "Forget Test Phone One?");
        assert_eq!(
            confirm.view.hint, "CarPlay ends now.",
            "the session it ends is named"
        );
        // An offline phone: no CarPlay row, no session to end.
        p.open = Some("aa:00:00:00:00:02".into());
        let (_, rows) = p.screen("Phones".into(), Vec::new(), &s);
        assert_eq!(
            rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
            ["Status", FORGET_THIS]
        );
        let Step::Ask(confirm) = p.step(1, &s) else {
            panic!()
        };
        assert!(confirm.view.hint.is_empty());
        // Back: the list, the focus on that phone.
        assert_eq!(p.back(&s), Some(1));
        assert_eq!(p.back(&s), None, "on the list Back leaves the page");
    }

    #[test]
    fn a_phone_gone_from_the_state_closes_its_page() {
        let mut p = Phones {
            open: Some("aa:00:00:00:00:02".into()),
        };
        let (title, rows) = p.screen("Phones".into(), Vec::new(), &json!({"devices": []}));
        assert_eq!((title.as_str(), rows[0].label.as_str()), ("Phones", EMPTY));
        assert_eq!(p.open, None);
    }

    #[test]
    fn forget_all_asks_about_every_phone() {
        let s = state();
        let Step::Ask(confirm) = Phones::default().step(2, &s) else {
            panic!()
        };
        assert_eq!(confirm.forget, Forget::All);
        assert_eq!(confirm.view.message, "Forget all 2 phones?");
        assert_eq!(confirm.view.hint, "CarPlay ends now.");
        let one =
            json!({"devices": [{"id": "x", "name": "Test Phone Three", "status": "offline"}]});
        let Step::Ask(confirm) = Phones::default().step(1, &one) else {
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
