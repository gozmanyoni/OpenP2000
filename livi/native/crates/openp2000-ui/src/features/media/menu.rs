// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The Media page's sources on the P2000 UI: which view is open, where the
//! knob stops, what a push, a touch, Back and core's next state lead to.
//!
//! LIVI's sources (`livi_ui_model::sources`) are the list: the phone, a USB
//! drive for each volume, the radio's bands where a receiver is in, and
//! AirPlay where its switch is on. With the phone alone there is no list: the
//! page is the phone's now playing, as before ([`View::Phone`]).
//!
//! Core plays and core says what plays (`files`, `dab`, `fm`, `sessions`,
//! `nowPlaying`); this module only reads that state and gives the actions
//! LIVI's own media page sends (`livi-ui/src/media_ui.rs`). Nothing here
//! draws, sends or keeps time by itself: the caller (`media_ui.rs`) shows it,
//! sends the actions and asks [`Menu::wait`] when to come back.

use std::time::{Duration, Instant};

use livi_core_proto::message::{Action, MediaControl};
use livi_core_proto::state::{Dab, DabScan, Entry, Files, Fm, Library, Repeat, State};
use livi_ui_model::interaction::{Act, Choice, InteractionView};
use livi_ui_model::media::{self, Radio};
use livi_ui_model::sources::{self, Kind as LiviKind};
use serde::Deserialize;
use serde_json::Value;

use crate::setup::Key;

/// How long the video's controls stay after the last turn, push or touch.
pub const OVERLAY: Duration = Duration::from_secs(6);
/// Core looks for drives and receivers later than it starts, or when asked:
/// how long the page says so after asking.
const LOOKING: Duration = Duration::from_secs(6);
/// Whether FM is offered.
const FM: bool = false;
/// One knob step on the seek bar.
pub const SEEK_STEP_MS: i64 = 10_000;
/// How long the knob rests on the seek bar before core is asked: it opens a song
/// again for each seek, so a turn of several steps is one.
pub const SEEK_REST: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// The phone's now playing: LIVI's page, not this module's.
    #[default]
    Phone,
    Sources,
    /// A folder of the drive.
    Files,
    /// Now playing: a file, a station or AirPlay.
    Player,
    Stations,
    /// The picture of a film or of AirPlay, over the whole screen.
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Phone,
    Usb,
    Dab,
    Fm,
    AirPlay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub kind: Kind,
    /// The volume's name; empty for the others.
    pub name: String,
    pub root: String,
}

/// One row of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// The small panel's first source: the player of what plays or was paused.
    Playing,
    Source(usize),
    /// Back to what plays from the drive.
    Now,
    Entry(usize),
    /// Scan for stations, or stop the scan.
    Scan,
    Station(u32),
}

/// One knob stop of the player and of the video's controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Back,
    Shuffle,
    Prev,
    Play,
    Next,
    Repeat,
    Seek,
    Star,
    Picture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Air {
    pub active: bool,
    pub video: bool,
    pub playing: bool,
}

/// What the "parked" question leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Then {
    /// Play this file.
    Play(String),
    /// Show the film that is loaded.
    Film,
    /// Show AirPlay's picture.
    AirPlay,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub then: Then,
    pub view: InteractionView,
    /// 0: Cancel, 1: Parked.
    pub focus: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Nothing,
    Moved,
    Cancel,
    Parked,
}

impl Ask {
    fn new(then: Then) -> Self {
        let choice = |label: &str, outlined| Choice {
            label: label.into(),
            outlined,
            enabled: true,
            act: Act::Dismiss,
        };
        Self {
            then,
            view: InteractionView {
                title: "Video".into(),
                message: "Video is for when the car is parked".into(),
                choices: vec![choice("Cancel", true), choice("Parked", false)],
                ..InteractionView::default()
            },
            focus: 0,
        }
    }

    pub fn touch(&self, choice: usize) -> Answer {
        match choice {
            0 => Answer::Cancel,
            1 => Answer::Parked,
            _ => Answer::Nothing,
        }
    }

    pub fn key(&mut self, key: Key) -> Answer {
        let to = match key {
            Key::Prev | Key::Up => 0,
            Key::Next | Key::Down => 1,
            Key::Push => return self.touch(self.focus),
            Key::Back => return Answer::Cancel,
        };
        if to == self.focus {
            return Answer::Nothing;
        }
        self.focus = to;
        Answer::Moved
    }
}

/// A file asked for, until core plays it or gives it up.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Trying {
    path: String,
    /// Core has taken it up.
    seen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folder {
    pub path: String,
    pub name: String,
    pub parent: Option<String>,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Default)]
pub struct Menu {
    pub view: View,
    pub kind: Option<Kind>,
    /// The drive that is open: its name and root.
    pub name: String,
    pub root: String,
    pub sources: Vec<Source>,
    /// What core plays from a drive (`folder` left out: `folder` below).
    pub files: Files,
    pub folder: Option<Folder>,
    pub dab: Radio,
    pub fm: Radio,
    pub scan: Option<DabScan>,
    /// The receiver is one the unit is too slow for (`slow_stick`).
    pub slow: bool,
    /// Core was asked to look for drives and receivers.
    asked: Option<Instant>,
    /// The list says so.
    looks: bool,
    pub air: Air,
    /// Core holds the picture back (the gear is known and not P).
    pub held: bool,
    pub phone_playing: bool,
    /// One short line for something that went wrong.
    pub notice: String,
    /// The list's first row in the window, and how many rows it shows.
    pub first: usize,
    pub fit: usize,
    /// Where the focus shall go (taken by the caller).
    pub focus: Option<usize>,
    pub ask: Option<Ask>,
    /// The stop the question came from (the focus after Cancel).
    pub asked_from: usize,
    /// "Parked" was answered since this program started.
    parked: bool,
    trying: Option<Trying>,
    /// The folder left upwards: its row gets the focus.
    came_from: Option<String>,
    /// The drive or the receiver of the open view is out.
    pub gone: bool,
    /// The last failure core named, so that it is said once.
    failure: String,
    /// The video's controls: shown, and until when (`None`: they stay).
    pub overlay: bool,
    until: Option<Instant>,
    /// Where the knob went on the seek bar, and when core is asked for it.
    seek: Option<(u32, Instant)>,
    /// The small panel: the sources begin with "Now playing", and a drive or the radio
    /// always opens on its list, which starts nothing.
    pub short_way: bool,
    /// The player was not opened from a list of its source: Back leads to the sources.
    straight: bool,
    /// `nowPlaying`'s player and title.
    on_air: String,
    now_title: String,
}

