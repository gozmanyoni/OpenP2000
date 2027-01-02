// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! From page to page: the open page, the knob and its order, Back and Home.

use crate::*;

/// The page a home tile opens. The tiles are routed by what they are, not by
/// where they are: the order on screen is `AppWindow.home-tiles`.
pub(crate) fn tile_page(tile: HomeTile) -> Page {
    match tile {
        HomeTile::Phone => Page::Projection,
        HomeTile::Media => Page::Media,
        HomeTile::Settings | HomeTile::Vehicle | HomeTile::Connections | HomeTile::Audio => Page::Settings,
    }
}

/// The home tile at a knob focus position, if there is one.
pub(crate) fn home_tile(ui: &AppWindow, index: i32) -> Option<HomeTile> {
    usize::try_from(index).ok().and_then(|i| ui.get_home_tiles().row_data(i))
}

/// The Media page's knob stops: the back chevron, previous, play/pause, next.
pub(crate) const MEDIA_STOPS: i32 = 4;

impl Controller {
    /// Home's picture, if the owner's own have changed since it was made.
    pub(crate) fn home_picture_again(&mut self, ui: &AppWindow) {
        if home_picture::changed() {
            set_home_picture(ui);
            // (the Tyres row may come or go with it)
            self.settings = std::cell::OnceCell::new();
        }
    }

    /// The small panel's order, and that of some themes: a page starts on its first
    /// item, before it is Back (on the small panel Home too), and the way back leads to where the
    /// page was left.
    pub(crate) fn small_order(&self, ui: &AppWindow) -> bool {
        (ui.global::<Ui>().get_compact() || look_setting::current().starts_on_rows()) && !self.from_back
    }

    pub(crate) fn enter_main(&mut self, ui: &AppWindow) {
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_editing(false);
        f.set_top_home(false);
        // (the recorder's pages begin with their first row, as there is something to see of it)
        let gauge = self.on_gauges(ui).then_some(self.vehicle.page + 1);
        let drives = self.on_drives(ui) && self.drive_pages.stops() > 0;
        // The small panel's pages begin with their first item too, if they have one; Back and
        // Home are before it.
        let first = self.small_order(ui) && ui.get_page() != Page::Home && self.target_count(ui) > 1;
        f.set_main_index(gauge.map_or(i32::from(drives || first), |stop| stop as i32));
        // In those themes a list of choices starts on the one that is set, so that a push changes nothing.
        let s = ui.global::<SettingsState>();
        if first && look_setting::current().starts_on_rows() && ui.get_page() == Page::Settings && s.get_kind() == ScreenKind::Select
            && let Some(set) = s.get_picks().iter().position(|p| p.selected)
        {
            f.set_main_index(i32::from(s.get_can_back()) + set as i32);
        }
        self.drives_moved(ui);
    }

    pub(crate) fn open_page(&mut self, ui: &AppWindow, page: Page) {
        self.forget = None;
        self.media_leave(ui);
        // The setup waits behind CarPlay, where it was, and is back with Home.
        if let Some(flow) = &mut self.setup {
            flow.hidden = page == Page::Projection;
            ui.global::<SetupState>().set_shown(!flow.hidden);
        }
        self.route.clear();
        self.trail.clear();
        self.entry = 0;
        ui.set_simulator_replay_active(false);
        if page == Page::Home {
            self.home_picture_again(ui);
        }
        ui.set_page(page);
        if page == Page::Settings {
            // Also the parts whose changes do not redraw the pages (signals).
            self.follow_core_state(ui);
            self.settings_screen(ui);
            ui.global::<SettingsState>().set_scroll(0.0);
        } else {
            // Settings left: a password shown on SSH access, or the Wi-Fi password on
            // Web interface, is forgotten.
            ssh_access::forget();
            web_setting::forget_wifi();
            telemetry_setting::stop_learning();
        }
        self.enter_main(ui);
        if page == Page::Media {
            self.media_enter(ui);
        }
    }

