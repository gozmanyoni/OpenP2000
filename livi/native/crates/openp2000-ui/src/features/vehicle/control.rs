// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The controller: gauges, drive recorder and the MCU with car data.

use crate::*;

/// The gauges' page is drawn at most this often.
pub(crate) const GAUGES_STEP: Duration = Duration::from_millis(100);

/// A button of the steering wheel or the controller, as the driver chose it.
pub(crate) fn wheel_press(ui: &AppWindow, controller: &RefCell<Controller>, gauges: &telemetry::Panel, act: Act) {
    println!("[ui] wheel buttons: {act:?}");
    match act {
        Act::Nothing => {}
        Act::NextPage | Act::PreviousPage if drives_setting::gauges_page() => controller.borrow_mut().turn_gauges(ui, act == Act::NextPage),
        Act::NextPage | Act::PreviousPage => gauges.turn(act == Act::NextPage),
        Act::PlayPause => controller.borrow_mut().media(MediaControl::PlayPause),
        Act::NextTrack => controller.borrow_mut().media(MediaControl::Next),
        Act::PreviousTrack => controller.borrow_mut().media(MediaControl::Prev),
        // (core knows whether one rings or goes on)
        Act::Call => {
            if let Some(core) = &controller.borrow().core {
                core.act(Action::AnswerOrEndCall);
            }
        }
        Act::Lap => controller.borrow_mut().drives.lap(std::time::Instant::now()),
        // (as the knob's own Home: what is open there decides)
        Act::Home => {
            if let Err(e) = tap(ui, "Home") {
                println!("[ui] wheel buttons: {e}");
            }
        }
    }
}

/// Asks for the messages the car's decoder needs now, if there is one.
pub(crate) fn ask_car(asker: &mut cardata::Asker, car: &Option<Box<dyn cardata::Decoder>>, wheel: &wheel::Wheel, gauges: &telemetry::Panel, holds: Holds, c: &Controller) {
    // (a made-up panel may stand on an MCU that knows nothing of this)
    if telemetry_setting::demo() {
        return;
    }
    if !telemetry_setting::mcu_ready() {
        return asker.stop();
    }
    if let Some(car) = car {
        // (the page of them is settings', and stays open under what lies over it)
        let up = gauges.wanted() || c.drive_pages.gauge_stop().is_some();
        let (chosen, drives) = (telemetry_setting::wheel_buttons(), c.drives.listens());
        let now = std::time::Instant::now();
        asker.follow(cardata::Wish {
            list: car.list(cardata::For { gauges: up, buttons: wheel::wanted(&chosen, wheel.open, holds), drives }, now),
            buttons: if holds == Holds::None { Vec::new() } else { wheel.held(&chosen, car.button_bits(holds), now) },
            quiet: false,
        });
    }
}

/// Where the gauges are to be: beside CarPlay or Android Auto on the driver's side, on Home at
/// the right, once it has made room for them ([`make_room`]).
pub(crate) fn telemetry_wanted(ui: &AppWindow, c: &Controller, reversing: bool) -> Option<telemetry_setting::Side> {
    if !telemetry_setting::on() || HOLD.with(Cell::get) {
        return None;
    }
    if home_is_clear(ui, c, reversing) {
        return (ui.get_home_gauges() > 0.0).then_some(telemetry_setting::Side::Right);
    }
    // Android Auto is told of the panel's room too (`content_insets`, livi-aa-stack).
    let phone = matches!(c.state["sessions"]["active"].as_str(), Some("carplay" | "androidauto"));
    let beside = phone && page_is_blank(ui, c, reversing);
    beside.then(|| telemetry_setting::room(&c.state["config"])).flatten()
}

/// Home keeps the gauges' room free for as long as they are switched on, also
/// while something lies over it. Only on the wide screen.
pub(crate) fn make_room(ui: &AppWindow, usable: bool) {
    let window = ui.window();
    let on = usable && telemetry_setting::on() && ui.global::<Ui>().get_gauges_beside();
    let room = if on { telemetry_setting::WIDTH as f32 / window.scale_factor() } else { 0.0 };
    if ui.get_home_gauges() != room {
        ui.set_home_gauges(room);
    }
}

impl Controller {
    /// The MCU has said what it can do: the pages are built with the gauges' row.
    pub(crate) fn telemetry_fitted(&mut self, ui: &AppWindow) {
        // Home's Vehicle comes and goes with the car's fault codes and the drive recorder; the focus
        // stays on its entry.
        let (had, has) = (ui.get_home_vehicle(), faults_setting::has_vehicle());
        ui.set_home_recording(drives_setting::recording());
        if had != has {
            let f = ui.global::<Focus>();
            let on = home_tile(ui, f.get_main_index()).filter(|_| ui.get_page() == Page::Home);
            ui.set_home_vehicle(has);
            if let Some(tile) = on {
                let at = ui.get_home_tiles().iter().position(|t| t == tile);
                f.set_main_index(at.unwrap_or(0) as i32);
            }
        }
        self.settings = std::cell::OnceCell::new();
        self.redraw_settings(ui);
    }