/// What a knob push, a touch or Back leads to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Step {
    pub actions: Vec<Action>,
    /// Leave the Media page.
    pub leave: bool,
}

impl Step {
    fn act(action: Action) -> Self {
        Self {
            actions: vec![action],
            leave: false,
        }
    }

    fn acts(actions: Vec<Action>) -> Self {
        Self {
            actions,
            leave: false,
        }
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Whether `path` is `root` or lies below it.
pub fn below(path: &str, root: &str) -> bool {
    !root.is_empty()
        && path
            .strip_prefix(root.trim_end_matches('/'))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// AirPlay's session is the active one and has a picture. (`sessions.active`
/// is a phone session for the rest of this UI: `core_link::Seen`.)
pub fn airplay_picture(state: &Value) -> bool {
    let s = &state["sessions"];
    text(&s["active"]) == "airplay" && s["video"] == true
}

/// The sources present, in LIVI's order, AirPlay last. The line input, the CD
/// drive and folders on the unit itself are not offered on the P2000.
pub fn present(state: &Value) -> Vec<Source> {
    let mut s = State::default();
    s.library = Library::deserialize(&state["library"]).unwrap_or_default();
    s.dab.receiver = state["dab"]["receiver"].as_str().map(str::to_string);
    s.fm.receiver = state["fm"]["receiver"].as_str().map(str::to_string);
    let on = |key: &str| state["config"][key].as_bool().unwrap_or(true);
    s.config.source_phone = on("sourcePhone");
    s.config.source_dab = on("sourceDab");
    s.config.source_fm = on("sourceFm");
    s.config.source_usb = on("sourceUsb");
    let mut out: Vec<Source> = sources::sources(&s)
        .into_iter()
        .filter_map(|src| {
            let kind = match src.kind {
                LiviKind::Phone => Kind::Phone,
                LiviKind::Dab => Kind::Dab,
                // Only an RTL-SDR has FM, and what it costs here is not measured:
                // not offered for now (its pages below are ready).
                LiviKind::Fm if !FM => return None,
                LiviKind::Fm => Kind::Fm,
                LiviKind::Usb => Kind::Usb,
                LiviKind::Line | LiviKind::Cd | LiviKind::Local => return None,
            };
            Some(Source {
                kind,
                name: src.name,
                root: src.root,
            })
        })
        .collect();
    if state["config"]["airplayEnabled"] == true {
        out.push(Source {
            kind: Kind::AirPlay,
            name: String::new(),
            root: String::new(),
        });
    }
    out
}

/// What `files` says without its folder (a long list, read apart).
fn files_of(v: &Value) -> Files {
    let ms = |key: &str| v[key].as_f64().unwrap_or(0.0).max(0.0) as u32;
    Files {
        active: v["active"] == true,
        playing: v["playing"] == true,
        file: v["file"].as_str().map(str::to_string),
        title: text(&v["title"]).into(),
        artist: text(&v["artist"]).into(),
        album: text(&v["album"]).into(),
        elapsed_ms: ms("elapsedMs"),
        duration_ms: ms("durationMs"),
        shuffle: v["shuffle"] == true,
        repeat: Repeat::deserialize(&v["repeat"]).unwrap_or_default(),
        video: v["video"] == true,
        ..Files::default()
    }
}

/// Why core did not play a file (`files.error`: `kind` and `detail`), in the
/// driver's words; empty where there is no such field. What plays is H.264,
/// 8 bit, up to 1920x1088.
fn failure_of(files: &Value) -> String {
    let e = &files["error"];
    let detail = text(&e["detail"]).trim();
    let or = |other: &'static str| if detail.is_empty() { other } else { detail }.to_string();
    match text(&e["kind"]) {
        "" => String::new(),
        "codec" => format!("{} video, only H.264 plays", or("unknown")),
        "profile" => format!("H.264 {}, only 8-bit 4:2:0 plays", or("of another kind")),
        "size" => format!("{}, up to 1920x1080 plays", or("wrong size")),
        _ => "damaged or of an unknown kind".into(),
    }
}

/// The receiver in is an RTL-SDR alone: core gives both bands its name, a
/// DAB+ stick with a decoder of its own never has an FM band. Decoding DAB+
/// from one takes several times what the unit's processor has.
fn slow_stick(state: &Value) -> bool {
    let name = &state["dab"]["receiver"];
    name.is_string() && *name == state["fm"]["receiver"]
}

fn same_folder(folder: &Option<Folder>, v: &Value) -> bool {
    let Some(f) = folder else { return v.is_null() };
    let list = v["entries"].as_array().map_or(&[][..], Vec::as_slice);
    v["path"] == f.path.as_str()
        && list.len() == f.entries.len()
        && list
            .iter()
            .zip(&f.entries)
            .all(|(a, b)| a["path"] == b.path.as_str() && a["folder"] == b.folder)
}

fn folder_of(v: &Value) -> Option<Folder> {
    let list = v["entries"].as_array()?;
    Some(Folder {
        path: text(&v["path"]).into(),
        name: text(&v["name"]).into(),
        parent: v["parent"].as_str().map(str::to_string),
        entries: list.iter().filter_map(|e| Entry::deserialize(e).ok()).collect(),
    })
}

/// The favourites first, each part in core's order.
fn favourites_first(mut radio: Radio) -> Radio {
    radio.stations.sort_by_key(|s| !s.favorite);
    radio.tuned_index = radio.stations.iter().position(|s| s.tuned);
    radio
}

/// The station before or after the tuned one, round at the ends.
fn neighbour(radio: &Radio, by: i32) -> Option<u32> {
    let n = radio.stations.len() as i32;
    if n == 0 {
        return None;
    }
    let at = match radio.tuned_index {
        Some(at) => (at as i32 + by).rem_euclid(n),
        None if by < 0 => n - 1,
        None => 0,
    };
    Some(radio.stations[at as usize].id)
}

fn dab_of(state: &Value) -> Radio {
    let s = State {
        dab: Dab::deserialize(&state["dab"]).unwrap_or_default(),
        ..State::default()
    };
    favourites_first(media::dab(&s))
}

fn fm_of(state: &Value) -> Radio {
    let s = State {
        fm: Fm::deserialize(&state["fm"]).unwrap_or_default(),
        ..State::default()
    };
    favourites_first(media::fm(&s))
}

fn tune(kind: Kind, id: u32) -> Action {
    match kind {
        Kind::Fm => Action::FmPlay { khz: id },
        _ => Action::DabPlay { service_id: id },
    }
}

/// A steering wheel key (next or previous) for the source that plays in the
/// unit itself; `None`: nothing plays here, the key is the phone's as before.
/// Core routes it for a drive; for the radio beside a CarPlay session core
/// gives it to the phone, so the station is chosen here.
pub fn wheel(state: &Value, forward: bool) -> Option<Action> {
    let plays = |key: &str| state[key]["playing"] == true;
    let by = if forward { 1 } else { -1 };
    if plays("files") {
        return Some(Action::Media {
            control: if forward { MediaControl::Next } else { MediaControl::Prev },
        });
    }
    let (kind, radio) = if plays("dab") {
        (Kind::Dab, dab_of(state))
    } else if plays("fm") {
        (Kind::Fm, fm_of(state))
    } else {
        return None;
    };
    neighbour(&radio, by).map(|id| tune(kind, id))
}

impl Menu {
    /// Whether this module's pages are shown (not LIVI's phone page).
    pub fn own(&self) -> bool {
        self.view != View::Phone
    }

    /// The parts of core's state this page shows.
    fn read(&mut self, state: &Value) {
        self.sources = present(state);
        let files = &state["files"];
        let file = std::mem::replace(&mut self.files, files_of(files)).file;
        // Until core is asked, the bar stays where the knob put it; another file ends that.
        self.seek = self.seek.filter(|_| self.files.active && self.files.file == file);
        if let Some((ms, _)) = self.seek {
            self.files.elapsed_ms = ms;
        }
        if !same_folder(&self.folder, &files["folder"]) {
            self.folder = folder_of(&files["folder"]);
        }
        self.dab = dab_of(state);
        self.fm = fm_of(state);
        self.slow = slow_stick(state);
        let band = if self.kind == Some(Kind::Fm) { "fm" } else { "dab" };
        self.scan = Option::<DabScan>::deserialize(&state[band]["scan"]).unwrap_or_default();
        let s = &state["sessions"];
        let now = &state["nowPlaying"];
        self.on_air = text(&now["player"]).to_string();
        self.now_title = text(&now["title"]).to_string();
        let from_phone = now["playing"] == true && matches!(text(&now["player"]), "" | "phone");
        let air = text(&s["active"]) == "airplay";
        self.air = Air {
            active: air,
            video: air && s["video"] == true,
            playing: air && from_phone,
        };
        self.phone_playing = !air && from_phone;
        self.held = s["held"] == true;
    }

    /// What plays, or else what is paused, and whether it plays.
    pub fn now(&self) -> Option<(Kind, bool)> {
        let phone = matches!(self.on_air.as_str(), "" | "phone");
        let all = [
            (Kind::Usb, self.files.playing, self.files.active, self.on_air == "files"),
            (Kind::Dab, self.dab.playing && !self.slow, self.dab.active && !self.slow, self.on_air == "dab"),
            (Kind::Fm, self.fm.playing, self.fm.active, self.on_air == "fm"),
            (Kind::AirPlay, self.air.playing, self.air.active, self.air.active),
            (Kind::Phone, self.phone_playing, phone && !self.now_title.is_empty(), phone),
        ];
        let here = || all.iter().filter(|a| self.sources.iter().any(|s| s.kind == a.0));
        if let Some(a) = here().find(|a| a.1) {
            return Some((a.0, true));
        }
        here().find(|a| a.2 && a.3).or_else(|| here().find(|a| a.2)).map(|a| (a.0, false))
    }

    /// The title of `now`, or its source's name.
    pub fn now_name(&self) -> String {
        let named = |s: &str, or: &str| if s.is_empty() { or.to_string() } else { s.to_string() };
        match self.now().map(|n| n.0) {
            Some(Kind::Usb) => named(&self.files.title, file_name(self.files.file.as_deref().unwrap_or_default())),
            Some(Kind::Dab) => named(self.dab.title.as_deref().unwrap_or_default(), "DAB+ radio"),
            Some(Kind::Fm) => named(self.fm.title.as_deref().unwrap_or_default(), "FM radio"),
            Some(Kind::AirPlay) => named(&self.now_title, "AirPlay"),
            Some(Kind::Phone) => named(&self.now_title, "Phone"),
            None => String::new(),
        }
    }

    /// The player of `now`; Back leads to the sources from there.
    fn to_player(&mut self) {
        let Some((kind, _)) = self.now() else { return };
        self.gone = false;
        if kind == Kind::Usb {
            self.drive_of_file();
        }
        self.go(if kind == Kind::Phone { View::Phone } else { View::Player }, Some(kind));
        self.straight = true;
    }

    fn radio(&self) -> &Radio {
        if self.kind == Some(Kind::Fm) { &self.fm } else { &self.dab }
    }

    /// The Media page opens: straight to what plays, to the phone when it is
    /// the only source, or to the list of sources.
    pub fn open(&mut self, state: &Value) -> Vec<Action> {
        self.notice.clear();
        self.trying = None;
        self.came_from = None;
        self.ask = None;
        self.gone = false;
        self.first = 0;
        self.overlay = false;
        self.kind = None;
        self.read(state);
        self.failure = failure_of(&state["files"]);
        if self.short_way && self.sources.len() > 1 {
            // What plays, else the sources.
            match self.now() {
                Some((_, true)) => self.to_player(),
                _ => self.go(View::Sources, None),
            }
            return self.look_for_drives();
        }
        let on_air = text(&state["nowPlaying"]["player"]);
        let has = |k: Kind| self.sources.iter().any(|s| s.kind == k);
        let kind = if self.files.playing || (self.files.active && on_air == "files") {
            Some(Kind::Usb)
        } else if self.dab.playing || (self.dab.active && on_air == "dab") {
            Some(Kind::Dab)
        } else if self.fm.playing || (self.fm.active && on_air == "fm") {
            Some(Kind::Fm)
        } else if self.air.active && has(Kind::AirPlay) {
            Some(Kind::AirPlay)
        } else if self.phone_playing || self.sources.len() <= 1 {
            Some(Kind::Phone)
        } else {
            None
        }
        .filter(|k| *k == Kind::Phone || has(*k))
        .filter(|k| *k != Kind::Dab || !self.slow);
        match kind {
            Some(Kind::Phone) => self.go(View::Phone, Some(Kind::Phone)),
            Some(Kind::Usb) => {
                self.drive_of_file();
                self.go(View::Player, Some(Kind::Usb));
            }
            Some(k) => {
                self.kind = Some(k);
                self.read(state);
                let scans = self.scan.is_some() && k != Kind::AirPlay;
                self.go(if scans { View::Stations } else { View::Player }, Some(k));
            }
            None if self.sources.len() <= 1 => self.go(View::Phone, Some(Kind::Phone)),
            None => self.go(View::Sources, None),
        }
        self.look_for_drives()
    }

    /// Core's drive scan and radio wait after a start until something is asked
    /// of them. Opening a folder (the same, or none) changes nothing that plays.
    fn look_for_drives(&mut self) -> Vec<Action> {
        if self.asked.is_some() || self.sources.iter().any(|s| s.kind != Kind::Phone && s.kind != Kind::AirPlay) {
            return Vec::new();
        }
        self.asked = Some(Instant::now());
        self.looks = true;
        let path = self.folder.as_ref().map(|f| f.path.clone()).unwrap_or_default();
        vec![Action::FilesOpen { path }]
    }

    /// Another core: it has to be asked again.
    pub fn new_core(&mut self) {
        self.asked = None;
        self.seek = None;
    }

    /// Core was just asked for drives and has none yet.
    pub fn looking(&self) -> bool {
        self.looks && !self.sources.iter().any(|s| s.kind == Kind::Usb)
    }

    /// The drive the loaded file is on becomes the open one.
    fn drive_of_file(&mut self) {
        let file = self.files.file.clone().unwrap_or_default();
        let on = self
            .sources
            .iter()
            .filter(|s| s.kind == Kind::Usb)
            .find(|s| below(&file, &s.root))
            .or_else(|| self.sources.iter().find(|s| s.kind == Kind::Usb));
        if let Some(s) = on {
            (self.name, self.root) = (s.name.clone(), s.root.clone());
        }
    }

    /// Another view, with the focus where it starts there.
    fn go(&mut self, view: View, kind: Option<Kind>) {
        self.view = view;
        self.kind = kind;
        self.straight = false;
        self.first = 0;
        let start = match view {
            View::Player | View::Video => self.stop_of(Stop::Play).unwrap_or(0),
            View::Stations => self.tuned_stop(),
            View::Files => self.file_stop(),
            View::Sources => 1,
            View::Phone => self.phone_stop(),
        };
        self.set_focus(start);
    }

    /// Where the phone's page starts: on the small panel its play button (after Back
    /// and previous), as the player does; else Back.
    fn phone_stop(&self) -> usize {
        if self.short_way { 2 } else { 0 }
    }

    pub fn set_focus(&mut self, stop: usize) {
        self.focus = Some(stop);
        self.reveal(stop);
    }

    /// The window moves so that the row at `stop` is in it. Returns whether it moved.
    pub fn reveal(&mut self, stop: usize) -> bool {
        let before = self.first;
        let (n, fit) = (self.items().len(), self.fit.max(1));
        match stop.checked_sub(1) {
            None => self.first = 0,
            Some(row) if row < self.first => self.first = row,
            Some(row) if row >= self.first + fit => self.first = row + 1 - fit,
            _ => {}
        }
        self.first = self.first.min(n.saturating_sub(fit));
        self.first != before
    }

    /// A finger moves the list by `rows`; the focus stays in the window.
    pub fn scroll(&mut self, rows: i32, stop: usize) -> bool {
        let (n, fit) = (self.items().len(), self.fit.max(1));
        let last = n.saturating_sub(fit) as i64;
        let to = (self.first as i64 + i64::from(rows)).clamp(0, last) as usize;
        if to == self.first {
            return false;
        }
        self.first = to;
        self.focus = Some(stop.clamp(to + 1, (to + fit).min(n)));
        true
    }

    fn stop_of(&self, stop: Stop) -> Option<usize> {
        self.stops().iter().position(|s| *s == stop)
    }

    fn row_stop(&self, item: impl Fn(&Item) -> bool) -> Option<usize> {
        self.items().iter().position(item).map(|i| i + 1)
    }

    /// The tuned station's row, else the first station, else the first row.
    fn tuned_stop(&self) -> usize {
        let tuned = self.radio().tuned;
        self.row_stop(|i| matches!(i, Item::Station(id) if Some(*id) == tuned))
            .or_else(|| self.row_stop(|i| matches!(i, Item::Station(_))))
            .unwrap_or(usize::from(!self.items().is_empty()))
    }

    /// The row a folder opens on: the folder it was left to, the file that
    /// is loaded, else the first entry.
    fn file_stop(&self) -> usize {
        let Some(f) = &self.folder else { return 0 };
        let wanted = self
            .came_from
            .as_deref()
            .or(self.files.file.as_deref().filter(|_| self.files.active));
        let at = wanted.and_then(|p| f.entries.iter().position(|e| e.path == p));
        self.row_stop(|i| *i == Item::Entry(at.unwrap_or(0))).unwrap_or(0)
    }

    /// The open folder, if it is one of the open drive.
    pub fn open_folder(&self) -> Option<&Folder> {
        self.folder.as_ref().filter(|f| !self.gone && below(&f.path, &self.root))
    }

    pub fn items(&self) -> Vec<Item> {
        match self.view {
            View::Sources => {
                let first = self.now().filter(|_| self.short_way).map(|_| Item::Playing);
                first.into_iter().chain((0..self.sources.len()).map(Item::Source)).collect()
            }
            View::Files => {
                let n = self.open_folder().map_or(0, |f| f.entries.len());
                let now = self.files.active && !self.gone && !self.short_way;
                now.then_some(Item::Now)
                    .into_iter()
                    .chain((0..n).map(Item::Entry))
                    .collect()
            }
            View::Stations if self.gone || self.slow => Vec::new(),
            View::Stations => std::iter::once(Item::Scan)
                .chain(self.radio().stations.iter().map(|s| Item::Station(s.id)))
                .collect(),
            View::Phone | View::Player | View::Video => Vec::new(),
        }
    }

    pub fn stops(&self) -> &'static [Stop] {
        use Stop::*;
        match (self.view, self.kind) {
            (View::Player, Some(Kind::Usb)) => &[Back, Shuffle, Prev, Play, Next, Repeat, Seek],
            (View::Player, Some(Kind::Dab | Kind::Fm)) => &[Back, Prev, Play, Next, Star],
            (View::Player, Some(Kind::AirPlay)) if self.air.video => &[Back, Prev, Play, Next, Picture],
            (View::Player, Some(Kind::AirPlay)) if self.air.active => &[Back, Prev, Play, Next],
            (View::Video, Some(Kind::Usb)) => &[Back, Prev, Play, Next, Seek],
            _ => &[Back],
        }
    }

    /// How many knob stops the view has, Back included.
    pub fn count(&self) -> usize {
        match self.view {
            View::Sources | View::Files | View::Stations => 1 + self.items().len(),
            _ => self.stops().len(),
        }
    }

    /// Whether the stop is the seek bar (a push takes the knob, turning seeks).
    pub fn seeks(&self, stop: usize) -> bool {
        self.stops().get(stop) == Some(&Stop::Seek) && self.files.duration_ms > 0
    }

    /// Core's state changed while the page is open; `stop` has the focus.
    pub fn follow(&mut self, state: &Value, stop: usize, now: Instant) -> Vec<Action> {
        let before = stop.checked_sub(1).and_then(|i| self.items().get(i).copied());
        let old_folder = self.folder.as_ref().map(|f| f.path.clone());
        let was_playing = self.files.playing;
        let had_airplay = self.air.active;
        self.read(state);
        if self.view == View::Phone {
            // Drives that turn up while the page has just opened on the phone
            // for want of them: the list, unless the phone plays or is used.
            let fresh = self.asked.is_some_and(|t| now < t + LOOKING);
            if fresh && stop == self.phone_stop() && !self.phone_playing && self.sources.len() > 1 {
                self.asked = Some(now - LOOKING);
                self.go(View::Sources, None);
            }
            return Vec::new();
        }
        let mut out = Vec::new();
        self.follow_presence();
        self.follow_failure(&state["files"]);
        self.follow_video(&mut out);
        if self.view == View::Player && self.kind == Some(Kind::AirPlay) && self.air.active && !had_airplay {
            // A phone connected: from the way there to its buttons.
            self.set_focus(self.stop_of(Stop::Play).unwrap_or(0));
        }
        if self.view == View::Video && self.kind == Some(Kind::Usb) && was_playing != self.files.playing {
            // Paused: the controls stay. Running again: they go after a while.
            self.until = self.files.playing.then(|| now + OVERLAY);
            self.overlay |= !self.files.playing;
        }
        // The focus: a new folder starts afresh, a list that shifted keeps its row.
        if self.view == View::Files && old_folder != self.folder.as_ref().map(|f| f.path.clone()) {
            self.first = 0;
            self.set_focus(self.file_stop());
            self.came_from = None;
        } else if self.focus.is_none()
            && let Some(item) = before
        {
            let n = self.items().len();
            let at = self.row_stop(|i| *i == item).unwrap_or(stop.min(n));
            if at != stop {
                self.set_focus(at);
            } else {
                self.reveal(stop);
            }
        } else if self.focus.is_none() && stop >= self.count() {
            self.set_focus(self.count() - 1);
        }
        out
    }

    /// The open drive or receiver went, or is back.
    fn follow_presence(&mut self) {
        let here = match self.kind {
            Some(Kind::Usb) => self.sources.iter().any(|s| s.kind == Kind::Usb && s.root == self.root),
            Some(Kind::Dab) => self.dab.receiver,
            Some(Kind::Fm) => self.fm.receiver,
            _ => true,
        };
        if here == !self.gone {
            return;
        }
        self.gone = !here;
        if here {
            return;
        }
        self.trying = None;
        self.notice.clear();
        self.ask = None;
        let list = if self.kind == Some(Kind::Usb) { View::Files } else { View::Stations };
        let kind = self.kind;
        self.go(list, kind);
        self.set_focus(0);
    }

    fn cannot(&mut self, path: &str, why: &str) {
        // With a reason core has stopped and the focus is on the file: no name.
        self.notice = match file_name(path) {
            _ if !why.is_empty() => format!("Can't play this: {why}"),
            "" => "This file can't be played".into(),
            name => format!("Can't play {name}"),
        };
    }

    /// A file that cannot be played. Core skips it, or stops when it was the
    /// last; where core names the reason (`failure_of`) that is said too.
    fn follow_failure(&mut self, files: &Value) {
        let why = failure_of(files);
        let again = self.trying.as_ref().is_some_and(|t| self.files.file.as_deref() == Some(t.path.as_str()));
        let named = !why.is_empty() && !self.files.active && (why != self.failure || again);
        self.failure.clone_from(&why);
        let mut failed = None;
        if let Some(t) = &mut self.trying {
            let ours = self.files.active && self.files.file.as_deref() == Some(t.path.as_str());
            if ours && self.files.playing && (self.files.elapsed_ms > 0 || self.files.duration_ms > 0) && !named {
                self.trying = None;
            } else if ours && !named {
                t.seen = true;
            } else if t.seen || named {
                failed = Some(t.path.clone());
                self.trying = None;
            }
        } else if named {
            failed = Some(self.files.file.clone().unwrap_or_default());
        }
        let Some(path) = failed else { return };
        self.cannot(&path, &why);
        if !self.files.active && self.kind == Some(Kind::Usb) && matches!(self.view, View::Player | View::Video) {
            // The folder, on the file that failed.
            self.came_from = Some(path);
            self.go(View::Files, Some(Kind::Usb));
            self.came_from = None;
        }
    }

    fn follow_video(&mut self, out: &mut Vec<Action>) {
        match (self.view, self.kind) {
            // The next file of a folder is a film: its picture, once that was allowed.
            (View::Player, Some(Kind::Usb)) if film(&self.files) && self.trying.is_none() => {
                if self.parked {
                    self.show_video(Kind::Usb);
                } else if self.ask.is_none() {
                    out.push(Action::FilesPause);
                    self.ask = Some(Ask::new(Then::Film));
                }
            }
            // The film ended or was given up.
            (View::Video, Some(Kind::Usb)) if !self.files.video && self.trying.is_none() => {
                let to = if self.files.active { View::Player } else { View::Files };
                self.go(to, Some(Kind::Usb));
            }
            (View::Video, Some(Kind::AirPlay)) if !self.air.video => {
                self.go(View::Player, Some(Kind::AirPlay));
            }
            _ => {}
        }
        if self.ask.as_ref().is_some_and(|a| a.then == Then::AirPlay) && !self.air.video {
            self.ask = None;
        }
    }

    fn show_video(&mut self, kind: Kind) {
        self.go(View::Video, Some(kind));
        self.overlay = true;
        self.until = None;
    }

    /// The controls show from now on for a while (a knob step, a push, a touch).
    pub fn wake(&mut self, now: Instant) -> bool {
        let shown = std::mem::replace(&mut self.overlay, true);
        let runs = self.kind == Some(Kind::AirPlay) || self.files.playing;
        self.until = runs.then(|| now + OVERLAY);
        if !shown && self.view == View::Video {
            self.focus = Some(self.stop_of(Stop::Play).unwrap_or(0));
        }
        !shown
    }

    pub fn hide(&mut self) {
        self.overlay = false;
        self.until = None;
    }

    /// When to come back to hide the controls; `None`: nothing to wait for.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let until = match self.view {
            View::Video if self.overlay => self.until?,
            View::Sources if self.looking() => self.asked? + LOOKING,
            _ => return None,
        };
        Some(until.saturating_duration_since(now))
    }

