// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// Touches on the phone's picture reach core at their place on it, and only
/// while the picture shows: not under the reverse view, not while the
/// calibration is open, not on the page without a phone. From and back to Home.
pub(crate) fn phone_touch_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use touch::Signal::{Down, Up};
    let now = std::time::Instant::now();
    let size = (ui.global::<Ui>().get_width() as u32, ui.global::<Ui>().get_height() as u32);
    let mut touch = touch::Touch::new(None, size);
    let step = |v: f64| (v * 255.0).round() as u16 * 255;
    let hear = |touch: &mut touch::Touch, signal, covered| {
        hear_touch(ui, c, touch, signal, covered, now);
        match c.borrow_mut().phone_touch.take() {
            Some(Input::Pointer { points, .. }) => Some((points[0].phase, points[0].x, points[0].y)),
            _ => None,
        }
    };
    let near = |sent: Option<(Phase, f64, f64)>, phase, (x, y): (f64, f64)| {
        let ok = sent.is_some_and(|s| s.0 == phase && (s.1 - x).abs() < 0.01 && (s.2 - y).abs() < 0.01);
        assert!(ok, "{phase:?} at ({x}, {y}): {sent:?}");
    };
    let at = |x: f64, y: f64| Down { x: step(x), y: step(y) };
    let phone = ui.get_phone();
    c.borrow_mut().open_page(ui, Page::Projection);
    settle(ui);

    ui.set_phone(PhoneState::Connected);
    settle(ui);
    assert_eq!(hear(&mut touch, at(0.5, 0.5), false), None, "no picture yet");
    assert_eq!(hear(&mut touch, Up, false), None);

    ui.set_phone(PhoneState::Streaming);
    settle(ui);
    for (x, y) in [(0.0, 0.0), (0.02, 0.98), (0.98, 0.02), (0.5, 0.5), (0.98, 0.98)] {
        near(hear(&mut touch, at(x, y), false), Phase::Down, (x, y));
        near(hear(&mut touch, Up, false), Phase::Up, (x, y));
    }
    near(hear(&mut touch, at(0.8, 0.5), false), Phase::Down, (0.8, 0.5));
    near(hear(&mut touch, at(0.2, 0.4), false), Phase::Move, (0.2, 0.4));
    near(hear(&mut touch, Up, false), Phase::Up, (0.2, 0.4));
    assert_eq!(ui.get_page(), Page::Projection);

    assert_eq!(hear(&mut touch, at(0.5, 0.5), true), None, "under the reverse view");
    assert_eq!(hear(&mut touch, Up, true), None);

    // The calibration takes the finger away from the phone.
    near(hear(&mut touch, at(0.5, 0.5), false), Phase::Down, (0.5, 0.5));
    follow_calibration(ui, c, &mut touch, false, now + touch::HOLD);
    assert!(c.borrow().calibration.is_some());
    let taken = c.borrow_mut().phone_touch.take();
    assert!(
        matches!(&taken, Some(Input::Pointer { points, .. }) if points[0].phase == Phase::Cancel),
        "{taken:?}"
    );
    assert_eq!(hear(&mut touch, Up, false), None);
    assert_eq!(hear(&mut touch, at(0.5, 0.5), false), None);
    assert_eq!(hear(&mut touch, Up, false), None);
    // Left alone, it closes.
    follow_calibration(ui, c, &mut touch, false, now + touch::HOLD * 8);
    assert!(c.borrow().calibration.is_none());

    ui.set_phone(phone);
    tap(ui, "Home")?;
    assert_eq!(ui.get_page(), Page::Home);
    Ok(())
}

