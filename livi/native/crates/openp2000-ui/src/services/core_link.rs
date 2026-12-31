// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The framebuffer UI as a client of a running `livi-core` (`--core`).
//!
//! It follows what LIVI's desktop UI does over the same socket
//! (`livi-ui/src/follow.rs`, `main.rs: reported`, `keys_ui.rs`): core says
//! which side is in front on the main screen (`state.front.main`) and whether
//! a phone session exists (`state.sessions.active`); the UI asks for a side
//! with `Action::Show` and sends the keys that belong to the phone as
//! `Input::Key`. Nothing here draws: the caller owns the Slint window.
//!
//! Keys arrive as the MCU listener's names (`{"key":"Back","pressed":true}`),
//! the same lines `openp2000-keys` reads, so this UI takes that bridge's place
//! while it runs (a FIFO has one reader).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use livi_core_client::{Client, Event, wait_for_socket};
use livi_core_proto::state::Front;
use serde_json::Value;

use crate::core_state::{Status, redraws_settings};
use crate::media;
use crate::pairing;

/// A change of these top-level keys is the controller's to follow
/// (`Msg::State`): what the settings pages draw, and a pairing request, which
/// is shown over whatever page is in front. Without the second the request
/// waited, unseen, until a page that reads the whole state (Settings) opened.
fn follows_change(keys: &BTreeSet<String>) -> bool {
    redraws_settings(keys) || pairing::changed(keys)
}

/// The Media page is open: only then are the changes it shows passed on
/// (`Msg::Media`). A song's position alone changes once a second, also while
/// CarPlay has the screen.
pub static MEDIA_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether a change of these top-level keys is the Media page's (`media.rs`);
/// nothing is while it is closed.
fn media_change(keys: &BTreeSet<String>, open: bool) -> bool {
    open && ["", "files", "library", "nowPlaying", "dab", "fm", "sessions", "config"]
        .iter()
        .any(|k| keys.contains(*k))
}

/// A steering wheel key for the next (`true`) or previous track.
pub fn wheel(name: &str) -> Option<bool> {
    match name.to_ascii_lowercase().as_str() {
        "next" | "nexttrack" => Some(true),
        "previous" | "prev" | "prevtrack" => Some(false),
        _ => None,
    }
}

/// Back held this long leaves the projection for the car's own UI.
pub const LONG_BACK: Duration = Duration::from_millis(700);
const RECONNECT: Duration = Duration::from_secs(1);
/// Start-up: how long the display is left alone, at most, while a core that
/// answered the connection has not yet sent its state.
pub const CORE_WAIT: Duration = Duration::from_millis(3000);

/// What core's state says that this UI follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    /// `state.front.main`; `None` without a core.
    pub front: Option<Front>,
    /// A phone session exists (`state.sessions.active` is not null).
    pub streaming: bool,
}

impl Seen {
    /// AirPlay's session is not a phone's here: it neither opens the phone's
    /// page nor asks for the projection by itself. Its picture is the Media
    /// page's, after the "parked" question (`Msg::Picture`).
    pub fn of(state: &Value) -> Self {
        if state["sessions"]["active"] == "airplay" {
            return Self {
                front: Some(Front::Livi),
                streaming: false,
            };
        }
        Self {
            front: serde_json::from_value(state["front"]["main"].clone()).ok(),
            streaming: !state["sessions"]["active"].is_null(),
        }
    }
}

/// How the phone is shown: no session, a session without a picture yet, or
/// a session whose picture exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    None,
    Connected,
    Streaming,
}

