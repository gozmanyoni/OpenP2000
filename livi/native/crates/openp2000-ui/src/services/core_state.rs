// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the framebuffer UI shows of core's state (`--core`), besides which
//! side is in front (`core_link`): the settings pages and the home page's
//! status. Nothing here draws.
//!
//! The settings pages are LIVI's own model (`livi_ui_model::settings`), which
//! the desktop UI feeds with core's state (`livi-ui/src/settings_ui.rs`:
//! `render`, `send`). The stand-alone simulator fed it a made-up state, and
//! the `--core` mode still did, so the paired phone was missing from the
//! device list. Here it gets the same parts of core's state as upstream, and
//! what the user changes goes to core as the same actions.

use std::collections::BTreeSet;

use livi_core_proto::message::{Action, Radio as CoreRadio};
use livi_core_proto::state::{DeviceStatus, DeviceView};
use livi_ui_model::settings::STATE_READ;
use livi_ui_model::settings::node::Radio;
use livi_ui_model::settings::view::Change;
use serde_json::{Map, Value};

use crate::artwork::ArtKey;

/// The parts of core's state the settings pages read, as their own value.
pub fn settings_state(state: &Value) -> Value {
    let mut out = Map::new();
    for key in STATE_READ {
        if let Some(part) = state.get(key) {
            out.insert(key.to_string(), part.clone());
        }
    }
    Value::Object(out)
}

/// A change of these top-level keys can change a settings page. The vehicle's
/// signals and the position are left out: they change many times a second
/// while driving and only feed pages this UI does not draw; they are read
/// whenever a page is opened.
pub fn redraws_settings(keys: &BTreeSet<String>) -> bool {
    keys.contains("")
        || STATE_READ
            .iter()
            .any(|key| !["signals", "gnss"].contains(key) && keys.contains(*key))
}

/// The action core gets for one change made on a settings page, as the
/// desktop UI sends it.
pub fn action_for(change: Change) -> Action {
    match change {
        Change::Config(patch) => Action::SetConfig { patch },
        Change::DongleOn(radio) => Action::SetDongleRadio {
            radio: match radio {
                Radio::Wifi => CoreRadio::Wifi,
                Radio::Bt => CoreRadio::Bt,
            },
            on: true,
        },
        Change::Act(action) => action,
    }
}

/// What the home page and the status file say about the phone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// Name of the phone whose session is the active one; empty without one.
    pub phone: String,
    /// The active session's protocol as core names it (`carplay`,
    /// `androidauto`, `airplay`); empty without one.
    pub session: String,
    /// Paired phones, and those of them that are reachable now.
    pub paired: usize,
    pub connected: usize,
    /// A phone's hands-free link over Bluetooth is up.
    pub bluetooth: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    /// A USB stick with music or films is there (core lists no other).
    pub usb: bool,
    /// Which cover core publishes (`artwork::ArtKey`; the picture itself is
    /// not copied here, and so not compared on every patch).
    pub artwork: ArtKey,
}

impl Status {
    pub fn of(state: &Value) -> Self {
        let devices: Vec<DeviceView> =
            serde_json::from_value(state["devices"].clone()).unwrap_or_default();
        // Read in place: `nowPlaying` carries the cover as a long text.
        let now = &state["nowPlaying"];
        let text = |key: &str| now[key].as_str().unwrap_or_default().to_string();
        let name = |d: &DeviceView| {
            [&d.name, &d.model]
                .into_iter()
                .flatten()
                .find(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| d.id.clone())
        };
        Self {
            phone: devices
                .iter()
                .find(|d| d.status == DeviceStatus::Active)
                .map(name)
                .unwrap_or_default(),
            session: state["sessions"]["active"].as_str().unwrap_or_default().to_string(),
            paired: devices.len(),
            connected: devices
                .iter()
                .filter(|d| d.status != DeviceStatus::Offline)
                .count(),
            bluetooth: devices.iter().any(|d| d.bluetooth),
            title: text("title"),
            artist: text("artist"),
            album: text("album"),
            playing: now["playing"].as_bool().unwrap_or(false),
            usb: state["library"]["volumes"]
                .as_array()
                .is_some_and(|v| v.iter().any(|v| v["kind"] == "removable")),
            artwork: ArtKey::of(state),
        }
    }
}

#[cfg(test)]
mod tests {
    use livi_ui_model::i18n::Strings;
    use livi_ui_model::settings::schema;
    use livi_ui_model::settings::view::{Presence, Row, RowKind, Screen, Settings};
    use serde_json::json;

    use super::*;

