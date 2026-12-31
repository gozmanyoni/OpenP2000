// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// The Car page: its button on Home is there once the MCU has said that it passes on
/// the car's messages; the knob and a finger open it, and it shows what the car says.
pub(crate) fn car_page_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let state = ui.global::<CarState>();
    let tiles = ui.get_home_tiles().row_count() as i32;
    let (button, home) = ((20.0, 18.0), (ui.global::<Ui>().get_width() - 20.0, 18.0));
    let turn_past = || -> Result<(), String> {
        tap(ui, "Home")?;
        (0..tiles + 2).try_for_each(|_| tap(ui, "Right"))
    };
    turn_past()?;
    assert_eq!(f.get_main_index(), tiles - 1, "no button without such an MCU");
    touch_at(ui, button.0, button.1);
    assert_eq!(ui.get_page(), Page::Home);
    assert!(c.borrow_mut().porsche_fitted(ui) && !c.borrow_mut().porsche_fitted(ui), "a frame for the first word only");
    turn_past()?;
    assert_eq!(f.get_main_index(), tiles - 1, "not after the last tile");
    tap(ui, "Home")?;
    assert_eq!(f.get_main_index(), 0, "Home starts on its first tile");
    tap(ui, "Left")?;
    tap(ui, "Left")?;
    assert_eq!(f.get_main_index(), tiles, "before the first tile, as on the screen");
    tap(ui, "Right")?;
    assert_eq!(f.get_main_index(), 0);
    tap(ui, "Left")?;
    capture("compact-home-car")?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), f.get_main_index()), (Page::Car, 0));
    assert!(state.get_bars().iter().all(|b| b.value == "–") && state.get_values().iter().all(|v| v.value == "–"));
    let now = std::time::Instant::now();
    let hear = |id: u32, d: [u8; 8]| {
        let line = json!({"signal": "can", "bus": 0, "id": id, "age": 0, "d": d});
        let message = cardata::Message::read(&line, now).flatten().expect("a message");
        c.borrow_mut().porsche_hears(ui, &message, now)
    };
    let engine = [0, 0x80, 113, 128, 0, 155, 85, 40];
    assert!(hear(0x311, engine) && !hear(0x311, engine), "a frame for news only");
    assert!(hear(0x211, [0xbc, 0x10, 0x80, 0, 0x58, 0xd0, 0x70, 0]));
    let shown: Vec<_> = state.get_bars().iter().map(|b| b.value).chain(state.get_values().iter().map(|v| v.value)).collect();
    assert_eq!(shown, ["95 °C", "3.4 bar", "–", "P", "–", "14.2 V"]);
    let clock = ui.get_clock();
    assert!(hear(0x301, [0x96, 3, 0, 0, 13, 58, 4, 0]) && ui.get_clock() == "13:58", "the car's time");
    capture("compact-car")?;
    assert!(hear(0x311, [0, 0x80, 113, 128, 0, 185, 85, 40]) && state.get_bars().iter().next().is_some_and(|b| b.hot));
    capture("compact-car-hot")?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home, "a push leads Home");
    assert!(!hear(0x311, engine), "nothing to draw on Home");
    touch_at(ui, button.0, button.1);
    assert_eq!(ui.get_page(), Page::Car, "touched");
    assert_eq!(state.get_bars().iter().next().map(|b| b.value), Some("95 °C".into()), "what came meanwhile");
    touch_at(ui, 30.0, 18.0);
    assert_eq!(ui.get_page(), Page::Car, "the title is no way back");
    touch_at(ui, home.0, home.1);
    assert_eq!(ui.get_page(), Page::Home, "the top row's Home");
    // As before for the checks after this one.
    c.borrow_mut().porsche = None;
    state.set_fitted(false);
    ui.set_clock(clock);
    tap(ui, "Home")?;
    Ok(())
}