/// The phone's side of the screen as this UI follows it.
///
/// Core reports a session (`sessions.active`) as soon as the phone has
/// started one over Bluetooth, seconds before its video stream exists; core
/// itself puts the projection in front only once that stream is there
/// (`livi-core/src/projection/screens.rs: front_main`). The UI used to open
/// its projection page, which is transparent while a phone streams, at the
/// session's start: on the P2000 that showed the empty video layer, a black
/// screen, until the first picture (and for good if the video never came).
/// Now a new session only asks core for the projection (`pending`); the
/// page follows `front.main`, and the page is drawn as the phone's
/// (transparent) only once this session has had a picture (`video`).
///
/// OpenP2000: the media host also marks its first picture (`picture_mark.rs`).
/// Core took that up 3.4-6.4 s late on the car, so a pending session's page is
/// shown as the phone's at the host's mark already (`early`), until core says
/// the same or the session ends.
#[derive(Debug, Default)]
pub struct Phone {
    video: bool,
    pending: bool,
    early: bool,
}

impl Phone {
    /// Takes core's new state (`now`) after `before`.
    pub fn follow(&mut self, before: Seen, now: Seen) {
        if !now.streaming {
            *self = Self::default();
            return;
        }
        // A session that starts while this UI follows core; not one that
        // already ran behind the UI when the UI (re)started.
        if !before.streaming && before.front.is_some() {
            self.pending = true;
        }
        if now.front == Some(Front::Projection) {
            self.video = true;
            self.pending = false;
            self.early = false;
        }
    }

    /// OpenP2000: the host's first picture is on the layer, for the session
    /// that waits for it: true if that changes what is shown (the phone's
    /// page, before core puts the projection in front).
    pub fn picture_on_layer(&mut self) -> bool {
        if !self.pending || self.video || self.early {
            return false;
        }
        self.early = true;
        true
    }

    /// What is in front as this UI shows it: core's side, or the projection
    /// at the host's picture mark while core has not said so yet.
    pub fn front(&self, now: Seen) -> Option<Front> {
        if self.early && now.streaming {
            Some(Front::Projection)
        } else {
            now.front
        }
    }

    pub fn look(&self, now: Seen) -> Look {
        match (now.streaming, self.video || self.early) {
            (false, _) => Look::None,
            (true, false) => Look::Connected,
            (true, true) => Look::Streaming,
        }
    }

    /// The UI is to ask core for the projection although its own page is
    /// not the phone's yet: a new session waits for its first picture.
    pub fn pending(&self) -> bool {
        self.pending
    }
}

/// Both ends of the channel the `--core` loop reads.
pub type Channel = (Sender<Msg>, mpsc::Receiver<Msg>);

/// At most this many messages that were already waiting are applied before
/// the `--core` loop draws, so that a steady stream cannot hold a frame back.
pub const COALESCE: usize = 64;

/// The next message that is already waiting while the `--core` loop owes a
/// frame (`taken`: how many it applied since its last frame), or `None` when
/// it is time to draw. A knob turned fast queues its detents while a frame is
/// drawn; one frame for each would leave the screen further behind the knob
/// with every frame, one frame for all of them shows where the knob is now.
pub fn waiting(rx: &mpsc::Receiver<Msg>, taken: &mut usize) -> Option<Msg> {
    if *taken < COALESCE
        && let Ok(msg) = rx.try_recv()
    {
        *taken += 1;
        return Some(msg);
    }
    *taken = 0;
    None
}

#[derive(Debug)]
pub enum Msg {
    /// A line from stdin, and when it came: a frame may keep it waiting.
    Line(String, Instant),
    InputClosed,
    /// The first connection attempt failed: no core is running (yet).
    Absent,
    Connected(Client),
    Seen(Seen),
    /// Core's state changed in a part the settings pages or the status show.
    State,
    /// Core's state changed in a part the open Media page shows (`media.rs`).
    Media,
    /// AirPlay's picture came or went.
    Picture(bool),
    /// A helper thread finished something the open settings page shows (the Car Setting page).
    Redraw,
    /// The cover thread finished a picture (`artwork::Loader`).
    Cover,
    /// Nothing arrived for a while: step the connecting overlay.
    Tick,
    Gone(String),
}

