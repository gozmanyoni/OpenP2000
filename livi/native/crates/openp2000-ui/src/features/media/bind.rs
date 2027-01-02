// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The Media page's sources (`media`) on the screen: what the model says is
//! put into `MediaMenu` (ui/openp2000_media.slint), keys and touches go to the
//! model, its actions go to core. Settings > Media's lines are here too.
//!
//! Everything is made when the Media page opens. While it is closed core's
//! changes of these parts are not even passed on (`core_link::MEDIA_OPEN`).
//! A list has only the rows on the screen; a knob step inside the window
//! changes no row, so it repaints the two rows it moves between.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use livi_core_proto::message::Action;
use livi_core_proto::state::Repeat;
use livi_ui_model::settings::view::{Change, Row, RowKind};
use livi_ui_model::settings::web_setting;
use serde_json::Value;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::artwork::{ArtKey, decode_scaled};
use crate::media::{self, Answer, Item, Kind, Menu, View, below};
use crate::media_demo;
use super::phone_time::{PhoneTime, Told};
use crate::{
    AppWindow, Controller, Focus, FocusZone, MediaMenu, MediaMenuExtras, MediaMenuIcon, MediaMenuRow, MediaMenuView,
    Page, ReverseState, core_link, setup, show_interaction,
};

/// The settings page with the AirPlay switch.
pub const SETTINGS_ROUTE: &str = "media";

/// What the Media page keeps besides the model.
#[derive(Default)]
pub struct Shown {
    pub menu: Menu,
    /// How far the phone's song is.
    phone_time: PhoneTime,
    /// The Media page is open (`core_link::MEDIA_OPEN` tells core's thread).
    open: bool,
    /// The "parked" question is on the screen.
    pub asking: bool,
    rows: Rc<VecModel<MediaMenuRow>>,
    logos: HashMap<u32, (ArtKey, Option<slint::Image>)>,
    /// The AirPlay switch as core started with it.
    airplay_at_start: Option<bool>,
    /// CarPlay sessions there were while AirPlay is the active one.
    beside: Option<Vec<u32>>,
    /// Core's state as the checks feed it (without a core).
    pub fed: Value,
    /// The actions sent, for the checks.
    pub sent: Vec<Action>,
    /// `fed` is `media_demo`'s, and has changed since it was shown.
    demo: bool,
    demo_changed: bool,
}

fn info(label: &str, value: String) -> Row {
    Row {
        kind: RowKind::Info,
        label: label.into(),
        value,
        enabled: true,
        ..Row::default()
    }
}

/// The name AirPlay is announced under (core's own rule).
fn airplay_name(state: &Value) -> String {
    livi_core_proto::helper::mirror_name(state["config"]["carName"].as_str().unwrap_or_default())
}

/// The unit's Wi-Fi network, where it is known.
fn wifi_name() -> Option<String> {
    web_setting::wifi_credentials().map(|(ssid, _)| ssid)
}

/// The AirPlay switch is not as core started with it.
fn changed(state: &Value, at_start: Option<bool>) -> bool {
    at_start.is_some_and(|was| was != (state["config"]["airplayEnabled"] == true))
}

/// Settings > Media: how AirPlay is used, under its switch. Core takes the switch up
/// when it starts: a changed one offers that, but never ends a phone's session.
pub fn settings_rows(rows: Vec<Row>, state: &Value, at_start: Option<bool>) -> Vec<Row> {
    let mut out = Vec::new();
    let phone = matches!(state["sessions"]["active"].as_str(), Some(p) if p != "airplay");
    for (i, row) in rows.into_iter().enumerate() {
        if i == 0 {
            out.push(row);
            out.push(info("On the phone, join this Wi-Fi", wifi_name().unwrap_or("The car's Wi-Fi".into())));
            out.push(info("Then pick this name for AirPlay", airplay_name(state)));
            if changed(state, at_start) {
                out.push(match phone {
                    true => info("Takes effect", "At the unit's next start".into()),
                    false => Row {
                        kind: RowKind::Button,
                        label: "Takes effect at the next start".into(),
                        button: "Restart now".into(),
                        outlined: true,
                        enabled: true,
                        change: Some(Change::Act(Action::Restart)),
                        ..Row::default()
                    },
                });
            }
        } else {
            out.push(row);
        }
    }
    out
}

