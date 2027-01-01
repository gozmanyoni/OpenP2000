// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! `--check`: the Media page with every source, driven by the knob and by
//! touch on core states made up here, each page and message drawn
//! (`media-menu-*.png` and so on). No core, phone, drive or receiver is
//! involved; the actions core would get are read back.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use livi_core_proto::message::{Action, MediaControl};
use livi_core_proto::state::State;
use serde_json::{Value, json};
use slint::{Global, Model};

use crate::{
    AppWindow, Controller, Focus, HomeTile, InteractionState, MediaMenu, MediaMenuView, Page, ScreenKind,
    SettingsState, artwork, down_enter, settle, tap,
};

type Check = Result<(), Box<dyn std::error::Error>>;
type Capture<'a> = &'a mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>;

pub const ROOT: &str = "/media/usb/ROADTRIP";

pub fn entry(dir: &str, name: &str, folder: bool) -> Value {
    json!({"name": name, "path": format!("{dir}/{name}"), "folder": folder, "video": name.ends_with(".mp4") || name.ends_with(".mkv")})
}

/// The drive's root, or a folder of it.
pub fn folder(path: &str, names: &[(&str, bool)]) -> Value {
    folder_at(ROOT, path, names)
}

pub fn folder_at(root: &str, path: &str, names: &[(&str, bool)]) -> Value {
    json!({
        "path": path,
        "name": path.rsplit('/').next(),
        "parent": (path != root).then(|| path.rsplit_once('/').unwrap().0),
        "entries": names.iter().map(|(n, d)| entry(path, n, *d)).collect::<Vec<_>>(),
    })
}

pub fn stations() -> Value {
    let one = |id: u32, label: &str, favorite: bool| {
        json!({"serviceId": id, "label": label, "shortLabel": "", "ensemble": "Sydney 1", "channel": "9A",
            "frequencyHz": 202_928_000, "favorite": favorite, "hidden": false})
    };
    json!([one(1, "ABC Classic", false), one(2, "Double J", true), one(3, "Radio National", false),
        one(4, "Triple J", true), one(5, "ABC Jazz", false), one(6, "SBS Radio 1", false),
        one(7, "SBS Chill", false), one(8, "NewsRadio", false)])
}

fn error(kind: &str, detail: &str) -> Value {
    json!({"kind": kind, "detail": detail})
}

/// A whole state from the parts a scenario is about.
pub fn full(parts: Value) -> Value {
    // (`files.error` is the engine's; a core without it has no such field.)
    let error = parts["files"].get("error").cloned();
    let mut state = State::filled(parts);
    if let Some(e) = error {
        state["files"]["error"] = e;
    }
    state
}

struct Bench<'a> {
    ui: &'a AppWindow,
    c: &'a Rc<RefCell<Controller>>,
}

impl Bench<'_> {
    fn feed(&self, parts: Value) {
        let state = full(parts);
        self.c.borrow_mut().media.fed = state.clone();
        self.c.borrow_mut().follow(self.ui, Some(&state));
        self.c.borrow_mut().media_changed(self.ui);
        settle(self.ui);
    }

    fn at(&self) -> i32 {
        Focus::get(self.ui).get_main_index()
    }

    fn view(&self) -> MediaMenuView {
        MediaMenu::get(self.ui).get_view()
    }

    fn title(&self) -> String {
        MediaMenu::get(self.ui).get_title().into()
    }

    fn labels(&self) -> Vec<String> {
        MediaMenu::get(self.ui).get_rows().iter().map(|r| r.label.into()).collect()
    }

    /// The small panel: its sources begin with "Now playing" (`Menu::short_way`).
    fn small(&self) -> bool {
        crate::Ui::get(self.ui).get_compact()
    }

    fn message(&self) -> String {
        MediaMenu::get(self.ui).get_message().into()
    }

    /// The actions since the last call.
    fn sent(&self) -> Vec<Action> {
        std::mem::take(&mut self.c.borrow_mut().media.sent)
    }

    /// The knob rests on the seek bar: nothing was asked before, this is all after.
    fn rested(&self) -> Vec<Action> {
        assert!(self.sent().is_empty(), "core is asked when the knob rests");
        std::thread::sleep(crate::media::SEEK_REST);
        self.c.borrow_mut().media_tick(self.ui);
        self.sent()
    }

    fn to(&self, stop: i32) -> Result<(), String> {
        while self.at() < stop {
            tap(self.ui, "Right")?;
        }
        while self.at() > stop {
            tap(self.ui, "Left")?;
        }
        Ok(())
    }

    fn push(&self, stop: i32) -> Result<(), String> {
        self.to(stop)?;
        tap(self.ui, "Enter")
    }

    fn open(&self) -> Result<(), String> {
        tap(self.ui, "Home")?;
        self.ui.invoke_home_open(HomeTile::Media);
        settle(self.ui);
        Ok(())
    }
}