    /// A Home tile, pushed or touched.
    pub(crate) fn open_tile(&mut self, ui: &AppWindow, tile: HomeTile) {
        self.open_page(ui, tile_page(tile));
        if tile == HomeTile::Vehicle {
            // While it records, the live view at once.
            self.open_vehicle(ui, self.drives.recording().then_some(drives_setting::RECORD));
        }
        match tile {
            HomeTile::Connections => self.open_entry(ui, &["devices"]),
            HomeTile::Audio => self.open_entry(ui, &["audio", dsp_eq::ROUTE]),
            _ => {}
        }
    }

    /// A page of Settings straight from the main menu: Back there leads Home, not to Settings.
    /// Without such a page the list of Settings stays.
    fn open_entry(&mut self, ui: &AppWindow, keys: &[&str]) {
        let mut route = Vec::new();
        for key in keys {
            let Some(at) = self.settings().node(&route).and_then(|n| n.children().iter().position(|n| n.route_key() == Some(key))) else {
                return;
            };
            route.push(at);
        }
        self.entry = route.len();
        self.route = route;
        self.trail.clear();
        self.settings_screen(ui);
        self.enter_main(ui);
    }

    pub(crate) fn home(&mut self, ui: &AppWindow) {
        self.open_page(ui, Page::Home);
    }

    pub(crate) fn target_count(&self, ui: &AppWindow) -> i32 {
        match ui.get_page() {
            Page::Home => ui.get_home_tiles().row_count() as i32,
            // Back, previous, play/pause, next (the cover is not a stop: `media-art-stop`).
            Page::Media if self.media_own(ui) => self.media.menu.count() as i32,
            Page::Media => MEDIA_STOPS,
            // The back chevron while no phone streams (the phone has the keys then).
            Page::Projection if ui.get_phone() != PhoneState::Streaming => 1,
            Page::Settings => {
                let s = ui.global::<SettingsState>();
                let base = i32::from(s.get_can_back());
                base + match s.get_kind() {
                    // The empty Phones page's card is not a stop.
                    ScreenKind::List if !s.get_empty_title().is_empty() => 0,
                    ScreenKind::List => self.rows.len() as i32,
                    ScreenKind::Select => s.get_picks().row_count() as i32,
                    ScreenKind::Number => 3,
                    ScreenKind::Text | ScreenKind::Color | ScreenKind::Slider => 1,
                    // Preset, Reset and the bands (Back is the base).
                    ScreenKind::Equalizer => dsp_eq::STOPS as i32 - 1,
                    ScreenKind::Drives if self.drive_pages.gauges() => self.vehicle.pages(&Env::at(std::time::Instant::now())) as i32,
                    ScreenKind::Drives => self.drive_pages.stops() as i32,
                    _ => 0,
                }
            }
            _ => 0,
        }
    }

    pub(crate) fn back(&mut self, ui: &AppWindow) {
        if self.on_drives(ui)
            && let Some(stop) = self.drive_pages.back()
        {
            ui.global::<Focus>().set_main_index(stop as i32);
            return self.drives_moved(ui);
        }
        if ui.get_page() == Page::Settings && self.route.len() > self.entry {
            self.leave_child(ui);
        } else if ui.get_page() == Page::Media {
            // One step up; Home from the sources, or from the phone when it is the only one.
            self.media_back(ui);
        } else if ui.get_page() != Page::Home {
            self.home(ui);
        }
        // Back on Home does nothing: there is no menu to open.
    }

