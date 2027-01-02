// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The controller: the pages of Settings, and what is set on them.

use crate::*;

/// The unit's restart tool: `OPENP2000_RESTART`, else the initramfs's own if it is there.
pub(crate) fn restart_tool() -> Option<PathBuf> {
    match std::env::var_os("OPENP2000_RESTART") {
        Some(tool) => Some(PathBuf::from(tool)).filter(|t| !t.as_os_str().is_empty()),
        None => Some(PathBuf::from("/bin/p2000-restart")).filter(|t| t.exists()),
    }
}

/// How long a wheel button's row waits for its press.
pub(crate) const LEARN_FOR: Duration = Duration::from_secs(15);

/// The Equalizer graph's values for the Slint view (settings/equalizer.slint).
pub(crate) fn show_graph(s: &SettingsState, g: &dsp_eq::Graph) {
    let strings = |v: &[String]| {
        ModelRc::from(Rc::new(VecModel::from(
            v.iter().map(|t| slint::SharedString::from(t.as_str())).collect::<Vec<_>>(),
        )))
    };
    // The labels never change: set once.
    if s.get_eq_labels().row_count() != g.labels.len() {
        s.set_eq_labels(strings(&g.labels));
        s.set_eq_names(strings(&g.names));
    }
    s.set_eq_gains(ModelRc::from(Rc::new(VecModel::from(
        g.gains.iter().map(|v| i32::from(*v)).collect::<Vec<_>>(),
    ))));
    s.set_eq_texts(strings(&g.texts));
    s.set_eq_curve(g.curve.as_str().into());
    s.set_eq_preset(g.preset.as_str().into());
}

/// One row of a settings list for the Slint view. A paired phone is drawn
/// as the desktop UI draws it (`livi-ui/src/settings_ui/render.rs`), without
/// its "delete" tool: the phone's own page (Settings > Phones) forgets it.
pub(crate) fn row_data(row: &Row, focus_at: i32) -> RowData {
    let device = row.device.as_ref();
    let image = device.map_or(row.icon, |d| Some(d.protocol_icon));
    let transport = device.and_then(|d| d.transport_icon);
    let battery = device.and_then(|d| d.battery);
    RowData {
        label: row.label.clone().into(),
        value: row.value.clone().into(),
        icon: image.map(icon).unwrap_or_default(),
        has_icon: image.is_some(),
        node: row.node as i32,
        focus_at,
        tool_offset: -1,
        enabled: row.enabled,
        checked: row.checked,
        level: row.level,
        dimmed: row.dimmed,
        icon_active: device.is_some_and(|d| d.presence == Presence::Active),
        has_transport: transport.is_some(),
        transport: transport.map(icon).unwrap_or_default(),
        has_battery: battery.is_some(),
        battery: battery.map_or(0, |b| i32::from(b.0)),
        charging: battery.is_some_and(|b| b.1),
        has_signal: device.is_some_and(|d| d.signal.is_some()),
        signal: device.and_then(|d| d.signal).map_or(0, i32::from),
        presence: match device.map(|d| d.presence) {
            Some(Presence::Active) => 0,
            Some(Presence::Available) => 1,
            _ => 2,
        },
        // A button with a change of its own (SSH access's Generate and
        // Show/Hide; `Controller::press`) is drawn as one; other button rows
        // (core actions this UI does not make) stay as before.
        button: row.button.as_str().into(),
        outlined: row.outlined,
        kind: match row.kind {
            ModelRowKind::Button if row.change.is_some() => RowKind::Button,
            ModelRowKind::Switch => RowKind::Toggle,
            ModelRowKind::Slider => RowKind::Slider,
            ModelRowKind::Info | ModelRowKind::Progress => RowKind::Info,
            ModelRowKind::Device => RowKind::Device,
            _ => RowKind::Route,
        },
        ..Default::default()
    }
}

impl Controller {
    /// Starts the restart tool; false without one. It does not come back: the unit goes down.
    /// If it ends all the same, that is said in the log and the screen can be left with Back.
    pub(crate) fn restart_unit(&mut self) -> bool {
        let Some(tool) = self.restart_tool.clone() else {
            return false;
        };
        std::thread::Builder::new()
            .name("restart".into())
            .spawn(move || {
                let out = std::process::Command::new(&tool)
                    .stdin(std::process::Stdio::null())
                    .status();
                eprintln!("[ui] the unit did not restart: {out:?}");
            })
            .is_ok()
    }

