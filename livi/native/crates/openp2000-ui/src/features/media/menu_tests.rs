// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use serde_json::json;

use super::*;

const ROOT: &str = "/media/usb/ROADTRIP";

fn drive(files: Value) -> Value {
    State::filled(json!({
        "library": {"volumes": [{"kind": "removable", "name": "ROADTRIP", "path": ROOT, "tracks": 0}]},
        "files": files,
    }))
}

fn radio(playing: bool, station: u32) -> Value {
    let one = |id: u32, label: &str, favorite: bool, hidden: bool| {
        json!({"serviceId": id, "label": label, "shortLabel": "", "ensemble": "E", "channel": "9A",
            "frequencyHz": 1, "favorite": favorite, "hidden": hidden})
    };
    State::filled(json!({"dab": {"receiver": "RTL2832U", "active": true, "playing": playing, "station": station,
        "stations": [one(1, "A", false, false), one(2, "B", true, false), one(3, "C", false, false)]}}))
}

fn opened(state: &Value) -> Menu {
    let mut m = Menu { fit: 6, ..Menu::default() };
    m.open(state);
    m
}

#[test]
fn the_phone_alone_is_the_page_of_before() {
    let mut m = opened(&State::filled(json!({})));
    assert_eq!(m.view, View::Phone);
    assert!(!m.own());
    assert!(m.back().leave, "Back leads Home");
}

#[test]
fn a_state_without_the_parts_is_the_phone_alone() {
    for state in [Value::Null, json!({}), json!({"files": 3, "dab": "x", "sessions": []})] {
        assert_eq!(opened(&state).view, View::Phone, "{state}");
        assert_eq!(wheel(&state, true), None);
        assert!(!airplay_picture(&state));
    }
}

#[test]
fn the_line_input_the_cd_and_the_units_own_folders_are_not_offered() {
    let state = State::filled(json!({"library": {"volumes": [
        {"kind": "removable", "name": "A", "path": "/media/usb/A", "tracks": 0},
        {"kind": "local", "name": "Music", "path": "/root/Music", "tracks": 0}]}}));
    let kinds: Vec<Kind> = present(&state).iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [Kind::Phone, Kind::Usb]);
}

#[test]
fn airplay_is_a_source_only_with_its_switch() {
    let kinds = |on: bool| {
        let s = State::filled(json!({"config": {"airplayEnabled": on}}));
        present(&s).iter().map(|s| s.kind).collect::<Vec<_>>()
    };
    assert_eq!(kinds(false), [Kind::Phone]);
    assert_eq!(kinds(true), [Kind::Phone, Kind::AirPlay]);
}

#[test]
fn the_wheel_goes_to_what_plays_in_the_unit_or_else_to_the_phone() {
    assert_eq!(wheel(&State::filled(json!({})), true), None, "the phone's, as before");
    let files = |playing| drive(json!({"active": true, "playing": playing, "file": format!("{ROOT}/a.mp3")}));
    assert_eq!(wheel(&files(true), true), Some(Action::Media { control: MediaControl::Next }));
    assert_eq!(wheel(&files(true), false), Some(Action::Media { control: MediaControl::Prev }));
    assert_eq!(wheel(&files(false), true), None, "a paused drive leaves the wheel to the phone");
    // Stations in the order of the list: B (favourite), A, C, around.
    assert_eq!(wheel(&radio(true, 2), true), Some(Action::DabPlay { service_id: 1 }));
    assert_eq!(wheel(&radio(true, 2), false), Some(Action::DabPlay { service_id: 3 }));
    assert_eq!(wheel(&radio(false, 2), true), None);
}

#[test]
fn the_reason_of_a_failure_is_optional_and_said_in_words() {
    for files in [json!({}), Value::Null, json!({"error": null}), json!({"error": "x"}), json!({"error": {}})] {
        assert_eq!(failure_of(&files), "", "{files}");
    }
    let why = |kind: &str, detail: &str| failure_of(&json!({"error": {"kind": kind, "detail": detail}}));
    assert_eq!(why("codec", "HEVC"), "HEVC video, only H.264 plays");
    assert_eq!(why("profile", "high-10"), "H.264 high-10, only 8-bit 4:2:0 plays");
    assert_eq!(why("size", "3840x2160"), "3840x2160, up to 1920x1080 plays");
    assert_eq!(why("broken", ""), "damaged or of an unknown kind");
    assert_eq!(why("another", ""), "damaged or of an unknown kind");
}

