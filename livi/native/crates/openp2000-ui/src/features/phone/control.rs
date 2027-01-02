// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The controller: pairing, the phones and their pages.

use crate::*;

/// `--demo`: the phone's song is paused, or another source plays.
pub(crate) static DEMO_PHONE_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The sample data's pairing request (0: none); a new number is a new request.
pub(crate) static DEMO_PAIRING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Home's first entry: what the active session (core's name for it) runs.
pub(crate) fn phone_name(session: &str) -> &'static str {
    match session {
        "carplay" => "CarPlay",
        "androidauto" => "Android Auto",
        _ => "Phone",
    }
}

/// A pairing request or a "Forget …?" on LIVI's interaction page.
pub(crate) fn show_interaction(ui: &AppWindow, v: &livi_ui_model::interaction::InteractionView, focus: usize) {
    let s = ui.global::<InteractionState>();
    s.set_title(v.title.as_str().into());
    s.set_message(v.message.as_str().into());
    s.set_code(v.code.as_str().into());
    s.set_has_progress(false);
    s.set_progress(0.0);
    s.set_detail(v.detail.as_str().into());
    s.set_hint(v.hint.as_str().into());
    s.set_alert(v.alert);
    let mut at = 0;
    let choices: Vec<InteractionChoice> = v
        .choices
        .iter()
        .map(|c| InteractionChoice {
            label: c.label.as_str().into(),
            outlined: c.outlined,
            enabled: c.enabled,
            focus_at: if c.enabled {
                at += 1;
                at - 1
            } else {
                -1
            },
        })
        .collect();
    s.set_choices(ModelRc::from(Rc::new(VecModel::from(choices))));
    let f = ui.global::<Focus>();
    f.set_editing(false);
    f.set_zone(FocusZone::Main);
    f.set_main_index(focus as i32);
}

/// The "Connecting to <phone>" overlay as it is now.
pub(crate) fn show_connecting(ui: &AppWindow, alpha: f32, phone: &str, frame: i32) {
    let o = ui.global::<OverlayState>();
    if o.get_connect_alpha() != alpha {
        o.set_connect_alpha(alpha);
    }
    if alpha > 0.0 {
        make_rings(&o);
        o.set_connect_text(connecting::text(phone).into());
        o.set_connect_frame(frame);
    }
}

/// The spinner's pictures for the card as it is now, made when the overlay is
/// first shown and again only if the card changes size.
pub(crate) fn make_rings(o: &OverlayState<'_>) {
    let ring = spinner::Ring::of(o.get_ring_diameter(), o.get_ring_dot());
    if o.get_connect_ring_side() == ring.side as i32 && o.get_connect_rings().row_count() > 0 {
        return;
    }
    let pictures: Vec<slint::Image> = (0..spinner::PICTURES)
        .map(|frame| {
            let bytes = spinner::picture(ring, frame);
            let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &bytes, ring.side, ring.side,
            );
            slint::Image::from_rgba8_premultiplied(pixels)
        })
        .collect();
    o.set_connect_ring_side(ring.side as i32);
    o.set_connect_rings(ModelRc::from(Rc::new(VecModel::from(pictures))));
}

impl Controller {
    /// Core's pairing request (`pairing`): shown over the page in front and
    /// closed when core closes it. Not over a phone's picture: CarPlay has the
    /// screen and the keys then, and the request is declined when the agent's
    /// wait runs out, as before. The setup, if open, waits behind it.
    pub(crate) fn follow_pairing(&mut self, ui: &AppWindow, core_state: Option<&Value>) {
        let Some(ask) = core_state.and_then(pairing::asked) else {
            self.pairing_answered = None;
            if self.pairing.is_some() {
                self.close_pairing(ui);
            }
            return;
        };
        let prompt = pairing::Prompt::new(&ask);
        let shown = self.pairing.as_ref().map(|p| p.id);
        if shown == Some(prompt.id) || self.pairing_answered == Some(prompt.id) {
            return;
        }
        if ui.get_page() == Page::Projection && ui.get_phone() == PhoneState::Streaming {
            return;
        }
        println!("[ui] pairing: a phone asks to pair, shown");
        self.media_drop_question(ui);
        self.media_covered(ui);
        // A "Forget …?" open is dropped (nothing forgotten); the request
        // covers the Phones page under it.
        if self.forget.take().is_some() && ui.get_page() == Page::Interaction {
            ui.set_page(Page::Settings);
        }
        if shown.is_none() {
            self.pairing_over = Some(ui.get_page());
        }
        self.pairing = Some(prompt);
        ui.global::<SetupState>().set_shown(false);
        ui.global::<Place>().set_question(Part::Phone);
        ui.set_page(Page::Interaction);
        self.show_pairing(ui);
    }

