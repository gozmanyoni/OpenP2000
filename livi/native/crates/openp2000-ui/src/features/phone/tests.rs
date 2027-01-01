// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Settings > Phones driven as the unit drives it: keys through
//! `Controller::key`, touch through `press` and the interaction buttons.
use crate::*;

fn ui() -> AppWindow {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    window.set_size(PhysicalSize::new(1280, 480));
    ui.show().unwrap();
    ui
}

fn key(ui: &AppWindow, c: &mut Controller, name: &str) {
    let text = key_text(name).unwrap();
    c.key(ui, text.as_str(), true);
    c.key(ui, text.as_str(), false);
}

fn keys(ui: &AppWindow, c: &mut Controller, names: &[&str]) {
    for name in names {
        key(ui, c, name);
    }
}

/// Settings opened and the knob turned to Phones and pushed; core's
/// state `state` (as the `--core` loop feeds it).
fn on_phones(ui: &AppWindow, c: &mut Controller, state: &Value) {
    c.open_page(ui, Page::Settings);
    let at = c.rows.iter().position(|r| r.label == "Connections" || r.label == "Devices").unwrap();
    for _ in 0..=at {
        key(ui, c, "Down");
    }
    key(ui, c, "Enter");
    assert!(c.on_phones());
    feed(ui, c, state);
}

fn feed(ui: &AppWindow, c: &mut Controller, state: &Value) {
    let changed = c.follow(ui, Some(state));
    c.redraw_for_state(ui, changed);
}

fn labels(c: &Controller) -> Vec<String> {
    c.rows.iter().map(|r| r.label.clone()).collect()
}

fn focus(ui: &AppWindow) -> i32 {
    ui.global::<Focus>().get_main_index()
}

fn forget(n: u8) -> Action {
    Action::ForgetDevice { id: format!("aa:00:00:00:00:0{n}") }
}

#[test]
fn restart_system_asks_first_and_returns_to_its_row() {
    let ui = ui();
    let mut c = Controller::new();
    c.open_page(&ui, Page::Settings);
    let row = |c: &Controller, label: &str| c.rows.iter().position(|r| r.label == label).unwrap();
    let system = c.rows[row(&c, "System")].node;
    c.open_touch(&ui, system);
    let at = row(&c, "Restart System");
    let node = c.rows[at].node;
    for _ in 0..=at {
        key(&ui, &mut c, "Down");
    }
    let (route, on) = (c.route.clone(), focus(&ui));
    // By knob: Cancel has the focus, so a second push changes nothing.
    key(&ui, &mut c, "Enter");
    assert_eq!(ui.get_page(), Page::Interaction);
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Restart OpenP2000?");
    key(&ui, &mut c, "Enter");
    assert_eq!((ui.get_page(), focus(&ui)), (Page::Settings, on));
    assert!(c.route == route && c.phone_actions.is_empty(), "nothing sent");
    // By touch, then Restart.
    c.open_touch(&ui, node);
    assert_eq!(ui.get_page(), Page::Interaction);
    c.forget_touch(&ui, 1);
    assert_eq!(c.phone_actions, [Action::Restart]);
    assert_eq!(ui.get_page(), Page::Settings);
    assert_eq!(c.route, route, "no empty page");
}

#[test]
fn restart_system_restarts_the_unit_when_it_has_the_tool() {
    let ui = ui();
    let mut c = Controller::new();
    c.restart_tool = Some("/usr/bin/true".into());
    c.open_page(&ui, Page::Settings);
    c.ask(&ui, phones::Confirm::restart());
    c.forget_touch(&ui, 1);
    assert!(c.phone_actions.is_empty(), "not core's restart");
    assert_eq!(ui.get_page(), Page::Interaction, "the screen says so until it goes dark");
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Restarting…");
    c.forget_touch(&ui, 1);
    key(&ui, &mut c, "Enter");
    assert_eq!(ui.get_page(), Page::Interaction);
    key(&ui, &mut c, "Escape");
    assert_eq!(ui.get_page(), Page::Settings, "Back still leaves");
}

