// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The theme Arc: its main menu (`ui/openp2000/themes/arc/home.slint`) and the knob's order.

use crate::*;

/// Every entry by a push and by a touch: its own page, and one Back leads Home from there. Each
/// entry looks different under the knob. From and back to Home.
pub(crate) fn arc_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let tiles: Vec<HomeTile> = ui.get_home_tiles().iter().collect();
    let mut prints = HashSet::new();
    for (i, tile) in tiles.iter().copied().enumerate() {
        for touched in [false, true] {
            tap(ui, "Home")?;
            if touched {
                touch_at(ui, 800.0, 76.0 + 48.0 * (i as f32 + 0.5));
            } else {
                turn_to(ui, tile)?;
                let print = capture(&format!("arc-menu-{i}"))?["frame_fingerprint"].to_string();
                assert!(prints.insert(print), "{tile:?} looks like another entry");
                tap(ui, "Enter")?;
            }
            assert_eq!(ui.get_page(), tile_page(tile), "{tile:?}, touched: {touched}");
            let want = match tile {
                HomeTile::Connections => Some("Connections"),
                HomeTile::Audio => Some("Equalizer"),
                HomeTile::Settings => Some("Settings"),
                _ => None,
            };
            if let Some(want) = want {
                assert!(title().starts_with(want), "{} for {want}", title());
            }
            capture(&format!("arc-page-{i}"))?;
            tap(ui, "Escape")?;
            assert_eq!(ui.get_page(), Page::Home, "one Back from {tile:?}");
            assert!(c.borrow().route.is_empty());
        }
    }
    // What plays is in the status box while it does.
    let quiet = capture("arc-status-quiet")?["frame_fingerprint"].clone();
    let (title, playing) = (ui.get_track_title(), ui.get_playing());
    ui.set_track_title("A song with rather a long title".into());
    assert_eq!(capture("arc-status-paused")?["frame_fingerprint"], quiet);
    ui.set_playing(true);
    assert_ne!(capture("arc-status-playing")?["frame_fingerprint"], quiet);
    ui.set_track_title(title);
    ui.set_playing(playing);
    order_checks(ui, c, capture)
}

/// The knob's order without the checks' `from_back`: a page starts on its first row, Back is before
/// it, and the way back leads to the row the page was left on. From and back to Home.
fn order_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let at = || ui.global::<Focus>().get_main_index();
    c.borrow_mut().from_back = false;
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    assert_eq!(at(), 1, "on the first row");
    let first = capture("arc-order-first")?["frame_fingerprint"].clone();
    tap(ui, "Left")?;
    assert_eq!(at(), 0, "then Back");
    assert_ne!(capture("arc-order-back")?["frame_fingerprint"], first);
    for _ in 0..3 {
        tap(ui, "Right")?;
    }
    let left = capture("arc-order-third")?["frame_fingerprint"].clone();
    tap(ui, "Enter")?;
    assert_eq!((c.borrow().route.len(), at()), (1, 1), "a page below starts on its first row too");
    capture("arc-order-child")?;
    tap(ui, "Escape")?;
    assert_eq!((c.borrow().route.len(), at()), (0, 3), "the row it was left on");
    assert_eq!(capture("arc-order-returned")?["frame_fingerprint"], left);
    // A list of choices starts on the one that is set: two pushes change nothing.
    let s = ui.global::<SettingsState>();
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    let audio = c.borrow().rows.iter().position(|r| r.label == "Audio").expect("Audio") as i32;
    ui.global::<Focus>().set_main_index(audio + 1);
    tap(ui, "Enter")?;
    let boost = c.borrow().rows.iter().position(|r| r.label == "Call microphone boost").expect("its row") as i32;
    ui.global::<Focus>().set_main_index(boost + 1);
    tap(ui, "Enter")?;
    assert_eq!(s.get_kind(), ScreenKind::Select);
    let set = s.get_picks().iter().position(|p| p.selected).expect("one is set") as i32;
    assert_eq!(at(), set + 1, "on the choice that is set");
    capture("arc-order-choice")?;
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    capture("arc-order-media")?;
    assert_eq!((ui.get_page(), at()), (Page::Media, 2), "on play");
    tap(ui, "Home")?;
    c.borrow_mut().from_back = true;
    Ok(())
}
