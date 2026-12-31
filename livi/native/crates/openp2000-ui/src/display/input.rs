// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Keys and touches as the window's events.

use crate::*;

pub(crate) fn key_code(text: &str) -> Option<&'static str> {
    if text == slint::SharedString::from(Key::LeftArrow).as_str() {
        Some("ArrowLeft")
    } else if text == slint::SharedString::from(Key::RightArrow).as_str() {
        Some("ArrowRight")
    } else if text == slint::SharedString::from(Key::UpArrow).as_str() {
        Some("ArrowUp")
    } else if text == slint::SharedString::from(Key::DownArrow).as_str() {
        Some("ArrowDown")
    } else if text == slint::SharedString::from(Key::Return).as_str() || text == "\n" {
        Some("Enter")
    } else if text == slint::SharedString::from(Key::Escape).as_str()
        || text == slint::SharedString::from(Key::Backspace).as_str()
    {
        Some("Escape")
    } else if text == slint::SharedString::from(Key::Home).as_str() {
        Some("Home")
    } else {
        None
    }
}

pub(crate) fn key_text(name: &str) -> Result<slint::SharedString, String> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "left" | "arrowleft" => Key::LeftArrow.into(),
        "right" | "arrowright" => Key::RightArrow.into(),
        "up" | "arrowup" => Key::UpArrow.into(),
        "down" | "arrowdown" => Key::DownArrow.into(),
        "enter" | "return" | "select" => Key::Return.into(),
        "escape" | "back" => Key::Escape.into(),
        "home" => Key::Home.into(),
        _ => return Err(format!("unknown key: {name}")),
    })
}

pub(crate) fn dispatch(ui: &AppWindow, name: &str, down: bool) -> Result<(), String> {
    let text = key_text(name)?;
    ui.global::<Focus>().set_touched(false);
    ui.window().dispatch_event(if down {
        WindowEvent::KeyPressed { text }
    } else {
        WindowEvent::KeyReleased { text }
    });
    advance(16);
    Ok(())
}

/// Hands the window what a touch line came to; whether there was anything.
pub(crate) fn dispatch_touch(ui: &AppWindow, events: Vec<WindowEvent>) -> bool {
    let any = !events.is_empty();
    if any {
        let f = ui.global::<Focus>();
        f.set_touched(true);
        f.set_top_home(false);
    }
    for event in events {
        ui.window().dispatch_event(event);
        advance(16);
    }
    any
}

/// A touch line: for the calibration while it is open, else for the page.
/// Whether the screen may have changed.
pub(crate) fn hear_touch(
    ui: &AppWindow,
    c: &RefCell<Controller>,
    touch: &mut touch::Touch,
    signal: touch::Signal,
    covered: bool,
    now: std::time::Instant,
) -> bool {
    // A car without a touch panel (CIC): whatever the MCU sends is no finger.
    if !car::current().touch() {
        return false;
    }
    touch.watch(signal, now);
    if c.borrow().calibration.is_none() {
        return dispatch_touch(ui, touch.heard(signal, covered));
    }
    let taken = dispatch_touch(ui, touch.cancel());
    let finger = touch.raw(signal, covered);
    finger.is_some_and(|f| c.borrow_mut().calibration_heard(ui, f, now)) || taken
}