#[test]
fn the_knob_reaches_each_phones_forget_and_back_leaves_without_change() {
    let ui = ui();
    let mut c = Controller::new();
    on_phones(&ui, &mut c, &two_phones());
    assert_eq!(labels(&c), ["Test Phone One · Connected", "Test Phone Two", "CarPlay on Test Phone One", phones::FORGET_ALL]);
    assert!(c.rows[0].label.ends_with(phones::CONNECTED));
    let data = ui.global::<SettingsState>().get_rows();
    for i in 0..4 {
        assert_eq!(data.row_data(i).unwrap().kind, RowKind::Button, "row {i} is drawn as a button");
    }
    assert_eq!(data.row_data(0).unwrap().button.as_str(), phones::FORGET);
    assert!(data.row_data(0).unwrap().has_icon, "the phone keeps its icon");
    assert_eq!(c.target_count(&ui), 5, "Back, two phones, CarPlay, Forget all");
    keys(&ui, &mut c, &["Escape"]);
    assert!(c.route.is_empty(), "Back leaves Phones");
    assert!(c.phone_actions.is_empty(), "nothing sent");
}

#[test]
fn a_phone_row_asks_first_with_cancel_focused_and_then_sends_forget_device() {
    let ui = ui();
    let mut c = Controller::new();
    on_phones(&ui, &mut c, &two_phones());
    keys(&ui, &mut c, &["Down", "Down", "Enter"]);
    assert_eq!(ui.get_page(), Page::Interaction);
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget Test Phone Two?");
    assert_eq!(focus(&ui), 0, "Cancel first");
    keys(&ui, &mut c, &["Enter"]);
    assert_eq!((ui.get_page(), focus(&ui)), (Page::Settings, 2), "Cancel: back where it was");
    keys(&ui, &mut c, &["Enter", "Right", "Escape"]);
    assert_eq!(ui.get_page(), Page::Settings, "Back cancels");
    assert!(c.phone_actions.is_empty());
    keys(&ui, &mut c, &["Enter", "Right", "Enter"]);
    assert_eq!(c.phone_actions, [forget(2)]);
    assert_eq!((ui.get_page(), focus(&ui)), (Page::Settings, 0));
    // Core's next state drops the phone; the list follows.
    feed(&ui, &mut c, &json!({"devices": [two_phones()["devices"][0].clone()]}));
    assert_eq!(labels(&c), ["Test Phone One · Connected", "CarPlay on Test Phone One", phones::FORGET_ALL]);
}

#[test]
fn forgetting_the_connected_phone_says_carplay_ends_and_its_carplay_row_shows_it() {
    let ui = ui();
    let mut c = Controller::new();
    on_phones(&ui, &mut c, &two_phones());
    keys(&ui, &mut c, &["Down", "Enter"]);
    let s = ui.global::<InteractionState>();
    assert_eq!(s.get_message().as_str(), "Forget Test Phone One?");
    assert_eq!(s.get_hint().as_str(), "CarPlay ends now.");
    keys(&ui, &mut c, &["Right", "Enter"]);
    assert_eq!(c.phone_actions, [forget(1)]);
    on_phones(&ui, &mut c, &two_phones());
    keys(&ui, &mut c, &["Down", "Down", "Down", "Enter"]);
    assert_eq!(ui.get_page(), Page::Projection);
    assert_eq!(c.phone_actions.last(), Some(&Action::SelectDevice { id: "aa:00:00:00:00:01".into() }));
}

#[test]
fn forget_all_asks_and_sends_forget_all_and_the_empty_page_says_how_to_pair() {
    let ui = ui();
    let mut c = Controller::new();
    on_phones(&ui, &mut c, &two_phones());
    keys(&ui, &mut c, &["Down", "Down", "Down", "Down", "Enter"]);
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget all 2 phones?");
    keys(&ui, &mut c, &["Right", "Enter"]);
    assert_eq!(c.phone_actions, [Action::ForgetAllDevices]);
    feed(&ui, &mut c, &json!({"devices": []}));
    assert_eq!(labels(&c), [phones::EMPTY]);
    keys(&ui, &mut c, &["Down", "Enter"]);
    assert_eq!(ui.get_page(), Page::Settings, "the empty page does nothing on a push");
    assert_eq!(c.phone_actions.len(), 1);
}