    pub(crate) fn activate(&mut self, ui: &AppWindow) {
        self.activations += 1;
        let index = ui.global::<Focus>().get_main_index().max(0) as usize;
        match ui.get_page() {
            Page::Home => {
                if let Some(tile) = home_tile(ui, index as i32) {
                    self.open_tile(ui, tile);
                }
            }
            Page::Settings => {
                let s = ui.global::<SettingsState>();
                if s.get_can_back() && index == 0 {
                    return self.back(ui);
                }
                let index = index.saturating_sub(usize::from(s.get_can_back()));
                match s.get_kind() {
                    ScreenKind::List if self.on_phones() => self.phones_step(ui, index),
                    ScreenKind::List => {
                        if let Some(row) = self.rows.get(index).cloned().filter(|row| row.enabled) {
                            if row.kind == ModelRowKind::Device {
                                // A paired phone: ask core for its session
                                // and show it, as the desktop UI does.
                                if let (Some(core), Some(action)) = (&self.core, row.action) {
                                    core.act(action);
                                }
                                if row.local == Some(Local::ToProjection) {
                                    return self.open_page(ui, Page::Projection);
                                }
                            } else if row.kind == ModelRowKind::Switch {
                                // In place: the page and the focus stay.
                                return self.toggle(ui, index);
                            } else if row.change.is_some() {
                                // A button with its own change: in place too.
                                return self.press(ui, index);
                            } else if self.is_restart(row.node) {
                                return self.ask(ui, phones::Confirm::restart());
                            } else if self.settings().opens(&self.route, row.node) {
                                return self.enter_child(ui, row.node);
                            }
                            self.settings_screen(ui);
                            // (the small panel: it stays on the row)
                            if !self.small_order(ui) {
                                self.enter_main(ui);
                            }
                        }
                    }
                    ScreenKind::Select => {
                        self.change(self.settings().pick(
                            &self.route,
                            index,
                            &self.state,
                            &Strings::new("en"),
                        ));
                        self.leave_child(ui);
                    }
                    ScreenKind::Drives => self.drives_push(ui, index + 1),
                    ScreenKind::Number if index == 0 || index == 2 => {
                        self.adjust(ui, if index == 0 { -1 } else { 1 });
                    }
                    _ => {}
                }
            }
            Page::Media if self.media_own(ui) => self.media_activate(ui, index),
            Page::Media => match index {
                0 => self.back(ui),
                1 => self.media(MediaControl::Prev),
                2 => self.media(MediaControl::PlayPause),
                3 => self.media(MediaControl::Next),
                _ => {}
            },
            Page::Projection if index == 0 && ui.get_phone() != PhoneState::Streaming => self.back(ui),
            _ => {
                self.unavailable_actions += 1;
            }
        }
    }

    /// The small panel's Home button, at the right of the top row. The knob's order is
    /// the screen's: Back, Home, then the page's own stops. Whether the key was for it.
    pub(crate) fn top_home_key(&mut self, ui: &AppWindow, code: &str) -> bool {
        let f = ui.global::<Focus>();
        let on = f.get_top_home();
        f.set_top_home(false);
        let there = ui.global::<Ui>().get_compact()
            && self.small_order(ui)
            && !ui.get_nav_hidden()
            && !matches!(ui.get_page(), Page::Home | Page::Interaction)
            && !self.on_drives(ui)
            && f.get_zone() == FocusZone::Main
            && !f.get_editing();
        if !there {
            return false;
        }
        let back = matches!(code, "ArrowLeft" | "ArrowUp");
        let on_way = matches!(code, "ArrowRight" | "ArrowDown");
        match f.get_main_index() {
            0 if on && code == "Enter" => {
                self.activations += 1;
                self.home(ui);
                true
            }
            // To Back, which is the stop it already has.
            0 if on && back => true,
            // On to the page's first stop, if it has one.
            0 if on && on_way => {
                let last = self.target_count(ui) <= 1;
                f.set_top_home(last);
                last
            }
            0 if on_way => {
                f.set_top_home(true);
                true
            }
            // From the first stop: the page's own step takes the knob off it.
            1 if back => {
                f.set_top_home(true);
                false
            }
            _ => false,
        }
    }