    fn core_state() -> Value {
        json!({
            "front": {"main": "projection"},
            "sessions": {"active": "carplay", "position": 1, "total": 1},
            "config": {"bindings": {}, "darkMode": true},
            "system": {},
            "signals": {"Vehicle.Speed": 50},
            "nowPlaying": {"title": "Song", "artist": "Band", "playing": true, "elapsedMs": 5.0},
            "devices": [
                {"id": "aa", "name": "iPhone", "protocol": "carplay", "lastTransport": "wifi",
                 "status": "active", "session": 1, "bluetooth": true, "batteryLevel": 80.0},
                {"id": "bb", "model": "Pixel 9", "protocol": "androidauto", "status": "offline"},
                {"id": "cc", "status": "available", "session": 2}
            ]
        })
    }

    #[test]
    fn the_settings_pages_get_the_parts_of_cores_state_they_read() {
        let s = settings_state(&core_state());
        assert_eq!(s["devices"], core_state()["devices"]);
        assert_eq!(s["config"]["darkMode"], true);
        assert_eq!(s["signals"]["Vehicle.Speed"], 50);
        // What they do not read is not copied.
        assert!(s.get("front").is_none() && s.get("nowPlaying").is_none());
        // No core state at all is an empty object, not null.
        assert_eq!(settings_state(&Value::Null), json!({}));
    }

    /// The rows of Settings > Devices for this state.
    fn devices_page(settings: &Settings, state: &Value) -> Vec<Row> {
        let route = settings.find(&["devices"]).expect("a Devices page");
        match settings.screen(&route, state, &Strings::new("en")) {
            Some(Screen::List { rows, .. }) => rows,
            _ => panic!("the Devices page is a list"),
        }
    }

    #[test]
    fn the_device_list_shows_cores_paired_phones() {
        let settings = Settings::new(schema());
        let state = settings_state(&core_state());
        let rows = devices_page(&settings, &state);
        let phones: Vec<_> = rows.iter().filter(|r| r.kind == RowKind::Device).collect();
        let shown: Vec<_> = phones
            .iter()
            .map(|r| {
                (
                    r.label.as_str(),
                    r.device.as_ref().unwrap().presence,
                    r.enabled,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("iPhone", Presence::Active, true),
                ("Pixel 9", Presence::Offline, false),
                ("cc", Presence::Available, true),
            ]
        );
        // Choosing a phone that has a session asks core for it.
        assert_eq!(
            phones[2].action,
            Some(Action::SelectDevice { id: "cc".into() })
        );
        // The simulator's made-up state is what gave the empty list.
        let fake = json!({"config": {}, "system": {}, "devices": []});
        let rows = devices_page(&settings, &fake);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].kind, rows[0].label.as_str()),
            (RowKind::Info, "No paired devices")
        );
    }

    #[test]
    fn only_keys_a_settings_page_reads_redraw_it() {
        let keys = |list: &[&str]| list.iter().map(|k| k.to_string()).collect::<BTreeSet<_>>();
        assert!(redraws_settings(&keys(&["devices"])));
        assert!(redraws_settings(&keys(&["front", "config"])));
        assert!(
            redraws_settings(&keys(&[""])),
            "the whole state was replaced"
        );
        assert!(!redraws_settings(&keys(&["signals"])));
        assert!(!redraws_settings(&keys(&[
            "front",
            "nowPlaying",
            "gnss"
        ])));
    }

    #[test]
    fn changes_go_to_core_as_the_desktop_ui_sends_them() {
        let patch = json!({"darkMode": false});
        assert_eq!(
            action_for(Change::Config(patch.clone())),
            Action::SetConfig { patch }
        );
        assert_eq!(
            action_for(Change::DongleOn(Radio::Bt)),
            Action::SetDongleRadio {
                radio: CoreRadio::Bt,
                on: true
            }
        );
        let pick = Action::SelectDevice { id: "aa".into() };
        assert_eq!(action_for(Change::Act(pick.clone())), pick);
    }

    #[test]
    fn the_status_names_the_active_phone_and_the_track() {
        assert_eq!(
            Status::of(&core_state()),
            Status {
                phone: "iPhone".into(),
                session: "carplay".into(),
                paired: 3,
                connected: 2,
                bluetooth: true,
                title: "Song".into(),
                artist: "Band".into(),
                album: String::new(),
                playing: true,
                usb: false,
                artwork: ArtKey::default(),
            }
        );
        assert_eq!(Status::of(&Value::Null), Status::default());
        let drives = |kind: &str| json!({"library": {"volumes": [{"kind": "local"}, {"kind": kind}]}});
        assert!(Status::of(&drives("removable")).usb && !Status::of(&drives("local")).usb);
        // A phone without a name is shown by its model, then its id.
        let s = json!({"devices": [{"id": "bb", "model": "Pixel 9", "status": "active"}]});
        assert_eq!(Status::of(&s).phone, "Pixel 9");
    }
}