/// The knob's order on the small panel (`Controller::small_order`): a page starts on its first
/// item, before that are Home and Back; the way back leads to the row and the scroll position the
/// page was left with; a finger takes the light off the top row. From and back to Home.
pub(crate) fn small_order_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let s = ui.global::<SettingsState>();
    let at = || (f.get_main_index(), f.get_top_home());
    let depth = || c.borrow().route.len();
    let print = |v: &Value| v["frame_fingerprint"].clone();
    c.borrow_mut().from_back = false;
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Settings, (1, false)), "on the first row");
    let first = capture("compact-order-first")?;
    tap(ui, "Left")?;
    assert_eq!(at(), (0, true), "then Home");
    let home = capture("compact-order-home")?;
    tap(ui, "Left")?;
    assert_eq!(at(), (0, false), "then Back");
    let back = capture("compact-order-back")?;
    assert!(print(&first) != print(&home) && print(&home) != print(&back) && print(&first) != print(&back), "each is lit");
    tap(ui, "Left")?;
    assert_eq!(at(), (0, false), "and no further");
    tap(ui, "Right")?;
    assert_eq!(at(), (0, true));
    tap(ui, "Right")?;
    assert_eq!(at(), (1, false));
    // The last row of a list that scrolls, and back: the same picture. By the key, then by Back.
    let rows = c.borrow().rows.len() as i32;
    for _ in 0..rows {
        tap(ui, "Right")?;
    }
    assert_eq!(at(), (rows, false));
    let left = capture("compact-order-last-row")?;
    assert!(s.get_scroll() < 0.0, "the list scrolls");
    for by_key in [true, false] {
        tap(ui, "Enter")?;
        assert_eq!((depth(), at(), s.get_scroll()), (1, (1, false), 0.0), "a child page from its top");
        if by_key {
            tap(ui, "Escape")?;
        } else {
            tap(ui, "Left")?;
            tap(ui, "Left")?;
            tap(ui, "Enter")?;
        }
        assert_eq!((depth(), at()), (0, (rows, false)), "the row it was left on");
        assert_eq!(print(&capture("compact-order-returned")?), print(&left), "scrolled as before");
    }
    // Settings opened anew starts at the top; Home by a push on it.
    for _ in 0..rows {
        tap(ui, "Left")?;
    }
    assert_eq!(at(), (0, true));
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Home, (0, false)), "a push on Home");
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    assert_eq!((at(), s.get_scroll()), ((1, false), 0.0));
    // A finger: neither Home nor Back stays lit.
    tap(ui, "Left")?;
    dispatch_touch(ui, vec![WindowEvent::PointerExited]);
    assert!(!f.get_top_home() && f.get_touched());
    tap(ui, "Home")?;
    assert!(!f.get_touched());
    // The phone's page starts on play, and has the same way out.
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Media, (2, false)), "on play");
    tap(ui, "Left")?;
    tap(ui, "Left")?;
    assert_eq!(at(), (0, true));
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home);
    // A page with nothing but Back and Home.
    turn_to(ui, HomeTile::Phone)?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Projection, (0, false)));
    tap(ui, "Right")?;
    tap(ui, "Right")?;
    assert_eq!(at(), (0, true));
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home);
    c.borrow_mut().from_back = true;
    Ok(())
}