    /// The gauges' room beside CarPlay, as the switch, the MCU and the driving
    /// side want it. `sure`: an MCU that has not spoken by now has no car data.
    pub(crate) fn arrange_telemetry(&mut self, sure: bool) {
        if self.core.is_some() && (sure || telemetry_setting::on() || !telemetry_setting::wished()) {
            let changes = telemetry_setting::arrange(&self.state["config"]);
            if !changes.is_empty() {
                self.change(changes);
            }
        }
    }

    pub(crate) fn on_drives(&self, ui: &AppWindow) -> bool {
        ui.get_page() == Page::Settings && ui.global::<SettingsState>().get_kind() == ScreenKind::Drives
    }

    /// The knob is at another stop of the drive recorder's pages.
    pub(crate) fn drives_moved(&mut self, ui: &AppWindow) {
        if self.on_drives(ui) {
            let stop = ui.global::<Focus>().get_main_index().max(0) as usize;
            self.drive_pages.show(ui, stop, &mut self.drives, std::time::Instant::now());
        }
    }

    /// A push or a touch on one of their stops.
    pub(crate) fn drives_push(&mut self, ui: &AppWindow, stop: usize) {
        if self.on_drives(ui) {
            // (the gauges have nothing to push: on to the phone)
            if stop > 0 && self.drive_pages.gauge_stop().is_some() {
                return self.to_phone(ui);
            }
            let f = ui.global::<Focus>();
            f.set_zone(FocusZone::Main);
            let to = self.drive_pages.push(stop, &mut self.drives, std::time::Instant::now());
            f.set_main_index(to.unwrap_or(stop) as i32);
            self.drives_moved(ui);
            self.drives_follow(ui);
        }
    }

    /// The live view turned: to its second half where it has one, then away.
    pub(crate) fn drives_away(&mut self, ui: &AppWindow) -> bool {
        if !self.on_drives(ui) {
            return false;
        }
        if self.drive_pages.turns_over(&self.drives) {
            self.drives_moved(ui);
            return true;
        }
        let away = self.drive_pages.turns_away(&self.drives);
        if away {
            self.to_phone(ui);
        }
        away
    }

    /// The live view touched: New lap or Stop, or (neither) its other half.
    pub(crate) fn live_touch(&mut self, ui: &AppWindow, what: Option<drives_ui::Offer>) {
        if !self.on_drives(ui) {
            return;
        }
        let now = std::time::Instant::now();
        match what {
            None => self.drive_pages.turn_over(),
            Some(drives_ui::Offer::Stop) => {
                if let Some(stop) = self.drive_pages.touch_stop(&mut self.drives, now) {
                    ui.global::<Focus>().set_main_index(stop as i32);
                }
            }
            Some(_) => self.drive_pages.touch_lap(&mut self.drives, now),
        }
        self.drives_moved(ui);
        self.drives_follow(ui);
    }

    /// The gauges where they are a page: opened from wherever the driver is, the next one or the
    /// one before, and past the last of them the phone.
    pub(crate) fn turn_gauges(&mut self, ui: &AppWindow, on: bool) {
        if !self.on_drives(ui) || self.drive_pages.gauge_stop().is_none() {
            // (without the car's data there are none)
            if faults_setting::has_vehicle() && self.open_vehicle(ui, Some(drives_setting::GAUGES)) {
                self.drive_pages.gauges_from(on);
                self.enter_main(ui);
            }
            return;
        }
        match self.drive_pages.turn_gauges(on) {
            Some(stop) => {
                ui.global::<Focus>().set_main_index(stop as i32);
                self.drives_moved(ui);
            }
            None => self.to_phone(ui),
        }
    }

    /// The gauges' page, if it is up, as the car has it now: ten times a second at most.
    /// Whether there is something to draw.
    pub(crate) fn gauges_live(&mut self, ui: &AppWindow, now: std::time::Instant) -> bool {
        let up = self.on_drives(ui) && self.drive_pages.gauge_stop().is_some();
        let due = up && self.gauges_drawn.is_none_or(|at| now.saturating_duration_since(at) >= GAUGES_STEP);
        if due {
            self.gauges_drawn = Some(now);
            self.drive_pages.live(ui, &mut self.drives, now);
        }
        due
    }

    /// A step of the live view, if that is up: true for something to draw.
    pub(crate) fn drives_live(&mut self, ui: &AppWindow, now: std::time::Instant) -> bool {
        self.drives.look(now);
        let up = self.on_drives(ui) && self.drive_pages.listens() == drives::Open::Live;
        if up && let Some(stop) = self.drive_pages.live(ui, &mut self.drives, now) {
            ui.global::<Focus>().set_main_index(stop as i32);
            self.drives_moved(ui);
        }
        self.drives_follow(ui);
        up
    }