pub fn run(ui: &AppWindow, c: &Rc<RefCell<Controller>>, capture: Capture) -> Check {
    let b = Bench { ui, c };
    b.sent();
    phone_alone(&b)?;
    sources(&b, capture)?;
    drive(&b, capture)?;
    drive_trouble(&b, capture)?;
    video(&b, capture)?;
    radio(&b, capture)?;
    airplay(&b, capture)?;
    settings(&b, capture)?;
    // As before all of this.
    c.borrow_mut().media.fed = Value::Null;
    c.borrow_mut().follow(ui, None);
    tap(ui, "Home")?;
    b.sent();
    assert_eq!(c.borrow().held.len(), 0, "all key press/release pairs balanced");
    Ok(())
}

/// Nobody without a stick sees a change: LIVI's phone page, Back leads Home.
fn phone_alone(b: &Bench) -> Check {
    b.c.borrow_mut().media_new_core();
    b.feed(json!({}));
    b.open()?;
    assert_eq!((b.ui.get_page(), b.view()), (Page::Media, MediaMenuView::Off));
    assert_eq!(b.c.borrow().target_count(b.ui), crate::MEDIA_STOPS);
    tap(b.ui, "Escape")?;
    assert_eq!(b.ui.get_page(), Page::Home);
    // Core is asked once to look for drives (nothing that plays changes).
    assert_eq!(b.sent(), [Action::FilesOpen { path: String::new() }]);
    b.open()?;
    assert!(b.sent().is_empty());
    // They come right after: the list, without another push.
    b.c.borrow_mut().media_new_core();
    b.open()?;
    b.feed(json!({"library": volumes()}));
    assert_eq!((b.view(), b.labels().len()), (MediaMenuView::List, 3));
    // A list without a drive says that core still looks.
    b.c.borrow_mut().media_new_core();
    b.feed(json!({"config": {"airplayEnabled": true}}));
    b.open()?;
    assert_eq!(MediaMenu::get(b.ui).get_notice().as_str(), "Looking for drives");
    assert!(b.c.borrow().media_wait().is_some());
    b.sent();
    Ok(())
}

fn volumes() -> Value {
    json!({"volumes": [{"kind": "removable", "name": "ROADTRIP", "path": ROOT, "tracks": 0},
        {"kind": "removable", "name": "WORK", "path": "/media/usb/WORK", "tracks": 0}]})
}

fn sources(b: &Bench, capture: Capture) -> Check {
    let all = json!({"library": volumes(), "dab": {"receiver": "DAB stick", "stations": stations()},
        "config": {"airplayEnabled": true}});
    b.feed(all.clone());
    b.open()?;
    assert_eq!((b.view(), b.title().as_str(), b.at()), (MediaMenuView::List, "Media", 1));
    if b.small() {
        assert_eq!(b.labels(), ["Phone", "DAB+ radio", "USB", "USB", "AirPlay"]);
        let names: Vec<_> = MediaMenu::get(b.ui).get_rows().iter().map(|r| r.detail.to_string()).collect();
        assert_eq!(names, ["", "", "ROADTRIP", "WORK", ""], "the drives' names at the right");
    } else {
        assert_eq!(b.labels(), ["Phone", "DAB+ radio", "ROADTRIP", "WORK", "AirPlay"]);
    }
    let one = capture("media-menu-sources")?["frame_fingerprint"].clone();
    b.to(3)?;
    assert_ne!(capture("media-menu-sources-usb")?["frame_fingerprint"], one);
    b.to(5)?;
    capture("media-menu-sources-airplay")?;
    tap(b.ui, "Right")?;
    assert_eq!(b.at(), 5, "the turn stops at the last source");
    // Phone: LIVI's page; Back leads here, then Home.
    b.push(1)?;
    assert_eq!((b.ui.get_page(), b.view()), (Page::Media, MediaMenuView::Off));
    assert_eq!(b.c.borrow().target_count(b.ui), crate::MEDIA_STOPS);
    tap(b.ui, "Escape")?;
    assert_eq!((b.view(), b.at()), (MediaMenuView::List, 1));
    b.push(0)?;
    assert_eq!(b.ui.get_page(), Page::Home, "the chevron leads Home");
    assert!(b.sent().is_empty(), "nothing played, nothing is asked of the phone");
    // The phone plays: straight to its page, the list one step back.
    let mut playing = all;
    playing["nowPlaying"] = json!({"title": "Song", "artist": "Band", "playing": true, "player": "phone"});
    playing["sessions"] = json!({"active": "carplay"});
    b.feed(playing);
    b.open()?;
    assert_eq!(b.view(), MediaMenuView::Off);
    b.ui.invoke_media_back();
    assert_eq!((b.view(), b.at()), (MediaMenuView::List, 1), "touching the chevron");
    let row = |i| MediaMenu::get(b.ui).get_rows().row_data(i).unwrap();
    let below = i32::from(b.small());
    if b.small() {
        assert_eq!((row(0).label.as_str(), row(0).detail.as_str(), row(0).now), ("Now playing", "Song", true));
        let dots: Vec<_> = MediaMenu::get(b.ui).get_rows().iter().map(|r| r.dot).collect();
        assert_eq!(dots, [false, true, false, false, false], "one dot, on the phone; five rows fit");
        capture("media-menu-sources-playing")?;
        b.push(1)?;
        assert_eq!(b.view(), MediaMenuView::Off, "Now playing: the phone's page");
        tap(b.ui, "Escape")?;
        assert_eq!((b.view(), b.at()), (MediaMenuView::List, 1));
    } else {
        assert_eq!(row(0).detail.as_str(), "Playing");
    }
    // Touch: a row opens, the chevron leads back.
    MediaMenu::get(b.ui).invoke_pick(3 + below);
    assert_eq!((b.view(), b.title().as_str()), (MediaMenuView::List, "ROADTRIP"));
    assert_eq!(b.sent(), [Action::FilesOpen { path: ROOT.into() }]);
    MediaMenu::get(b.ui).invoke_pick(0);
    assert_eq!((b.title().as_str(), b.at()), ("Media", 3 + below));
    Ok(())
}

