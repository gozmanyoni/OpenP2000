// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The controller: first-start setup and calibration.

use crate::*;

/// What the setup's touch hit.
#[derive(Clone, Copy)]
pub(crate) enum SetupTouch {
    Stop(usize),
    Letter(usize),
    Back,
}

/// The Done step's Wi-Fi line from `p2000-wifi-country apply`'s answer
/// (`applied`, `unchanged`, `later <why>`, `failed <what>`).
pub(crate) fn wifi_text(answer: &str, band: &str) -> String {
    let (word, why) = answer.split_once(' ').unwrap_or((answer, ""));
    match word {
        "applied" => format!("Wi-Fi now runs on {band}. A phone may need a moment to find it again."),
        "unchanged" => format!("Wi-Fi already runs on {band}."),
        "later" if !why.is_empty() => format!("Wi-Fi changes to {band} at the next start: {why}."),
        "failed" => format!("Wi-Fi could not switch to {band} now. The next start tries again."),
        _ => format!("Wi-Fi changes to {band} at the next start."),
    }
}

/// How long it waits at most for the MCU to hold the buttons back.
pub(crate) const SETTLE_FOR: Duration = Duration::from_secs(3);

/// After every message: a finger that has rested long enough opens the
/// calibration, an open one runs out, and a new matrix goes into use.
pub(crate) fn follow_calibration(
    ui: &AppWindow,
    c: &RefCell<Controller>,
    touch: &mut touch::Touch,
    covered: bool,
    now: std::time::Instant,
) {
    if touch.held(now) && !covered && touch_panel::available() && c.borrow().calibration.is_none() {
        dispatch_touch(ui, touch.cancel());
        c.borrow_mut().start_calibration(ui, now);
    }
    let mut c = c.borrow_mut();
    c.calibration_tick(ui, now);
    if let Some(matrix) = c.touch_matrix.take() {
        touch.set_matrix(matrix);
    }
}

/// When `follow_calibration` has something to do next, if at all.
pub(crate) fn calibration_wait(c: &Controller, touch: &touch::Touch, now: std::time::Instant) -> Option<Duration> {
    let open = c.calibration.as_ref().map(|c| c.left(now));
    let hold = touch.hold_left(now).filter(|_| touch_panel::available());
    open.into_iter().chain(hold).min()
}

impl Controller {
    /// The setup is open and not behind CarPlay.
    pub(crate) fn setup_shown(&self) -> bool {
        self.setup.as_ref().is_some_and(|f| !f.hidden)
    }

    /// A start of the UI: the setup opens where this system has it
    /// (`first_setup::available`) and it has not been finished on this unit.
    pub(crate) fn setup_at_start(&mut self, ui: &AppWindow) {
        if first_setup::available() && !first_setup::done() {
            self.start_setup(ui, setup::Kind::First);
        }
    }

    /// What the setup needs to know of the vehicle now.
    pub(crate) fn vehicle(&self) -> setup::Vehicle {
        let record = first_setup::record();
        let engine = telemetry_setting::engine();
        let (blower, boost) = telemetry_setting::blower_keys();
        setup::Vehicle {
            car: livi_core_proto::car::current(),
            mcu: self.mcu,
            accepted: record.mcu_accepted(&self.mcu_build),
            engine_asked: record.engine || engine.is_some(),
            engine,
            blower,
            boost,
            faults: telemetry_setting::offers().faults,
        }
    }

    /// A finished unit whose vehicle has steps it has not been through (a
    /// modified MCU flashed since): only those. With `--core` once core is
    /// there: before, what the unit keeps may not be in place.
    pub(crate) fn setup_vehicle(&mut self, ui: &AppWindow) {
        if first_setup::available() && self.setup.is_none() && !self.setup_later && first_setup::done() && self.vehicle().open_steps() {
            self.start_setup(ui, setup::Kind::Vehicle);
        }
    }

    /// Opens the setup over the page shown.
    pub(crate) fn start_setup(&mut self, ui: &AppWindow, kind: setup::Kind) {
        self.setup_table = wifi_country::load_table();
        self.setup_chosen = None;
        let mut flow = setup::Flow::new(&self.setup_table, &wifi_country::saved(), kind, self.vehicle());
        self.setup_rows = None;
        // Behind CarPlay if it has the screen now (a start with a session on).
        flow.hidden = ui.get_page() == Page::Projection;
        self.setup = Some(flow);
        self.show_setup(ui);
    }