/// Where one key event goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// To the UI's own focus handling, under this simulator key name.
    Ui(&'static str),
    /// To core, as the code the user's bindings give the action.
    Core { code: String, down: bool },
    /// To core as a press and a release at once.
    CoreTap(String),
    /// Leave the projection for the UI's home page.
    Leave,
    Drop,
}

/// The core key bindings a listener name stands for, first bound one wins
/// (rotation falls back to the directional binding, as in `openp2000-keys`).
fn bindings_of(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "left" | "tiltleft" => &["left"],
        "right" | "tiltright" => &["right"],
        "up" | "tiltup" => &["up"],
        "down" | "tiltdown" => &["down"],
        "rotateleft" | "knobleft" => &["knobLeft", "left"],
        "rotateright" | "knobright" => &["knobRight", "right"],
        "enter" | "select" | "push" => &["selectDown"],
        "back" | "escape" => &["back"],
        "next" | "nexttrack" => &["next"],
        "previous" | "prev" | "prevtrack" => &["prev"],
        "voice" | "siri" => &["voiceAssistant"],
        _ => return None,
    })
}

fn code_for(config: &Value, name: &str) -> Option<String> {
    bindings_of(name)?
        .iter()
        .filter_map(|binding| config["bindings"][*binding].as_str())
        .find(|code| !code.is_empty())
        .map(str::to_string)
}

/// The simulator key a listener name means while the UI has the screen.
pub fn ui_key(name: &str) -> Option<&'static str> {
    Some(match name {
        "left" | "tiltleft" | "rotateleft" | "knobleft" => "Left",
        "right" | "tiltright" | "rotateright" | "knobright" => "Right",
        "up" | "tiltup" => "Up",
        "down" | "tiltdown" => "Down",
        "enter" | "select" | "push" => "Enter",
        "back" | "escape" => "Back",
        "home" | "menu" => "Home",
        _ => return None,
    })
}

/// Media and voice keys reach the phone from any page (core lets them
/// through behind the UI: `livi-core/src/projection.rs: works_behind`).
fn works_behind(name: &str) -> bool {
    matches!(
        name,
        "next" | "nexttrack" | "previous" | "prev" | "prevtrack" | "voice" | "siri"
    )
}

#[derive(Debug, Default)]
pub struct Keys {
    back_down: Option<Instant>,
    /// Keys that are down, and whether the press went to the UI (else core).
    down: std::collections::HashMap<String, bool>,
}

impl Keys {
    /// `projection`: the phone's picture has the screen. Then every key is
    /// the phone's, except Home/Menu and a long Back, which leave it. Back is
    /// sent on release so that a long press can be told apart; core acts on
    /// the press of a CarPlay key only, so the delay is the press length.
    pub fn route(
        &mut self,
        name: &str,
        pressed: bool,
        projection: bool,
        config: &Value,
        now: Instant,
    ) -> Route {
        let name = name.to_ascii_lowercase();
        let name = name.as_str();
        let to_core =
            |down| code_for(config, name).map_or(Route::Drop, |code| Route::Core { code, down });
        // A release goes where its press went, whichever side has the screen
        // by now. Selecting the CarPlay tile changes sides between the two:
        // without its release the UI took the next push of the knob for a
        // repeat and ignored it.
        if !pressed && let Some(to_ui) = self.down.remove(name) {
            return match ui_key(name) {
                Some(key) if to_ui => Route::Ui(key),
                _ => to_core(false),
            };
        }
        let route = self.route_now(name, pressed, projection, config, now);
        if pressed {
            match route {
                Route::Ui(_) => drop(self.down.insert(name.to_string(), true)),
                Route::Core { .. } => drop(self.down.insert(name.to_string(), false)),
                _ => {}
            }
        }
        route
    }