#[test]
fn a_film_the_phone_took_the_layer_from_goes_on_where_it_was() {
    let folder = json!({"path": ROOT, "name": "ROADTRIP", "entries": [
        {"name": "f.mp4", "path": format!("{ROOT}/f.mp4"), "folder": false, "video": true}]});
    let film = |playing: bool| {
        drive(json!({"active": true, "playing": playing, "video": playing, "file": format!("{ROOT}/f.mp4"),
            "elapsedMs": 61_000, "durationMs": 90_000, "folder": folder.clone()}))
    };
    let mut m = opened(&film(false));
    assert_eq!(m.view, View::Sources);
    m.activate(2);
    assert_eq!(m.view, View::Player);
    let play = m.stop_of(Stop::Play).unwrap();
    assert!(m.activate(play).actions.is_empty(), "asks first");
    assert_eq!(m.answered(true), [Action::FilesResume], "not from its start");
    m.follow(&film(false), play, Instant::now());
    assert_eq!(m.view, View::Video, "until core has the picture again");
    assert!(!m.through());
    m.follow(&film(true), 2, Instant::now());
    assert!(m.through());
}

#[test]
fn the_question_starts_on_cancel_and_is_asked_once_a_start() {
    let folder = json!({"path": ROOT, "name": "ROADTRIP", "entries": [
        {"name": "f.mp4", "path": format!("{ROOT}/f.mp4"), "folder": false, "video": true}]});
    let state = drive(json!({"folder": folder}));
    let mut m = opened(&state);
    m.activate(2);
    m.follow(&state, 0, Instant::now());
    assert!(m.activate(1).actions.is_empty(), "nothing before the answer");
    let ask = m.ask.as_mut().expect("the question");
    assert_eq!(ask.focus, 0);
    assert_eq!(ask.key(Key::Push), Answer::Cancel);
    assert_eq!(ask.key(Key::Next), Answer::Moved);
    assert_eq!(ask.key(Key::Push), Answer::Parked);
    assert_eq!(ask.key(Key::Back), Answer::Cancel);
    assert!(m.answered(false).is_empty());
    assert_eq!(m.view, View::Files);
    m.activate(1);
    assert!(m.ask.is_some(), "a Cancel is not remembered");
    let play = vec![Action::FilesPlay { path: format!("{ROOT}/f.mp4") }];
    assert_eq!(m.answered(true), play);
    m.back();
    assert_eq!(m.activate(1).actions, play, "asked once");
    assert!(m.ask.is_none());
}

#[test]
fn the_controls_go_by_themselves_only_while_the_film_runs() {
    let now = Instant::now();
    let film = |playing: bool| {
        drive(json!({"active": true, "playing": playing, "video": true, "file": format!("{ROOT}/f.mp4"), "elapsedMs": 5000, "durationMs": 9000}))
    };
    let mut m = opened(&film(true));
    m.follow(&film(true), 0, now);
    m.answered(true);
    assert_eq!(m.view, View::Video);
    m.follow(&film(true), 2, now);
    m.wake(now);
    assert_eq!(m.wait(now), Some(OVERLAY));
    assert!(!m.tick(now + OVERLAY / 2));
    assert!(m.tick(now + OVERLAY));
    assert!(!m.overlay);
    assert_eq!(m.wait(now), None, "no timer while hidden");
    assert!(m.wake(now), "the first turn only shows them");
    assert!(!m.wake(now));
    m.follow(&film(false), 2, now);
    assert_eq!(m.wait(now), None, "paused: they stay");
    assert!(m.overlay);
}

fn small(state: &Value) -> Menu {
    let mut m = Menu { fit: 5, short_way: true, ..Menu::default() };
    m.open(state);
    m
}

