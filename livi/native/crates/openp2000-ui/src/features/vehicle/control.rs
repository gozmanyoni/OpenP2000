// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The controller: gauges, drive recorder and the MCU with car data.

use livi_core_proto::message::PhoneApp;

use crate::*;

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
        // (`run.rs` has it: the camera's)
        Act::FrontCamera => {}
        Act::Lap => controller.borrow_mut().drives.lap(std::time::Instant::now()),
        Act::PhoneHome => controller.borrow_mut().open_on_phone(ui, PhoneApp::Home),
        Act::Maps => controller.borrow_mut().open_on_phone(ui, PhoneApp::Maps),
        Act::Phone => controller.borrow_mut().open_on_phone(ui, PhoneApp::Phone),
        Act::Music => controller.borrow_mut().open_on_phone(ui, PhoneApp::Music),
        // (as the knob's own Home: what is open there decides)
        Act::Home => {
            if let Err(e) = tap(ui, "Home") {
                println!("[ui] wheel buttons: {e}");
            }
        }
    }
}

/// The wheel's button that accepts a call, or the one that ends it.
pub(crate) fn call_button(controller: &RefCell<Controller>, end: bool) {
    println!("[ui] wheel buttons: {} call", if end { "end" } else { "accept" });
    // (core knows whether one rings or goes on, or the assistant listens)
    if let Some(core) = &controller.borrow().core {
        core.act(Action::CallButton { end });
    }
}

/// Asks for the messages the car's decoder needs now, if there is one.
pub(crate) fn ask_car(asker: &mut mcu::Asker, car: &Option<Box<dyn cardata::Decoder>>, wheel: &wheel::Wheel, gauges: &telemetry::Panel, holds: Holds, switch: &camera_switch::Switch, c: &Controller) {
    // (a made-up panel may stand on an MCU that knows nothing of this)
    if telemetry_setting::demo() {
        return;
    }
    if !telemetry_setting::mcu_ready() {
        return asker.stop();
    }
    if let Some(car) = car {
        // (the page of them is settings', and stays open under what lies over it)
        let up = gauges.wanted() || c.drive_pages.gauges();
        let (chosen, drives) = (telemetry_setting::wheel_buttons(), c.drives.listens());
        let now = std::time::Instant::now();
        asker.follow(mcu::Wish {
            list: car.list(cardata::For { gauges: up, buttons: wheel.wanted(&chosen, holds), drives, camera: switch.listens(telemetry_setting::front_camera()) }, now),
            buttons: if holds == Holds::None { Vec::new() } else { wheel.held(&chosen, car.button_bits(holds), now) },
            camera: switch.asks(),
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
            self.show_drives(ui, stop);
        }
    }

    /// One of these pages, with the knob at `stop`.
    pub(crate) fn show_drives(&mut self, ui: &AppWindow, stop: usize) {
        let now = std::time::Instant::now();
        self.drive_pages.show(ui, stop, &mut self.drives, now);
        if self.drive_pages.gauges() {
            if let Some(page) = stop.checked_sub(1) {
                self.step_vehicle(Event::At(page), now);
            }
            self.show_gauges(ui, now);
        }
    }

    /// The gauges' state takes a step; what is to follow from it is the caller's.
    pub(crate) fn step_vehicle(&mut self, event: Event, now: std::time::Instant) -> Option<Effect> {
        self.vehicle.reduce(event, &Env::at(now))
    }

    pub(crate) fn on_gauges(&self, ui: &AppWindow) -> bool {
        self.on_drives(ui) && self.drive_pages.gauges()
    }

    /// Whether something on their page is another than before.
    pub(crate) fn show_gauges(&self, ui: &AppWindow, now: std::time::Instant) -> bool {
        bind::show(ui, &view_model::Sheet::of(&self.vehicle, &Env::at(now)))
    }

    /// The car's decoder has news; whether something on the screen follows it.
    pub(crate) fn vehicle_hears(&mut self, ui: &AppWindow, readings: cardata::Readings, board: timers::Board, clock: Option<cardata::CarClock>, now: std::time::Instant) -> bool {
        self.step_vehicle(Event::Heard { readings, board, clock }, now);
        let minute = clock.is_some() && self.tick_clock(ui);
        self.gauges_live(ui, now) || minute
    }

    /// A finger on the gauges.
    pub(crate) fn tap_gauges(&mut self, ui: &AppWindow) {
        self.step_vehicle(Event::Tapped, std::time::Instant::now());
        self.enter_main(ui);
    }

    /// A push or a touch on one of their stops.
    pub(crate) fn drives_push(&mut self, ui: &AppWindow, stop: usize) {
        if self.on_drives(ui) {
            // (the gauges have nothing to push: on to the phone)
            if stop > 0 && self.drive_pages.gauges() {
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
        let now = std::time::Instant::now();
        if !self.on_gauges(ui) {
            // (without the car's data there are none)
            if telemetry_setting::gauges_fitted() && self.open_vehicle(ui, Some(drives_setting::GAUGES)) {
                self.step_vehicle(Event::From { first: on }, now);
                self.enter_main(ui);
            }
            return;
        }
        match self.step_vehicle(Event::Turned { on }, now) {
            Some(Effect::Page(page)) => {
                ui.global::<Focus>().set_main_index(page as i32 + 1);
                self.drives_moved(ui);
            }
            _ => self.to_phone(ui),
        }
    }

    /// The gauges' page, if it is up, as the car has it now: ten times a second at most.
    /// Whether there is something to draw.
    pub(crate) fn gauges_live(&mut self, ui: &AppWindow, now: std::time::Instant) -> bool {
        self.on_gauges(ui) && self.step_vehicle(Event::Due, now).is_some() && self.show_gauges(ui, now)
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
        if self.on_gauges(ui) {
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
        let keys: Vec<_> = self.settings().node(&self.route).map(|v| v.children().iter().map(|n| n.route_key()).collect()).unwrap_or_default();
        // The gauges are all there is: no list with one row.
        let only = keys == [Some(drives_setting::GAUGES)];
        let page = if only { Some(drives_setting::GAUGES) } else { page };
        if let Some(row) = keys.iter().position(|key| page.is_some() && *key == page) {
            self.route.push(row);
            self.entry += usize::from(only);
        }
        self.settings_screen(ui);
        self.enter_main(ui);
        true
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
            flow.vehicle.faults = telemetry_setting::offers().faults;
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
