// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Settings > Screen > Theme.

use crate::*;
use look_setting::Look;

/// On the page Screen: each theme offered, chosen with the knob, is shown at once, saved and ticked,
/// and Home has it too. Back on the first, every page is as it was: nothing of another theme stays.
pub(crate) fn look_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let size = ui.global::<Ui>();
    let (width, height) = (size.get_width() as u32, size.get_height() as u32);
    let offered: Vec<Look> = Look::ALL.into_iter().filter(|l| l.fits(width, height)).collect();
    let row = || c.borrow().rows.iter().position(|r| r.label == "Theme").map(|at| at as i32 + 1);
    // (not with a theme for this run)
    assert_eq!(row().is_some(), offered.len() > 1 && std::env::var_os(look_setting::ENV).is_none());
    let Some(row) = row() else {
        return Ok(());
    };
    let route = c.borrow().route.clone();
    let own = look_setting::current();
    let stop = ui.global::<Focus>().get_main_index();
    let mut pictures = |ui: &AppWindow, name: &str| -> Result<[Value; 2], Box<dyn std::error::Error>> {
        ui.global::<Focus>().set_main_index(row);
        let page = capture(&format!("theme-{name}-screen"))?["frame_fingerprint"].clone();
        c.borrow_mut().open_page(ui, Page::Home);
        settle(ui);
        let home = capture(&format!("theme-{name}-home"))?["frame_fingerprint"].clone();
        c.borrow_mut().open_page(ui, Page::Settings);
        c.borrow_mut().route.clone_from(&route);
        c.borrow_mut().settings_screen(ui);
        c.borrow_mut().enter_main(ui);
        Ok([page, home])
    };
    let before = pictures(ui, "before")?;
    let choose = |look: Look| -> Result<(), Box<dyn std::error::Error>> {
        ui.global::<Focus>().set_main_index(row);
        tap(ui, "Enter")?;
        let s = ui.global::<SettingsState>();
        assert_eq!((s.get_title().as_str(), s.get_kind()), ("Theme", ScreenKind::Select));
        let picks: Vec<_> = s.get_picks().iter().collect();
        assert_eq!(picks.len(), offered.len());
        assert!(picks.iter().zip(&offered).all(|(p, l)| p.selected == (*l == look_setting::current())), "the one shown is ticked");
        let at = offered.iter().position(|l| *l == look).ok_or("not offered")?;
        ui.global::<Focus>().set_main_index(at as i32 + 1);
        tap(ui, "Enter")?;
        assert_eq!(look_setting::current(), look);
        assert_eq!(look_setting::parse(&std::fs::read_to_string(look_setting::file_path())?), Some(look));
        Ok(())
    };
    let mut seen = vec![];
    for look in offered.iter().copied().filter(|l| *l != own) {
        choose(look)?;
        let now = pictures(ui, look.key())?;
        assert!(now[0] != before[0] && now[1] != before[1] && !seen.contains(&now), "{look:?} looks like another theme");
        seen.push(now);
    }
    choose(own)?;
    assert_eq!(pictures(ui, "after")?, before, "something of another theme stayed");
    ui.global::<Focus>().set_main_index(stop);
    Ok(())
}
