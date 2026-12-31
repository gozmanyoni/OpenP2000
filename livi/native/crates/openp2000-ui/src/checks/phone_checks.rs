// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// A phone asks to pair (core's `interaction`, `pairing`): the prompt covers
/// the page with the phone's name and code, the knob moves between Decline
/// and Pair and chooses, Back declines, and the page it covered comes back.
/// An answered request is not shown again while core still has it; a request
/// core closes by itself (the agent's wait ran out) closes the prompt.
pub(crate) fn pairing_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let feed = |state: Value| {
        c.borrow_mut().follow(ui, Some(&state));
        settle(ui);
    };
    let asking = |id: u32| {
        json!({"devices": [], "interaction": {"kind": "pairing", "id": id, "name": "iPhone", "mac": "AA:BB:CC:DD:EE:FF", "passkey": 123456}})
    };
    let closed = || json!({"devices": [], "interaction": null});
    let index = || ui.global::<Focus>().get_main_index();
    tap(ui, "Home")?;
    feed(asking(1));
    assert_eq!(ui.get_page(), Page::Interaction, "the request covers the page");
    let s = ui.global::<InteractionState>();
    assert!(s.get_message().contains("iPhone"), "{}", s.get_message());
    assert_eq!(s.get_code().chars().filter(char::is_ascii_digit).collect::<String>(), "123456");
    assert_eq!(s.get_choices().row_count(), 2);
    assert_eq!(index(), 0, "Decline has the focus first");
    capture("pairing-request")?;
    tap(ui, "Right")?;
    assert_eq!(index(), 1, "turning moves to Pair");
    capture("pairing-request-pair")?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home, "back to the page it covered");
    assert_eq!(c.borrow().pairing_answered, Some(1));
    assert!(c.borrow().pairing.is_none());
    feed(asking(1));
    assert_eq!(ui.get_page(), Page::Home, "an answered request is not shown again");
    feed(closed());
    // Back declines.
    feed(asking(2));
    assert_eq!(ui.get_page(), Page::Interaction);
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), c.borrow().pairing_answered), (Page::Home, Some(2)));
    feed(closed());
    // Core closes the request by itself: the prompt goes, the page comes back.
    feed(asking(3));
    assert_eq!(ui.get_page(), Page::Interaction);
    feed(closed());
    assert_eq!(ui.get_page(), Page::Home);
    assert!(c.borrow().pairing.is_none());
    // From Settings: back to the same settings page.
    ui.invoke_home_open(HomeTile::Settings);
    let title = ui.global::<SettingsState>().get_title().to_string();
    feed(asking(4));
    assert_eq!(ui.get_page(), Page::Interaction);
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), ui.global::<SettingsState>().get_title().to_string()), (Page::Settings, title));
    feed(json!({"devices": []}));
    tap(ui, "Home")?;
    assert_eq!(c.borrow().held.len(), 0, "all key press/release pairs balanced");
    Ok(())
}

/// Two invented phones as core lists them: the first in a CarPlay session.
pub(crate) fn two_phones() -> Value {
    json!({"devices": [
        {"id": "aa:00:00:00:00:01", "name": "Test Phone One", "protocol": "carplay", "lastTransport": "wifi",
         "status": "active", "session": 1, "batteryLevel": 64.0},
        {"id": "aa:00:00:00:00:02", "name": "Test Phone Two", "protocol": "carplay", "status": "offline"}
    ]})
}