impl Controller {
    pub fn media_settings_rows(&self, rows: Vec<Row>) -> Vec<Row> {
        settings_rows(rows, &self.state, self.media.airplay_at_start)
    }

    /// For the checks, which have no core.
    pub fn media_airplay_started(&mut self, on: bool) {
        self.media.airplay_at_start = Some(on);
    }

    /// Core is there, or there again.
    pub fn media_new_core(&mut self) {
        self.media.menu.new_core();
        self.media.phone_time = PhoneTime::default();
        self.media.airplay_at_start = None;
    }

    /// The model with core's state (or the checks').
    fn with_media<R>(&mut self, f: impl FnOnce(&mut Menu, &Value) -> R) -> R {
        match &self.core {
            Some(core) => f(&mut self.media.menu, &core.mirror().json),
            None => f(&mut self.media.menu, &self.media.fed),
        }
    }

    /// The phone page's buttons with `--demo`. Returns whether they were taken.
    pub fn media_demo_phone(&mut self, action: &Action) -> bool {
        if self.core.is_none() && self.media.demo {
            media_demo::answer(&mut self.media.fed, action);
            self.media.demo_changed = true;
        }
        self.media.demo_changed
    }

    /// The knob's seek that still waits is asked for before what the driver does next.
    pub fn media_ask_seek(&mut self) {
        let seek = self.media.menu.take_seek();
        self.media_send(seek.into_iter().collect());
    }

    fn media_send(&mut self, actions: Vec<Action>) {
        if !actions.is_empty() {
            self.media_ask_seek();
        }
        for action in actions {
            match &self.core {
                Some(core) => core.act(action.clone()),
                None => self.unavailable_actions += 1,
            }
            if self.core.is_none() {
                if self.media.demo {
                    media_demo::answer(&mut self.media.fed, &action);
                    self.media.demo_changed = true;
                    continue;
                }
                self.media.sent.push(action);
            }
        }
    }

    /// Whether the Media page shows one of this module's views.
    pub fn media_own(&self, ui: &AppWindow) -> bool {
        ui.get_page() == Page::Media && self.media.menu.own()
    }

    /// The Media page opens.
    pub fn media_enter(&mut self, ui: &AppWindow) {
        self.media.open = true;
        core_link::MEDIA_OPEN.store(true, Ordering::Relaxed);
        if self.core.is_none() && self.media.fed.is_null() && Self::demo_state().is_some() {
            self.media.demo = true;
            self.media.fed = media_demo::start();
        }
        self.media.menu.fit = ui.global::<MediaMenu>().get_fit().max(1) as usize;
        self.media.menu.short_way = ui.global::<crate::Ui>().get_compact();
        let actions = self.with_media(Menu::open);
        self.media_send(actions);
        self.media_show(ui);
    }

    /// Another page opens: a film pauses, and core's changes are not followed.
    pub fn media_leave(&mut self, ui: &AppWindow) {
        if !std::mem::take(&mut self.media.open) {
            return;
        }
        core_link::MEDIA_OPEN.store(false, Ordering::Relaxed);
        self.media.asking = false;
        let actions = self.media.menu.left();
        self.media_send(actions);
        ui.global::<MediaMenu>().set_view(MediaMenuView::Off);
        self.media.logos.clear();
    }

    /// Core's files, radio, library or sessions changed. Returns whether
    /// there may be something to draw.
    pub fn media_changed(&mut self, ui: &AppWindow) -> bool {
        if !self.media.open {
            return false;
        }
        let stop = ui.global::<Focus>().get_main_index().max(0) as usize;
        let actions = self.with_media(|m, state| m.follow(state, stop, Instant::now()));
        self.media_send(actions);
        self.media_show(ui);
        true
    }