    /// The setup's knob or touch outcome.
    pub(crate) fn setup_outcome(&mut self, ui: &AppWindow, outcome: setup::Outcome) {
        match outcome {
            setup::Outcome::Nothing => return,
            setup::Outcome::Moved => {}
            setup::Outcome::Chosen(code) => {
                // Saved at once; the Wi-Fi changes at the latest at the next start.
                match wifi_country::write(&code, &self.setup_table) {
                    Ok(()) => self.setup_chosen = Some(code),
                    Err(e) => {
                        eprintln!("openp2000-ui: the Wi-Fi country was not saved: {e}");
                        if let Some(flow) = &mut self.setup {
                            flow.country = wifi_country::saved();
                        }
                    }
                }
            }
            setup::Outcome::Accepted | setup::Outcome::Declined => {
                let accepted = outcome == setup::Outcome::Accepted;
                println!("[ui] setup: the modified MCU: {outcome:?}");
                let said = if accepted { first_setup::MCU_NOTICE } else { 0 };
                let build = if accepted { self.mcu_build.clone() } else { String::new() };
                if let Err(e) = first_setup::update(|r| (r.mcu, r.mcu_build) = (said, build)) {
                    eprintln!("openp2000-ui: the answer about the MCU was not recorded: {e}");
                }
                self.use_mcu(ui);
                self.arrange_telemetry(!accepted);
                if !accepted && self.setup.as_ref().is_some_and(|f| f.kind() == setup::Kind::Vehicle) {
                    return self.setup_outcome(ui, setup::Outcome::Later);
                }
                self.setup_finished(ui);
            }
            setup::Outcome::Picked(row, key) => {
                telemetry_setting::choose(row, key);
                self.setup_finished(ui);
            }
            setup::Outcome::Finished => self.setup_finished(ui),
            setup::Outcome::Close | setup::Outcome::Later => {
                self.setup_later |= outcome == setup::Outcome::Later;
                self.setup = None;
                ui.global::<SetupState>().set_shown(false);
                if ui.get_page() == Page::Settings {
                    self.settings_screen(ui);
                }
                // (the MCU may have spoken on the last step only)
                self.setup_vehicle(ui);
                return;
            }
        }
        self.show_setup(ui);
    }

    /// The last step was reached: recorded, and the Wi-Fi follows the country.
    pub(crate) fn setup_finished(&mut self, ui: &AppWindow) {
        let Some(flow) = self.setup.as_ref().filter(|f| f.step() == setup::Step::Done) else {
            return;
        };
        let engine = flow.engine_done();
        if let Err(e) = first_setup::update(|r| {
            r.done = true;
            r.engine |= engine;
        }) {
            eprintln!("openp2000-ui: the setup was not recorded as done: {e}");
        }
        self.apply_wifi(ui);
    }

    /// Opens the touch panel's calibration over the page shown. The phone's
    /// picture is left first: its keys would go to the phone.
    pub(crate) fn start_calibration(&mut self, ui: &AppWindow, now: std::time::Instant) {
        if ui.get_page() == Page::Projection {
            self.home(ui);
        }
        println!("[ui] touch: calibration open");
        self.calibration = Some(calibrate::Calibration::new(now));
        self.show_calibration(ui);
    }

    pub(crate) fn show_calibration(&self, ui: &AppWindow) {
        let s = ui.global::<TouchCalibrationState>();
        if let Some(c) = &self.calibration {
            let view = c.view();
            s.set_target_x(view.target.0 as f32);
            s.set_target_y(view.target.1 as f32);
            s.set_title(view.title.into());
            s.set_hint(view.hint.as_str().into());
        }
        s.set_active(self.calibration.is_some());
    }

    /// Closed; without a new matrix the one in use stays.
    pub(crate) fn close_calibration(&mut self, ui: &AppWindow) {
        self.calibration = None;
        self.show_calibration(ui);
        self.redraw_settings(ui);
    }

    /// Used from now on (`touch_matrix`), and from the file at the next start.
    pub(crate) fn keep_calibration(&mut self, saved: touch_panel::Saved) {
        self.touch_matrix = Some(saved.matrix());
        match touch_panel::save(saved) {
            Ok(()) => println!("[ui] touch: {saved:?} saved"),
            Err(e) => eprintln!("openp2000-ui: the touch calibration was not saved: {e}"),
        }
    }

    /// The panel's raw finger for the calibration; whether the screen changed.
    pub(crate) fn calibration_heard(&mut self, ui: &AppWindow, finger: Option<(f64, f64)>, now: std::time::Instant) -> bool {
        let Some(c) = &mut self.calibration else {
            return false;
        };
        match c.heard(finger, now) {
            calibrate::Step::Nothing => return false,
            calibrate::Step::Changed => self.show_calibration(ui),
            calibrate::Step::Done(m) => {
                self.keep_calibration(touch_panel::Saved::Matrix(m));
                self.close_calibration(ui);
            }
        }
        true
    }

    /// Its time has run out: closed, nothing changed.
    pub(crate) fn calibration_tick(&mut self, ui: &AppWindow, now: std::time::Instant) {
        if self.calibration.as_ref().is_some_and(|c| c.left(now).is_zero()) {
            println!("[ui] touch: calibration given up, nothing changed");
            self.close_calibration(ui);
        }
    }

    pub(crate) fn setup_key(&mut self, ui: &AppWindow, key: setup::Key) {
        if let Some(flow) = &mut self.setup {
            let outcome = flow.key(key);
            self.setup_outcome(ui, outcome);
        }
    }