/// Settings > Phones (`openp2000/phones.rs`): the list with "Forget" on
/// each phone, "Forget …?" straight from a phone's row (Cancel first; Back
/// and Cancel forget nothing), Forget one and Forget all (the actions core
/// gets), the empty page; by knob and by touch; a pairing request over an
/// open "Forget …?" (`phones-*.png`).
pub(crate) fn phones_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let feed = |state: Value| {
        let changed = c.borrow_mut().follow(ui, Some(&state));
        c.borrow_mut().redraw_for_state(ui, changed);
        settle(ui);
    };
    let index = || ui.global::<Focus>().get_main_index();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let labels = || c.borrow().rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
    let sent = || c.borrow().phone_actions.clone();
    let one = |n: u8| Action::ForgetDevice { id: format!("aa:00:00:00:00:0{n}") };
    tap(ui, "Home")?;
    ui.invoke_home_open(HomeTile::Settings);
    let list_title = if Profile::detect().p2000 { "Connections" } else { "Devices" };
    let at = c.borrow().rows.iter().position(|r| r.label == list_title).ok_or("no Phones row")?;
    down_enter(ui, 1 + at)?;
    assert_eq!(title(), list_title);
    feed(two_phones());
    assert_eq!(labels(), ["Test Phone One · Connected", "Test Phone Two", "CarPlay on Test Phone One", phones::FORGET_ALL]);
    assert!(c.borrow().rows[0].label.ends_with(phones::CONNECTED), "the connected phone is marked");
    assert!(c.borrow().rows[..2].iter().all(|r| r.button == phones::FORGET), "Forget on each phone");
    let drawn = ui.global::<SettingsState>().get_rows();
    assert!((0..4).all(|i| drawn.row_data(i).unwrap().kind == RowKind::Button), "drawn as buttons");
    capture("phones-list")?;
    if ui.global::<Ui>().get_compact() {
        // The small panel: the bin on the second phone, and the last row, a
        // button from edge to edge; touched where they are drawn.
        let bin = ui.global::<Ui>().get_width() - 38.0;
        for (x, y, message) in [(bin, 98.0, "Forget Test Phone Two?"), (30.0, 178.0, "Forget all 2 phones?")] {
            touch_at(ui, x, y);
            assert_eq!(ui.get_page(), Page::Interaction, "{message}");
            assert_eq!(ui.global::<InteractionState>().get_message().as_str(), message);
            tap(ui, "Escape")?;
            assert_eq!(ui.get_page(), Page::Settings);
        }
        ui.global::<Focus>().set_main_index(4);
        settle(ui);
        capture("compact-phones-forget-all")?;
        ui.global::<Focus>().set_main_index(2);
        settle(ui);
        capture("compact-phones-focus")?;
        ui.global::<Focus>().set_main_index(0);
    }
    // The knob: a phone's row asks at once, Cancel has the focus; Cancel and Back forget nothing.
    down_enter(ui, 2)?;
    assert_eq!(ui.get_page(), Page::Interaction);
    let s = ui.global::<InteractionState>();
    assert_eq!(s.get_message().as_str(), "Forget Test Phone Two?");
    assert_eq!((index(), s.get_choices().row_data(0).map(|c| c.label.to_string())), (0, Some("Cancel".into())));
    capture("phones-forget")?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), title().as_str(), index()), (Page::Settings, list_title, 2), "Cancel: where it was");
    tap(ui, "Enter")?;
    tap(ui, "Right")?;
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), index()), (Page::Settings, 2), "Back cancels");
    assert!(sent().is_empty(), "nothing forgotten yet");
    tap(ui, "Enter")?;
    tap(ui, "Right")?;
    capture("phones-forget-focus")?;
    tap(ui, "Enter")?;
    assert_eq!(sent(), [one(2)]);
    assert_eq!((ui.get_page(), title().as_str(), index()), (Page::Settings, list_title, 0), "back on the list");
    // Core's next state: the phone is gone.
    feed(json!({"devices": [two_phones()["devices"][0].clone()]}));
    assert_eq!(labels(), ["Test Phone One · Connected", "CarPlay on Test Phone One", phones::FORGET_ALL]);
    // The phone in a session: the "Forget …?" says CarPlay ends.
    down_enter(ui, 1)?;
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget Test Phone One?");
    assert_eq!(ui.global::<InteractionState>().get_hint().as_str(), "CarPlay ends now.");
    capture("phones-forget-connected")?;
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), index()), (Page::Settings, 1));
    // Forget all, the last row.
    down_enter(ui, 2)?;
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget the one phone?");
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert_eq!(sent(), [one(2), Action::ForgetAllDevices]);
    feed(json!({"devices": []}));
    assert_eq!(labels(), [phones::EMPTY]);
    capture("phones-empty")?;
    // Touch: a phone's row asks, Cancel; again, Forget; Forget all; CarPlay shows it.
    feed(two_phones());
    let s = ui.global::<SettingsState>();
    s.invoke_press(1);
    assert_eq!(ui.get_page(), Page::Interaction);
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget Test Phone Two?");
    ui.global::<InteractionState>().invoke_choose(0);
    assert_eq!((ui.get_page(), title().as_str()), (Page::Settings, list_title));
    s.invoke_press(1);
    ui.global::<InteractionState>().invoke_choose(1);
    assert_eq!(sent().last(), Some(&one(2)));
    s.invoke_press(3);
    ui.global::<InteractionState>().invoke_choose(1);
    assert_eq!(sent().last(), Some(&Action::ForgetAllDevices));
    // A pairing request over an open "Forget …?": the request is shown, nothing
    // is forgotten, and once it is answered the Phones page is back.
    let before = sent().len();
    s.invoke_press(3);
    assert_eq!(ui.get_page(), Page::Interaction);
    feed(json!({"devices": two_phones()["devices"], "interaction": {"kind": "pairing", "id": 40, "name": "Test Phone Three", "mac": "AA:00:00:00:00:03", "passkey": 123456}}));
    assert!(c.borrow().forget.is_none() && c.borrow().pairing.is_some());
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), title().as_str()), (Page::Settings, list_title));
    assert_eq!(sent().len(), before);
    feed(json!({"devices": []}));
    // Touching the Phones row on the Settings page opens it too.
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    let node = c.borrow().rows[at].node;
    s.invoke_open(node as i32);
    assert_eq!(title(), list_title);
    tap(ui, "Home")?;
    assert_eq!(c.borrow().held.len(), 0, "all key press/release pairs balanced");
    Ok(())
}