    /// AirPlay's picture came: its page, with the question or the picture.
    pub fn airplay_picture(&mut self, ui: &AppWindow) {
        if !matches!(ui.get_page(), Page::Home | Page::Media | Page::Settings)
            || self.setup_shown()
            || ui.global::<ReverseState>().get_shown()
        {
            return;
        }
        if ui.get_page() != Page::Media {
            self.open_page(ui, Page::Media);
        }
        let film = self.media.menu.covered();
        self.media_send(film);
        self.media.menu.airplay_came();
        self.media_show(ui);
    }

    /// A CarPlay session starts: the video layer is the phone's now. Core
    /// pauses the film where it is and lets the layer go when it is asked for
    /// the projection, which happens in the same pass.
    pub fn media_give_way(&mut self, ui: &AppWindow) {
        if self.media.menu.view == View::Video {
            self.media.menu.give_way();
            self.media_show(ui);
        }
    }

    /// The reverse view, or a pairing request, covers the page: a film pauses.
    pub fn media_covered(&mut self, ui: &AppWindow) {
        let actions = self.media.menu.covered();
        if !actions.is_empty() {
            self.media_send(actions);
            self.media_show(ui);
        }
    }

    /// A phone that starts CarPlay while AirPlay is the active session: core
    /// leaves AirPlay in front, here CarPlay always wins.
    pub fn carplay_before_airplay(&mut self, state: &Value) {
        if self.media.airplay_at_start.is_none() {
            self.media.airplay_at_start = state["config"]["airplayEnabled"].as_bool();
        }
        if state["sessions"]["active"] != "airplay" {
            self.media.beside = None;
            return;
        }
        let list = state["devices"].as_array().map_or(&[][..], Vec::as_slice);
        let carplay: Vec<(u32, &str)> = list
            .iter()
            .filter(|d| d["protocol"] == "carplay")
            .filter_map(|d| Some((d["session"].as_u64()? as u32, d["id"].as_str()?)))
            .collect();
        let now = carplay.iter().map(|(n, _)| *n).collect();
        let Some(before) = self.media.beside.replace(now) else {
            return;
        };
        if let Some((_, id)) = carplay.iter().find(|(n, _)| !before.contains(n)) {
            println!("[ui] media: CarPlay starts beside AirPlay, CarPlay goes in front");
            let id = id.to_string();
            self.phone_act(Action::SelectDevice { id });
        }
    }

    /// A push, or a touch on a row or button.
    pub fn media_activate(&mut self, ui: &AppWindow, stop: usize) {
        let step = self.media.menu.activate(stop);
        self.media_step(ui, step);
    }

    pub fn media_back(&mut self, ui: &AppWindow) {
        let step = self.media.menu.back();
        self.media_step(ui, step);
    }

    fn media_step(&mut self, ui: &AppWindow, step: media::Step) {
        self.media_send(step.actions);
        if step.leave {
            return self.home(ui);
        }
        self.media_show(ui);
    }

    pub fn media_touch(&mut self, ui: &AppWindow, stop: i32) {
        if !self.media_own(ui) || ui.global::<ReverseState>().get_shown() || stop < 0 {
            return;
        }
        if stop as usize >= self.media.menu.count() {
            return;
        }
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_editing(false);
        f.set_main_index(stop);
        self.media.menu.wake(Instant::now());
        self.media.menu.focus = None;
        self.media_activate(ui, stop as usize);
    }

    pub fn media_scroll(&mut self, ui: &AppWindow, rows: i32) {
        let stop = ui.global::<Focus>().get_main_index().max(0) as usize;
        if self.media_own(ui) && self.media.menu.scroll(rows, stop) {
            self.media_show(ui);
        }
    }

    /// The knob moved the focus to `stop`: the list's window goes with it.
    pub fn media_moved(&mut self, ui: &AppWindow, stop: usize) {
        if self.media.menu.reveal(stop) {
            self.media_show(ui);
        }
    }