#[test]
fn touch_on_a_phone_row_asks_cancels_and_forgets() {
    let ui = ui();
    let mut c = Controller::new();
    on_phones(&ui, &mut c, &two_phones());
    c.press(&ui, 1);
    assert_eq!(ui.get_page(), Page::Interaction);
    c.pairing_touch(&ui, 0);
    assert_eq!(ui.get_page(), Page::Settings);
    assert!(c.phone_actions.is_empty());
    c.press(&ui, 1);
    c.pairing_touch(&ui, 1);
    assert_eq!(c.phone_actions, [forget(2)]);
    c.press(&ui, 3);
    c.pairing_touch(&ui, 1);
    assert_eq!(c.phone_actions, [forget(2), Action::ForgetAllDevices]);
}

#[test]
fn home_or_a_pairing_request_drops_an_open_question_without_forgetting() {
    let ui = ui();
    let mut c = Controller::new();
    on_phones(&ui, &mut c, &two_phones());
    keys(&ui, &mut c, &["Down", "Down", "Down", "Down", "Enter"]);
    keys(&ui, &mut c, &["Home"]);
    assert_eq!((ui.get_page(), c.forget.is_none()), (Page::Home, true));
    on_phones(&ui, &mut c, &two_phones());
    keys(&ui, &mut c, &["Down", "Down", "Down", "Down", "Enter"]);
    let mut asking = two_phones();
    asking["interaction"] = json!({"kind": "pairing", "id": 9, "name": "Test Phone Three", "mac": "AA:00:00:00:00:03", "passkey": 123456});
    feed(&ui, &mut c, &asking);
    assert!(c.forget.is_none() && c.pairing.is_some());
    assert_eq!(ui.get_page(), Page::Interaction);
    keys(&ui, &mut c, &["Escape"]);
    assert_eq!(ui.get_page(), Page::Settings, "the Phones page is back");
    assert!(c.on_phones());
    assert!(c.phone_actions.is_empty());
}

#[test]
fn a_button_brings_the_phone_s_page_up_with_what_it_opens() {
    use livi_core_proto::message::PhoneApp;
    let ui = ui();
    let mut c = Controller::new();
    let session = |active: Value| json!({"sessions": {"active": active}, "devices": []});
    // Without a phone, and with AirPlay's sound only: nothing, the page stays.
    for none in [Value::Null, json!("airplay")] {
        c.open_page(&ui, Page::Settings);
        feed(&ui, &mut c, &session(none));
        c.open_on_phone(&ui, PhoneApp::Home);
        assert!(ui.get_page() == Page::Settings && c.phone_actions.is_empty());
    }
    for phone in ["carplay", "androidauto"] {
        for (act, app) in [(Act::PhoneHome, PhoneApp::Home), (Act::Maps, PhoneApp::Maps), (Act::Phone, PhoneApp::Phone), (Act::Music, PhoneApp::Music)] {
            // (a page that opens without a core takes the state it has: fed after it)
            c.open_page(&ui, Page::Settings);
            feed(&ui, &mut c, &session(json!(phone)));
            c.phone_actions.clear();
            let cell = RefCell::new(c);
            wheel_press(&ui, &cell, &telemetry::Panel::default(), act);
            c = cell.into_inner();
            assert_eq!(c.phone_actions, [Action::OpenOnPhone { app }]);
            assert_eq!(ui.get_page(), Page::Projection);
        }
    }
    // Not over a question that waits for its answer.
    c.open_page(&ui, Page::Settings);
    feed(&ui, &mut c, &session(json!("carplay")));
    c.phone_actions.clear();
    c.ask(&ui, phones::Confirm::restart());
    c.open_on_phone(&ui, PhoneApp::Maps);
    assert!(ui.get_page() == Page::Interaction && c.phone_actions.is_empty());
}