/// The small panel's Home and top row (`Ui.compact`): every tile opens
/// its own page, pushed and touched where it is drawn; Back leads Home from
/// there and up one page from a page below it; the top row's Home and
/// scroll buttons work. From and back to Home.
pub(crate) fn compact_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let s = ui.global::<SettingsState>();
    let tiles = ui.get_home_tiles().row_count();
    let opened = |i: usize| {
        let tile = home_tile(ui, i as i32);
        assert_eq!(Some(ui.get_page()), tile.map(tile_page), "tile {i}");
        if ui.get_page() == Page::Settings {
            assert_eq!(s.get_title(), "Settings", "tile {i}");
        }
        // (the phone's page: on play)
        let start = if tile == Some(HomeTile::Media) { 2 } else { 0 };
        assert_eq!(f.get_main_index(), start, "tile {i}: on Back, as every page starts here");
        f.set_main_index(0);
    };
    let (width, height) = (ui.global::<Ui>().get_width(), ui.global::<Ui>().get_height());
    let home_button = (width - 20.0, 18.0);
    for i in 0..tiles {
        tap(ui, "Home")?;
        for _ in 0..i {
            tap(ui, "Right")?;
        }
        tap(ui, "Enter")?;
        opened(i);
        capture(&format!("compact-tile-{i}"))?;
        tap(ui, "Escape")?;
        assert_eq!((ui.get_page(), f.get_main_index()), (Page::Home, 0), "Back from tile {i}");
        // The tile's outer corner and its middle, then the top row's Home button.
        for (dx, dy) in [(0.5, 0.5), (0.06, 0.04)] {
            touch_at(ui, (i as f32 + dx) * width / tiles as f32, height - 54.0 * (1.0 - dy));
            opened(i);
            touch_at(ui, home_button.0, home_button.1);
            assert_eq!(ui.get_page(), Page::Home, "the Home button from tile {i}");
            assert_eq!((f.get_zone(), f.get_main_index()), (FocusZone::Main, 0), "the knob goes on from there");
        }
    }
    // The picture over the bar opens nothing.
    tap(ui, "Home")?;
    touch_at(ui, width / 2.0, height / 3.0);
    assert_eq!(ui.get_page(), Page::Home);
    car_page_checks(ui, c, capture)?;
    small_order_checks(ui, c, capture)?;
    // From Settings itself Back on Connections leads to Settings.
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    down_enter(ui, 1)?;
    assert_eq!(s.get_title(), "Connections");
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), s.get_title().as_str()), (Page::Settings, "Settings"));
    // The title's last letters lead back too, the room behind them does not.
    down_enter(ui, 1)?;
    touch_at(ui, 170.0, 18.0);
    assert_eq!(s.get_title(), "Connections", "beside the title");
    touch_at(ui, 110.0, 18.0);
    assert_eq!((ui.get_page(), s.get_title().as_str()), (Page::Settings, "Settings"));
    // A list longer than the page: down to its end and up again by touch, the
    // focus left where it was. (Only the flat look has buttons for that.)
    if !car_profile::current().style.flat {
        tap(ui, "Home")?;
        return Ok(());
    }
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    let car = c.borrow().rows.iter().position(|r| r.label == "Car").ok_or("Car")?;
    down_enter(ui, 1 + car)?;
    let print = |v: Value| v["frame_fingerprint"].clone();
    let top = print(capture("compact-scroll-top")?);
    let (up, down) = ((width - 40.0 - 54.0, 18.0), (width - 40.0 - 18.0, 18.0));
    touch_at(ui, up.0, up.1);
    assert_eq!(print(capture("compact-scroll-top")?), top, "nothing above the first row");
    let (mut end, mut pages) = (top.clone(), 0);
    loop {
        touch_at(ui, down.0, down.1);
        let next = print(capture("compact-scroll-end")?);
        if next == end {
            break; // nothing below the last row
        }
        (end, pages) = (next, pages + 1);
        assert!(pages < 6, "the list has an end");
    }
    assert!(pages > 0, "longer than the page");
    for _ in 0..pages {
        touch_at(ui, up.0, up.1);
    }
    assert_eq!(print(capture("compact-scroll-top")?), top);
    assert_eq!((c.borrow().route.len(), f.get_main_index()), (1, 0));
    tap(ui, "Home")?;
    Ok(())
}

/// Home's first entry and its page say what the connected phone runs, and "Phone"
/// before and after.
pub(crate) fn phone_name_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    tap(ui, "Home")?;
    let phone = ui.get_phone();
    assert_eq!(ui.get_phone_name(), "Phone");
    let idle = capture("home-phone-none")?;
    for (session, name) in [("carplay", "CarPlay"), ("androidauto", "Android Auto")] {
        let state = json!({"sessions": {"active": session}, "devices": [
            {"id": "aa", "name": "Test phone", "protocol": session, "status": "active", "session": 1}
        ]});
        c.borrow_mut().follow(ui, Some(&state));
        assert_eq!(ui.get_phone_name(), name);
        assert_eq!(c.borrow().status.phone, "Test phone");
        ui.set_phone(PhoneState::Streaming);
        let on = capture(&format!("home-phone-{session}"))?;
        assert_ne!(on["frame_fingerprint"], idle["frame_fingerprint"], "{name} is on the tile");
        ui.set_phone(PhoneState::Connected);
        tap(ui, "Enter")?;
        assert_eq!(ui.get_page(), Page::Projection);
        capture(&format!("projection-connecting-{session}"))?;
        tap(ui, "Escape")?;
    }
    c.borrow_mut().follow(ui, None);
    ui.set_phone(phone);
    assert_eq!(ui.get_phone_name(), "Phone", "the phone is gone");
    assert_eq!(capture("home-phone-gone")?["frame_fingerprint"], idle["frame_fingerprint"]);
    Ok(())
}