const TOP: &[(&str, bool)] = &[
    ("Albums", true),
    ("Films", true),
    ("Podcasts", true),
    ("01 Northern Road.mp3", false),
    ("02 A song with a name that is far too long for one row of this list, so that it has to end in dots somewhere before the edge.flac", false),
    ("03 Harbour.m4a", false),
    ("04 Late.mp3", false),
    ("Trailer.mp4", false),
    ("05 Home.ogg", false),
];

fn on_drive(files: Value) -> Value {
    // Core names the player of a loaded file, playing or not.
    let now = match files["active"] == true {
        true => json!({"title": files["title"], "artist": files["artist"], "album": files["album"],
            "playing": files["playing"], "player": "files"}),
        false => json!({}),
    };
    json!({"library": volumes(), "files": files, "nowPlaying": now})
}

fn song(playing: bool, more: Value) -> Value {
    let mut files = json!({"active": true, "playing": playing, "file": format!("{ROOT}/03 Harbour.m4a"),
        "track": 3, "tracks": 5, "title": "Harbour", "artist": "The Ferrymen", "album": "Crossings",
        "elapsedMs": 73_000, "durationMs": 244_000, "repeat": "all", "folder": folder(ROOT, TOP)});
    for (k, v) in more.as_object().unwrap() {
        files[k] = v.clone();
    }
    files
}