    /// Whether child `node` of the open page is LIVI's Restart System. Its page has no rows:
    /// the desktop UI restarts on opening it. Here the row asks first.
    pub(crate) fn is_restart(&self, node: usize) -> bool {
        let at: Vec<usize> = self.route.iter().copied().chain([node]).collect();
        self.settings()
            .node(&at)
            .and_then(livi_ui_model::settings::node::Node::route_key)
            == Some("restart")
    }

    /// A settings helper thread is done (Car Setting, Equalizer, Web
    /// interface, SSH access): draw the open list or Equalizer graph again.
    pub(crate) fn redraw_settings(&mut self, ui: &AppWindow) {
        if self.setup.is_some() {
            self.show_setup(ui);
        }
        let kind = ui.global::<SettingsState>().get_kind();
        if ui.get_page() == Page::Settings && matches!(kind, ScreenKind::List | ScreenKind::Equalizer | ScreenKind::Slider) {
            self.settings_screen(ui);
            let f = ui.global::<Focus>();
            let last = (self.target_count(ui) - 1).max(0);
            if f.get_main_index() > last {
                f.set_main_index(last);
            }
        }
    }

    /// The wheel button that was pressed for the row that waits: without an action
    /// yet, the choice of one opens.
    pub(crate) fn button_learned(&mut self, ui: &AppWindow, button: buttons::Button) {
        telemetry_setting::learned(button);
        let next = self.settings().node(&self.route).and_then(|n| buttons::next(n, &telemetry_setting::wheel_buttons()));
        let Some(next) = next.filter(|_| ui.get_page() == Page::Settings) else {
            return self.redraw_settings(ui);
        };
        self.enter_child(ui, next);
    }

    /// Settings > Car > Wheel buttons or a page of it is on the screen.
    pub(crate) fn on_buttons(&self, ui: &AppWindow) -> bool {
        ui.get_page() == Page::Settings && self.settings().node(&self.route).is_some_and(buttons::is_own_page)
    }

    /// A row waits for its press only so long: then it says that none came, and the
    /// buttons are the radio's again.
    pub(crate) fn follow_learning(&mut self, ui: &AppWindow, now: std::time::Instant) {
        if !telemetry_setting::wheel_buttons().learning() {
            self.learn_since = None;
            return;
        }
        let Some(since) = self.learn_since else {
            self.learn_since = Some(now);
            let wake = redraw_later();
            let _ = std::thread::Builder::new().name("learn-wait".into()).spawn(move || {
                for wait in [SETTLE_FOR, LEARN_FOR - SETTLE_FOR + Duration::from_millis(100)] {
                    std::thread::sleep(wait);
                    wake();
                }
            });
            return;
        };
        if now.saturating_duration_since(since) >= LEARN_FOR {
            println!("[ui] wheel buttons: no press was heard");
            self.learn_since = None;
            telemetry_setting::unheard();
            self.redraw_settings(ui);
        }
    }

    /// The part of the system the open page belongs to.
    fn part(&self) -> Part {
        let keys: Vec<_> = (1..=self.route.len())
            .filter_map(|n| self.settings().node(&self.route[..n]).and_then(livi_ui_model::settings::node::Node::route_key))
            .collect();
        match keys.first() {
            Some(&"devices" | &"carplay") => Part::Phone,
            _ if keys.contains(&dsp_eq::ROUTE) => Part::Media,
            _ => Part::Car,
        }
    }