    /// A touch on the setup (`which`: a button or row, a letter, the back chevron).
    pub(crate) fn setup_touch(&mut self, ui: &AppWindow, which: SetupTouch) {
        if !self.setup_shown() || ui.global::<ReverseState>().get_shown() {
            return;
        }
        let Some(flow) = &mut self.setup else { return };
        let outcome = match which {
            SetupTouch::Stop(i) => flow.touch(i),
            SetupTouch::Letter(i) => flow.touch_letter(i),
            SetupTouch::Back => flow.key(setup::Key::Back),
        };
        self.setup_outcome(ui, outcome);
    }

    /// The band the country chosen in this run of the setup gets, now if
    /// that is safe: never while a phone session exists (the switch is
    /// `p2000-wifi-country apply`, which refuses too while a phone is on
    /// the Wi-Fi). Otherwise at the next start. The answer comes from a
    /// thread; the Done step says it.
    pub(crate) fn apply_wifi(&mut self, ui: &AppWindow) {
        let Some(code) = self.setup_chosen.take() else {
            if let Some(flow) = &mut self.setup {
                flow.wifi.clear();
            }
            return;
        };
        let band = setup::band_of(&self.setup_table, &code).map_or("", |(b, _)| b.text());
        let session = ui.get_phone() != PhoneState::None || !self.status.phone.is_empty();
        let text = if session {
            format!("Wi-Fi changes to {band} at the next start: CarPlay is running.")
        } else {
            let answer = self.wifi_apply.clone();
            *answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let wake = redraw_later();
            let tool = std::env::var_os("OPENP2000_WIFI_APPLY")
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "/bin/p2000-wifi-country".into());
            let spawned = std::thread::Builder::new().name("wifi-country".into()).spawn(move || {
                let out = std::process::Command::new(&tool)
                    .arg("apply")
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .output();
                let line = match out {
                    Ok(o) => String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string(),
                    Err(_) => String::new(),
                };
                *answer.lock().unwrap_or_else(|e| e.into_inner()) = Some(line);
                wake();
            });
            if spawned.is_ok() {
                format!("Switching the Wi-Fi to {band}…")
            } else {
                format!("Wi-Fi changes to {band} at the next start.")
            }
        };
        self.setup_band = band.to_string();
        if let Some(flow) = &mut self.setup {
            flow.wifi = text;
        }
    }

    /// The setup on screen as it is now.
    pub(crate) fn show_setup(&mut self, ui: &AppWindow) {
        let s = ui.global::<SetupState>();
        // The Wi-Fi switch's answer, once its thread has one.
        let answer = self.wifi_apply.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(flow) = &mut self.setup else {
            s.set_shown(false);
            return;
        };
        if let Some(line) = answer {
            flow.wifi = wifi_text(&line, &self.setup_band);
        }
        let shown_clock = Some(self.clock.0.as_str()).filter(|c| !c.is_empty());
        let view = flow.view(shown_clock);
        s.set_step(match view.step {
            setup::Step::Welcome => SetupStep::Welcome,
            setup::Step::Country => SetupStep::Country,
            setup::Step::Time => SetupStep::Time,
            setup::Step::Notice => SetupStep::Mcu,
            setup::Step::Engines => SetupStep::Engines,
            setup::Step::Engine => SetupStep::Engine,
            setup::Step::Supercharger => SetupStep::Supercharger,
            setup::Step::Boost => SetupStep::Boost,
            setup::Step::Done => SetupStep::Done,
        });
        s.set_step_text(view.step_text.into());
        s.set_title(view.title.into());
        let strings = |v: Vec<String>| {
            ModelRc::from(Rc::new(VecModel::from(
                v.into_iter().map(slint::SharedString::from).collect::<Vec<_>>(),
            )))
        };
        s.set_lines(strings(view.lines));
        s.set_note(view.note.into());
        s.set_buttons(strings(view.buttons));
        s.set_can_back(view.can_back);
        s.set_letters(strings(view.letters.into_iter().map(|(l, _)| l).collect()));
        s.set_list(view.step.list());
        // Drawn once per visit of the step; the focus moves over it.
        let rows = view.step.list().then_some((view.step, flow.group));
        if self.setup_rows != rows {
            self.setup_rows = rows;
            s.set_rows(ModelRc::from(Rc::new(VecModel::from(
                flow.rows()
                    .into_iter()
                    .map(|r| SetupRow { name: r.name.into(), detail: r.detail.into() })
                    .collect::<Vec<_>>(),
            ))));
        }
        s.set_focus(flow.focus as i32);
        s.set_shown(!flow.hidden);
    }

    /// The setup's state for the snapshot JSON.
    pub(crate) fn setup_state(&self) -> Value {
        self.setup.as_ref().map_or(Value::Null, |f| {
            json!({"step":format!("{:?}",f.step()),"focus":f.focus,"hidden":f.hidden,
                "country":f.country,"kind":format!("{:?}",f.kind()),"wifi":f.wifi,
                "steps":f.steps().iter().map(|s|format!("{s:?}")).collect::<Vec<_>>()})
        })
    }
}