fn drive(b: &Bench, capture: Capture) -> Check {
    b.feed(on_drive(json!({})));
    b.open()?;
    b.push(2)?;
    assert_eq!(b.sent(), [Action::FilesOpen { path: ROOT.into() }]);
    assert_eq!((b.message().as_str(), b.at()), ("Reading the USB drive", 0));
    capture("media-usb-reading")?;
    b.feed(on_drive(json!({"folder": folder(ROOT, TOP)})));
    assert_eq!((b.message().as_str(), b.at()), ("", 1), "the first entry has the focus");
    let fit = MediaMenu::get(b.ui).get_fit() as usize;
    assert!(fit < TOP.len());
    assert_eq!(b.labels().len(), fit, "only the rows on the screen exist");
    capture("media-usb-browser")?;
    b.to(9)?;
    assert_eq!(b.labels()[0], TOP[TOP.len() - fit].0, "the window went with the knob");
    capture("media-usb-browser-end")?;
    // Down into a folder and back up, on the folder that was left.
    b.push(2)?;
    let films = format!("{ROOT}/Films");
    assert_eq!(b.sent(), [Action::FilesOpen { path: films.clone() }]);
    b.feed(on_drive(json!({"folder": folder(&films, &[])})));
    assert_eq!((b.title().as_str(), b.message().as_str()), ("Films", "Nothing to play in this folder"));
    capture("media-usb-empty-folder")?;
    tap(b.ui, "Escape")?;
    assert_eq!(b.sent(), [Action::FilesOpen { path: ROOT.into() }]);
    b.feed(on_drive(json!({"folder": folder(ROOT, TOP)})));
    assert_eq!(b.at(), 2, "on the folder that was left");
    // Touch: a drag moves the list, the focus stays in the window.
    let far = 3.min(TOP.len() - fit);
    MediaMenu::get(b.ui).invoke_scroll(3);
    assert_eq!((b.labels()[0].as_str(), b.at()), (TOP[far].0, far as i32 + 1));
    MediaMenu::get(b.ui).invoke_scroll(-9);
    assert_eq!(b.labels()[0], TOP[0].0);
    // A song: now playing at once, filled when core has it.
    b.push(6)?;
    assert_eq!(b.sent(), [Action::FilesPlay { path: format!("{ROOT}/03 Harbour.m4a") }]);
    assert_eq!((b.view(), b.at()), (MediaMenuView::Player, 3), "on play and pause");
    b.feed(on_drive(song(true, json!({}))));
    assert_eq!(MediaMenu::get(b.ui).get_heading().as_str(), "Harbour");
    capture("media-usb-playing-plain")?;
    let mut state = on_drive(song(true, json!({"shuffle": true})));
    state["nowPlaying"] = json!({"title": "Harbour", "artist": "The Ferrymen", "album": "Crossings", "playing": true,
        "player": "files", "artwork": artwork::sample_png(500, 500)});
    b.feed(state);
    capture("media-usb-playing")?;
    for (stop, want) in [
        (1, Action::FilesShuffle),
        (2, Action::Media { control: MediaControl::Prev }),
        (3, Action::FilesPause),
        (4, Action::Media { control: MediaControl::Next }),
        (5, Action::FilesRepeat),
    ] {
        b.push(stop)?;
        assert_eq!(b.sent(), [want], "stop {stop}");
    }
    // Just used, a switch still says whether it is on.
    {
        for (stop, on, off) in [
            (1, json!({"shuffle": true}), json!({"shuffle": false})),
            (5, json!({"repeat": "all"}), json!({"repeat": "off"})),
        ] {
            let mut shown = Vec::new();
            for parts in [on, off] {
                b.push(stop)?;
                b.sent();
                b.feed(on_drive(song(true, parts)));
                assert_eq!(b.at(), stop as i32);
                shown.push(capture(&format!("media-switch-{stop}-{}", shown.len()))?["frame_fingerprint"].clone());
            }
            assert_ne!(shown[0], shown[1], "on and off look the same at stop {stop}");
        }
        let mut state = on_drive(song(true, json!({"shuffle": true})));
        state["nowPlaying"] = json!({"title": "Harbour", "artist": "The Ferrymen", "album": "Crossings", "playing": true,
            "player": "files", "artwork": artwork::sample_png(500, 500)});
        b.feed(state);
    }
    // The seek bar: a push takes the knob, turning seeks, a push gives it back.
    b.push(6)?;
    assert!(Focus::get(b.ui).get_editing());
    tap(b.ui, "Right")?;
    tap(b.ui, "Right")?;
    tap(b.ui, "Left")?;
    assert_eq!(b.rested(), [Action::FilesSeek { ms: 83_000 }], "one for the three steps");
    capture("media-usb-seek")?;
    tap(b.ui, "Enter")?;
    assert!(!Focus::get(b.ui).get_editing());
    tap(b.ui, "Right")?;
    assert_eq!(b.at(), 6, "the last stop");
    MediaMenu::get(b.ui).invoke_seek(0.5);
    assert_eq!(b.sent(), [Action::FilesSeek { ms: 122_000 }]);
    // Back: the folder, on the song, with a way back to now playing.
    tap(b.ui, "Escape")?;
    assert!(b.sent().is_empty(), "the folder is open already");
    if b.small() {
        // That way is the first of the sources here.
        assert_eq!((b.view(), b.at()), (MediaMenuView::List, 6), "the song's row");
        assert_eq!(MediaMenu::get(b.ui).get_total(), TOP.len() as i32);
        capture("media-usb-browser-playing")?;
        tap(b.ui, "Escape")?;
        assert_eq!((b.title().as_str(), b.at()), ("Media", 3), "the sources, on the drive");
        tap(b.ui, "Enter")?;
        assert_eq!((b.title().as_str(), b.view()), ("ROADTRIP", MediaMenuView::List), "its folders, not the player");
        b.sent();
        tap(b.ui, "Escape")?;
    } else {
        assert_eq!((b.view(), b.at()), (MediaMenuView::List, 7), "the song's row, one below the way back");
        assert_eq!(MediaMenu::get(b.ui).get_total(), TOP.len() as i32 + 1);
        capture("media-usb-browser-playing")?;
        b.to(1)?;
        assert_eq!(b.labels()[0], "Harbour");
        capture("media-usb-browser-now")?;
    }
    b.push(1)?;
    assert_eq!(b.view(), MediaMenuView::Player);
    // Home and Media again: straight to what plays.
    b.open()?;
    assert_eq!((b.view(), b.title().as_str()), (MediaMenuView::Player, "ROADTRIP"));
    if b.small() {
        tap(b.ui, "Escape")?;
        assert_eq!((b.title().as_str(), b.at()), ("Media", 1), "Back: the sources, on Now playing");
        tap(b.ui, "Escape")?;
        assert_eq!(b.ui.get_page(), Page::Home, "and Home");
        b.open()?;
    }
    b.feed(on_drive(song(false, json!({}))));
    b.push(3)?;
    assert_eq!(b.sent(), [Action::FilesResume]);
    Ok(())
}