    /// The recorder knows which page is up, and Home and the gauges whether it records.
    pub(crate) fn drives_follow(&mut self, ui: &AppWindow) {
        let open = if self.on_drives(ui) { self.drive_pages.listens() } else { drives::Open::None };
        self.drives.attend(open);
        if drives_setting::set_recording(self.drives.recording()) {
            self.telemetry_fitted(ui);
        }
    }

    /// The live view is drawn again after so long without a word from the car.
    pub(crate) fn drives_wait(&self, ui: &AppWindow) -> Option<Duration> {
        if self.on_drives(ui) && self.drive_pages.gauge_stop().is_some() {
            return Some(if telemetry_setting::demo() { GAUGES_STEP } else { Duration::from_secs(1) });
        }
        let up = self.on_drives(ui) && self.drive_pages.listens() == drives::Open::Live;
        (up || self.drives.recording()).then_some(Duration::from_secs(1))
    }

    /// Home > Vehicle, or one of its pages at once. False without it.
    pub(crate) fn open_vehicle(&mut self, ui: &AppWindow, page: Option<&str>) -> bool {
        if ui.get_page() != Page::Settings {
            self.open_page(ui, Page::Settings);
        }
        let Some(at) = self.settings().node(&[]).and_then(|root| root.children().iter().position(faults_setting::is_vehicle)) else {
            return false;
        };
        // (Back there leads Home, not to Settings)
        self.route = vec![at];
        self.trail.clear();
        self.entry = 1;
        let is = |n: &livi_ui_model::settings::node::Node| page.is_some() && n.route_key() == page;
        if let Some(row) = self.settings().node(&self.route).and_then(|v| v.children().iter().position(is)) {
            self.route.push(row);
        }
        self.settings_screen(ui);
        self.enter_main(ui);
        true
    }

    /// The MCU passes on the messages of a Porsche: Home has the Car page's button.
    /// Whether that is news.
    pub(crate) fn porsche_fitted(&mut self, ui: &AppWindow) -> bool {
        let new = self.porsche.is_none();
        self.porsche.get_or_insert_default();
        ui.global::<CarState>().set_fitted(true);
        new
    }

    /// A message of the car; whether something on the screen follows it.
    pub(crate) fn porsche_hears(&mut self, ui: &AppWindow, message: &cardata::Message, now: std::time::Instant) -> bool {
        if let Some(car) = &mut self.porsche {
            car.hear(message);
        }
        let clock = self.tick_clock(ui);
        self.porsche_shows(ui, now) || clock
    }

    /// The Car page's values, if it is up; whether one is another than before.
    pub(crate) fn porsche_shows(&mut self, ui: &AppWindow, now: std::time::Instant) -> bool {
        let Some(car) = self.porsche.as_ref().filter(|_| ui.get_page() == Page::Car) else {
            return false;
        };
        let page = car.page(now);
        if page == self.porsche_page {
            return false;
        }
        let state = ui.global::<CarState>();
        let bars = page.bars.iter().map(|b| CarBar { label: b.label.into(), note: b.note.into(), value: b.value.as_str().into(), level: b.level, hot: b.hot });
        state.set_bars(ModelRc::new(VecModel::from_iter(bars)));
        let values = page.values.iter().map(|(label, value)| CarValue { label: (*label).into(), value: value.as_str().into() });
        state.set_values(ModelRc::new(VecModel::from_iter(values)));
        self.porsche_page = page;
        true
    }

    /// When to look again without a message: a value grows old, the car's next minute.
    pub(crate) fn porsche_wait(&self, ui: &AppWindow) -> Option<Duration> {
        let minute = self.porsche.as_ref().and_then(|car| car.next_minute(std::time::Instant::now()));
        let page = (ui.get_page() == Page::Car).then_some(Duration::from_secs(2));
        minute.into_iter().chain(page).min()
    }

    /// The MCU has said what it can do: used once the driver has accepted that
    /// it is a modified one. Whether something of it changed.
    /// `build`: which one it is (`cardata::build`); accepted is one of them.
    pub(crate) fn mcu_heard(&mut self, ui: &AppWindow, mcu: telemetry_setting::Mcu, build: &str) -> bool {
        self.mcu = mcu;
        let accepted = (self.mcu_build != build).then(|| first_setup::record().mcu_accepted(build));
        self.mcu_build = build.to_string();
        if let Some(flow) = &mut self.setup {
            flow.heard(mcu, accepted);
            self.show_setup(ui);
        }
        self.use_mcu(ui)
    }

    /// Settings and gauges follow the MCU's word and the driver's.
    pub(crate) fn use_mcu(&mut self, ui: &AppWindow) -> bool {
        use telemetry_setting::Mcu;
        let mcu = if self.mcu == Mcu::Ready && !first_setup::mcu_accepted(&self.mcu_build) { Mcu::NotAccepted } else { self.mcu };
        let asks = faults_setting::set_fitted(self.mcu_asks && mcu == Mcu::Ready);
        let new = telemetry_setting::set_mcu(mcu);
        if new {
            println!("[ui] telemetry: the MCU and the car's messages: {mcu:?}");
        }
        if new || asks {
            self.telemetry_fitted(ui);
        }
        new
    }
}
