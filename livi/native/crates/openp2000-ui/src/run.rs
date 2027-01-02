// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The unit's main loop (`--core`): the listener's lines and core's messages in, frames out.

use crate::*;

/// What core says about the main screen, applied the way LIVI's desktop UI
/// applies it (`livi-ui/src/main.rs`, `Update::Front`): the projection page
/// follows `front.main`. A phone session that starts asks core for its
/// picture (`core_link::Phone`); the page changes when core puts it in front.
pub(crate) fn follow_core(
    ui: &AppWindow,
    controller: &RefCell<Controller>,
    seen: &mut core_link::Seen,
    shown: &mut core_link::Phone,
    now: core_link::Seen,
) {
    use livi_core_proto::state::Front;
    // OpenP2000: what is in front as shown, the host's picture mark included
    let before = shown.front(*seen);
    shown.follow(*seen, now);
    let after = shown.front(now);
    // A CarPlay session starts: a film leaves the video layer to it.
    if shown.pending() && !seen.streaming {
        controller.borrow_mut().media_give_way(ui);
    }
    let phone = match shown.look(now) {
        core_link::Look::None => PhoneState::None,
        core_link::Look::Connected => PhoneState::Connected,
        core_link::Look::Streaming => PhoneState::Streaming,
    };
    if ui.get_phone() != phone {
        ui.set_phone(phone);
    }
    if after != before {
        match (after, ui.get_page()) {
            (Some(Front::Projection), Page::Projection) => {}
            (Some(Front::Projection), _) => {
                controller.borrow_mut().open_page(ui, Page::Projection)
            }
            (_, Page::Projection) => controller.borrow_mut().home(ui),
            _ => {}
        }
    }
    *seen = now;
}

/// OpenP2000: the host's first picture is on the layer: the phone's page
/// shows now, not when core passes the news on (seconds later on the car).
/// Core is still asked for the projection meanwhile. Looked for before a
/// pass's own work and between its steps, so that a slow step cannot hold
/// the picture back. Returns whether the page was flipped.
pub(crate) fn picture_mark_flip(
    ui: &AppWindow,
    controller: &RefCell<Controller>,
    mark: Option<&Path>,
    mark_wait: &mut picture_mark::Wait,
    phone: &mut core_link::Phone,
    seen: core_link::Seen,
    connecting: &mut connecting::Connecting,
) -> bool {
    let waiting = mark.is_some() && phone.pending() && phone.look(seen) == core_link::Look::Connected;
    if mark_wait.due(waiting, picture_mark::uptime_ms, || mark.and_then(picture_mark::read))
        && phone.picture_on_layer()
    {
        eprintln!(
            "openp2000-ui: the host's first picture is on the layer; \
             the phone shows before core says so"
        );
        frame_log::reason("picture-mark");
        ui.set_phone(PhoneState::Streaming);
        if ui.get_page() != Page::Projection {
            controller.borrow_mut().open_page(ui, Page::Projection);
        }
        connecting.follow(phone.look(seen), std::time::Instant::now());
        return true;
    }
    false
}

/// The lights' state for core, if there is one to tell and a core to tell it to.
pub(crate) fn tell_night(core: &Option<livi_core_client::Client>, night: Option<bool>) {
    if let (Some(core), Some(on)) = (core, night) {
        core.act(night_wire::night_action(on));
        eprintln!("openp2000-ui: headlights {}: nightMode {on}", if on { "on" } else { "off" });
    }
}

/// What `main` hands the `--core` loop.
pub(crate) struct CoreRun {
    pub(crate) link: core_link::Channel,
    pub(crate) hold: core_link::Hold,
    pub(crate) night: night::Night,
    pub(crate) reverse: reverse::Reverse,
    /// `--reverse-camera`: the camera driver's flag.
    pub(crate) camera: reverse::Camera,
    pub(crate) touch: touch::Touch,
    pub(crate) exit_with_input: bool,
}