pub(crate) fn no_touch_checks(ui: &AppWindow, c: &Rc<RefCell<Controller>>) {
    use touch::Signal::{Down, Up};
    let now = std::time::Instant::now();
    let size = (ui.global::<Ui>().get_width() as u32, ui.global::<Ui>().get_height() as u32);
    let mut touch = touch::Touch::new(None, size);
    let page = ui.get_page();
    for part in 0..=8u16 {
        let at = Down { x: part * 8128, y: 32512 };
        assert!(!hear_touch(ui, c, &mut touch, at, false, now), "a touch was heard");
        assert!(!hear_touch(ui, c, &mut touch, Up, false, now));
    }
    hear_touch(ui, c, &mut touch, Down { x: 32512, y: 32512 }, false, now);
    follow_calibration(ui, c, &mut touch, false, now + touch::HOLD * 2);
    assert!(c.borrow().calibration.is_none(), "a calibration without a touch panel");
    assert!(c.borrow().phone_touch.is_none());
    assert_eq!(ui.get_page(), page);
    assert!(!touch_panel::available());
    assert!(c.borrow().settings().find(&["system", touch_panel::ROUTE]).is_none());
}

/// The calibration's file in the output directory, none yet.
pub(crate) fn calibration_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("touch-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe { std::env::set_var(touch_panel::FILE_ENV, dir.join("touch.conf")) };
    Ok(())
}

/// The calibration on a panel that is mirrored and shifted: opened by a
/// resting finger where nothing can be hit; left alone, cancelled or not
/// proven it changes nothing; done, a touch opens the tile it is on, also
/// after a restart; Reset. From and back to Home.
pub(crate) fn calibration_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::custom::touch::TARGETS;
    let start = std::time::Instant::now();
    let at = |s: u64| start + Duration::from_secs(s);
    let size = (ui.global::<Ui>().get_width() as u32, ui.global::<Ui>().get_height() as u32);
    let mut touch = touch::Touch::new(None, size);
    let panel = |(x, y): (f64, f64)| {
        let step = |v: f64| (v * 255.0).round() as u16 * 255;
        touch::Signal::Down { x: step(0.95 - x * 0.85), y: step(y * 0.8 + 0.12) }
    };
    let press = |touch: &mut touch::Touch, target: (f64, f64), s: u64| {
        hear_touch(ui, c, touch, panel(target), false, at(s));
        hear_touch(ui, c, touch, touch::Signal::Up, false, at(s));
        follow_calibration(ui, c, touch, false, at(s));
        settle(ui);
    };
    let open = || ui.global::<TouchCalibrationState>().get_active();
    let settings_tile = (0.875, 0.875);
    assert_eq!(home_tile(ui, 2), Some(HomeTile::Settings));

    tap(ui, "Home")?;
    let home = capture("touch-home")?["frame_fingerprint"].clone();
    assert_eq!(touch_panel::load(), touch_panel::Saved::Nothing);
    press(&mut touch, (0.125, 0.875), 0);
    assert_eq!(ui.get_page(), Page::Settings, "the phone touched, the entry on the other side opens");
    tap(ui, "Home")?;

    // A finger rests on a tile: the calibration, and no click on the tile.
    let hold = |touch: &mut touch::Touch, s: u64| {
        hear_touch(ui, c, touch, panel(settings_tile), false, at(s));
        assert_eq!(calibration_wait(&c.borrow(), touch, at(s)), Some(touch::HOLD));
        follow_calibration(ui, c, touch, false, at(s + 9));
        assert!(!open());
        follow_calibration(ui, c, touch, false, at(s + 10));
        assert!(open());
        hear_touch(ui, c, touch, touch::Signal::Up, false, at(s + 11));
        settle(ui);
        assert_eq!(ui.get_page(), Page::Home, "no click from the resting finger");
    };
    hold(&mut touch, 0);
    capture("touch-cross-1")?;
    // Left alone.
    follow_calibration(ui, c, &mut touch, false, at(10 + 29));
    assert!(open());
    follow_calibration(ui, c, &mut touch, false, at(10 + 30));
    assert!(!open());
    assert_eq!(capture("touch-home")?["frame_fingerprint"], home);

    // Back closes it, other keys do nothing.
    hold(&mut touch, 100);
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert!(open() && ui.get_page() == Page::Home);
    tap(ui, "Escape")?;
    assert!(!open());

    // A cross missed: refused, from the first cross again. Then right, but
    // not proven in time.
    hold(&mut touch, 200);
    for target in [TARGETS[0], TARGETS[1], (0.5, 0.5), TARGETS[3]] {
        press(&mut touch, target, 211);
    }
    capture("touch-refused")?;
    for target in TARGETS {
        press(&mut touch, target, 212);
    }
    capture("touch-prove")?;
    press(&mut touch, (0.2, 0.8), 213);
    capture("touch-missed")?;
    follow_calibration(ui, c, &mut touch, false, at(212 + 15));
    assert!(!open());
    assert_eq!(touch_panel::load(), touch_panel::Saved::Nothing, "nothing saved by any of these");

    // Done: from now on a touch is where the finger is.
    hold(&mut touch, 300);
    for target in TARGETS.into_iter().chain([calibrate::CHECK]) {
        press(&mut touch, target, 311);
    }
    assert!(!open());
    assert_eq!(capture("touch-home")?["frame_fingerprint"], home);
    let lands = |touch: &mut touch::Touch| -> Result<(), String> {
        for (at, tile) in [((0.125, 0.875), HomeTile::Phone), ((0.5, 0.875), HomeTile::Media), (settings_tile, HomeTile::Settings)] {
            press(touch, at, 320);
            assert_eq!(ui.get_page(), tile_page(tile));
            tap(ui, "Home")?;
        }
        Ok(())
    };
    lands(&mut touch)?;
    // The next start.
    let mut again = touch::Touch::new(None, size);
    again.set_matrix(touch_panel::load().matrix());
    lands(&mut again)?;

    // Settings > System > Touchscreen, where this system has the page.
    let at_page = c.borrow().settings().find(&["system", touch_panel::ROUTE]).ok_or("no Touch page")?;
    let mut page = |name: &str| -> Result<(), Box<dyn std::error::Error>> {
        c.borrow_mut().open_page(ui, Page::Settings);
        c.borrow_mut().route.clone_from(&at_page);
        c.borrow_mut().settings_screen(ui);
        capture(name).map(|_| ())
    };
    page("settings-touch")?;
    c.borrow_mut().press(ui, 1);
    assert!(open(), "Calibrate");
    tap(ui, "Escape")?;
    assert!(!open() && ui.get_page() == Page::Settings, "back on the page");
    c.borrow_mut().press(ui, 2);
    assert_eq!(touch_panel::load(), touch_panel::Saved::Default);
    assert!(!touch_panel::due_at_start(), "a Reset does not ask at every start");
    assert_eq!(c.borrow().touch_matrix, Some(None));
    c.borrow_mut().touch_matrix = None;
    page("settings-touch-reset")?;
    tap(ui, "Home")?;
    Ok(())
}