fn drive_trouble(b: &Bench, capture: Capture) -> Check {
    // A file core gives up: it stops (the last one), or goes on with the next.
    b.feed(on_drive(json!({"folder": folder(ROOT, TOP)})));
    b.open()?;
    b.push(2)?;
    b.push(9)?;
    let path = format!("{ROOT}/05 Home.ogg");
    assert_eq!(b.sent().last(), Some(&Action::FilesPlay { path: path.clone() }));
    let taken = json!({"file": path, "title": "", "elapsedMs": 0, "durationMs": 0});
    b.feed(on_drive(song(true, taken.clone())));
    assert_eq!(MediaMenu::get(b.ui).get_notice().as_str(), "");
    b.feed(on_drive(json!({"active": false, "file": path, "folder": folder(ROOT, TOP)})));
    assert_eq!(b.view(), MediaMenuView::List, "back in the folder");
    assert_eq!(MediaMenu::get(b.ui).get_notice().as_str(), "Can't play 05 Home.ogg");
    assert_eq!(b.at(), 9, "on the file that failed");
    capture("media-usb-cannot-play")?;
    b.push(9)?;
    b.feed(on_drive(song(true, taken)));
    b.feed(on_drive(song(true, json!({}))));
    assert_eq!(b.view(), MediaMenuView::Player, "core went on with the next");
    assert_eq!(MediaMenu::get(b.ui).get_notice().as_str(), "Can't play 05 Home.ogg");
    capture("media-usb-skipped")?;
    // Core says why, where it can.
    b.push(3)?;
    b.feed(on_drive(json!({"active": false, "file": format!("{ROOT}/04 Late.mp3"), "error": error("broken", ""), "folder": folder(ROOT, TOP)})));
    assert_eq!(MediaMenu::get(b.ui).get_notice().as_str(), "Can't play this: damaged or of an unknown kind");
    assert_eq!((b.view(), b.at()), (MediaMenuView::List, 7), "the folder, on the file core names");
    capture("media-usb-broken")?;
    b.sent();
    // The drive is pulled out while it plays.
    b.feed(json!({"library": {"volumes": []}}));
    assert_eq!((b.view(), b.message().as_str(), b.at()), (MediaMenuView::List, "The USB drive was removed", 0));
    assert!(b.labels().is_empty());
    capture("media-usb-removed")?;
    tap(b.ui, "Enter")?;
    assert_eq!(b.ui.get_page(), Page::Home, "the phone is the only source left");
    // An empty drive.
    b.feed(on_drive(json!({"folder": folder(ROOT, &[])})));
    b.open()?;
    b.push(2)?;
    assert_eq!(b.message(), "Nothing to play on this drive");
    capture("media-usb-empty")?;
    b.sent();
    Ok(())
}

fn film(playing: bool, elapsed: u32) -> Value {
    song(playing, json!({"file": format!("{ROOT}/Trailer.mp4"), "title": "", "artist": "", "album": "",
        "video": true, "elapsedMs": elapsed, "durationMs": 95_000}))
}