#[test]
fn the_small_panel_goes_from_what_plays_to_the_sources_and_home() {
    let mut phone = drive(json!({}));
    phone["nowPlaying"] = json!({"playing": true, "player": "phone", "title": "Song"});
    let stick = drive(json!({"active": true, "playing": true, "file": format!("{ROOT}/A/a.mp3")}));
    for (state, player) in [(&phone, View::Phone), (&stick, View::Player), (&radio(true, 2), View::Player)] {
        let mut m = small(state);
        assert_eq!(m.view, player);
        assert!(!m.back().leave);
        assert_eq!((m.view, m.focus, m.items()[0]), (View::Sources, Some(1), Item::Playing));
        // "Now playing" leads to the same player, and Back from it to the sources again.
        assert_eq!(m.activate(1), Step::default());
        assert_eq!(m.view, player);
        assert!(!m.back().leave);
        assert!(m.back().leave, "Home from the sources");
    }
    // Paused: the sources, with the row.
    let m = small(&drive(json!({"active": true, "playing": false, "file": format!("{ROOT}/A/a.mp3")})));
    assert_eq!((m.view, m.items()[0], m.now()), (View::Sources, Item::Playing, Some((Kind::Usb, false))));
    // Nothing loaded: no row.
    assert_eq!(small(&drive(json!({}))).items()[0], Item::Source(0));
    // The phone alone: its page, then Home.
    let mut m = small(&State::filled(json!({})));
    assert_eq!(m.view, View::Phone);
    assert!(m.back().leave);
}

#[test]
fn on_the_small_panel_a_source_opens_on_its_list_and_starts_nothing() {
    let find = |m: &Menu, kind| m.items().iter().position(|i| matches!(i, Item::Source(n) if m.sources[*n].kind == kind)).unwrap() + 1;
    for playing in [true, false] {
        let mut m = small(&drive(json!({"active": true, "playing": playing, "file": format!("{ROOT}/A/a.mp3")})));
        if playing {
            m.back();
        }
        let step = m.activate(find(&m, Kind::Usb));
        assert_eq!((m.view, step.actions), (View::Files, vec![Action::FilesOpen { path: ROOT.into() }]));
        assert!(!m.items().contains(&Item::Now));
        let mut m = small(&radio(playing, 2));
        if playing {
            m.back();
        }
        let step = m.activate(find(&m, Kind::Dab));
        assert_eq!((m.view, step.actions), (View::Stations, vec![]));
        assert!(!m.back().leave, "to the sources");
        assert_eq!(m.view, View::Sources);
    }
}

#[test]
fn a_turn_on_the_seek_bar_is_one_seek_once_the_knob_rests() {
    let song = |file: &str, ms: u32| {
        drive(json!({"active": true, "playing": true, "file": format!("{ROOT}/{file}"), "elapsedMs": ms, "durationMs": 200_000}))
    };
    let mut m = opened(&song("a.mp3", 50_000));
    assert_eq!((m.view, m.kind), (View::Player, Some(Kind::Usb)));
    let t = Instant::now();
    m.seek_steps(1, t);
    // Core's second goes on meanwhile: the bar stays with the knob, the next step counts from there.
    m.follow(&song("a.mp3", 51_000), 6, t);
    assert_eq!(m.files.elapsed_ms, 60_000);
    let last = t + SEEK_REST / 2;
    m.seek_steps(2, last);
    assert_eq!(m.seek_due(t + SEEK_REST), None, "each step begins the rest again");
    assert_eq!(m.seek_wait(t + SEEK_REST), Some(SEEK_REST / 2));
    assert_eq!(m.seek_due(last + SEEK_REST), Some(Action::FilesSeek { ms: 80_000 }));
    assert_eq!((m.seek_due(last + SEEK_REST), m.seek_wait(t)), (None, None), "once");
    m.follow(&song("a.mp3", 81_000), 6, t);
    assert_eq!(m.files.elapsed_ms, 81_000, "core's again");
    // A touch is at once, and in place of the knob's.
    m.seek_steps(1, t);
    assert_eq!(m.seek_share(0.5), Some(Action::FilesSeek { ms: 100_000 }));
    assert_eq!(m.take_seek(), None);
    // The next song came first: it is not the one that was turned.
    m.seek_steps(1, t);
    m.follow(&song("b.mp3", 0), 6, t);
    assert_eq!((m.take_seek(), m.files.elapsed_ms), (None, 0));
}