/// The first-start setup's files in the output directory: a short in-car
/// table, the saved country, the setup's record, `/run/p2000-ap.info` and a
/// fake `p2000-wifi-country` that logs its calls and answers what
/// `apply.answer` says.
pub(crate) fn setup_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("setup-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("state"))?;
    std::fs::write(
        dir.join("wifi-country.tab"),
        "# CC|name|band|channel|cap_dbm|note|source\n\
         00|Not set (worldwide)|2.4|6|-|No country chosen: 2.4 GHz channel 6, allowed in a car everywhere checked.|test\n\
         AU|Australia|5|36|-|5 GHz channel 36 is allowed in a car.|test\n\
         AT|Austria|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|test\n\
         CA|Canada|2.4|6|-|Aftermarket 5 GHz is not allowed in a car.|test\n\
         DE|Germany|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|test\n\
         JP|Japan|2.4|6|-|5 GHz channel 36 is indoor only.|test\n\
         NZ|New Zealand|5|36|-|5 GHz channel 36 is allowed in a car.|test\n\
         GB|United Kingdom|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|test\n\
         US|United States|5|36|-|5 GHz channel 36 is allowed in a car.|test\n",
    )?;
    std::fs::write(dir.join("ap.info"), "country=00\nband=2.4\nchannel=6\n")?;
    std::fs::write(dir.join("apply.answer"), "applied\n")?;
    let tool = dir.join("p2000-wifi-country");
    std::fs::write(&tool, "#!/bin/sh\necho \"$@\" >> \"$0.calls\"\ncat \"${0%/*}/apply.answer\"\n")?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755))?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_WIFI_COUNTRY_TAB", dir.join("wifi-country.tab"));
        std::env::set_var("OPENP2000_WIFI_COUNTRY_FILE", dir.join("state/wifi-country.conf"));
        std::env::set_var("OPENP2000_SETUP_FILE", dir.join("state/setup.conf"));
        std::env::set_var("OPENP2000_AP_INFO", dir.join("ap.info"));
        std::env::set_var("OPENP2000_WIFI_APPLY", &tool);
    }
    Ok(())
}