    pub(crate) fn show_pairing(&self, ui: &AppWindow) {
        let Some(p) = &self.pairing else { return };
        show_interaction(ui, &p.view, p.focus);
    }

    /// The "Forget …?" of Settings > Phones, on the page a pairing request uses.
    pub(crate) fn show_forget(&self, ui: &AppWindow) {
        let Some(c) = &self.forget else { return };
        show_interaction(ui, &c.view, c.focus);
    }

    pub(crate) fn forget_outcome(&mut self, ui: &AppWindow, outcome: phones::Outcome) {
        match outcome {
            phones::Outcome::Nothing => {}
            phones::Outcome::Moved => self.show_forget(ui),
            phones::Outcome::Cancel => self.close_forget(ui, false),
            phones::Outcome::Forget(action) => {
                println!(
                    "[ui] {}",
                    match action {
                        Action::Restart => "restart asked for",
                        Action::ForgetAllDevices => "phones: forget all",
                        _ => "phones: forget one",
                    }
                );
                if action == Action::Restart && self.restart_unit() {
                    self.forget = Some(phones::Confirm::restarting());
                    return self.show_forget(ui);
                }
                self.phone_act(action);
                self.close_forget(ui, true);
            }
        }
    }

    /// Back to Settings > Phones: after a Forget on the list (core's next
    /// state shows the change), after a Cancel where it was.
    pub(crate) fn close_forget(&mut self, ui: &AppWindow, forgotten: bool) {
        self.forget = None;
        if ui.get_page() != Page::Interaction {
            return;
        }
        ui.set_page(Page::Settings);
        self.settings_screen(ui);
        self.enter_main(ui);
        if !forgotten {
            ui.global::<Focus>().set_main_index(self.forget_focus);
        }
    }

    /// A touch on the "Forget …?" buttons.
    pub(crate) fn forget_touch(&mut self, ui: &AppWindow, choice: usize) {
        let outcome = self.forget.as_ref().map_or(phones::Outcome::Nothing, |c| c.touch(choice));
        self.forget_outcome(ui, outcome);
    }

    /// An action of Settings > Phones: to core (kept for the checks).
    pub(crate) fn phone_act(&mut self, action: Action) {
        self.phone_actions.push(action.clone());
        match &self.core {
            Some(core) => core.act(action),
            None => self.unavailable_actions += 1,
        }
    }

    /// A touch on the phone's picture (x and y from 0 to 1): to core, which
    /// gives it to the phone in front.
    pub(crate) fn touch_phone(&mut self, phase: TouchPhase, x: f32, y: f32) {
        let place = |v: f32| f64::from(v.clamp(0.0, 1.0));
        let input = Input::Pointer {
            screen: CoreScreen::Main,
            points: vec![Point {
                id: 0,
                x: place(x),
                y: place(y),
                phase: match phase {
                    TouchPhase::Down => Phase::Down,
                    TouchPhase::Move => Phase::Move,
                    TouchPhase::Up => Phase::Up,
                    TouchPhase::Cancel => Phase::Cancel,
                },
            }],
        };
        if let Some(core) = &self.core {
            core.input(input.clone());
        }
        self.phone_touch = Some(input);
    }