/// The `--core` loop: key lines from stdin and core's state changes, one at
/// a time; after each, core is told which side this UI now shows and the
/// changed part of the screen is drawn.
pub(crate) fn run_with_core(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    controller: &RefCell<Controller>,
    output: &Path,
    (width, height): (u32, u32),
    with: CoreRun,
) -> Result<(), Box<dyn std::error::Error>> {
    let CoreRun {
        link: (tx, rx),
        mut hold,
        mut night,
        reverse: mut reversing,
        mut camera,
        mut touch,
        exit_with_input,
    } = with;
    use core_link::{Msg, Route};
    use livi_core_proto::state::Front;
    use std::sync::mpsc::RecvTimeoutError;

    LEAN.with(|l| l.set(true));
    std::thread::Builder::new().name("keys".into()).spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(Msg::Line(line, std::time::Instant::now())).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::InputClosed);
    })?;

    let mut client: Option<livi_core_client::Client> = None;
    let mut keys = core_link::Keys::default();
    let mut seen = core_link::Seen::default();
    let mut phone = core_link::Phone::default();
    let mut connecting = connecting::Connecting::default();
    // OpenP2000: the host's first-picture mark, looked for while a session waits
    let mark = picture_mark::path();
    let mut mark_wait = picture_mark::Wait::default();
    // The cover is decoded on a thread of its own, and only where it shows.
    controller.borrow_mut().artwork.start_worker(cover_ready());
    // True once this connection's state has been applied: only then may the
    // UI say which side it shows, or it would take the screen from a
    // projection that was in front before the UI started.
    let mut welcomed = false;
    let mut shown: Option<Front> = None;
    let mut reverse_told = None;
    let mut last_loss = String::new();
    // A frame is owed for what was applied; it is drawn once no message waits
    // (`core_link::waiting`), so that queued knob steps cost one frame.
    let mut owed = false;
    let mut taken = 0;
    let mut gauges = telemetry::Panel::default();
    let mut car_feed = telemetry::Feed::default();
    // What the car's messages mean, once the MCU has said which car it is.
    let mut car: Option<Box<dyn cardata::Decoder>> = None;
    let mut asker = mcu::Asker::default();
    let mut fault_asker = faults::Asker::default();
    // the MCU can keep a button from the car's own head unit
    let mut holds = Holds::None;
    let mut wheel = wheel::Wheel::default();
    let mut camera_bar = camera_bar::Bar::default();
    let mut switch = camera_switch::Switch::default();
    // Whether the camera's driver was last told to show the front or side camera.
    let mut other_shown = None;
    let mut warnings = notice::Notice::default();
    // The MCU says what it can do when the unit starts, and the listener again to
    // each UI; one that has not by then has no car data.
    const MCU_SPEAKS: Duration = Duration::from_secs(8);
    let begun = std::time::Instant::now();
    if telemetry_setting::wished() {
        gauges.clear();
        std::thread::spawn(|| {
            std::thread::sleep(MCU_SPEAKS);
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
    }
    loop {
        let waited_from = std::time::Instant::now();
        // How long the connecting overlay's wait was meant to be (frame log).
        let mut due: Option<Duration> = None;
        // Start-up: wait for core's first word at most until the hold ends.
        let msg = match hold.left(std::time::Instant::now()) {
            // A frame is owed: first what already waits, then the frame.
            _ if owed => match core_link::waiting(&rx, &mut taken) {
                Some(msg) => msg,
                None => {
                    owed = false;
                    // (before the frame, which is drawn around the banner)
                    if reversing.on() {
                        put_away(&mut warnings);
                    }
                    if flip_blank(ui, &controller.borrow(), reversing.on()) {
                        show_warnings(&mut warnings, &controller.borrow());
                        continue;
                    }
                    snapshot(
                        ui,
                        window,
                        &controller.borrow(),
                        output,
                        width,
                        height,
                        None,
                    )?;
                    if !reversing.on() && !HOLD.with(Cell::get) {
                        show_warnings(&mut warnings, &controller.borrow());
                    }
                    continue;
                }
            },
            Some(left) => match rx.recv_timeout(left) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    eprintln!("openp2000-ui: no state from core yet; showing the UI");
                    hold.release();
                    HOLD.with(|h| h.set(false));
                    frame_log::reason("hold-timeout");
                    let c = controller.borrow();
                    snapshot(ui, window, &c, output, width, height, None)?;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
            // While the connecting overlay shows (or fades) the loop steps it,
            // at its next step's time: messages do not push that back.
            None if connecting.active() => {
                let wait = connecting.wait(std::time::Instant::now());
                due = Some(wait);
                match rx.recv_timeout(wait) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => core_link::Msg::Tick,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // Animate only the menu. Input preempts each wait, and the
            // connecting overlay above keeps its independent 100 ms cadence.
            None if !reversing.wanted()
                && matches!(ui.get_page(), Page::Home | Page::Settings | Page::Media)
                && (ui.window().has_active_animations() || picture_due(ui)) =>
            {
                match rx.recv_timeout(Duration::from_millis(24)) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => {
                        // snapshot() already advances the virtual clock by 16 ms.
                        advance(8);
                        frame_log::reason("animation");
                        snapshot(ui, window, &controller.borrow(), output, width, height, None)?;
                        show_warnings(&mut warnings, &controller.borrow());
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // Reversing with a camera driver: its flag every POLL_MS; a
            // frame only when it changed (or for the clock's next minute, or
            // what the touch calibration waits for).
            None if reversing.wanted() && camera.enabled() => {
                let tick = calibration_wait(&controller.borrow(), &touch, waited_from)
                    .into_iter()
                    .fold(clock::until_next_minute(clock::now_ms()), Duration::min);
                let poll = Duration::from_millis(if reversing.waiting() {
                    reverse::Camera::START_POLL_MS
                } else {
                    reverse::Camera::POLL_MS
                });
                match rx.recv_timeout(tick.min(poll)) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => {
                        if tick > poll && !camera.update(true) && !reversing.waited(std::time::Instant::now()) && !camera_bar.is_due(camera.live(), std::time::Instant::now()) && !switch.is_due(std::time::Instant::now()) {
                            continue;
                        }
                        frame_log::reason("camera");
                        core_link::Msg::Tick
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // Otherwise until the clock's next minute at the latest, until the
            // controls over a film go, or what the touch calibration waits for.
            None => match rx.recv_timeout({
                let controller = controller.borrow();
                calibration_wait(&controller, &touch, waited_from)
                    .into_iter()
                    .chain(controller.media_wait())
                    .chain(warnings.wait(waited_from))
                    .chain(switch.wait(waited_from))
                    .chain(controller.drives_wait(ui))
                    .chain(controller.vehicle.clock.map(|clock| clock.next_minute(waited_from)))
                    .fold(clock::until_next_minute(clock::now_ms()), Duration::min)
            }) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => core_link::Msg::Tick,
                Err(RecvTimeoutError::Disconnected) => break,
            },
        };
        if hold.ends_with(&msg) {
            hold.release();
            HOLD.with(|h| h.set(false));
        }
        if frame_log::enabled() {
            frame_log::reason(match &msg {
                Msg::Absent => "no-core",
                Msg::State => "core-state",
                Msg::Media | Msg::Picture(_) => "core-media",
                Msg::Redraw => "redraw",
                Msg::Cover => "cover",
                Msg::Tick if connecting.active() => "spinner",
                Msg::Tick => "tick",
                Msg::InputClosed => "input-closed",
                Msg::Connected(_) => "core-connected",
                Msg::Gone(_) => "core-gone",
                Msg::Seen(_) => "core-seen",
                Msg::Line(..) => "input",
            });
        }
        // Frame log: this pass's own timing (`frame_log::pass_line`).
        let woke = std::time::Instant::now();
        let woke_usage = frame_log::enabled().then(frame_log::thread_usage);
        let mut core_time = Duration::ZERO;
        let pass_kind = frame_log::enabled().then(frame_log::reason_now);
        controller.borrow_mut().detail = frame_log::Detail::default();
        let emit_pass = |core: Duration| {
            if let (Some(kind), Some(before)) = (pass_kind, woke_usage) {
                let detail = controller.borrow().detail;
                frame_log::pass(
                    kind,
                    woke.duration_since(waited_from),
                    due,
                    woke.elapsed(),
                    core,
                    (before, frame_log::thread_usage()),
                    &detail,
                );
            }
        };
        let mut to_phone = false;
        // OpenP2000: the host's picture first, before this message's own
        // work (a state change can take seconds on the car).
        picture_mark_flip(ui, controller, mark.as_deref(), &mut mark_wait, &mut phone, seen, &mut connecting);
        match msg {
            // No core to wait for: the hold has ended, draw.
            Msg::Absent => {}
            Msg::State => {
                let changed = controller.borrow_mut().follow_core_state(ui);
                // Between the two halves: the host's picture, if it came.
                picture_mark_flip(ui, controller, mark.as_deref(), &mut mark_wait, &mut phone, seen, &mut connecting);
                controller.borrow_mut().redraw_for_state(ui, changed);
            }
            Msg::Media => {
                if !controller.borrow_mut().media_changed(ui) {
                    emit_pass(core_time);
                    continue;
                }
            }
            Msg::Picture(false) => continue,
            Msg::Picture(true) => controller.borrow_mut().airplay_picture(ui),
            Msg::Redraw => controller.borrow_mut().redraw_settings(ui),
            Msg::Cover => {}
            // The connecting overlay is stepped below, on every pass.
            Msg::Tick => {
                let now = std::time::Instant::now();
                let mut c = controller.borrow_mut();
                c.drives_live(ui, now);
                c.gauges_live(ui, now);
            }
            Msg::InputClosed if exit_with_input => break,
            Msg::InputClosed => {
                eprintln!("openp2000-ui: key input closed; running without keys");
                continue;
            }
            Msg::Connected(c) => {
                eprintln!("openp2000-ui: connected to core");
                last_loss.clear();
                // This UI may be up before what the unit keeps is in place; core is not.
                reverse_volume::read_again();
                show_picture(picture::current());
                controller.borrow_mut().core = Some(c.clone());
                controller.borrow_mut().media_new_core();
                client = Some(c);
                shown = None;
            }
            Msg::Gone(reason) => {
                if reason != last_loss {
                    eprintln!("openp2000-ui: core is gone: {reason}");
                    last_loss = reason;
                }
                client = None;
                welcomed = false;
                reverse_told = None;
                car_feed.forget();
                let mut c = controller.borrow_mut();
                c.core = None;
                c.core_state_changed(ui);
                drop(c);
                follow_core(ui, controller, &mut seen, &mut phone, core_link::Seen::default());
                connecting.follow(core_link::Look::None, std::time::Instant::now());
            }
            Msg::Seen(now) => {
                if !welcomed {
                    tell_night(&client, night.core_is_back());
                    // What the unit keeps is in place now: what was accepted, and the engine.
                    let mut c = controller.borrow_mut();
                    c.use_mcu(ui);
                    c.setup_vehicle(ui);
                    c.home_picture_again(ui);
                }
                welcomed = true;
                follow_core(ui, controller, &mut seen, &mut phone, now);
                connecting.follow(phone.look(now), std::time::Instant::now());
            }
            Msg::Line(line, came) => {
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(on) = night::headlight(&event) {
                    tell_night(&client, night.heard(on));
                    continue;
                }
                if let Some((mcu, decoder)) = cardata::mcu(&event) {
                    // (one that says it again: what is known stays)
                    if car.is_none() || decoder.is_none() {
                        car = decoder;
                    }
                    let offers = car.as_ref().map(|car| car.offers());
                    if let Some(offers) = offers {
                        telemetry_setting::set_offers(offers);
                    }
                    holds = cardata::holds(&event);
                    wheel.calls = offers.and_then(|has| has.calls).filter(|_| holds != Holds::None);
                    asker.slots = cardata::slots(&event);
                    let cameras = cardata::cameras(&event) && offers.is_some_and(|has| has.camera);
                    let new = telemetry_setting::set_holds(holds) | telemetry_setting::set_cameras(cameras);
                    switch.able(telemetry_setting::front_fitted());
                    reversing.forget_camera();
                    if new && mcu == telemetry_setting::Mcu::Ready {
                        controller.borrow_mut().telemetry_fitted(ui);
                    }
                    {
                        let mut c = controller.borrow_mut();
                        if c.mcu != mcu {
                            println!("[ui] the MCU is a modified one: {mcu:?} ({event})");
                        }
                        c.mcu_asks = faults::fitted(&event) && offers.is_some_and(|has| has.faults);
                        let new = c.mcu_heard(ui, mcu, &cardata::build(&event));
                        if welcomed {
                            if new {
                                c.arrange_telemetry(false);
                            }
                            c.setup_vehicle(ui);
                        }
                    }
                    ask_car(&mut asker, &car, &wheel, &gauges, holds, &switch, &controller.borrow());
                    continue;
                }
                if let Some(line) = faults::Line::read(&event) {
                    if let Some(line) = line {
                        fault_asker.hear(line);
                    }
                    continue;
                }
                let now = std::time::Instant::now();
                let message = cardata::Message::read(&event, came);
                if let Some(message) = message {
                    let (Some(decoder), Some(message)) = (&mut car, message) else {
                        continue;
                    };
                    let chosen = telemetry_setting::wheel_buttons();
                    let of_controller = decoder.controller(&message).filter(|_| holds == Holds::Controller);
                    let heard = if let Some(knock) = of_controller {
                        Some(wheel.knocked(knock, message.sent, &chosen, now))
                    } else {
                        (message.bus == 0 && decoder.wheel().contains(&message.id)).then(|| wheel.hear(&message, &chosen, decoder.button_bits(Holds::Wheel), now))
                    };
                    if let Some(heard) = heard {
                        match heard {
                            wheel::Heard::Nothing => {}
                            wheel::Heard::Learned(button) => {
                                println!("[ui] wheel buttons: {button:x?} is chosen");
                                controller.borrow_mut().button_learned(ui, button);
                            }
                            // (the camera's picture is up: what the driver cannot see stays,
                            // but a call is heard)
                            // (the switch knows whether the car is in reverse)
                            wheel::Heard::Press(Act::FrontCamera) => switch.button(now),
                            wheel::Heard::Press(act) if reversing.on() && act != Act::Call => {}
                            wheel::Heard::Press(act) => wheel_press(ui, controller, &gauges, act),
                            wheel::Heard::Call { end } => call_button(controller, end),
                        }
                        ask_car(&mut asker, &car, &wheel, &gauges, holds, &switch, &controller.borrow());
                        continue;
                    }
                    if let Some(parked) = decoder.parked(&message) {
                        switch.parks(parked);
                    }
                    if let Some(cardata::Told::Motion(motion)) = decoder.drive(&message) {
                        switch.drives(motion.speed, message.sent);
                    }
                    switch.tick(now);
                    let news = decoder.hear(&message, now);
                    if let Some(said) = decoder.calendar() {
                        clock::from_car(said);
                    }
                    // (not before core has spoken: what the unit keeps is not in place then)
                    let on = welcomed && controller.borrow().drives.listens();
                    let told = decoder.drive(&message).filter(|_| on);
                    if let Some(told) = told {
                        let warning = decoder.warnings(now).and_then(|codes| codes.first().copied());
                        controller.borrow_mut().drives.hear(told, &message, &decoder.readings(), warning, now);
                    }
                    // A step of the live view with each word on the motion, ten a second.
                    let live = matches!(told, Some(cardata::Told::Motion(_))) && controller.borrow_mut().drives_live(ui, now);
                    // (what it needs next may follow from what it heard)
                    ask_car(&mut asker, &car, &wheel, &gauges, holds, &switch, &controller.borrow());
                    let Some(car) = &car else {
                        continue;
                    };
                    if news == cardata::News::Nothing && told.is_none() {
                        continue;
                    }
                    // (which they draw themselves, if they are up)
                    // The gauges draw it on their own layer: no frame here.
                    let board = if on { controller.borrow_mut().drives.board(now) } else { timers::Board::default() };
                    gauges.hear(car.readings(), board);
                    let live = live | controller.borrow_mut().vehicle_hears(ui, car.readings(), board, car.clock(), now);
                    if news != cardata::News::All && !live {
                        continue;
                    }
                    if car.offers().phone && welcomed && let Some(core) = &client {
                        let clock = Some(clock::now_ms()).filter(|ms| *ms >= clock::PLAUSIBLE * 1000);
                        let news = [car_feed.changed(&car.readings(), car.offers().tank, now), car_feed.offer(car.phone(now, clock))];
                        for values in news.into_iter().flatten() {
                            core.act(livi_core_proto::message::Action::CarSignals { values });
                        }
                    }
                    let new = car.warnings(now).is_some_and(|codes| warnings.hear(&codes, now));
                    if !telemetry_setting::warnings() {
                        warnings.quiet();
                    }
                    if !(new && telemetry_setting::warnings()) && !live {
                        continue;
                    }
                    // (a new warning: on to the frame)
                } else
                // The window's `--demo`: what only a phone brings up.
                if client.is_none() && Controller::demo_state().is_some()
                    && let Some(what) = event["demo"].as_str()
                {
                    let now = std::time::Instant::now();
                    match what {
                        "pairing" => {
                            DEMO_PAIRING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            controller.borrow_mut().follow_core_state(ui);
                        }
                        "connecting" => {
                            let shown = connecting.active();
                            connecting.follow(core_link::Look::None, now);
                            if !shown {
                                connecting.follow(core_link::Look::Connected, now);
                            }
                        }
                        _ => continue,
                    }
                } else
                if let Some(signal) = touch::signal(&event) {
                    if !hear_touch(ui, controller, &mut touch, signal, reversing.on(), std::time::Instant::now()) {
                        continue;
                    }
                    to_phone = controller.borrow_mut().phone_touch.take().is_some();
                } else if let Some(signal) = reverse::signal(&event) {
                    // Reversing: a frame only when the view changes (never
                    // while reverse is off).
                    reversing.set_auto(reverse_auto(&controller.borrow()));
                    let wanted = reversing.wanted();
                    if let reverse::Signal::Camera(told) = signal {
                        switch.hear(told, telemetry_setting::front_after_reverse(), std::time::Instant::now());
                        ask_car(&mut asker, &car, &wheel, &gauges, holds, &switch, &controller.borrow());
                    }
                    reversing.heard(signal);
                    reversing.wait(camera.enabled(), camera.live(), std::time::Instant::now());
                    tell_reverse_volume(client.as_ref().filter(|_| welcomed), reversing.gear(), &mut reverse_told);
                    if !apply_reverse(ui, &mut reversing) && reversing.wanted() == wanted {
                        continue;
                    }
                } else {
                    // Other lines (other car signals) are not keys.
                    let Some(name) = event["key"].as_str() else {
                        continue;
                    };
                    let pressed = event["pressed"].as_bool().unwrap_or(true);
                    // Next and previous on the steering wheel are for what
                    // plays in the unit itself, if anything does.
                    if let (Some(forward), Some(c)) = (core_link::wheel(name), &client) {
                        let local = media::wheel(&c.mirror().json, forward);
                        if let Some(action) = local {
                            if pressed {
                                controller.borrow_mut().media_ask_seek();
                                c.act(action);
                            }
                            emit_pass(core_time);
                            continue;
                        }
                    }
                    // Reversing, the knob is the camera picture's: never the page's or the
                    // phone's below, which the driver does not see.
                    let ui_key = core_link::ui_key(&name.to_ascii_lowercase());
                    let taken = match camera_bar.key(name, ui_key, pressed, reversing.wanted(), camera.live(), std::time::Instant::now()) {
                        camera_bar::Heard::Pass => false,
                        camera_bar::Heard::Nothing => continue,
                        camera_bar::Heard::Turn => {
                            if !switch.turn(std::time::Instant::now()) {
                                continue;
                            }
                            reversing.swap();
                            true
                        }
                        camera_bar::Heard::Back => {
                            switch.close();
                            true
                        }
                        heard => {
                            if let camera_bar::Heard::Picture(picture) = heard {
                                show_picture(picture);
                            }
                            show_camera_bar(ui, &camera_bar);
                            true
                        }
                    };
                    // Back dismisses the connecting overlay (and still acts).
                    if pressed && name == "Back" && !taken {
                        connecting.dismiss();
                    }
                    let projection = ui.get_page() == Page::Projection
                        && ui.get_phone() == PhoneState::Streaming
                        && controller.borrow().calibration.is_none();
                    let route = match &client {
                        _ if taken => Route::Drop,
                        Some(c) => {
                            let mirror = c.mirror();
                            keys.route(name, pressed, projection, &mirror.json["config"], std::time::Instant::now())
                        }
                        None => keys.route(name, pressed, projection, &Value::Null, std::time::Instant::now()),
                    };
                    match route {
                        // The reverse view covers the UI: no presses to the
                        // page under it (releases still pass, to stay paired).
                        Route::Ui(_) if pressed && reversing.wanted() => continue,
                        Route::Ui(key) => {
                            if let Err(e) = dispatch(ui, key, pressed) {
                                eprintln!("openp2000-ui: {e}");
                            }
                        }
                        Route::Leave => controller.borrow_mut().home(ui),
                        Route::Core { code, down } => {
                            if let Some(c) = &client {
                                let t = std::time::Instant::now();
                                c.input(Input::Key { code, down });
                                core_time += t.elapsed();
                            }
                            emit_pass(core_time);
                            continue;
                        }
                        Route::CoreTap(code) => {
                            if let Some(c) = &client {
                                let t = std::time::Instant::now();
                                c.input(Input::Key {
                                    code: code.clone(),
                                    down: true,
                                });
                                c.input(Input::Key { code, down: false });
                                core_time += t.elapsed();
                            }
                            emit_pass(core_time);
                            continue;
                        }
                        Route::Drop if taken => {}
                        Route::Drop => continue,
                    }
                }
            }
        }
        picture_mark_flip(ui, controller, mark.as_deref(), &mut mark_wait, &mut phone, seen, &mut connecting);
        // "Automatic on reverse gear" may have changed (core's state, or the
        // settings page): the view goes down or up with it.
        let tail = std::time::Instant::now();
        {
            let mut c = controller.borrow_mut();
            c.art_hold = phone.pending();
            c.art_step(ui);
        }
        // "Front camera fitted" was changed: its other rows come and go with it.
        if switch.is_able() != telemetry_setting::front_fitted() {
            switch.able(!switch.is_able());
            reversing.forget_camera();
            controller.borrow_mut().telemetry_fitted(ui);
        }
        switch.tick(std::time::Instant::now());
        reversing.set_auto(reverse_auto(&controller.borrow()));
        camera.update(reversing.wanted());
        reversing.wait(camera.enabled(), camera.live(), std::time::Instant::now());
        apply_reverse(ui, &mut reversing);
        // The driver follows the reverse input, which may be off for the front camera. (Also at
        // the start: a UI that ended during its view left the switch on.)
        if other_shown != Some(reversing.force()) {
            other_shown = Some(reversing.force());
            livi_ui_model::settings::camera_view::show_other(reversing.force());
        }
        tell_reverse_volume(client.as_ref().filter(|_| welcomed), reversing.gear(), &mut reverse_told);
        if reversing.on() {
            controller.borrow_mut().media_covered(ui);
        }
        controller.borrow_mut().media_tick(ui);
        follow_calibration(ui, controller, &mut touch, reversing.on(), std::time::Instant::now());
        // The phone's time, once it has set the clock (a new minute, or an
        // offset from core's state).
        controller.borrow_mut().tick_clock(ui);
        connecting.tick(std::time::Instant::now());
        show_connecting(
            ui,
            connecting.alpha(),
            &controller.borrow().status.phone,
            connecting.frame(),
        );
        // What core is asked for: the page shown, or the projection a new
        // session waits for while the home page stays up.
        let on_projection = ui.get_page() == Page::Projection;
        let front = if on_projection || phone.pending() || controller.borrow().media_wants_projection(ui) {
            Front::Projection
        } else {
            Front::Livi
        };
        if welcomed
            && shown != Some(front)
            && let Some(c) = &client
        {
            let t = std::time::Instant::now();
            c.show(CoreScreen::Main, front);
            core_time += t.elapsed();
            shown = Some(front);
        }
        controller.borrow_mut().detail.tail_us = tail.elapsed().as_micros() as u64;
        // The camera area is see-through with --reverse-see-through, or
        // while the camera driver shows a live picture (read again here: the
        // reverse view may just have come up or gone down).
        camera.update(reversing.wanted());
        if camera_bar.is_due(camera.live(), std::time::Instant::now()) {
            camera_bar.close();
            show_camera_bar(ui, &camera_bar);
            controller.borrow_mut().redraw_settings(ui);
        }
        let see_through = reversing.cfg.see_through || camera.live();
        let rs = ui.global::<ReverseState>();
        if rs.get_see_through() != see_through {
            rs.set_see_through(see_through);
            place_picture(ui, camera.picture());
        }
        // Holes only on the page that shows the phone (never for a request)
        // or a film (`media::Menu::through`), or, while reversing, only where a see-through camera area is.
        show_video_through(if reversing.on() {
            see_through
        } else {
            on_projection || controller.borrow().media_through(ui)
        });
        // The gauges lie above this UI: down before it draws anything.
        if welcomed {
            controller.borrow_mut().arrange_telemetry(begun.elapsed() >= MCU_SPEAKS);
        }
        controller.borrow_mut().drives_follow(ui);
        make_room(ui, gauges.usable());
        gauges.follow(telemetry_wanted(ui, &controller.borrow(), reversing.on()));
        controller.borrow_mut().follow_learning(ui, std::time::Instant::now());
        wheel.open = controller.borrow().on_buttons(ui) && !reversing.on();
        ask_car(&mut asker, &car, &wheel, &gauges, holds, &switch, &controller.borrow());
        {
            // "Press the button now..." only once the MCU keeps it from the radio; not for
            // ever, if it cannot be told.
            let mut c = controller.borrow_mut();
            let all = car.as_ref().map_or(&[][..], |car| car.button_bits(holds));
            let young = c.learn_since.is_some_and(|since| since.elapsed() < SETTLE_FOR);
            if telemetry_setting::settling(young && !asker.holds(all)) {
                c.redraw_settings(ui);
            }
        }
        let ask = controller.borrow_mut().faults_ask.take();
        if let Some(ask) = ask {
            fault_asker.start(ask, redraw_later());
        }
        emit_pass(core_time);
        // A touch that went to the phone changed nothing here, unless it
        // rested long enough to open the calibration.
        owed |= !to_phone || controller.borrow().calibration.is_some();
    }
    Ok(())
}