    pub fn media_seek(&mut self, ui: &AppWindow, steps: i32) {
        self.media.menu.seek_steps(steps, Instant::now());
        self.media_show(ui);
    }

    pub fn media_seek_to(&mut self, ui: &AppWindow, share: f32) {
        self.media.menu.wake(Instant::now());
        let seek = self.media.menu.seek_share(share);
        self.media_send(seek.into_iter().collect());
        self.media_show(ui);
    }

    /// A knob key on the video page. Returns whether it only brought the
    /// controls up.
    pub fn media_wake(&mut self, ui: &AppWindow) -> bool {
        if self.media.menu.view != View::Video {
            return false;
        }
        let woke = self.media.menu.wake(Instant::now());
        if woke {
            self.media_show(ui);
        }
        woke
    }

    /// A touch on the picture: the controls come or go.
    pub fn media_picture_touched(&mut self, ui: &AppWindow) {
        if !self.media_own(ui) {
            return;
        }
        if !self.media.menu.wake(Instant::now()) {
            self.media.menu.hide();
        }
        self.media_show(ui);
    }

    /// When the loop has to come back for the video's controls, or the phone's song.
    pub fn media_wait(&self) -> Option<Duration> {
        let now = Instant::now();
        let song = self.media_shows_phone().then(|| self.media.phone_time.wait(now)).flatten();
        self.media.menu.wait(now).into_iter().chain(self.media.menu.seek_wait(now)).chain(song).min()
    }

    fn media_shows_phone(&self) -> bool {
        self.media.open && self.media.menu.view == View::Phone
    }

    /// The phone's song goes on: its line and times.
    fn media_phone_line(&self, ui: &AppWindow) {
        let line = self.media.phone_time.line(Instant::now());
        ui.set_total_ms(line.length_ms);
        ui.set_elapsed_ms(line.elapsed_ms);
        ui.set_progress(line.progress);
    }

    pub fn media_tick(&mut self, ui: &AppWindow) {
        if std::mem::take(&mut self.media.demo_changed) {
            crate::DEMO_PHONE_PAUSED.store(!media_demo::phone_plays(&self.media.fed), Ordering::Relaxed);
            self.follow_core_state(ui);
            self.media_changed(ui);
        }
        if let Some(seek) = self.media.menu.seek_due(Instant::now()) {
            self.media_send(vec![seek]);
        }
        if self.media.menu.tick(Instant::now()) {
            ui.global::<Focus>().set_editing(false);
            self.media_show(ui);
        }
        if self.media_shows_phone() {
            self.media_phone_line(ui);
        }
    }

    /// The page leaves the video layer uncovered.
    pub fn media_through(&self, ui: &AppWindow) -> bool {
        self.media_own(ui) && self.media.menu.through()
    }

    /// Core is to put AirPlay's picture on the screen.
    pub fn media_wants_projection(&self, ui: &AppWindow) -> bool {
        self.media_own(ui) && self.media.menu.wants_projection()
    }

    pub fn media_question_key(&mut self, ui: &AppWindow, key: setup::Key) {
        let answer = self.media.menu.ask.as_mut().map_or(Answer::Nothing, |a| a.key(key));
        self.media_answer(ui, answer);
    }

    pub fn media_question_touch(&mut self, ui: &AppWindow, choice: usize) {
        let answer = self.media.menu.ask.as_ref().map_or(Answer::Nothing, |a| a.touch(choice));
        self.media_answer(ui, answer);
    }

    fn media_answer(&mut self, ui: &AppWindow, answer: Answer) {
        match answer {
            Answer::Nothing => return,
            Answer::Moved => {
                if let Some(a) = &self.media.menu.ask {
                    show_interaction(ui, &a.view, a.focus);
                }
                return;
            }
            Answer::Cancel | Answer::Parked => {}
        }
        let actions = self.media.menu.answered(answer == Answer::Parked);
        self.media.menu.wake(Instant::now());
        self.media_send(actions);
        self.media_show(ui);
    }