    /// Whether the open settings page is Settings > Phones.
    pub(crate) fn on_phones(&self) -> bool {
        self.settings()
            .node(&self.route)
            .and_then(livi_ui_model::settings::node::Node::route_key)
            == Some(phones::ROUTE)
    }

    /// A question over the open settings page; Cancel returns to the row.
    pub(crate) fn ask(&mut self, ui: &AppWindow, confirm: phones::Confirm) {
        self.forget_focus = ui.global::<Focus>().get_main_index();
        self.forget = Some(confirm);
        ui.global::<Place>().set_question(Part::Phone);
        ui.set_page(Page::Interaction);
        self.show_forget(ui);
    }

    /// A push or touch on row `index` of Settings > Phones.
    pub(crate) fn phones_step(&mut self, ui: &AppWindow, index: usize) {
        match self.phones.step(index, &self.state) {
            phones::Step::Nothing => {}
            phones::Step::Ask(confirm) => self.ask(ui, confirm),
            phones::Step::Show(id) => {
                self.phone_act(Action::SelectDevice { id });
                self.open_page(ui, Page::Projection);
            }
        }
    }

    /// The request is gone (answered, or closed by core): back to the page it covered.
    pub(crate) fn close_pairing(&mut self, ui: &AppWindow) {
        self.pairing = None;
        let back = self.pairing_over.take().unwrap_or(Page::Home);
        if ui.get_page() == Page::Interaction {
            if back == Page::Settings {
                ui.set_page(Page::Settings);
                self.settings_screen(ui);
                self.enter_main(ui);
            } else {
                self.open_page(ui, back);
            }
        }
        if let Some(flow) = &self.setup {
            ui.global::<SetupState>().set_shown(!flow.hidden);
        }
    }

    pub(crate) fn pairing_outcome(&mut self, ui: &AppWindow, outcome: pairing::Outcome) {
        match outcome {
            pairing::Outcome::Nothing => {}
            pairing::Outcome::Moved => self.show_pairing(ui),
            pairing::Outcome::Answer(action) => {
                if let Action::AnswerPairing { id, accept } = &action {
                    println!("[ui] pairing: {}", if *accept { "accepted" } else { "declined" });
                    self.pairing_answered = Some(*id);
                }
                match &self.core {
                    Some(core) => core.act(action),
                    None => eprintln!("openp2000-ui: no core to answer the pairing request"),
                }
                self.close_pairing(ui);
            }
        }
    }

    /// A touch on the pairing request's buttons.
    pub(crate) fn pairing_touch(&mut self, ui: &AppWindow, choice: usize) {
        if ui.global::<ReverseState>().get_shown() {
            return;
        }
        if self.pairing.is_none() && self.media.asking {
            return self.media_question_touch(ui, choice);
        }
        if self.pairing.is_none() {
            return self.forget_touch(ui, choice);
        }
        let outcome = self
            .pairing
            .as_ref()
            .map_or(pairing::Outcome::Nothing, |p| p.touch(choice));
        self.pairing_outcome(ui, outcome);
    }

    /// A button for the phone's home screen or one of its apps: the phone's page comes up, and core
    /// asks the phone. Nothing without CarPlay or Android Auto, or over a question that waits for
    /// its answer. (A call that rings is core's to know; the page is then the phone's already.)
    pub(crate) fn open_on_phone(&mut self, ui: &AppWindow, app: livi_core_proto::message::PhoneApp) {
        let phone = matches!(self.status.session.as_str(), "carplay" | "androidauto");
        if !phone || ui.get_page() == Page::Interaction || self.calibration.is_some() {
            return;
        }
        self.phone_act(Action::OpenOnPhone { app });
        if ui.get_page() != Page::Projection {
            self.open_page(ui, Page::Projection);
        }
    }

    /// To the phone, or without one Home, where the gauges may be.
    pub(crate) fn to_phone(&mut self, ui: &AppWindow) {
        match self.status.session.as_str() {
            "carplay" | "androidauto" => self.open_tile(ui, HomeTile::Phone),
            _ => self.home(ui),
        }
    }
}
