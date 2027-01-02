// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The CIC look's main menu (`ui/openp2000/cic/home.slint`).

use crate::*;

/// Every entry by a push and by a touch: its own page, and one Back leads Home from there. Each
/// entry looks different under the knob. From and back to Home.
pub(crate) fn cic_checks(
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
                let print = capture(&format!("cic-menu-{i}"))?["frame_fingerprint"].to_string();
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
            capture(&format!("cic-page-{i}"))?;
            tap(ui, "Escape")?;
            assert_eq!(ui.get_page(), Page::Home, "one Back from {tile:?}");
            assert!(c.borrow().route.is_empty());
        }
    }
    // What plays is in the status box while it does.
    let quiet = capture("cic-status-quiet")?["frame_fingerprint"].clone();
    let (title, playing) = (ui.get_track_title(), ui.get_playing());
    ui.set_track_title("A song with rather a long title".into());
    assert_eq!(capture("cic-status-paused")?["frame_fingerprint"], quiet);
    ui.set_playing(true);
    assert_ne!(capture("cic-status-playing")?["frame_fingerprint"], quiet);
    ui.set_track_title(title);
    ui.set_playing(playing);
    Ok(())
}