    /// The question is dropped (another one covers it).
    pub fn media_drop_question(&mut self, ui: &AppWindow) {
        if std::mem::take(&mut self.media.asking) {
            self.media.menu.ask = None;
            if ui.get_page() == Page::Interaction {
                ui.set_page(Page::Media);
                self.media_show(ui);
            }
        }
    }

    /// Puts the model on the screen; the question over it, or away again.
    fn media_show(&mut self, ui: &AppWindow) {
        if let Some(ask) = &self.media.menu.ask {
            if !self.media.asking && ui.get_page() == Page::Media {
                self.media.asking = true;
                ui.global::<crate::Place>().set_question(crate::Part::Media);
                show_interaction(ui, &ask.view, ask.focus);
                ui.set_page(Page::Interaction);
            }
        } else if std::mem::take(&mut self.media.asking) && ui.get_page() == Page::Interaction {
            ui.set_page(Page::Media);
            // Back where the question came from.
            let (menu, f) = (&mut self.media.menu, ui.global::<Focus>());
            if menu.focus.is_none() {
                menu.focus = Some(menu.asked_from);
            }
            f.set_zone(FocusZone::Main);
        }
        let s = ui.global::<MediaMenu>();
        let menu = &self.media.menu;
        s.set_title(menu.title().into());
        let looking = menu.notice.is_empty() && menu.view == View::Sources && menu.looking();
        s.set_notice(if looking { "Looking for drives" } else { menu.notice.as_str() }.into());
        // On the small panel the notice takes a row of the list.
        let fit = s.get_fit().max(1) as usize;
        if std::mem::replace(&mut self.media.menu.fit, fit) != fit {
            let stop = ui.global::<Focus>().get_main_index().max(0) as usize;
            let stop = self.media.menu.focus.unwrap_or(stop);
            self.media.menu.reveal(stop);
        }
        let menu = &self.media.menu;
        match menu.view {
            View::Phone => {
                let told = self.with_media(|_, state| Told::of(&state["nowPlaying"]));
                self.media.phone_time.hear(told, Instant::now());
                self.media_phone_line(ui);
            }
            View::Sources | View::Files | View::Stations => self.media_list(ui),
            View::Player => self.media_player(ui),
            View::Video => self.media_video(ui),
        }
        // Last: a view that comes up is filled already.
        s.set_view(match self.media.menu.view {
            View::Phone => MediaMenuView::Off,
            View::Sources | View::Files | View::Stations => MediaMenuView::List,
            View::Player => MediaMenuView::Player,
            View::Video => MediaMenuView::Video,
        });
        if !self.media.asking
            && ui.get_page() == Page::Media
            && let Some(stop) = self.media.menu.focus.take()
        {
            // (the phone's page on play where pages start on their first item)
            let stop = if stop == 0 && self.media.menu.view == View::Phone && self.small_order(ui) { 2 } else { stop };
            let f = ui.global::<Focus>();
            f.set_editing(false);
            f.set_main_index(stop as i32);
        }
        if self.media.menu.view == View::Sources {
            self.media_picture(ui);
        }
    }

    /// The sources' picture follows the focused row.
    pub fn media_picture(&self, ui: &AppWindow) {
        let menu = &self.media.menu;
        if menu.view != View::Sources {
            return;
        }
        let row = (ui.global::<Focus>().get_main_index() - 1).max(0) as usize;
        let picture = match menu.sources.get(row).map(|s| s.kind) {
            Some(Kind::Phone) => "phone",
            Some(Kind::Dab | Kind::Fm) => "radio",
            Some(Kind::AirPlay) => "airplay",
            Some(Kind::Usb) | None => "music",
        };
        ui.global::<MediaMenu>().set_picture(picture.into());
    }