    pub(crate) fn settings_screen(&mut self, ui: &AppWindow) {
        // Fault codes: the rows are what was read.
        let build = faults_setting::version();
        if std::mem::replace(&mut self.faults_built, build) != build {
            self.settings = std::cell::OnceCell::new();
        }
        if std::mem::take(&mut self.picture_new) {
            set_home_picture(ui);
            // (the Tyres row comes and goes with the sports car)
            self.settings = std::cell::OnceCell::new();
        }
        if std::mem::take(&mut self.look_new) {
            look::apply(ui, look_setting::current());
        }
        // SSH access: its status is read in the background while its page
        // is open (first, so that the first draw says "Checking…"); a
        // password made there is forgotten as soon as the page is left.
        if self.settings().node(&self.route).is_some_and(ssh_access::is_page) {
            ssh_access::refresh_if_stale(redraw_later());
        } else {
            ssh_access::forget();
        }
        // Web interface: the Wi-Fi password shown there is hidden again once the page is left.
        if !self.settings().node(&self.route).is_some_and(web_setting::is_page) {
            web_setting::forget_wifi();
        }
        // Wheel buttons: a row waits for its press only while its page is open.
        if !self.settings().node(&self.route).is_some_and(livi_ui_model::settings::buttons::of_one) {
            telemetry_setting::stop_learning();
        }
        ui.global::<Place>().set_settings(self.part());
        let on_phones = self.on_phones();
        let on_media = self.settings().node(&self.route).and_then(livi_ui_model::settings::node::Node::route_key)
            == Some(media_ui::SETTINGS_ROUTE);
        let s = ui.global::<SettingsState>();
        // Every settings page has the back chevron as its first focus stop:
        // on a child page it goes one page up, on the main page to Home.
        s.set_can_back(true);
        s.set_show_apply(false);
        s.set_capture_open(false);
        // The drive recorder's pages have no rows of Settings.
        let key = self.settings().node(&self.route).and_then(livi_ui_model::settings::node::Node::route_key);
        let ours = [drives_setting::GAUGES, drives_setting::RECORD, drives_setting::DRIVES, drives_setting::TIMERS];
        if let Some(key) = ours.into_iter().find(|k| Some(*k) == key) {
            // (a page that is up and drawn again stays where it is)
            if s.get_kind() == ScreenKind::Drives && self.drive_pages.is(key) {
                return;
            }
            self.rows.clear();
            s.set_kind(ScreenKind::Drives);
            let now = std::time::Instant::now();
            self.drive_pages.open(ui, key, &mut self.drives, now);
            self.step_vehicle(Event::Opened { wide: ui.global::<Ui>().get_wide() }, now);
            return self.show_drives(ui, 0);
        }
        let Some(screen) = self
            .settings()
            .screen(&self.route, &self.state, &Strings::new("en"))
        else {
            self.route.clear();
            self.trail.clear();
            return self.settings_screen(ui);
        };
        match screen {
            Screen::List { title, mut rows, .. } => {
                if self.route.is_empty() {
                    // (it is Home's)
                    let list = self.settings();
                    rows.retain(|r| !list.node(&[r.node]).is_some_and(faults_setting::is_vehicle));
                }
                let (title, rows) = if on_phones {
                    self.phones.screen(title, rows, &self.state)
                } else if on_media {
                    (title, self.media_settings_rows(rows))
                } else {
                    (title, rows)
                };
                // The small panel says it in a card, as CarPlay's page does.
                let compact = ui.global::<Ui>().get_compact();
                let empty = on_phones
                    && compact
                    && rows.first().is_some_and(|r| r.label == phones::EMPTY);
                let (head, text) = phones::EMPTY.split_once(". ").filter(|_| empty).unwrap_or_default();
                s.set_empty_title(head.into());
                s.set_empty_text(text.into());
                s.set_title(title.into());
                s.set_kind(ScreenKind::List);
                s.set_icons(rows.iter().any(|r| r.icon.is_some()));
                self.rows = rows;
                // Read the saved curve on entry, never on each knob detent.
                if self.route.is_empty() && self.rows.iter().any(|row| row.label == "Audio") {
                    show_graph(&s, &dsp_eq::graph(&dsp_eq::load()));
                }
                // One knob stop per row, in order: the list scrolls to the row that has the
                // focus (SettingsView reveals the row a stop holds), so every row of a long
                // page (About) can be reached.
                s.set_focus_rows(ModelRc::from(Rc::new(VecModel::from(
                    (0..self.rows.len() as i32).collect::<Vec<_>>(),
                ))));
                s.set_rows(ModelRc::from(Rc::new(VecModel::from(
                    self.rows
                        .iter()
                        .enumerate()
                        .map(|(i, row)| {
                            let mut data = row_data(row, i as i32);
                            // Connections: not the phone of the row below it.
                            if compact && row.icon == Some("SmartphoneOutlined") {
                                data.icon = icon("LinkOutlined");
                            }
                            // Phones' rows are drawn as buttons, "Forget" on each phone
                            // (`phones_step` acts).
                            if on_phones && row.kind == ModelRowKind::Button {
                                data.kind = RowKind::Button;
                                if compact {
                                    match row.button.as_str() {
                                        phones::FORGET => data.button_icon = icon("DeleteOutlined"),
                                        phones::SHOW => data.button_icon = icon("OpenInFull"),
                                        _ => data.wide_button = true,
                                    }
                                    data.has_button_icon = !data.wide_button;
                                }
                            }
                            data
                        })
                        .collect::<Vec<_>>(),
                ))));
            }
            Screen::Select { title, options } => {
                // Preview only. Selection still goes through the existing DSP model.
                if title == "Preset" {
                    let curves: Vec<slint::SharedString> = options.iter().map(|choice| {
                        dsp_eq::PRESETS.iter()
                            .find(|(_, label, _)| *label == choice.label.as_str())
                            .and_then(|(id, _, _)| dsp_eq::preset_gains(id))
                            .map(|g| dsp_eq::curve(&g).into())
                            .unwrap_or_else(|| s.get_eq_curve())
                    }).collect();
                    s.set_preset_curves(ModelRc::from(Rc::new(VecModel::from(curves))));
                }
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Select);
                s.set_picks(ModelRc::from(Rc::new(VecModel::from(
                    options
                        .into_iter()
                        .map(|p| PickData {
                            label: p.label.into(),
                            selected: p.selected,
                        })
                        .collect::<Vec<_>>(),
                ))));
            }
            Screen::Number {
                title,
                value,
                min,
                max,
                step,
                text,
            } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Number);
                s.set_number_value(value as f32);
                s.set_number_step(step as f32);
                s.set_number_text(text.into());
                s.set_number_has_min(min.is_some());
                s.set_number_has_max(max.is_some());
                s.set_number_min(min.unwrap_or(0.0) as f32);
                s.set_number_max(max.unwrap_or(0.0) as f32);
            }
            Screen::Slider { title, level, text } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Slider);
                s.set_level(level);
                s.set_level_text(text.into());
            }
            Screen::Text {
                title,
                value,
                max_len,
                ..
            } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Text);
                s.set_text_value(value.into());
                s.set_text_max(max_len.unwrap_or(64) as i32);
            }
            Screen::Color { title, .. }
            | Screen::Custom { title, .. }
            | Screen::Calibration { title, .. }
            | Screen::Wheels { title, .. } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Pending);
                s.set_pending_name("No hardware service connected".into());
            }
            Screen::Equalizer { title, graph } => {
                self.rows.clear();
                // (what some themes call it)
                s.set_eq_title(title.replacen("Equalizer", "Tone", 1).into());
                s.set_title(title.into());
                show_graph(&s, &graph);
                s.set_kind(ScreenKind::Equalizer);
            }
        }
    }

    /// The knob on the Equalizer graph (`dsp_eq::knob`): turning moves
    /// between Preset, Reset and the bands, or sets the band being adjusted.
    pub(crate) fn equalizer_knob(&mut self, ui: &AppWindow, input: dsp_eq::Knob) {
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        let nav = dsp_eq::Nav {
            index: f.get_main_index().max(0) as usize,
            adjusting: f.get_editing(),
        };
        let (nav, step) = dsp_eq::knob(nav, input);
        f.set_main_index(nav.index as i32);
        f.set_editing(nav.adjusting);
        match step {
            dsp_eq::Step::Nothing => {}
            dsp_eq::Step::Gain(band, steps) => {
                if let Some(change) = dsp_eq::step_gain(&dsp_eq::load().gains(), band, steps) {
                    self.change([change]);
                    self.settings_screen(ui);
                }
            }
            dsp_eq::Step::Open(child) => self.open_child(ui, child),
            dsp_eq::Step::Leave => self.back(ui),
        }
    }

    /// Touch on the Equalizer graph: a band touched (selected), dragged to a
    /// height (0 top, 1 bottom: set to the value drawn there).
    pub(crate) fn equalizer_touch(&mut self, ui: &AppWindow, band: usize, y: Option<f32>) {
        if ui.global::<SettingsState>().get_kind() != ScreenKind::Equalizer || band >= dsp_eq::BANDS {
            return;
        }
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_editing(false);
        f.set_main_index(dsp_eq::stop_index(dsp_eq::Stop::Band(band)) as i32);
        if let Some(y) = y
            && let Some(change) = dsp_eq::set_gain(
                &dsp_eq::load().gains(),
                band,
                dsp_eq::gain_at(f64::from(y)).into(),
            )
        {
            self.change([change]);
            self.settings_screen(ui);
        }
    }

    /// A finger on the slider of the open page.
    pub(crate) fn slider_touch(&mut self, ui: &AppWindow, level: f32) {
        if ui.global::<SettingsState>().get_kind() == ScreenKind::Slider {
            self.change(self.settings().level(&self.route, None, level));
            self.settings_screen(ui);
        }
    }

    /// Opens a child page of the open page (the Equalizer's Preset and Reset).
    pub(crate) fn open_child(&mut self, ui: &AppWindow, child: usize) {
        if self.settings().opens(&self.route, child) {
            self.enter_child(ui, child);
        }
    }

    /// The open page's child `node`, from its top.
    pub(crate) fn enter_child(&mut self, ui: &AppWindow, node: usize) {
        let s = ui.global::<SettingsState>();
        self.trail.push((ui.global::<Focus>().get_main_index(), s.get_scroll()));
        self.route.push(node);
        // An empty wheel button's page waits for its press at once.
        let waits = self.settings().node(&self.route).and_then(|n| buttons::opened(n, &telemetry_setting::wheel_buttons()));
        self.change(waits);
        self.settings_screen(ui);
        s.set_scroll(0.0);
        self.enter_main(ui);
    }

    /// The page above the open one; on the small panel as it was left.
    pub(crate) fn leave_child(&mut self, ui: &AppWindow) {
        let popped = self.route.pop();
        let left = self.trail.pop();
        self.settings_screen(ui);
        self.enter_main(ui);
        if let Some((focus, scroll)) = left.filter(|_| self.small_order(ui)) {
            let last = (self.target_count(ui) - 1).max(0);
            ui.global::<Focus>().set_main_index(focus.clamp(0, last));
            ui.global::<SettingsState>().set_scroll(scroll);
        }
        self.refocus(ui, popped);
    }

    /// Back on the Equalizer graph from its Preset or Reset page: the focus
    /// returns to the stop that opened it (other pages start on Back).
    pub(crate) fn refocus(&self, ui: &AppWindow, popped: Option<usize>) {
        if ui.global::<SettingsState>().get_kind() != ScreenKind::Equalizer {
            return;
        }
        let stop = match popped {
            Some(dsp_eq::PRESET_CHILD) => dsp_eq::Stop::Preset,
            Some(dsp_eq::RESET_CHILD) => dsp_eq::Stop::Reset,
            _ => return,
        };
        ui.global::<Focus>().set_main_index(dsp_eq::stop_index(stop) as i32);
    }

    /// A row with a change of its own (a button, e.g. SSH access's Generate
    /// and Show/Hide) was pushed or touched: the change is made in place,
    /// the page drawn again and the focus kept.
    pub(crate) fn press(&mut self, ui: &AppWindow, index: usize) {
        if ui.get_page() == Page::Settings
            && ui.global::<SettingsState>().get_kind() == ScreenKind::List
            && self.on_phones()
        {
            return self.phones_step(ui, index);
        }
        let Some(change) = self
            .rows
            .get(index)
            .filter(|row| row.enabled && row.kind != ModelRowKind::Switch)
            .and_then(|row| row.change.clone())
        else {
            return;
        };
        if self.restart_tool.is_some() && matches!(change, Change::Act(Action::Restart)) {
            // Settings > Media, "Restart now": the unit's restart, not core's.
            return self.ask(ui, phones::Confirm::restart());
        }
        self.change([change]);
        if std::mem::take(&mut self.setup_again) {
            return self.start_setup(ui, setup::Kind::Again);
        }
        match self.touch_ask.take() {
            Some(touch_panel::Ask::Calibrate) => return self.start_calibration(ui, std::time::Instant::now()),
            Some(touch_panel::Ask::Reset) => self.keep_calibration(touch_panel::Saved::Default),
            None => {}
        }
        self.settings_screen(ui);
        let f = ui.global::<Focus>();
        let last = (self.target_count(ui) - 1).max(0);
        if f.get_main_index() > last {
            f.set_main_index(last);
        }
    }

    /// A touch on a row that opens a page (SettingsRow's `open`, with the
    /// row's node): the same as the knob's push on it.
    pub(crate) fn open_touch(&mut self, ui: &AppWindow, node: usize) {
        if ui.get_page() != Page::Settings || ui.global::<SettingsState>().get_kind() != ScreenKind::List {
            return;
        }
        let Some(at) = self.rows.iter().position(|r| r.node == node && r.kind != ModelRowKind::Device) else {
            return;
        };
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_main_index(at as i32 + i32::from(ui.global::<SettingsState>().get_can_back()));
        self.activate(ui);
    }

    /// A touch on an option of a choice (SelectBody's `pick`): the same as the
    /// knob's push on it, chosen and back on the page before.
    pub(crate) fn pick_touch(&mut self, ui: &AppWindow, option: usize) {
        let s = ui.global::<SettingsState>();
        if ui.get_page() != Page::Settings || s.get_kind() != ScreenKind::Select || option >= s.get_picks().row_count() {
            return;
        }
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_main_index(option as i32 + i32::from(s.get_can_back()));
        self.activate(ui);
    }

    /// A touch on a number's minus or plus: the value it came to.
    pub(crate) fn number_touch(&mut self, ui: &AppWindow, value: f32) {
        if ui.get_page() != Page::Settings || ui.global::<SettingsState>().get_kind() != ScreenKind::Number {
            return;
        }
        self.change(self.settings().number(&self.route, value as f64, &self.state));
        self.settings_screen(ui);
    }

    /// A checkbox row was pushed (controller) or its box touched. The value
    /// changes in place, as on the desktop UI: the page is drawn again and
    /// the focus stays on the row, so the next push turns it back. Going
    /// through `enter_main` here put the focus on Back, and the next push
    /// then left the page instead of toggling again.
    pub(crate) fn toggle(&mut self, ui: &AppWindow, index: usize) {
        let Some(row) = self
            .rows
            .get(index)
            .filter(|row| row.enabled && row.kind == ModelRowKind::Switch)
            .cloned()
        else {
            return;
        };
        let changes: Vec<Change> = match row.change {
            Some(change) => std::iter::once(change)
                .chain(row.action.map(Change::Act))
                .collect(),
            None => self
                .settings()
                .toggle(&self.route, row.node, &self.state)
                .into_iter()
                .collect(),
        };
        self.change(changes);
        self.settings_screen(ui);
        let f = ui.global::<Focus>();
        let last = (self.target_count(ui) - 1).max(0);
        if f.get_main_index() > last {
            f.set_main_index(last);
        }
    }

    pub(crate) fn adjust(&mut self, ui: &AppWindow, delta: i32) {
        if ui.get_page() == Page::Media {
            return self.media_seek(ui, delta);
        }
        let s = ui.global::<SettingsState>();
        match s.get_kind() {
            ScreenKind::Number => {
                let mut value = s.get_number_value() + delta as f32 * s.get_number_step();
                if s.get_number_has_min() {
                    value = value.max(s.get_number_min());
                }
                if s.get_number_has_max() {
                    value = value.min(s.get_number_max());
                }
                self.change(self.settings().number(&self.route, value as f64, &self.state));
            }
            ScreenKind::Slider => {
                let step = self.settings().level_step(&self.route);
                let value = (s.get_level() + delta as f32 * step).clamp(0.0, 1.0);
                self.change(self.settings().level(&self.route, None, value));
            }
            _ => {}
        }
        self.settings_screen(ui);
    }
}
