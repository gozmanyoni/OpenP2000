// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! `openp2000-window --demo`: a phone that plays, a made-up USB stick, DAB+ receiver and
//! AirPlay switch for the Media page. The page's actions change this state the way core would, so that folders open
//! and songs start. Nothing plays, and nothing of this runs beside a core.

use livi_core_proto::message::{Action, MediaControl};
use serde_json::{Value, json};

use crate::media_checks::{full, stations};

const ROOT: &str = "/media/usb/MUSIC";
const FILES: &[&str] = &[
    "Favourites/01 Northern Road.mp3",
    "Favourites/02 Harbour.m4a",
    "Favourites/03 A song whose name is longer than one line.flac",
    "Road trip/01 Morning.mp3",
    "Road trip/02 Coast.mp3",
    "Trailer.mp4",
    "Late.mp3",
    "Home.ogg",
];

pub fn start() -> Value {
    let stick = json!([{"kind": "removable", "name": "MUSIC", "path": ROOT, "tracks": 0}]);
    full(json!({
        "nowPlaying": {"player": "phone", "playing": true, "title": "A Rather Long Title of a Song",
            "elapsedMs": 73_000, "durationMs": 244_000},
        "library": {"volumes": stick},
        "dab": {"receiver": "DAB stick", "stations": stations()},
        "config": {"airplayEnabled": true, "carName": "OpenP2000"},
    }))
}

fn folder(path: &str) -> Value {
    let below = path.strip_prefix(ROOT).unwrap_or_default().trim_start_matches('/');
    let mut names: Vec<(&str, bool)> = Vec::new();
    for f in FILES {
        let Some(rest) = f.strip_prefix(below).map(|r| r.trim_start_matches('/')) else {
            continue;
        };
        let (name, dir) = rest.split_once('/').map_or((rest, false), |(d, _)| (d, true));
        if !names.contains(&(name, dir)) {
            names.push((name, dir));
        }
    }
    crate::media_checks::folder_at(ROOT, path, &names)
}

/// What core would make of `action`. One source plays at a time, the phone included.
pub fn answer(state: &mut Value, action: &Action) {
    match action {
        Action::FilesPlay { .. } | Action::FilesResume => {
            state["nowPlaying"]["playing"] = json!(false);
            state["nowPlaying"]["player"] = json!("files");
            state["dab"]["playing"] = json!(false);
        }
        Action::DabPlay { .. } | Action::DabResume => {
            state["nowPlaying"]["playing"] = json!(false);
            state["nowPlaying"]["player"] = json!("dab");
            state["files"]["playing"] = json!(false);
        }
        Action::PhoneResume => {
            state["nowPlaying"]["playing"] = json!(true);
            state["nowPlaying"]["player"] = json!("phone");
            state["files"]["playing"] = json!(false);
            state["dab"]["playing"] = json!(false);
        }
        Action::PhoneMedia { control: MediaControl::PlayPause } => {
            if phone_plays(state) {
                state["nowPlaying"]["playing"] = json!(false);
            } else {
                return answer(state, &Action::PhoneResume);
            }
        }
        _ => {}
    }
    match action {
        Action::FilesOpen { path } => {
            let path = if path.is_empty() { ROOT } else { path };
            state["files"]["folder"] = folder(path);
        }
        Action::FilesPlay { path } => {
            let name = path.rsplit('/').next().unwrap_or_default();
            let title = name.rsplit_once('.').map_or(name, |(n, _)| n);
            for (key, value) in [
                ("active", json!(true)),
                ("playing", json!(true)),
                ("file", json!(path)),
                ("title", json!(title)),
                ("artist", json!("The Ferrymen")),
                ("album", json!("Crossings")),
                ("video", json!(name.ends_with(".mp4"))),
                ("elapsedMs", json!(73_000)),
                ("durationMs", json!(244_000)),
            ] {
                state["files"][key] = value;
            }
            state["dab"]["active"] = json!(false);
            state["dab"]["playing"] = json!(false);
        }
        Action::FilesPause => state["files"]["playing"] = json!(false),
        Action::FilesResume => state["files"]["playing"] = json!(true),
        Action::FilesSeek { ms } => state["files"]["elapsedMs"] = json!(ms),
        Action::FilesShuffle => state["files"]["shuffle"] = json!(state["files"]["shuffle"] != true),
        Action::FilesRepeat => {
            let next = match state["files"]["repeat"].as_str() {
                Some("all") => "one",
                Some("one") => "off",
                _ => "all",
            };
            state["files"]["repeat"] = json!(next);
        }
        Action::DabPlay { service_id } => {
            for (key, value) in [
                ("active", json!(true)),
                ("playing", json!(true)),
                ("station", json!(service_id)),
                ("lastStation", json!(service_id)),
                ("text", json!("Now: The Ferrymen with Harbour, live in the studio.")),
                ("signal", json!({"locked": true, "quality": 71})),
            ] {
                state["dab"][key] = value;
            }
            state["files"]["active"] = json!(false);
            state["files"]["playing"] = json!(false);
        }
        Action::DabPause => state["dab"]["playing"] = json!(false),
        Action::DabResume => state["dab"]["playing"] = json!(true),
        _ => {}
    }
}

pub fn phone_plays(state: &Value) -> bool {
    state["nowPlaying"]["playing"] == true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_stick_opens_folders_and_plays() {
        let mut s = start();
        answer(&mut s, &Action::FilesOpen { path: String::new() });
        let labels = |s: &Value| -> Vec<String> {
            let list = s["files"]["folder"]["entries"].as_array().unwrap();
            list.iter().map(|e| e["name"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(labels(&s), ["Favourites", "Road trip", "Trailer.mp4", "Late.mp3", "Home.ogg"]);
        answer(&mut s, &Action::FilesOpen { path: format!("{ROOT}/Road trip") });
        assert_eq!(labels(&s), ["01 Morning.mp3", "02 Coast.mp3"]);
        assert_eq!(s["files"]["folder"]["parent"], ROOT);
        answer(&mut s, &Action::FilesPlay { path: format!("{ROOT}/Road trip/02 Coast.mp3") });
        assert_eq!((&s["files"]["playing"], &s["files"]["title"]), (&json!(true), &json!("02 Coast")));
        assert!(!phone_plays(&s), "the stick took over from the phone");
        answer(&mut s, &Action::PhoneMedia { control: MediaControl::PlayPause });
        assert!(phone_plays(&s) && s["files"]["playing"] == false);
        answer(&mut s, &Action::PhoneMedia { control: MediaControl::PlayPause });
        assert!(!phone_plays(&s));
        answer(&mut s, &Action::DabResume);
        assert!(s["dab"]["playing"] == true && s["files"]["playing"] == false, "one source at a time");
        // Core's own type takes all of it.
        assert_eq!(livi_core_proto::state::State::filled(s.clone())["files"]["title"], "02 Coast");
    }
}