    fn route_now(
        &mut self,
        name: &str,
        pressed: bool,
        projection: bool,
        config: &Value,
        now: Instant,
    ) -> Route {
        let to_core =
            |down| code_for(config, name).map_or(Route::Drop, |code| Route::Core { code, down });
        if !projection {
            self.back_down = None;
            if works_behind(name) {
                return to_core(pressed);
            }
            return ui_key(name).map_or(Route::Drop, Route::Ui);
        }
        match name {
            "home" | "menu" if pressed => Route::Leave,
            "home" | "menu" => Route::Drop,
            "back" | "escape" if pressed => {
                self.back_down = Some(now);
                Route::Drop
            }
            "back" | "escape" => match self.back_down.take() {
                Some(since) if now.saturating_duration_since(since) >= LONG_BACK => Route::Leave,
                Some(_) => code_for(config, name).map_or(Route::Drop, Route::CoreTap),
                None => Route::Drop,
            },
            _ => to_core(pressed),
        }
    }
}

/// Start-up of the display. This UI usually starts while the phone's picture
/// is in front, and its first frame used to be the home page, written over
/// the video until core's state arrived (seen on the unit as one flicker).
/// While held, the caller renders but writes nothing; the hold ends with
/// core's first state, with the news that there is no core, or after `wait`.
#[derive(Debug)]
pub struct Hold {
    until: Option<Instant>,
}

impl Hold {
    pub fn new(now: Instant, wait: Duration) -> Self {
        Self {
            until: (!wait.is_zero()).then(|| now + wait),
        }
    }

    pub fn held(&self) -> bool {
        self.until.is_some()
    }

    /// How long to wait for the next message at most; `None` when not held.
    pub fn left(&self, now: Instant) -> Option<Duration> {
        self.until.map(|until| until.saturating_duration_since(now))
    }

    /// Core has spoken (its state, or a refusal), or there is no core.
    pub fn ends_with(&self, msg: &Msg) -> bool {
        self.held() && matches!(msg, Msg::Seen(_) | Msg::Absent | Msg::Gone(_))
    }

    pub fn release(&mut self) {
        self.until = None;
    }
}