    /// Hides the controls when their time is up. Returns whether it did.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.wait(now) != Some(Duration::ZERO) {
            return false;
        }
        match self.view {
            View::Video => self.hide(),
            _ => self.looks = false,
        }
        true
    }

    /// The picture is on the video layer: the page leaves it uncovered.
    pub fn through(&self) -> bool {
        self.view == View::Video
            && !self.held
            && match self.kind {
                Some(Kind::AirPlay) => self.air.video,
                _ => self.files.video && !self.gone,
            }
    }

    /// Core is to put AirPlay's picture on the screen.
    pub fn wants_projection(&self) -> bool {
        self.view == View::Video && self.kind == Some(Kind::AirPlay) && self.air.video
    }

    /// AirPlay's picture came: its page, and the question or the picture.
    pub fn airplay_came(&mut self) {
        self.air.active = true;
        self.air.video = true;
        self.go(View::Player, Some(Kind::AirPlay));
        self.asked_from = self.stop_of(Stop::Picture).unwrap_or(0);
        self.picture(Then::AirPlay);
    }

    /// Asks once per start of this program, else goes ahead.
    fn picture(&mut self, then: Then) -> Vec<Action> {
        if self.parked {
            return self.allowed(then);
        }
        self.ask = Some(Ask::new(then));
        Vec::new()
    }

    fn allowed(&mut self, then: Then) -> Vec<Action> {
        match then {
            Then::Play(path) => {
                self.trying = Some(Trying {
                    path: path.clone(),
                    seen: false,
                });
                self.show_video(Kind::Usb);
                vec![Action::FilesPlay { path }]
            }
            Then::Film => {
                // (The phone's picture took the layer meanwhile: it opens again.)
                self.trying = self.files.file.clone().filter(|_| !self.files.video).map(|path| Trying { path, seen: false });
                self.show_video(Kind::Usb);
                vec![Action::FilesResume]
            }
            Then::AirPlay => {
                self.show_video(Kind::AirPlay);
                Vec::new()
            }
        }
    }

    /// The question's answer.
    pub fn answered(&mut self, parked: bool) -> Vec<Action> {
        let Some(ask) = self.ask.take() else {
            return Vec::new();
        };
        if !parked {
            return Vec::new();
        }
        self.parked = true;
        self.allowed(ask.then)
    }

    fn enter(&mut self, i: usize) -> Vec<Action> {
        let Some(src) = self.sources.get(i).cloned() else {
            return Vec::new();
        };
        self.gone = false;
        match src.kind {
            Kind::Phone => {
                self.go(View::Phone, Some(Kind::Phone));
                let here = self.files.playing || self.dab.playing || self.fm.playing;
                if here { vec![Action::PhoneResume] } else { Vec::new() }
            }
            Kind::Usb => {
                (self.name, self.root) = (src.name, src.root);
                let file = self.files.file.as_deref().unwrap_or_default();
                // On the small panel always the folders: what plays has a row of its own.
                if !self.short_way && self.files.active && below(file, &self.root) {
                    self.go(View::Player, Some(Kind::Usb));
                    return Vec::new();
                }
                self.came_from = None;
                self.go(View::Files, Some(Kind::Usb));
                vec![Action::FilesOpen {
                    path: self.root.clone(),
                }]
            }
            Kind::Dab | Kind::Fm => {
                self.go(View::Stations, Some(src.kind));
                let r = self.radio();
                if self.short_way || self.slow || r.playing || r.stations.is_empty() || self.scan.is_some() {
                    return Vec::new();
                }
                vec![self.resume()]
            }
            Kind::AirPlay => {
                self.go(View::Player, Some(Kind::AirPlay));
                Vec::new()
            }
        }
    }

    fn resume(&self) -> Action {
        match self.kind {
            Some(Kind::Fm) => Action::FmResume,
            Some(Kind::Usb) => Action::FilesResume,
            _ => Action::DabResume,
        }
    }

    /// A push or a touch on a stop.
    pub fn activate(&mut self, stop: usize) -> Step {
        self.notice.clear();
        self.asked_from = stop;
        if stop == 0 {
            return self.back();
        }
        if matches!(self.view, View::Player | View::Video) {
            return match self.stops().get(stop).copied() {
                Some(s) => Step::acts(self.press(s)),
                None => Step::default(),
            };
        }
        let Some(item) = self.items().get(stop - 1).copied() else {
            return Step::default();
        };
        Step::acts(match item {
            Item::Playing => {
                self.to_player();
                Vec::new()
            }
            Item::Source(i) => self.enter(i),
            Item::Now => {
                self.go(View::Player, Some(Kind::Usb));
                Vec::new()
            }
            Item::Entry(i) => self.open_entry(i),
            Item::Scan if self.scan.is_some() => vec![Action::DabStopScan],
            Item::Scan if self.kind == Some(Kind::Fm) => vec![Action::FmScan],
            Item::Scan => vec![Action::DabScan],
            Item::Station(id) => {
                let r = self.radio();
                let (tuned, playing) = (r.tuned == Some(id), r.playing);
                let kind = self.kind.unwrap_or(Kind::Dab);
                self.go(View::Player, Some(kind));
                if tuned && playing { Vec::new() } else { vec![tune(kind, id)] }
            }
        })
    }

    fn open_entry(&mut self, i: usize) -> Vec<Action> {
        let Some(e) = self.open_folder().and_then(|f| f.entries.get(i)).cloned() else {
            return Vec::new();
        };
        if e.folder {
            self.came_from = None;
            return vec![Action::FilesOpen { path: e.path }];
        }
        let loaded = self.files.active && self.files.file.as_deref() == Some(e.path.as_str());
        if e.video {
            let then = if loaded { Then::Film } else { Then::Play(e.path) };
            return self.picture(then);
        }
        self.go(View::Player, Some(Kind::Usb));
        if loaded {
            return if self.files.playing { Vec::new() } else { vec![Action::FilesResume] };
        }
        self.trying = Some(Trying {
            path: e.path.clone(),
            seen: false,
        });
        vec![Action::FilesPlay { path: e.path }]
    }

    /// A button of the player or of the video's controls.
    pub fn press(&mut self, stop: Stop) -> Vec<Action> {
        let media = |control| vec![Action::Media { control }];
        match (stop, self.kind) {
            (Stop::Back | Stop::Seek, _) => Vec::new(),
            (Stop::Picture, _) => self.picture(Then::AirPlay),
            (Stop::Star, Some(kind)) => {
                let r = self.radio();
                let Some(id) = r.tuned else { return Vec::new() };
                let favorite = !r.tuned_favorite;
                vec![match kind {
                    Kind::Fm => Action::FmFavorite { khz: id, favorite },
                    _ => Action::DabFavorite {
                        service_id: id,
                        favorite,
                    },
                }]
            }
            (Stop::Shuffle, _) => vec![Action::FilesShuffle],
            (Stop::Repeat, _) => vec![Action::FilesRepeat],
            (Stop::Prev | Stop::Next, Some(Kind::Usb)) => {
                self.trying = None;
                media(if stop == Stop::Next { MediaControl::Next } else { MediaControl::Prev })
            }
            (Stop::Play, Some(Kind::Usb)) if self.files.playing => vec![Action::FilesPause],
            // A film's picture comes with it.
            (Stop::Play, Some(Kind::Usb)) if self.is_film() && self.view == View::Player => {
                self.picture(Then::Film)
            }
            (Stop::Play, Some(Kind::Usb)) => vec![Action::FilesResume],
            (Stop::Prev | Stop::Next, Some(kind @ (Kind::Dab | Kind::Fm))) => {
                let by = if stop == Stop::Next { 1 } else { -1 };
                neighbour(self.radio(), by).map(|id| tune(kind, id)).into_iter().collect()
            }
            (Stop::Play, Some(Kind::Dab | Kind::Fm)) if self.radio().playing => vec![Action::DabPause],
            (Stop::Play, Some(Kind::Dab | Kind::Fm)) => vec![self.resume()],
            (_, Some(Kind::AirPlay)) => vec![Action::PhoneMedia {
                control: match stop {
                    Stop::Prev => MediaControl::Prev,
                    Stop::Next => MediaControl::Next,
                    _ => MediaControl::PlayPause,
                },
            }],
            _ => Vec::new(),
        }
    }

    /// The loaded file is a film, also while its picture is not up.
    fn is_film(&self) -> bool {
        let file = self.files.file.as_deref();
        let entries = self.folder.as_ref().map_or(&[][..], |f| &f.entries);
        self.files.video || entries.iter().any(|e| e.video && Some(e.path.as_str()) == file)
    }

    /// The seek bar, by the knob: core is asked when it rests (`seek_due`).
    pub fn seek_steps(&mut self, steps: i32, now: Instant) {
        let to = self.seek_ms(i64::from(self.files.elapsed_ms) + i64::from(steps) * SEEK_STEP_MS);
        self.seek = to.map(|ms| (ms, now + SEEK_REST));
    }

    /// The same by a touch (`share` of the length), at once.
    pub fn seek_share(&mut self, share: f32) -> Option<Action> {
        self.seek = None;
        let ms = self.seek_ms((f64::from(self.files.duration_ms) * f64::from(share)) as i64)?;
        Some(Action::FilesSeek { ms })
    }

    fn seek_ms(&mut self, ms: i64) -> Option<u32> {
        if self.kind != Some(Kind::Usb) || self.files.duration_ms == 0 {
            return None;
        }
        let ms = ms.clamp(0, i64::from(self.files.duration_ms)) as u32;
        // Shown at once; core's next state has the real one.
        self.files.elapsed_ms = ms;
        Some(ms)
    }

    /// The knob's seek that core was not asked for yet; taken, so that it is asked once.
    pub fn take_seek(&mut self) -> Option<Action> {
        self.seek.take().map(|(ms, _)| Action::FilesSeek { ms })
    }

    /// How long until the knob has rested.
    pub fn seek_wait(&self, now: Instant) -> Option<Duration> {
        self.seek.map(|(_, until)| until.saturating_duration_since(now))
    }

    /// The same once the knob has rested.
    pub fn seek_due(&mut self, now: Instant) -> Option<Action> {
        self.seek_wait(now).filter(Duration::is_zero).and_then(|_| self.take_seek())
    }

    pub fn back(&mut self) -> Step {
        self.notice.clear();
        let leave = Step {
            leave: true,
            ..Step::default()
        };
        match (self.view, self.kind) {
            _ if self.straight => self.to_sources(),
            (View::Sources, _) => leave,
            (View::Phone, _) if self.sources.len() <= 1 => leave,
            (View::Files, _) => {
                let up = self
                    .open_folder()
                    .filter(|f| f.path.trim_end_matches('/') != self.root.trim_end_matches('/'))
                    .and_then(|f| Some((f.path.clone(), f.parent.clone()?)));
                match up {
                    Some((path, parent)) => {
                        self.came_from = Some(path);
                        Step::act(Action::FilesOpen { path: parent })
                    }
                    None => self.to_sources(),
                }
            }
            (View::Player, Some(Kind::Usb)) => Step::acts(self.browse()),
            (View::Video, Some(Kind::Usb)) => {
                self.trying = None;
                let mut actions = vec![Action::FilesPause];
                actions.extend(self.browse());
                Step::acts(actions)
            }
            (View::Video, _) => {
                self.go(View::Player, Some(Kind::AirPlay));
                Step::default()
            }
            (View::Player, Some(kind @ (Kind::Dab | Kind::Fm))) => {
                self.go(View::Stations, Some(kind));
                Step::default()
            }
            _ => self.to_sources(),
        }
    }

    /// The sources, on the one that was open; with the phone alone, Home.
    fn to_sources(&mut self) -> Step {
        let at = self
            .sources
            .iter()
            .position(|s| Some(s.kind) == self.kind && (s.kind != Kind::Usb || s.root == self.root));
        let stop = match at {
            Some(i) if !self.straight => i + 1 + usize::from(self.short_way && self.now().is_some()),
            _ => 1,
        };
        self.gone = false;
        self.go(View::Sources, None);
        self.set_focus(stop);
        Step {
            leave: self.sources.len() <= 1,
            ..Step::default()
        }
    }

    /// The folder of the loaded file, or the one that is open already.
    fn browse(&mut self) -> Vec<Action> {
        self.go(View::Files, Some(Kind::Usb));
        let file = self.files.file.as_deref().unwrap_or_default();
        let dir = dir_of(file).to_string();
        if self.open_folder().is_some_and(|f| f.path == dir || !below(&dir, &self.root)) {
            return Vec::new();
        }
        vec![Action::FilesOpen {
            path: if below(&dir, &self.root) { dir } else { self.root.clone() },
        }]
    }

    /// The Media page is left: a film pauses.
    pub fn left(&mut self) -> Vec<Action> {
        let film = self.view == View::Video && self.kind == Some(Kind::Usb);
        self.view = View::Phone;
        self.ask = None;
        self.overlay = false;
        self.trying = None;
        if film { vec![Action::FilesPause] } else { Vec::new() }
    }

    /// The reverse view covers the page: a film pauses, its page stays.
    pub fn covered(&mut self) -> Vec<Action> {
        if self.view != View::Video || self.kind != Some(Kind::Usb) || !self.files.playing {
            return Vec::new();
        }
        self.files.playing = false;
        self.overlay = true;
        self.until = None;
        vec![Action::FilesPause]
    }

    /// CarPlay takes the video layer: the film's folder, or AirPlay's page.
    pub fn give_way(&mut self) {
        self.trying = None;
        self.hide();
        match self.kind {
            Some(Kind::AirPlay) => self.go(View::Player, Some(Kind::AirPlay)),
            _ => self.go(View::Files, Some(Kind::Usb)),
        }
    }

    /// The list's title.
    pub fn title(&self) -> String {
        let source = match self.kind {
            Some(Kind::Usb) if self.name.is_empty() => "USB drive",
            Some(Kind::Usb) => &self.name,
            Some(Kind::Dab) => "DAB+ radio",
            Some(Kind::Fm) => "FM radio",
            Some(Kind::AirPlay) => "AirPlay",
            Some(Kind::Phone) | None => "Media",
        };
        match (self.view, self.open_folder()) {
            (View::Files, Some(f)) if f.path != self.root && !f.name.is_empty() => f.name.clone(),
            _ => source.to_string(),
        }
    }

    /// What an empty list says: a heading and a line.
    pub fn message(&self) -> Option<(&'static str, &'static str)> {
        match self.view {
            View::Files if self.gone => Some(("The USB drive was removed", "Put it back in to go on.")),
            View::Files => match self.open_folder() {
                None => Some(("Reading the USB drive", "")),
                Some(f) if !f.entries.is_empty() => None,
                Some(f) if f.path == self.root => {
                    Some(("Nothing to play on this drive", "Copy music or MP4 videos to it."))
                }
                Some(_) => Some(("Nothing to play in this folder", "")),
            },
            View::Stations if self.gone => Some(("No radio receiver", "Plug the USB receiver in.")),
            View::Stations if self.slow => Some((
                "This stick is too slow for DAB+ on this unit",
                "It takes a DAB+ stick that decodes by itself.",
            )),
            View::Stations if self.radio().stations.is_empty() => Some(match self.scan {
                Some(_) => ("Looking for stations", "This takes a few minutes."),
                None => ("No stations yet", "Scan to find the stations here."),
            }),
            _ => None,
        }
    }

    /// The now playing page's three lines.
    pub fn heading(&self, now: (&str, &str, &str)) -> (String, String, String) {
        match self.kind {
            Some(Kind::Usb) => {
                let f = &self.files;
                let title = if f.title.is_empty() {
                    file_name(f.file.as_deref().unwrap_or_default()).to_string()
                } else {
                    f.title.clone()
                };
                (title, f.artist.clone(), f.album.clone())
            }
            Some(Kind::Dab | Kind::Fm) => {
                let r = self.radio();
                let title = r.title.clone().unwrap_or_else(|| self.title());
                let place = if r.stereo { format!("{} · Stereo", r.ensemble) } else { r.ensemble.clone() };
                (title, r.text.trim().to_string(), place)
            }
            _ => (now.0.into(), now.1.into(), now.2.into()),
        }
    }

    pub fn tuned(&self) -> &Radio {
        self.radio()
    }
}

/// A film runs and has the video layer.
fn film(f: &Files) -> bool {
    f.video && f.playing
}

#[cfg(test)]
#[path = "menu_tests.rs"]
mod tests;