/// The first-start setup, from the home page: shown at a start until it is
/// finished, with the knob and with touch; the country step left out when a
/// country is already set; under the reverse view; behind CarPlay when a
/// phone's session takes the screen, and no Wi-Fi switch then; run again
/// from Settings > System > Setup.
pub(crate) fn setup_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_core_proto::state::Front;
    let tool = std::env::var_os("OPENP2000_WIFI_APPLY").map(PathBuf::from).ok_or("no setup test files")?;
    let dir = tool.parent().map(Path::to_path_buf).ok_or("no setup test dir")?;
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let calls = || read("p2000-wifi-country.calls");
    let marker = dir.join("state/setup.conf");
    let country = dir.join("state/wifi-country.conf");
    let s = || ui.global::<SetupState>();
    let step = || c.borrow().setup.as_ref().map(setup::Flow::step);
    let focused = || {
        let c = c.borrow();
        let f = c.setup.as_ref().expect("the setup is open");
        f.entries[f.focus].name.clone()
    };
    let wifi = || c.borrow().setup.as_ref().map(|f| f.wifi.clone()).unwrap_or_default();
    // The Wi-Fi switch's thread has answered: draw it.
    let settle = || {
        for _ in 0..200 {
            if c.borrow().wifi_apply.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        c.borrow_mut().redraw_settings(ui);
    };
    assert_eq!(ui.get_page(), Page::Home);

    // 1. The first start: shown, the knob through every step.
    assert!(first_setup::available(), "the table is there");
    c.borrow_mut().setup_at_start(ui);
    assert!(s().get_shown());
    assert_eq!(step(), Some(setup::Step::Welcome));
    assert_eq!(c.borrow().setup.as_ref().map(|f| f.steps().len()), Some(4));
    let welcome = capture("setup-welcome")?;
    assert_eq!(welcome["setup"]["step"], "Welcome");
    assert_ne!(welcome["frame_fingerprint"], home["frame_fingerprint"], "the setup covers the page");
    tap(ui, "Right")?;
    assert_eq!(s().get_focus(), 1, "turned to Later");
    assert_ne!(capture("setup-welcome-later")?["frame_fingerprint"], welcome["frame_fingerprint"]);
    tap(ui, "Left")?;
    tap(ui, "Home")?;
    assert_eq!((step(), s().get_focus()), (Some(setup::Step::Welcome), 0), "Home stays on the setup");
    tap(ui, "Escape")?;
    assert_eq!(step(), Some(setup::Step::Welcome), "nothing before the welcome");
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Country));
    assert_eq!(s().get_rows().row_count(), 9, "eight countries and Other");
    assert_eq!(focused(), "Australia", "the list opens on its first row");
    assert_eq!(s().get_letters().iter().map(|l| l.to_string()).collect::<Vec<_>>(), ["A", "C", "G", "J", "N", "U"]);
    capture("setup-country")?;
    tap(ui, "Down")?;
    assert_eq!(focused(), "Canada", "a tilt jumps a letter");
    tap(ui, "Up")?;
    tap(ui, "Up")?;
    assert_eq!(focused(), setup::OTHER, "and wraps round to Other");
    tap(ui, "Up")?;
    tap(ui, "Right")?;
    assert_eq!(focused(), "United States");
    let us = capture("setup-country-us")?;
    assert!(us["setup"]["focus"] == 7);
    tap(ui, "Escape")?;
    assert_eq!(step(), Some(setup::Step::Welcome), "Back: one step back");
    tap(ui, "Enter")?;
    for _ in 0..8 {
        tap(ui, "Left")?;
    }
    assert_eq!(focused(), "Australia");
    tap(ui, "Enter")?;
    assert_eq!(std::fs::read_to_string(&country)?, "country=AU\n", "saved when chosen");
    assert_eq!(step(), Some(setup::Step::Time));
    assert!(!marker.exists(), "not done yet");
    capture("setup-time")?;
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Done));
    assert!(first_setup::done(), "recorded as done on reaching the end");
    settle();
    assert_eq!(calls(), "apply\n", "no session: the Wi-Fi switches now");
    assert_eq!(wifi(), "Wi-Fi now runs on 5 GHz. A phone may need a moment to find it again.");
    let done = capture("setup-done")?;
    assert_eq!(done["setup"]["country"], "AU");
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none() && !s().get_shown());
    assert_eq!(ui.get_page(), Page::Home);
    assert_eq!(capture("setup-closed")?["frame_fingerprint"], home["frame_fingerprint"], "the page as it was");

    // 2. Shown once.
    c.borrow_mut().setup_at_start(ui);
    assert!(c.borrow().setup.is_none(), "finished: not at the next start");

    // 3. A unit updated with a country from the web page: no country step;
    //    Later (touch) leaves it for the next start.
    std::fs::remove_file(&marker)?;
    std::fs::write(&country, "country=DE\n")?;
    c.borrow_mut().setup_at_start(ui);
    assert_eq!(
        c.borrow().setup.as_ref().map(|f| f.steps().to_vec()),
        Some(vec![setup::Step::Welcome, setup::Step::Time, setup::Step::Done])
    );
    s().invoke_button(1);
    assert!(c.borrow().setup.is_none(), "Later");
    assert!(!marker.exists(), "Later records nothing");
    assert_eq!(std::fs::read_to_string(&country)?, "country=DE\n");

    // 4. Touch through every step, and a Wi-Fi switch that has to wait.
    std::fs::remove_file(&country)?;
    std::fs::write(dir.join("apply.answer"), "later a phone is on the Wi-Fi\n")?;
    c.borrow_mut().setup_at_start(ui);
    assert_eq!(c.borrow().setup.as_ref().map(|f| f.steps().len()), Some(4), "no country: asked");
    s().invoke_button(0);
    assert_eq!(step(), Some(setup::Step::Country));
    s().invoke_letter(4);
    assert_eq!(focused(), "New Zealand", "the letter N");
    s().invoke_choose(5);
    assert_eq!(std::fs::read_to_string(&country)?, "country=NZ\n");
    s().invoke_back();
    assert_eq!((step(), focused()), (Some(setup::Step::Country), "New Zealand".to_string()), "back on the choice");
    s().invoke_choose(8);
    assert_eq!(std::fs::read_to_string(&country)?, "country=00\n", "Other / not listed");
    s().invoke_button(0);
    assert_eq!(step(), Some(setup::Step::Done));
    settle();
    assert_eq!(calls(), "apply\napply\n");
    assert_eq!(wifi(), "Wi-Fi changes to 2.4 GHz at the next start: a phone is on the Wi-Fi.");
    capture("setup-done-later")?;
    s().invoke_button(0);
    assert!(c.borrow().setup.is_none());

    // 5. Reverse during the setup: the reverse view covers it and takes no
    //    key or touch for it; reverse off, the setup is back as it was.
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":true})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    let reverse_home = capture("setup-reverse-over-home")?;
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":false})).ok_or("signal")?);
    apply_reverse(ui, &mut rev);
    std::fs::remove_file(&marker)?;
    c.borrow_mut().setup_at_start(ui);
    let before = capture("setup-before-reverse")?;
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":true})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    let over = capture("setup-reverse")?;
    assert_eq!(over["frame_fingerprint"], reverse_home["frame_fingerprint"], "the reverse view, nothing of the setup");
    tap(ui, "Enter")?;
    s().invoke_button(0);
    assert_eq!(step(), Some(setup::Step::Welcome), "no key or touch reaches the setup");
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":false})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    assert_eq!(capture("setup-after-reverse")?["frame_fingerprint"], before["frame_fingerprint"]);

    // 6. A phone connects during the setup: CarPlay takes the screen, the
    //    setup waits where it was; no Wi-Fi switch while the session exists.
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Country));
    tap(ui, "Right")?;
    let mut seen = core_link::Seen::default();
    let mut phone = core_link::Phone::default();
    let session = |front| core_link::Seen { front: Some(front), streaming: true };
    follow_core(ui, c, &mut seen, &mut phone, core_link::Seen { front: Some(Front::Livi), streaming: false });
    follow_core(ui, c, &mut seen, &mut phone, session(Front::Livi));
    assert_eq!(ui.get_page(), Page::Home);
    assert!(phone.pending(), "the session asks for the screen");
    follow_core(ui, c, &mut seen, &mut phone, session(Front::Projection));
    assert_eq!(ui.get_page(), Page::Projection, "CarPlay wins");
    assert!(!s().get_shown() && c.borrow().setup.as_ref().is_some_and(|f| f.hidden));
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Country), "keys are not the setup's");
    follow_core(ui, c, &mut seen, &mut phone, session(Front::Livi));
    assert_eq!(ui.get_page(), Page::Home);
    assert!(s().get_shown(), "back with the UI");
    assert_eq!((step(), focused()), (Some(setup::Step::Country), "Austria".to_string()), "where it was");
    tap(ui, "Enter")?;
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Done));
    assert_eq!(calls(), "apply\napply\n", "a session: no switch");
    assert_eq!(wifi(), "Wi-Fi changes to 2.4 GHz at the next start: CarPlay is running.");
    capture("setup-done-session")?;
    tap(ui, "Enter")?;
    follow_core(ui, c, &mut seen, &mut phone, core_link::Seen::default());
    assert_eq!(ui.get_phone(), PhoneState::None);

    // 7. Settings > System > Setup: the country, and Run again (the
    //    country step always, on the saved country); Later goes back there.
    assert!(first_setup::done());
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("Setup").ok_or("no Setup row (the table is there)")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title(), "Setup");
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    assert_eq!(value_of("Wi-Fi country").as_deref(), Some("Austria: Wi-Fi 2.4 GHz"));
    assert_eq!(value_of("Wi-Fi now").as_deref(), Some("2.4 GHz channel 6"));
    capture("setup-settings")?;
    down_enter(ui, 1 + index_of("First-start setup").ok_or("no Run again")?)?;
    assert!(s().get_shown());
    assert!(c.borrow().setup.as_ref().is_some_and(|f| f.kind() == setup::Kind::Again && f.steps().len() == 4));
    tap(ui, "Enter")?;
    assert_eq!(focused(), "Austria", "the saved country has the focus");
    tap(ui, "Escape")?;
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none());
    assert_eq!((ui.get_page(), ui.global::<SettingsState>().get_title().to_string()), (Page::Settings, "Setup".into()));
    tap(ui, "Home")?;

    // 8. A modified MCU speaks on this finished unit: only the vehicle's steps,
    //    and nothing is asked of it before the driver has accepted.
    use telemetry_setting::Mcu;
    telemetry_setting::choose(telemetry_setting::ENGINE, "none");
    telemetry_setting::choose(telemetry_setting::BLOWER, "off");
    telemetry_setting::choose(telemetry_setting::BOOST, "6");
    let speak_as = |mcu, build: &str| {
        c.borrow_mut().mcu_heard(ui, mcu, build);
        c.borrow_mut().setup_vehicle(ui);
    };
    let speak = |mcu| speak_as(mcu, if mcu == Mcu::Silent { "" } else { "bmw-cic 2.1.5" });
    c.borrow_mut().setup_later = false;
    speak(Mcu::Silent);
    assert!(c.borrow().setup.is_none(), "the maker's own: nothing to ask");
    speak(Mcu::Ready);
    assert_eq!(step(), Some(setup::Step::Notice));
    assert!(s().get_shown() && !s().get_can_back());
    assert!(!telemetry_setting::mcu_ready(), "not used yet");
    capture("setup-mcu")?;
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none() && !first_setup::mcu_accepted("bmw-cic 2.1.5"), "Not now");
    speak(Mcu::Ready);
    assert!(c.borrow().setup.is_none(), "not again in this start");
    assert!(!telemetry_setting::mcu_ready());
    c.borrow_mut().setup_later = false;
    speak(Mcu::Ready);
    tap(ui, "Enter")?;
    assert!(first_setup::mcu_accepted("bmw-cic 2.1.5") && first_setup::done(), "recorded, and the rest kept");
    assert!(telemetry_setting::mcu_ready(), "used from now on");
    if livi_core_proto::car::current().gauges() {
        assert_eq!((step(), s().get_rows().row_count()), (Some(setup::Step::Engines), 5));
        capture("setup-engines")?;
        tap(ui, "Right")?;
        tap(ui, "Right")?;
        tap(ui, "Enter")?;
        assert_eq!((step(), s().get_rows().row_count()), (Some(setup::Step::Engine), 6));
        for _ in 0..3 {
            tap(ui, "Right")?;
        }
        capture("setup-engine")?;
        tap(ui, "Enter")?;
        assert_eq!(telemetry_setting::engine().map(|e| e.key), Some("s65"), "saved when chosen");
        assert_eq!(step(), Some(setup::Step::Supercharger));
        tap(ui, "Right")?;
        capture("setup-supercharger")?;
        tap(ui, "Enter")?;
        assert_eq!(step(), Some(setup::Step::Boost));
        capture("setup-boost")?;
        assert!(!first_setup::record().engine, "not through yet");
        tap(ui, "Enter")?;
        assert_eq!(telemetry_setting::blower_keys(), ("flat", "6"));
        assert!(first_setup::record().engine);
    }
    assert_eq!(step(), Some(setup::Step::Done));
    capture("setup-vehicle-done")?;
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none());
    speak(Mcu::Ready);
    assert!(c.borrow().setup.is_none(), "asked once");
    // Another build of the MCU: the notice again and only that; the engine stays.
    let engine = telemetry_setting::engine().map(|e| e.key);
    speak_as(Mcu::Ready, "bmw-cic 2.1.6");
    assert_eq!(step(), Some(setup::Step::Notice));
    assert!(!telemetry_setting::mcu_ready(), "not used before it is accepted");
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Done));
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none() && first_setup::mcu_accepted("bmw-cic 2.1.6"));
    assert!(telemetry_setting::mcu_ready());
    assert_eq!(telemetry_setting::engine().map(|e| e.key), engine);
    // The maker's in between changes nothing.
    speak(Mcu::Silent);
    speak_as(Mcu::Ready, "bmw-cic 2.1.6");
    assert!(c.borrow().setup.is_none(), "accepted for this one");

    // 9. A first start on which it speaks while the setup is open, and the
    //    engine set in Settings before: the notice is one of the steps.
    std::fs::remove_file(&marker)?;
    speak(Mcu::Silent);
    c.borrow_mut().setup_at_start(ui);
    let count = || c.borrow().setup.as_ref().map(|f| f.steps().len());
    let before = count();
    speak(Mcu::TooOld);
    assert_eq!(count(), before.map(|n| n + 1), "the notice, and no engine: this MCU cannot be read");
    s().invoke_button(1);
    assert!(c.borrow().setup.is_none() && first_setup::record() == first_setup::Record::default());
    speak(Mcu::Silent);
    Ok(())
}