/// Connects to core's socket, again after every loss, and reports through
/// `tx`. `Msg::Gone` of one connection always precedes the next `Connected`.
/// If the very first attempt fails, `Msg::Absent` says so at once.
pub fn connect(socket: PathBuf, tx: Sender<Msg>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("core-link".into())
        .spawn(move || {
            let mut first = true;
            loop {
                let stream = if std::mem::take(&mut first) {
                    match std::os::unix::net::UnixStream::connect(&socket) {
                        Ok(stream) => stream,
                        Err(_) => {
                            if tx.send(Msg::Absent).is_err() {
                                return;
                            }
                            continue;
                        }
                    }
                } else {
                    match wait_for_socket(&socket, Duration::from_secs(3600)) {
                        Ok(stream) => stream,
                        Err(_) => continue,
                    }
                };
                let (ended, end) = mpsc::channel::<()>();
                let events = tx.clone();
                let mut status = None;
                let mut picture = false;
                let started = Client::start(stream, "openp2000-ui", move |event, state| {
                    // The settings pages and the status first, then the side
                    // in front: a page that opens is drawn from the new state.
                    let mirror = state.lock().unwrap_or_else(|e| e.into_inner());
                    let state = &mirror.json;
                    if let Event::Welcome { .. } | Event::Changed(_) = &event {
                        let now = Status::of(state);
                        let pages = match &event {
                            Event::Changed(keys) => follows_change(keys),
                            _ => true,
                        };
                        if pages || status.as_ref() != Some(&now) {
                            status = Some(now);
                            let _ = events.send(Msg::State);
                        }
                        let open = MEDIA_OPEN.load(Ordering::Relaxed);
                        if let Event::Changed(keys) = &event
                            && media_change(keys, open)
                        {
                            let _ = events.send(Msg::Media);
                        }
                        let now = media::airplay_picture(state);
                        if std::mem::replace(&mut picture, now) != now {
                            let _ = events.send(Msg::Picture(now));
                        }
                    }
                    let msg = match event {
                        Event::Welcome { .. } => Msg::Seen(Seen::of(state)),
                        Event::Changed(keys)
                            if ["", "front", "sessions"].iter().any(|k| keys.contains(*k)) =>
                        {
                            Msg::Seen(Seen::of(state))
                        }
                        Event::Gone(reason) => {
                            let _ = events.send(Msg::Gone(reason));
                            let _ = ended.send(());
                            return;
                        }
                        _ => return,
                    };
                    let _ = events.send(msg);
                });
                if let Ok(client) = started {
                    if tx.send(Msg::Connected(client)).is_err() {
                        return;
                    }
                    let _ = end.recv();
                }
                std::thread::sleep(RECONNECT);
            }
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn config() -> Value {
        json!({"bindings": {"left": "ArrowLeft", "right": "ArrowRight", "up": "ArrowUp",
            "down": "ArrowDown", "selectDown": "Enter", "back": "Backspace", "home": "KeyH",
            "next": "KeyN", "prev": "KeyB", "voiceAssistant": "KeyV",
            "knobLeft": "", "knobRight": "BracketRight"}})
    }

    fn core(code: &str, down: bool) -> Route {
        Route::Core {
            code: code.into(),
            down,
        }
    }

    #[test]
    fn airplay_neither_opens_the_phones_page_nor_waits_for_its_picture() {
        let state = |active: &str| {
            livi_core_proto::state::State::filled(json!({"front": {"main": "projection"},
                "sessions": {"active": active, "video": true}}))
        };
        let air = Seen::of(&state("airplay"));
        assert_eq!((air.front, air.streaming), (Some(Front::Livi), false));
        let mut phone = Phone::default();
        phone.follow(Seen::default(), air);
        assert!(!phone.pending());
        assert_eq!(Seen::of(&state("carplay")).front, Some(Front::Projection), "CarPlay as before");
    }

    #[test]
    fn a_closed_media_page_costs_nothing_while_a_song_plays() {
        let keys = |k: &str| BTreeSet::from([k.to_string()]);
        for key in ["files", "nowPlaying", "sessions", "dab", "telemetry"] {
            assert!(!media_change(&keys(key), false), "{key}");
        }
        assert!(media_change(&keys("files"), true));
        assert!(!media_change(&keys("telemetry"), true));
    }

    #[test]
    fn the_wheels_names_for_next_and_previous() {
        for (name, want) in [("Next", Some(true)), ("next", Some(true)), ("Prev", Some(false)),
            ("Previous", Some(false)), ("Back", None), ("PlayPause", None)] {
            assert_eq!(wheel(name), want, "{name}");
        }
    }

    #[test]
    fn knob_steps_that_wait_are_applied_together_before_one_frame() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..10 {
            tx.send(Msg::Line(r#"{"key":"Right","pressed":true}"#.into(), Instant::now()))
                .unwrap();
            tx.send(Msg::Line(r#"{"key":"Right","pressed":false}"#.into(), Instant::now()))
                .unwrap();
        }
        let mut taken = 0;
        let mut applied = 0;
        while let Some(msg) = waiting(&rx, &mut taken) {
            assert!(matches!(msg, Msg::Line(..)));
            applied += 1;
        }
        // All twenty lines before the one frame; the count starts again after it.
        assert_eq!((applied, taken), (20, 0));
        assert!(waiting(&rx, &mut taken).is_none(), "nothing left: draw");
        // A message that comes after the frame starts the next batch.
        tx.send(Msg::Tick).unwrap();
        assert!(matches!(waiting(&rx, &mut taken), Some(Msg::Tick)));
        drop(tx);
        assert!(
            waiting(&rx, &mut taken).is_none(),
            "a closed channel still draws what was applied"
        );
    }

    #[test]
    fn a_steady_stream_cannot_hold_a_frame_back() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..(COALESCE * 2 + 5) {
            tx.send(Msg::Tick).unwrap();
        }
        let mut taken = 0;
        let mut batches = Vec::new();
        for _ in 0..3 {
            let mut n = 0;
            while waiting(&rx, &mut taken).is_some() {
                n += 1;
            }
            batches.push(n);
        }
        assert_eq!(batches, [COALESCE, COALESCE, 5]);
    }

    #[test]
    fn a_pairing_request_reaches_the_controller_on_any_page() {
        let keys = |k: &[&str]| k.iter().map(|k| k.to_string()).collect::<BTreeSet<_>>();
        assert!(follows_change(&keys(&["interaction"])));
        assert!(follows_change(&keys(&["telemetry", "interaction"])));
        assert!(!follows_change(&keys(&["signals"])));
    }

    #[test]
    fn core_state_is_read_like_the_desktop_ui_reads_it() {
        let state = json!({"front": {"main": "projection", "cluster": "livi", "aux": "livi"},
            "sessions": {"active": "carplay", "position": 1, "total": 1}});
        assert_eq!(
            Seen::of(&state),
            Seen {
                front: Some(Front::Projection),
                streaming: true
            }
        );
        let idle = json!({"front": {"main": "livi"}, "sessions": {"active": null}});
        assert_eq!(
            Seen::of(&idle),
            Seen {
                front: Some(Front::Livi),
                streaming: false
            }
        );
        assert_eq!(Seen::of(&Value::Null), Seen::default());
    }

    #[test]
    fn a_new_session_asks_for_the_projection_but_shows_it_only_with_a_picture() {
        let idle = Seen {
            front: Some(Front::Livi),
            streaming: false,
        };
        let session = Seen {
            front: Some(Front::Livi),
            streaming: true,
        };
        let video = Seen {
            front: Some(Front::Projection),
            streaming: true,
        };
        let mut phone = Phone::default();
        phone.follow(Seen::default(), idle);
        assert_eq!((phone.look(idle), phone.pending()), (Look::None, false));
        // Bluetooth session, no video stream yet: the home page stays,
        // core is asked for the projection.
        phone.follow(idle, session);
        assert_eq!((phone.look(session), phone.pending()), (Look::Connected, true));
        // Further patches of the same session keep the request.
        phone.follow(session, session);
        assert!(phone.pending());
        // The picture exists: core puts the projection in front.
        phone.follow(session, video);
        assert_eq!((phone.look(video), phone.pending()), (Look::Streaming, false));
        // Back on the car's UI with the session behind: the phone's page is
        // the phone's at once when chosen again, nothing is asked.
        phone.follow(video, session);
        assert_eq!((phone.look(session), phone.pending()), (Look::Streaming, false));
        // The session ends; core gone looks the same.
        phone.follow(session, idle);
        assert_eq!((phone.look(idle), phone.pending()), (Look::None, false));
        phone.follow(idle, session);
        phone.follow(session, Seen::default());
        assert_eq!(
            (phone.look(Seen::default()), phone.pending()),
            (Look::None, false)
        );
    }

    // OpenP2000: the host's picture mark shows the phone before core says so
    #[test]
    fn the_hosts_picture_mark_shows_the_phone_before_core_does() {
        let idle = Seen {
            front: Some(Front::Livi),
            streaming: false,
        };
        let session = Seen {
            front: Some(Front::Livi),
            streaming: true,
        };
        let video = Seen {
            front: Some(Front::Projection),
            streaming: true,
        };
        let mut phone = Phone::default();
        // Without a session waiting for its picture a mark changes nothing.
        phone.follow(Seen::default(), idle);
        assert!(!phone.picture_on_layer());
        phone.follow(idle, session);
        assert_eq!(phone.front(session), Some(Front::Livi));
        assert!(phone.picture_on_layer());
        assert!(!phone.picture_on_layer(), "once");
        assert_eq!(phone.look(session), Look::Streaming);
        assert_eq!(phone.front(session), Some(Front::Projection));
        assert!(phone.pending(), "core is still asked for the projection");
        // Core's patches without the projection do not take the phone away.
        phone.follow(session, session);
        assert_eq!(phone.front(session), Some(Front::Projection));
        // Core catches up: nothing changes on the screen.
        phone.follow(session, video);
        assert_eq!(
            (phone.look(video), phone.front(video)),
            (Look::Streaming, Some(Front::Projection))
        );
        assert!(!phone.pending());
        // The car's UI chosen later is core's to say again.
        phone.follow(video, session);
        assert_eq!(phone.front(session), Some(Front::Livi));
        // A session that ends takes the early picture with it.
        let mut phone = Phone::default();
        phone.follow(idle, session);
        assert!(phone.picture_on_layer());
        phone.follow(session, idle);
        assert_eq!(
            (phone.look(idle), phone.front(idle)),
            (Look::None, Some(Front::Livi))
        );
        // A session found running at the UI's start waits for core.
        let mut phone = Phone::default();
        phone.follow(Seen::default(), session);
        assert!(!phone.picture_on_layer());
    }

    #[test]
    fn a_session_found_running_at_start_is_not_taken_to_the_front() {
        let session = Seen {
            front: Some(Front::Livi),
            streaming: true,
        };
        let mut phone = Phone::default();
        // First state after (re)connecting: the session ran behind the UI.
        phone.follow(Seen::default(), session);
        assert_eq!((phone.look(session), phone.pending()), (Look::Connected, false));
    }

    #[test]
    fn the_display_is_held_until_core_speaks_or_is_absent_or_time_is_up() {
        let t0 = Instant::now();
        let seen = Msg::Seen(Seen::default());
        // Not --core, or --core-wait 0: never held.
        let off = Hold::new(t0, Duration::ZERO);
        assert!(!off.held());
        assert_eq!(off.left(t0), None);
        assert!(!off.ends_with(&seen));

        let mut hold = Hold::new(t0, CORE_WAIT);
        assert!(hold.held());
        assert_eq!(hold.left(t0), Some(CORE_WAIT));
        let second = Duration::from_secs(1);
        assert_eq!(hold.left(t0 + second), Some(CORE_WAIT - second));
        // Past the limit the caller waits no longer, then releases.
        assert_eq!(hold.left(t0 + CORE_WAIT + second), Some(Duration::ZERO));
        // Keys and the connection itself say nothing about what is in front.
        assert!(!hold.ends_with(&Msg::Line("{}".into(), Instant::now())));
        assert!(!hold.ends_with(&Msg::InputClosed));
        // Core's state, no core at all, or a refusal end it.
        assert!(hold.ends_with(&seen));
        assert!(hold.ends_with(&Msg::Absent));
        assert!(hold.ends_with(&Msg::Gone("protocol".into())));
        hold.release();
        assert!(!hold.held());
        assert_eq!(hold.left(t0), None);
        assert!(!hold.ends_with(&seen));
    }

    #[test]
    fn with_the_ui_in_front_the_controller_drives_the_ui() {
        let mut keys = Keys::default();
        let now = Instant::now();
        let c = config();
        for (name, key) in [
            ("RotateLeft", "Left"),
            ("RotateRight", "Right"),
            ("Left", "Left"),
            ("Up", "Up"),
            ("Down", "Down"),
            ("Enter", "Enter"),
            ("Back", "Back"),
            ("Home", "Home"),
            ("Menu", "Home"),
        ] {
            assert_eq!(keys.route(name, true, false, &c, now), Route::Ui(key), "{name}");
            assert_eq!(keys.route(name, false, false, &c, now), Route::Ui(key), "{name}");
        }
        assert_eq!(keys.route("Mystery", true, false, &c, now), Route::Drop);
    }

    #[test]
    fn media_and_voice_reach_the_phone_from_any_page() {
        let mut keys = Keys::default();
        let now = Instant::now();
        let c = config();
        assert_eq!(keys.route("Next", true, false, &c, now), core("KeyN", true));
        assert_eq!(keys.route("Previous", true, false, &c, now), core("KeyB", true));
        assert_eq!(keys.route("Voice", false, false, &c, now), core("KeyV", false));
        // Without core's bindings (not connected) there is nothing to send.
        assert_eq!(keys.route("Next", true, false, &Value::Null, now), Route::Drop);
    }

    #[test]
    fn with_the_projection_in_front_keys_are_the_phones() {
        let mut keys = Keys::default();
        let now = Instant::now();
        let c = config();
        assert_eq!(keys.route("Left", true, true, &c, now), core("ArrowLeft", true));
        assert_eq!(keys.route("Left", false, true, &c, now), core("ArrowLeft", false));
        assert_eq!(keys.route("Enter", true, true, &c, now), core("Enter", true));
        // A bound wheel is used; an unbound one falls back to the direction.
        assert_eq!(keys.route("RotateRight", true, true, &c, now), core("BracketRight", true));
        assert_eq!(keys.route("RotateLeft", true, true, &c, now), core("ArrowLeft", true));
        assert_eq!(keys.route("Voice", true, true, &c, now), core("KeyV", true));
    }

    #[test]
    fn home_and_a_long_back_leave_the_projection() {
        let mut keys = Keys::default();
        let t0 = Instant::now();
        let c = config();
        assert_eq!(keys.route("Home", true, true, &c, t0), Route::Leave);
        assert_eq!(keys.route("Home", false, true, &c, t0), Route::Drop);
        assert_eq!(keys.route("Menu", true, true, &c, t0), Route::Leave);

        // A short Back is the phone's, sent when it is released.
        assert_eq!(keys.route("Back", true, true, &c, t0), Route::Drop);
        assert_eq!(
            keys.route("Back", false, true, &c, t0 + Duration::from_millis(120)),
            Route::CoreTap("Backspace".into())
        );
        // A long one leaves.
        assert_eq!(keys.route("Back", true, true, &c, t0), Route::Drop);
        assert_eq!(keys.route("Back", false, true, &c, t0 + LONG_BACK), Route::Leave);
        // A release whose press went to the UI is the UI's, not a long Back.
        assert_eq!(keys.route("Back", true, false, &c, t0), Route::Ui("Back"));
        let late = t0 + LONG_BACK;
        assert_eq!(keys.route("Back", false, true, &c, late), Route::Ui("Back"));
        // A stray release is nobody's.
        assert_eq!(keys.route("Back", false, true, &c, late), Route::Drop);
    }

    #[test]
    fn a_release_follows_its_press_across_a_change_of_sides() {
        let mut keys = Keys::default();
        let now = Instant::now();
        let c = config();
        let mut go = |name, pressed, projection| keys.route(name, pressed, projection, &c, now);
        // The knob is pushed on the CarPlay tile; the page is the phone's
        // when it is released. The UI still gets the release.
        assert_eq!(go("Enter", true, false), Route::Ui("Enter"));
        assert_eq!(go("Enter", false, true), Route::Ui("Enter"));
        // The next push is a fresh one for whoever has the screen.
        assert_eq!(go("Enter", true, true), core("Enter", true));
        // Pressed for the phone, released after the UI came to the front
        // (the phone's car icon): the phone gets its release.
        assert_eq!(go("Enter", false, false), core("Enter", false));
        assert_eq!(go("Left", true, true), core("ArrowLeft", true));
        assert_eq!(go("Left", false, false), core("ArrowLeft", false));
        // And then the UI is driven as usual.
        assert_eq!(go("Left", true, false), Route::Ui("Left"));
        assert_eq!(go("Left", false, false), Route::Ui("Left"));
    }
}