fn video(b: &Bench, capture: Capture) -> Check {
    b.feed(on_drive(json!({"folder": folder(ROOT, TOP)})));
    b.open()?;
    b.push(2)?;
    b.sent();
    b.push(8)?;
    let asks = InteractionState::get(b.ui);
    assert_eq!(b.ui.get_page(), Page::Interaction);
    assert_eq!(asks.get_message().as_str(), "Video is for when the car is parked");
    assert_eq!((b.at(), asks.get_choices().row_data(0).unwrap().label.as_str()), (0, "Cancel"));
    capture("media-video-question")?;
    tap(b.ui, "Enter")?;
    assert_eq!((b.ui.get_page(), b.at()), (Page::Media, 8), "Cancel: where it was");
    assert!(b.sent().is_empty(), "nothing plays");
    tap(b.ui, "Enter")?;
    tap(b.ui, "Escape")?;
    assert_eq!((b.ui.get_page(), b.at()), (Page::Media, 8), "Back cancels");
    tap(b.ui, "Enter")?;
    tap(b.ui, "Home")?;
    assert_eq!(b.ui.get_page(), Page::Home, "Home cancels");
    b.open()?;
    b.push(2)?;
    b.sent();
    b.push(8)?;
    tap(b.ui, "Right")?;
    capture("media-video-question-parked")?;
    tap(b.ui, "Enter")?;
    let play = Action::FilesPlay { path: format!("{ROOT}/Trailer.mp4") };
    assert_eq!(b.sent(), [play.clone()]);
    assert_eq!((b.ui.get_page(), b.view()), (Page::Media, MediaMenuView::Video));
    assert!(!b.c.borrow().media_through(b.ui), "covered until core has the film");
    capture("media-video-opening")?;
    b.feed(on_drive(film(true, 12_000)));
    assert!(b.c.borrow().media_through(b.ui), "the video layer shows through");
    assert!(b.c.borrow().media_wait().is_some(), "the controls go by themselves");
    capture("media-video-controls")?;
    // Their time is up: nothing is drawn, and nothing is left to wait for.
    b.c.borrow_mut().media.menu.hide();
    b.c.borrow_mut().media_changed(b.ui);
    assert!(!MediaMenu::get(b.ui).get_controls() && b.c.borrow().media_wait().is_none());
    let bare = capture("media-video-bare")?["frame_fingerprint"].clone();
    b.feed(on_drive(film(true, 13_000)));
    assert_eq!(capture("media-video-bare")?["frame_fingerprint"], bare, "a second later the same nothing");
    // The first turn only brings them up; then prev, pause, next, seek.
    tap(b.ui, "Right")?;
    assert_eq!((MediaMenu::get(b.ui).get_controls(), b.at()), (true, 2));
    tap(b.ui, "Enter")?;
    assert_eq!(b.sent(), [Action::FilesPause]);
    b.feed(on_drive(film(false, 13_000)));
    assert!(b.c.borrow().media_wait().is_none(), "paused: they stay");
    capture("media-video-paused")?;
    b.push(4)?;
    tap(b.ui, "Right")?;
    assert_eq!(b.rested(), [Action::FilesSeek { ms: 23_000 }]);
    capture("media-video-seek")?;
    tap(b.ui, "Enter")?;
    b.push(3)?;
    assert_eq!(b.sent(), [Action::Media { control: MediaControl::Next }]);
    // Touch on the picture: they go and come.
    MediaMenu::get(b.ui).invoke_woken();
    assert!(!MediaMenu::get(b.ui).get_controls());
    MediaMenu::get(b.ui).invoke_woken();
    assert!(MediaMenu::get(b.ui).get_controls());
    // The gear leaves P (core holds the picture back).
    let mut held = on_drive(film(true, 14_000));
    held["sessions"] = json!({"held": true});
    b.feed(held);
    assert!(!b.c.borrow().media_through(b.ui));
    capture("media-video-held")?;
    b.feed(on_drive(film(true, 15_000)));
    // The reverse view: the film pauses, its page stays.
    b.c.borrow_mut().media_covered(b.ui);
    assert_eq!(b.sent(), [Action::FilesPause]);
    b.feed(on_drive(film(true, 15_000)));
    // Back: pauses, and the folder is there on the film.
    tap(b.ui, "Escape")?;
    assert_eq!(b.sent(), [Action::FilesPause]);
    assert_eq!((b.view(), b.at()), (MediaMenuView::List, if b.small() { 8 } else { 9 }));
    assert!(!b.c.borrow().media_through(b.ui));
    // The question is not asked again; the paused film goes on.
    b.feed(on_drive(film(false, 15_000)));
    tap(b.ui, "Enter")?;
    assert_eq!((b.view(), b.sent()), (MediaMenuView::Video, vec![Action::FilesResume]));
    // Leaving the page by Home pauses it as well.
    b.feed(on_drive(film(true, 16_000)));
    tap(b.ui, "Home")?;
    assert_eq!(b.sent(), [Action::FilesPause]);
    // A CarPlay session: the video layer is let go at once.
    b.feed(on_drive(film(false, 16_000)));
    b.open()?;
    if b.small() {
        assert_eq!((b.view(), b.at()), (MediaMenuView::List, 1), "paused: the sources, on Now playing");
        b.push(1)?;
    }
    b.push(3)?;
    assert_eq!((b.view(), b.sent()), (MediaMenuView::Video, vec![Action::FilesResume]));
    b.feed(on_drive(film(true, 16_000)));
    b.c.borrow_mut().media_give_way(b.ui);
    assert!(b.sent().is_empty(), "core pauses it where it is when asked for the projection");
    assert_eq!(b.view(), MediaMenuView::List);
    // A film that cannot be played.
    b.feed(on_drive(json!({"folder": folder(ROOT, TOP)})));
    b.push(8)?;
    assert_eq!((b.view(), b.sent()), (MediaMenuView::Video, vec![play]));
    b.feed(on_drive(song(true, json!({"file": format!("{ROOT}/Trailer.mp4"), "elapsedMs": 0, "durationMs": 0}))));
    let refused = |kind: &str, detail: &str| {
        on_drive(json!({"file": format!("{ROOT}/Trailer.mp4"), "error": error(kind, detail), "folder": folder(ROOT, TOP)}))
    };
    b.feed(refused("codec", "HEVC"));
    assert_eq!(b.view(), MediaMenuView::List);
    assert_eq!(MediaMenu::get(b.ui).get_notice().as_str(), "Can't play this: HEVC video, only H.264 plays");
    assert_eq!(b.at(), 8, "on the film");
    capture("media-video-cannot-play")?;
    for (kind, detail, shot) in [("profile", "high-10", "profile"), ("size", "3840x2160", "size")] {
        // The same film again: its failure is told again, whatever was missed between.
        tap(b.ui, "Enter")?;
        assert_eq!(b.view(), MediaMenuView::Video);
        b.feed(refused(kind, detail));
        assert_eq!((b.view(), b.at()), (MediaMenuView::List, 8));
        capture(&format!("media-video-cannot-play-{shot}"))?;
    }
    b.sent();
    Ok(())
}