    pub(crate) fn key(&mut self, ui: &AppWindow, text: &str, down: bool) -> bool {
        let Some(code) = key_code(text) else {
            return false;
        };
        if !down {
            self.released += 1;
            self.held.remove(code);
            return true;
        }
        self.pressed += 1;
        let repeat = !self.held.insert(code.into());
        if self.calibration.is_some() {
            // The crosses take the keys: Back and Home close them.
            if !repeat && matches!(code, "Escape" | "Home") {
                self.close_calibration(ui);
            }
            return true;
        }
        if self.pairing.is_some() && ui.get_page() == Page::Interaction {
            // A pairing request takes the knob until it is answered or gone.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if let (Some(key), Some(prompt)) = (setup::Key::of(code), self.pairing.as_mut()) {
                let outcome = prompt.key(key);
                self.pairing_outcome(ui, outcome);
            }
            return true;
        }
        if self.forget.is_some() && ui.get_page() == Page::Interaction {
            // A "Forget …?" takes the knob until it is answered; Home cancels it.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if code == "Home" {
                self.home(ui);
            } else if let (Some(key), Some(confirm)) = (setup::Key::of(code), self.forget.as_mut()) {
                let outcome = confirm.key(key);
                self.forget_outcome(ui, outcome);
            }
            return true;
        }
        if self.media.asking && ui.get_page() == Page::Interaction {
            // "Parked?" before the first video: likewise.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if code == "Home" {
                self.home(ui);
            } else if let Some(key) = setup::Key::of(code) {
                self.media_question_key(ui, key);
            }
            return true;
        }
        if self.setup_shown() {
            // The reverse view covers the setup: its keys wait (the `--core`
            // loop drops them before they come here). Home stays on the setup.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if let Some(key) = setup::Key::of(code) {
                self.setup_key(ui, key);
            }
            return true;
        }
        if code == "Home" {
            self.home(ui);
            return true;
        }
        if repeat && code == "Enter" {
            return true;
        }
        // Over a film the first turn or push only brings the controls up.
        if self.media_own(ui) && code != "Escape" && self.media_wake(ui) {
            return true;
        }
        if self.top_home_key(ui, code) {
            return true;
        }
        // The Equalizer graph has its own knob handling (`dsp_eq::knob`):
        // turning (Left/Right on the P2000) or tilting moves or adjusts.
        if ui.get_page() == Page::Settings
            && ui.global::<SettingsState>().get_kind() == ScreenKind::Equalizer
        {
            let input = match code {
                "ArrowLeft" => dsp_eq::Knob::Prev,
                "ArrowRight" => dsp_eq::Knob::Next,
                "ArrowUp" => dsp_eq::Knob::Up,
                "ArrowDown" => dsp_eq::Knob::Down,
                "Enter" => dsp_eq::Knob::Press,
                "Escape" => dsp_eq::Knob::Back,
                _ => return true,
            };
            self.equalizer_knob(ui, input);
            return true;
        }
        let f = ui.global::<Focus>();
        let zone = match f.get_zone() {
            FocusZone::None => Zone::None,
            FocusZone::Nav => Zone::Nav,
            FocusZone::Main => Zone::Main,
        };
        let s = ui.global::<SettingsState>();
        let focused = if ui.get_page() == Page::Settings {
            match s.get_kind() {
                ScreenKind::Number if f.get_main_index() - i32::from(s.get_can_back()) == 1 => {
                    Focused::Number
                }
                // Not on Back: a push there leaves the page.
                ScreenKind::Slider if f.get_main_index() >= i32::from(s.get_can_back()) => {
                    Focused::Slider
                }
                ScreenKind::Text => Focused::Text,
                _ => Focused::Plain,
            }
        } else if self.media_own(ui) && self.media.menu.seeks(f.get_main_index().max(0) as usize) {
            Focused::Slider
        } else {
            Focused::Plain
        };
        let ctx = Context {
            zone,
            focused,
            editing: f.get_editing(),
            projection: ui.get_page() == Page::Projection,
            streaming: false,
            dashboard: false,
            settings_depth: self.route.len(),
            // Upstream leaves a page when the knob turns back past its first row;
            // the P2000 keeps its stops (Back is the way out).
            first: false,
            repeat,
            keyboard: false,
        };
        let outcome = decide(code, ctx, &self.state["config"]);
        match outcome {
            Outcome::EnterMain => self.enter_main(ui),
            Outcome::ToNav => self.back(ui),
            Outcome::MainStep(_) | Outcome::RowStep(_) if self.drives_away(ui) => {}
            Outcome::MainStep(d) | Outcome::RowStep(d) => {
                let count = self.target_count(ui);
                if count > 0 {
                    let at = f.get_main_index();
                    let to = (at + d).clamp(0, count - 1);
                    f.set_main_index(to);
                    self.drives_moved(ui);
                    if self.media_own(ui) {
                        f.set_editing(false);
                        self.media_moved(ui, to as usize);
                        self.media_picture(ui);
                    }
                }
            }
            Outcome::Activate => self.activate(ui),
            Outcome::SettingsBack => self.back(ui),
            Outcome::StartEditing => f.set_editing(true),
            Outcome::StopEditing => f.set_editing(false),
            Outcome::Adjust(d) => self.adjust(ui, d),
            _ => {}
        }
        true
    }
}