    fn media_list(&mut self, ui: &AppWindow) {
        let Shown { menu, rows, logos, .. } = &mut self.media;
        let s = ui.global::<MediaMenu>();
        let items = menu.items();
        let window = items.iter().skip(menu.first).take(menu.fit.max(1));
        let new: Vec<MediaMenuRow> = window.map(|item| row(menu, logos, *item)).collect();
        // In place: only what differs is drawn again.
        while rows.row_count() > new.len() {
            rows.remove(rows.row_count() - 1);
        }
        for (i, r) in new.into_iter().enumerate() {
            match rows.row_data(i) {
                Some(old) if old == r => {}
                Some(_) => rows.set_row_data(i, r),
                None => rows.push(r),
            }
        }
        if s.get_rows().row_count() == 0 {
            s.set_rows(ModelRc::from(rows.clone()));
        }
        s.set_first(menu.first as i32);
        s.set_total(items.len() as i32);
        if menu.view != View::Sources {
            s.set_picture("".into());
        }
        let (message, more) = menu.message().unwrap_or_default();
        s.set_message(message.into());
        s.set_message_more(more.into());
        let scan = menu.scan.as_ref().filter(|_| menu.view == View::Stations && !menu.gone);
        s.set_busy(scan.is_some());
        s.set_share(scan.map_or(0.0, |x| x.done as f32 / x.total.max(1) as f32));
    }

    fn media_player(&mut self, ui: &AppWindow) {
        let menu = &self.media.menu;
        let s = ui.global::<MediaMenu>();
        let now = &self.status;
        let (heading, second, third) = menu.heading((&now.title, &now.artist, &now.album));
        let mut length = 0;
        match menu.kind {
            Some(Kind::Dab | Kind::Fm) => {
                let r = menu.tuned();
                s.set_extras(MediaMenuExtras::Station);
                s.set_playing(r.playing);
                s.set_favourite(r.tuned_favorite);
                s.set_initials(if r.tuned.is_some() { r.tuned_initials.as_str() } else { "" }.into());
                let [red, green, blue] = r.tuned_badge;
                s.set_badge(slint::Color::from_rgb_u8(red, green, blue));
                // The model counts to 3, the bars to 5.
                s.set_signal(match r.signal_bars {
                    0 => 0,
                    1 => 2,
                    2 => 3,
                    _ => 5,
                });
            }
            Some(Kind::AirPlay) if !menu.air.active => {
                s.set_extras(MediaMenuExtras::Waiting);
                let wifi = wifi_name().map_or("Join the car's Wi-Fi on the phone".into(), |n| {
                    format!("Join the Wi-Fi {n} on the phone")
                });
                let restart = "Restart the unit first: Settings, Media, Restart now".to_string();
                let first = changed(&self.state, self.media.airplay_at_start).then_some(restart);
                let steps = [
                    wifi,
                    "Open AirPlay or Screen Mirroring in the Control Center".into(),
                    format!("Pick {}", airplay_name(&self.state)),
                ];
                let steps: Vec<slint::SharedString> = first.into_iter().chain(steps).map(Into::into).collect();
                s.set_steps(ModelRc::from(Rc::new(VecModel::from(steps))));
            }
            Some(Kind::AirPlay) => {
                s.set_extras(MediaMenuExtras::Airplay);
                s.set_playing(menu.air.playing);
                s.set_has_picture(menu.air.video);
            }
            _ => {
                let f = &menu.files;
                s.set_extras(MediaMenuExtras::File);
                s.set_playing(f.playing);
                s.set_shuffle(f.shuffle);
                s.set_repeat(match f.repeat {
                    Repeat::Off => 0,
                    Repeat::All => 1,
                    Repeat::One => 2,
                });
                s.set_elapsed(f.elapsed_ms as f32);
                length = f.duration_ms;
            }
        }
        s.set_length(length as f32);
        let waits = menu.kind == Some(Kind::AirPlay) && !menu.air.active;
        let restart = changed(&self.state, self.media.airplay_at_start);
        let nothing = menu.kind == Some(Kind::AirPlay) && heading.is_empty();
        s.set_heading(match () {
            () if waits && restart => "AirPlay starts with the unit".into(),
            () if waits => "Play from a phone".into(),
            () if nothing && menu.air.video => "Screen Mirroring".into(),
            () if nothing => "AirPlay is connected".into(),
            () => heading.into(),
        });
        s.set_second(second.into());
        s.set_third(third.into());
    }