fn radio_state(dab: Value) -> Value {
    let mut dab = dab;
    dab["receiver"] = json!("DAB stick");
    json!({"dab": dab})
}

fn radio(b: &Bench, capture: Capture) -> Check {
    b.feed(radio_state(json!({})));
    b.open()?;
    b.push(2)?;
    assert!(b.sent().is_empty());
    assert_eq!((b.title().as_str(), b.message().as_str(), b.at()), ("DAB+ radio", "No stations yet", 1));
    capture("media-radio-no-stations")?;
    tap(b.ui, "Enter")?;
    assert_eq!(b.sent(), [Action::DabScan]);
    b.feed(radio_state(json!({"scan": {"channel": "7C", "done": 12, "total": 38, "found": 0}})));
    capture("media-radio-scan")?;
    tap(b.ui, "Enter")?;
    assert_eq!(b.sent(), [Action::DabStopScan]);
    let mut half = stations();
    half.as_array_mut().unwrap().truncate(3);
    b.feed(radio_state(json!({"scan": {"channel": "9A", "done": 23, "total": 38, "found": 3}, "stations": half})));
    assert_eq!(b.at(), 1, "the focus stays on Stop");
    capture("media-radio-scan-found")?;
    // Favourites first; a station plays and shows.
    b.feed(radio_state(json!({"stations": stations()})));
    assert_eq!(b.labels()[..3], ["Scan for stations", "Double J", "Triple J"]);
    capture("media-radio-stations")?;
    b.push(3)?;
    assert_eq!(b.sent(), [Action::DabPlay { service_id: 4 }]);
    assert_eq!((b.view(), b.at()), (MediaMenuView::Player, 2));
    let on_air = |more: Value| {
        let mut dab = json!({"active": true, "playing": true, "station": 4, "lastStation": 4, "stations": stations(),
            "text": "Now: The Ferrymen with Harbour, live in the studio. Text us on 0439 757 555 with your request.",
            "signal": {"locked": true, "quality": 71}});
        for (k, v) in more.as_object().unwrap() {
            dab[k] = v.clone();
        }
        radio_state(dab)
    };
    b.feed(on_air(json!({})));
    assert_eq!(MediaMenu::get(b.ui).get_heading().as_str(), "Triple J");
    capture("media-radio-playing")?;
    let mut slide = on_air(json!({}));
    slide["nowPlaying"] = json!({"title": "Triple J", "playing": true, "player": "dab", "artwork": artwork::sample_png(320, 240)});
    b.feed(slide);
    capture("media-radio-playing-slide")?;
    for (stop, want) in [
        (1, Action::DabPlay { service_id: 2 }),
        (3, Action::DabPlay { service_id: 1 }),
        (4, Action::DabFavorite { service_id: 4, favorite: false }),
        (2, Action::DabPause),
    ] {
        b.push(stop)?;
        assert_eq!(b.sent(), [want], "stop {stop}");
    }
    b.feed(on_air(json!({"playing": false})));
    tap(b.ui, "Enter")?;
    assert_eq!(b.sent(), [Action::DabResume]);
    tap(b.ui, "Escape")?;
    assert_eq!((b.view(), b.at()), (MediaMenuView::List, 3), "on the tuned station");
    b.feed(on_air(json!({})));
    capture("media-radio-stations-playing")?;
    // The receiver is pulled out.
    b.feed(json!({}));
    assert_eq!((b.message().as_str(), b.at()), ("No radio receiver", 0));
    capture("media-radio-no-receiver")?;
    b.feed(on_air(json!({"playing": false})));
    assert_eq!(b.message(), "", "and back in");
    // An RTL-SDR stick: too slow for DAB+ here, and FM is not offered.
    b.feed(json!({"dab": {"receiver": "RTL2838UHIDIR", "stations": stations()}, "fm": {"receiver": "RTL2838UHIDIR"}}));
    b.open()?;
    assert_eq!(b.labels(), ["Phone", "DAB+ radio"]);
    capture("media-radio-slow-stick-row")?;
    b.push(2)?;
    assert_eq!((b.message().as_str(), b.at()), ("This stick is too slow for DAB+ on this unit", 0));
    assert!(b.labels().is_empty() && b.sent().is_empty(), "no scan and no station to start");
    capture("media-radio-slow-stick")?;
    // Beside a DAB+ stick it does not matter.
    b.feed(json!({"dab": {"receiver": "DAB stick", "stations": stations()}, "fm": {"receiver": "RTL2838UHIDIR"}}));
    assert_eq!(b.message(), "");
    Ok(())
}

fn airplay(b: &Bench, capture: Capture) -> Check {
    let state = |video: bool, playing: bool| {
        json!({"config": {"airplayEnabled": true, "carName": "OpenP2000"},
            "sessions": {"active": "airplay", "video": video, "position": 1, "total": 1},
            "nowPlaying": {"title": "Harbour", "artist": "The Ferrymen", "album": "Crossings", "playing": playing, "player": "phone",
                "elapsedMs": 1000.0, "durationMs": 200_000.0}})
    };
    b.feed(json!({"config": {"airplayEnabled": true, "carName": "OpenP2000"}}));
    b.open()?;
    assert_eq!(b.labels(), ["Phone", "AirPlay"]);
    b.push(2)?;
    assert_eq!((b.view(), b.at(), b.c.borrow().target_count(b.ui)), (MediaMenuView::Player, 0, 1));
    capture("media-airplay-how")?;
    b.feed(state(false, true));
    assert_eq!(b.at(), 2, "from the way there to play and pause");
    capture("media-airplay-playing")?;
    b.push(2)?;
    assert_eq!(b.sent(), [Action::PhoneMedia { control: MediaControl::PlayPause }]);
    // Screen Mirroring: "Show picture", the picture through the video page.
    b.feed(state(true, true));
    assert!(!b.c.borrow().media_wants_projection(b.ui), "not before it is asked for");
    b.to(4)?;
    capture("media-airplay-picture-button")?;
    // This start already has its answer (the film above): no question.
    tap(b.ui, "Enter")?;
    assert_eq!(b.view(), MediaMenuView::Video);
    assert!(b.c.borrow().media_wants_projection(b.ui) && b.c.borrow().media_through(b.ui));
    capture("media-airplay-picture")?;
    tap(b.ui, "Escape")?;
    assert_eq!(b.view(), MediaMenuView::Player);
    assert!(!b.c.borrow().media_wants_projection(b.ui));
    // It comes while another page is up; the phone ends it.
    tap(b.ui, "Home")?;
    b.c.borrow_mut().airplay_picture(b.ui);
    assert_eq!((b.ui.get_page(), b.view()), (Page::Media, MediaMenuView::Video));
    b.feed(state(false, false));
    assert_eq!(b.view(), MediaMenuView::Player);
    assert!(b.sent().is_empty());
    Ok(())
}

/// Settings > Media: the AirPlay switch with how to use it.
fn settings(b: &Bench, capture: Capture) -> Check {
    if !crate::Profile::detect().p2000 {
        return Ok(());
    }
    let rows = || b.c.borrow().rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
    b.feed(json!({}));
    let before = b.c.borrow().state.clone();
    tap(b.ui, "Home")?;
    b.c.borrow_mut().media_airplay_started(false);
    b.ui.invoke_home_open(HomeTile::Settings);
    // (Opening Settings reads core's state again: set after that.)
    b.c.borrow_mut().state["config"]["carName"] = json!("OpenP2000");
    let at = rows().iter().position(|l| l == "Media").ok_or("no Media row")?;
    down_enter(b.ui, 1 + at)?;
    let s = SettingsState::get(b.ui);
    assert_eq!((s.get_title().as_str(), s.get_kind()), ("Media", ScreenKind::List));
    assert_eq!(rows().len(), 3, "{:?}", rows());
    assert_eq!(rows()[0], "AirPlay");
    assert!(!b.c.borrow().rows[0].checked, "off by default");
    assert_eq!(b.c.borrow().rows[2].value, "OpenP2000 Mirror");
    capture("settings-media")?;
    tap(b.ui, "Down")?;
    tap(b.ui, "Enter")?;
    assert!(b.c.borrow().rows[0].checked);
    assert_eq!(b.at(), 1, "in place");
    use livi_ui_model::settings::kept;
    assert!(kept::wait_idle(Duration::from_secs(5)));
    let file = std::fs::read_to_string(kept::file().ok_or("no kept settings test file")?)?;
    assert_eq!(file.lines().last(), Some("airplayEnabled=true"), "kept across a power-off");
    // Core takes it up when it starts: offered, but not while a phone is on.
    assert_eq!((rows().len(), b.c.borrow().rows[3].button.as_str()), (4, "Restart now"));
    capture("settings-media-on")?;
    b.c.borrow_mut().state["sessions"] = json!({"active": "carplay"});
    b.c.borrow_mut().redraw_for_state(b.ui, true);
    assert_eq!((b.c.borrow().rows[3].button.as_str(), b.c.borrow().rows[3].value.as_str()), ("", "At the unit's next start"));
    capture("settings-media-on-carplay")?;
    b.c.borrow_mut().state["sessions"] = json!({});
    b.c.borrow_mut().state = before;
    Ok(())
}