    fn media_video(&mut self, ui: &AppWindow) {
        let menu = &self.media.menu;
        let s = ui.global::<MediaMenu>();
        let file = menu.kind == Some(Kind::Usb);
        s.set_extras(if file { MediaMenuExtras::File } else { MediaMenuExtras::Airplay });
        s.set_heading(if file { menu.heading(("", "", "")).0 } else { "AirPlay".into() }.into());
        s.set_playing(menu.files.playing);
        s.set_elapsed(menu.files.elapsed_ms as f32);
        s.set_length(if file { menu.files.duration_ms as f32 } else { 0.0 });
        s.set_controls(menu.overlay);
        s.set_curtain(if menu.held {
            "The picture is back when the car is in park"
        } else if menu.through() {
            ""
        } else {
            "Opening the video"
        }.into());
    }
}

/// A name for a row's right side.
fn short(name: &str) -> slint::SharedString {
    const MOST: usize = 24;
    if name.chars().count() <= MOST {
        return name.into();
    }
    format!("{}…", name.chars().take(MOST - 1).collect::<String>().trim_end()).into()
}

fn row(menu: &Menu, logos: &mut HashMap<u32, (ArtKey, Option<slint::Image>)>, item: Item) -> MediaMenuRow {
    let plain = |label: &str, icon| MediaMenuRow {
        label: label.into(),
        icon,
        ..Default::default()
    };
    match item {
        Item::Playing => MediaMenuRow {
            opens: true,
            now: true,
            detail: short(&menu.now_name()),
            ..plain("Now playing", MediaMenuIcon::Note)
        },
        Item::Source(i) => {
            let src = &menu.sources[i];
            let usb = src.kind == Kind::Usb;
            let file = menu.files.file.as_deref().unwrap_or_default();
            let (label, icon, on) = match src.kind {
                Kind::Phone => ("Phone", MediaMenuIcon::Phone, menu.phone_playing),
                Kind::Usb if src.name.is_empty() => ("USB drive", MediaMenuIcon::Usb, false),
                Kind::Usb => (src.name.as_str(), MediaMenuIcon::Usb, false),
                Kind::Dab => ("DAB+ radio", MediaMenuIcon::Radio, menu.dab.playing && !menu.slow),
                Kind::Fm => ("FM radio", MediaMenuIcon::Radio, menu.fm.playing),
                Kind::AirPlay => ("AirPlay", MediaMenuIcon::Airplay, menu.air.active),
            };
            let on = on || (usb && menu.files.playing && below(file, &src.root));
            if menu.short_way {
                // One source at a time.
                let plays = on && menu.now() == Some((src.kind, true));
                return MediaMenuRow {
                    opens: true,
                    dot: plays,
                    detail: match src.kind {
                        Kind::Dab if menu.slow => "Stick too slow".into(),
                        Kind::AirPlay if on && !plays => "Connected".into(),
                        Kind::Usb => short(&src.name),
                        _ => Default::default(),
                    },
                    ..plain(if usb { "USB" } else { label }, icon)
                };
            }
            MediaMenuRow {
                on,
                opens: true,
                detail: match src.kind {
                    Kind::Dab if menu.slow => "Stick too slow",
                    Kind::AirPlay if on && !menu.air.playing => "Connected",
                    _ if on => "Playing",
                    Kind::Usb if !src.name.is_empty() => "USB drive",
                    _ => "",
                }
                .into(),
                ..plain(label, icon)
            }
        }
        Item::Now => MediaMenuRow {
            on: true,
            opens: true,
            detail: if menu.files.playing { "Now playing" } else { "Paused" }.into(),
            ..plain(
                &menu.heading(("", "", "")).0,
                if menu.files.video { MediaMenuIcon::Film } else { MediaMenuIcon::Note },
            )
        },
        Item::Entry(i) => {
            let Some(e) = menu.open_folder().and_then(|f| f.entries.get(i)) else {
                return MediaMenuRow::default();
            };
            let icon = match (e.folder, e.video) {
                (true, _) => MediaMenuIcon::Folder,
                (_, true) => MediaMenuIcon::Film,
                _ => MediaMenuIcon::Note,
            };
            MediaMenuRow {
                on: menu.files.active && menu.files.file.as_deref() == Some(e.path.as_str()),
                opens: e.folder,
                ..plain(&e.name, icon)
            }
        }
        Item::Scan => match &menu.scan {
            Some(x) => MediaMenuRow {
                on: true,
                detail: format!("{} of {} · {} found", x.done, x.total, x.found).into(),
                ..plain("Stop the scan", MediaMenuIcon::Scan)
            },
            None => plain("Scan for stations", MediaMenuIcon::Scan),
        },
        Item::Station(id) => {
            let r = menu.tuned();
            let Some(st) = r.stations.iter().find(|s| s.id == id) else {
                return MediaMenuRow::default();
            };
            let logo = st.logo.as_deref().and_then(|text| {
                let key = ArtKey::of_text(text);
                let made = logos.entry(id).or_insert_with(|| (ArtKey::default(), None));
                if made.0 != key {
                    *made = (key, decode_scaled(text).map(crate::artwork::Cover::image));
                }
                made.1.clone()
            });
            let [red, green, blue] = st.badge;
            let on = st.tuned && r.active;
            MediaMenuRow {
                on,
                star: st.favorite,
                has_badge: true,
                initials: st.initials.as_str().into(),
                badge: slint::Color::from_rgb_u8(red, green, blue),
                has_logo: logo.is_some(),
                logo: logo.unwrap_or_default(),
                detail: match (on, r.playing) {
                    (true, true) => "Playing",
                    (true, false) => "Paused",
                    _ => "",
                }
                .into(),
                ..plain(&st.label, MediaMenuIcon::None)
            }
        }
    }
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod render_tests;

/// Touches on the pages of `MediaMenu`.
pub fn wire(ui: &AppWindow, c: &Rc<std::cell::RefCell<Controller>>) {
    let s = ui.global::<MediaMenu>();
    let (c1, weak) = (c.clone(), ui.as_weak());
    s.on_pick(move |i| {
        if let Some(ui) = weak.upgrade() {
            c1.borrow_mut().media_touch(&ui, i);
        }
    });
    let (c1, weak) = (c.clone(), ui.as_weak());
    s.on_scroll(move |rows| {
        if let Some(ui) = weak.upgrade() {
            c1.borrow_mut().media_scroll(&ui, rows);
        }
    });
    let (c1, weak) = (c.clone(), ui.as_weak());
    s.on_seek(move |share| {
        if let Some(ui) = weak.upgrade() {
            c1.borrow_mut().media_seek_to(&ui, share);
        }
    });
    let (c1, weak) = (c.clone(), ui.as_weak());
    s.on_woken(move || {
        if let Some(ui) = weak.upgrade() {
            c1.borrow_mut().media_picture_touched(&ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_drive_that_plays_says_so() {
        let drive = |name: &str| serde_json::json!({"kind": "removable", "name": name, "path": format!("/media/usb/{name}"), "tracks": 0});
        let state = livi_core_proto::state::State::filled(serde_json::json!({
            "library": {"volumes": [drive("MUSIC"), drive("MUSIC2")]},
            "files": {"active": true, "playing": true, "file": "/media/usb/MUSIC2/a.mp3"},
        }));
        let mut menu = Menu::default();
        menu.fit = 6;
        menu.open(&state);
        let on: Vec<_> = (0..menu.sources.len()).map(|i| row(&menu, &mut HashMap::new(), Item::Source(i))).filter(|r| r.on).map(|r| r.label.to_string()).collect();
        assert_eq!(on, ["MUSIC2"]);
    }
}
