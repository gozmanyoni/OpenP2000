// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// A car that has gauges and nothing else, a Porsche's: Vehicle is there once the MCU has named
/// it, and leads straight to them. The car's own time is the clock's.
pub(crate) fn gauges_only_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut car = openp2000_cars::by_platform("porsche-pcm30").ok_or("no such car")?;
    let was = (telemetry_setting::mcu_ready(), telemetry_setting::offers(), ui.get_clock(), c.borrow().vehicle);
    let faults = faults_setting::fitted();
    let g = ui.global::<GaugesState>();
    let stop = || ui.global::<Focus>().get_main_index();
    c.borrow_mut().vehicle = vehicle::State::default();
    faults_setting::set_fitted(false);
    telemetry_setting::set_mcu(telemetry_setting::Mcu::Silent);
    c.borrow_mut().telemetry_fitted(ui);
    tap(ui, "Home")?;
    let tiles = ui.get_home_tiles().row_count();
    assert!(!ui.get_home_vehicle(), "no entry without such an MCU");
    telemetry_setting::set_offers(car.offers());
    telemetry_setting::set_mcu(telemetry_setting::Mcu::Ready);
    c.borrow_mut().telemetry_fitted(ui);
    assert_eq!((ui.get_home_vehicle(), ui.get_home_tiles().row_count()), (true, tiles + 1));
    assert!(telemetry_setting::nodes().is_empty(), "nothing of it to set");
    // Its wheel's buttons have a row each, by name, once the MCU knows them.
    let row = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.node).ok_or(label.to_string());
    telemetry_setting::set_holds(Holds::Wheel);
    c.borrow_mut().telemetry_fitted(ui);
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    for label in ["Car", "Wheel buttons"] {
        let node = row(label)?;
        c.borrow_mut().open_touch(ui, node);
    }
    let labels: Vec<_> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    assert_eq!(labels, ["Programmable button", "Accept call", "End call", "Original radio"]);
    capture("named-buttons")?;
    telemetry_setting::set_holds(Holds::None);
    c.borrow_mut().home(ui);
    c.borrow_mut().telemetry_fitted(ui);
    turn_to(ui, HomeTile::Vehicle)?;
    capture("gauges-only-home")?;
    tap(ui, "Enter")?;
    assert_eq!((ui.global::<DrivesState>().get_page(), stop(), g.get_pages()), (DrivesPage::Gauges, 1, 3));
    assert_eq!((g.get_main().number.as_str(), g.get_note().as_str()), ("--", "No car data"));
    let now = std::time::Instant::now();
    let mut later = now;
    let mut hear = |id: u32, d: [u8; 8]| {
        later += GAUGES_STEP;
        let line = json!({"signal": "can", "bus": 0, "id": id, "age": 0, "d": d});
        let message = cardata::Message::read(&line, now).flatten().expect("a message");
        car.hear(&message, now);
        c.borrow_mut().vehicle_hears(ui, car.readings(), timers::Board::default(), car.clock(), later)
    };
    let engine = |oil: u8| [0, 0x80, 113, 128, 0, oil + 60, 85, 40];
    assert!(hear(0x311, engine(95)) && !hear(0x311, engine(95)), "a frame for news only");
    assert!(hear(0x211, [0xbc, 0x10, 0x53, 0, 180, 0, 0xa0, 0]));
    for (id, d) in [(0x300, [0, 0, 0, 0, 0, 0, 142, 0]), (0x240, [0, 0, 96, 113, 0, 0, 0, 0]), (0x66d, [0x41, 0x44, 6, 0, 0x18, 0x0a, 0xd0, 4])] {
        assert!(!hear(id, d), "no frame for what is on another page");
    }
    assert!(hear(0x301, [0x96, 3, 0, 0, 13, 58, 4, 0]) && ui.get_clock() == "13:58", "the car's time");
    let numbers = || g.get_values().iter().map(|v| v.number.to_string()).collect::<Vec<_>>();
    assert_eq!((g.get_main().number.as_str(), numbers()), ("95", vec!["3.4".into(), "87".into(), "D3".into()]));
    capture("gauges-only-oil")?;
    assert!(hear(0x311, engine(125)) && g.get_note() == "Oil is hot");
    capture("gauges-only-hot")?;
    tap(ui, "Down")?;
    assert_eq!((stop(), g.get_main().number.as_str(), numbers()), (2, "3.4", vec!["125".into(), "1071".into(), "14.2".into()]));
    capture("gauges-only-pressure")?;
    tap(ui, "Down")?;
    assert_eq!((stop(), g.get_main().number.as_str(), numbers()), (3, "48", vec!["10.9".into(), "6.5".into(), "32".into()]));
    assert_eq!(g.get_share(), 48.0 / 67.0);
    capture("gauges-only-fuel")?;
    tap(ui, "Up")?;
    tap(ui, "Escape")?;
    assert_eq!(ui.get_page(), Page::Home, "no list with one row on the way");
    assert!(!hear(0x311, engine(95)), "nothing to draw on Home");
    c.borrow_mut().open_tile(ui, HomeTile::Vehicle);
    assert_eq!((stop(), g.get_values().row_data(0).map(|v| v.number)), (2, Some("95".into())), "the page it was left with, and what came meanwhile");
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home, "a push leads on");
    // As before for the checks after this one.
    telemetry_setting::set_offers(was.1);
    telemetry_setting::set_mcu(if was.0 { telemetry_setting::Mcu::Ready } else { telemetry_setting::Mcu::Silent });
    faults_setting::set_fitted(faults);
    c.borrow_mut().vehicle = was.3;
    c.borrow_mut().telemetry_fitted(ui);
    ui.set_clock(was.2);
    tap(ui, "Home")?;
    Ok(())
}

/// A car without a touch panel (CIC): touch lines do nothing, a resting finger opens no
/// calibration and Settings > System has no page for it.
/// The drive recorder (drives_ui.rs): Home's entry, the live view, the three other pages with the
/// knob and a finger, by day too, and the deletion. From Home and back there.
pub(crate) fn drives_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("openp2000-drives-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let state = || ui.global::<DrivesState>();
    let stop = || ui.global::<Focus>().get_main_index();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let turn = |key: &str, count: usize| (0..count).try_for_each(|_| tap(ui, key));
    let to = |label: &str| -> Result<(), Box<dyn std::error::Error>> {
        let row = index_of(label).ok_or_else(|| format!("no row {label}"))? as i32 + 1;
        turn("Down", (row - stop()).max(0) as usize)?;
        turn("Up", (stop() - row).max(0) as usize)?;
        Ok(())
    };
    let open = |label: &str| -> Result<(), Box<dyn std::error::Error>> { to(label).and_then(|()| Ok(tap(ui, "Enter")?)) };
    let was_ready = telemetry_setting::mcu_ready();
    telemetry_setting::set_mcu(telemetry_setting::Mcu::Ready);
    c.borrow_mut().telemetry_fitted(ui);
    let live = || ui.global::<LiveState>();
    let (compact, wide) = (ui.global::<Ui>().get_compact(), ui.global::<Ui>().get_wide());
    let l = ui.global::<DrivesLayout>();
    let (left, across, seen) = (ui.global::<Ui>().get_margin(), l.get_plot_w(), l.get_seen());
    let dark = ui.global::<Theme>().get_dark();
    ui.global::<Theme>().set_dark(true);
    // Record: the live view, and nothing is recorded by that.
    c.borrow_mut().drives = drives::sample(&dir.join("live"))?;
    c.borrow_mut().drives.forget();
    turn_to(ui, HomeTile::Vehicle)?;
    capture("home-vehicle-drives")?;
    if ui.global::<Ui>().get_gauges_beside() {
        // The gauges' room: the car and the bar keep out of it.
        ui.set_home_gauges(telemetry_setting::WIDTH as f32);
        capture("home-gauges-room")?;
        ui.set_home_gauges(0.0);
    }
    tap(ui, "Enter")?;
    capture("vehicle-drives")?;
    let rows: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).filter(|l| l != "Fault codes").collect();
    let gauges = drives_setting::gauges_page();
    assert_eq!(gauges, !ui.global::<Ui>().get_gauges_beside());
    assert_eq!(rows[usize::from(gauges)..][..4], ["Record", "Timers", "Drives", "Delete all drives"]);
    if gauges {
        // A page of each, the knob's stops; a push leads on, here to Home, and the page is kept.
        let g = || ui.global::<GaugesState>();
        let pages = if wide { 2 } else { 3 };
        open("Gauges")?;
        assert_eq!((state().get_page(), stop(), g().get_pages(), g().get_note().as_str()), (DrivesPage::Gauges, 1, pages as i32, "No car data"));
        let now = std::time::Instant::now();
        assert!(c.borrow_mut().vehicle_hears(ui, drives::pretended(now), timers::Board::default(), None, now));
        for page in 0..pages {
            assert_eq!((stop(), g().get_page()), (page as i32 + 1, page as i32));
            assert!(!c.borrow_mut().gauges_live(ui, std::time::Instant::now() + GAUGES_STEP * (page as u32 + 1)), "no frame without news");
            assert_eq!(g().get_note(), "");
            capture(&format!("gauges-{page}"))?;
            turn("Down", 1)?;
        }
        assert_eq!(stop(), pages as i32, "the last one");
        ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
        capture("gauges-day")?;
        ui.global::<Theme>().set_dark(true);
        tap(ui, "Enter")?;
        assert_eq!(ui.get_page(), Page::Home);
        // The wheel's buttons, from anywhere: through all of them and on.
        for page in 0..pages {
            c.borrow_mut().turn_gauges(ui, true);
            assert_eq!((state().get_page(), stop()), (DrivesPage::Gauges, page as i32 + 1));
        }
        c.borrow_mut().turn_gauges(ui, true);
        assert_eq!(ui.get_page(), Page::Home);
        c.borrow_mut().turn_gauges(ui, false);
        assert_eq!(stop(), pages as i32, "backwards begins with the last");
        touch_at(ui, ui.global::<Ui>().get_rail() + left + 30.0, ui.global::<Ui>().get_height() * 0.5);
        assert_eq!(stop(), 1, "a tap goes round");
        tap(ui, "Escape")?;
        assert_eq!(title(), "Vehicle");
    }
    open("Record")?;
    assert_eq!((state().get_page(), stop(), live().get_recording(), live().get_talks()), (DrivesPage::Live, 1, false, false));
    capture("live-no-data")?;
    let step = || {
        let now = std::time::Instant::now();
        (0..10).for_each(|_| assert!(c.borrow_mut().drives_live(ui, now)));
    };
    let rehearse = |seconds| drives::rehearse(&mut c.borrow_mut().drives, seconds, std::time::Instant::now());
    c.borrow_mut().drives_follow(ui);
    rehearse(5);
    step();
    assert_eq!((live().get_talks(), live().get_places().as_str(), c.borrow_mut().drives.drives().len()), (true, if compact { "GPS: 2/s" } else { "GPS: 2 per second" }, 0));
    capture("live-ready")?;
    turn("Up", 1)?;
    assert_eq!((stop(), state().get_at()), (0, -1), "the way back");
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert!(live().get_recording() && drives_setting::recording());
    rehearse(125);
    step();
    assert_eq!((live().get_speed().as_str(), live().get_laps().row_count(), live().get_offers().row_count()), ("144", 3, 0));
    capture("live-recording")?;
    ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
    capture("live-recording-day")?;
    ui.global::<Theme>().set_dark(true);
    // A push asks; the way back from that is to go on.
    tap(ui, "Enter")?;
    assert_eq!((live().get_offers().row_count(), stop(), c.borrow().target_count(ui)), (3, 1, 4));
    capture("live-offers")?;
    tap(ui, "Escape")?;
    assert_eq!((live().get_offers().row_count(), state().get_page()), (0, DrivesPage::Live));
    // A turn leaves, and it goes on; Vehicle leads straight back.
    turn("Down", 1)?;
    if compact && !wide {
        assert!(live().get_second() && ui.get_page() == Page::Settings, "the other half first");
        capture("live-second")?;
        turn("Down", 1)?;
    }
    assert_eq!((ui.get_page(), ui.get_home_recording()), (Page::Home, true));
    capture("home-recording")?;
    turn_to(ui, HomeTile::Vehicle)?;
    tap(ui, "Enter")?;
    assert_eq!((state().get_page(), live().get_recording()), (DrivesPage::Live, true));
    tap(ui, "Escape")?;
    assert_eq!((title().as_str(), drives_setting::recording()), ("Vehicle", true));
    open("Record")?;
    tap(ui, "Enter")?;
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert_eq!((state().get_page(), drives_setting::recording(), stop()), (DrivesPage::Drive, false, 1));
    assert!(state().get_note().contains("2 laps, best 0:5"), "{}", state().get_note());
    capture("live-saved")?;
    tap(ui, "Escape")?;
    assert_eq!((title().as_str(), ui.get_home_recording()), ("Vehicle", false));
    // A finger has a button each for a lap and the end, where the car has a touch panel.
    open("Record")?;
    tap(ui, "Enter")?;
    rehearse(125);
    step();
    assert_eq!(live().get_touch(), car::current().touch());
    c.borrow_mut().live_touch(ui, Some(drives_ui::Offer::Lap));
    assert!(drives_setting::recording() && live().get_offers().row_count() == 0);
    c.borrow_mut().live_touch(ui, Some(drives_ui::Offer::Stop));
    assert_eq!((state().get_page(), drives_setting::recording(), stop()), (DrivesPage::Drive, false, 1));
    tap(ui, "Escape")?;
    tap(ui, "Home")?;
    ui.global::<Theme>().set_dark(dark);
    // None at all.
    c.borrow_mut().drives = drives::sample(&dir.join("none"))?;
    c.borrow_mut().drives.forget();
    turn_to(ui, HomeTile::Vehicle)?;
    tap(ui, "Enter")?;
    open("Drives")?;
    assert_eq!((state().get_empty(), stop(), c.borrow().target_count(ui)), (true, 0, 1));
    ui.global::<Theme>().set_dark(true);
    capture("drives-empty")?;
    tap(ui, "Enter")?;
    assert_eq!(title(), "Vehicle", "the chevron leads back");
    open("Timers")?;
    assert_eq!((state().get_empty(), stop()), (true, 1));
    tap(ui, "Escape")?;
    // Eight, the newest first; two of them with their logs.
    c.borrow_mut().drives = drives::sample(&dir.join("some"))?;
    let name = || state().get_name().to_string();
    open("Drives")?;
    assert_eq!((stop(), state().get_rows().row_count() as i32), (1, seen));
    assert!(!wide || (name() == "Today, 17:58" && state().get_plotted()));
    capture("drives")?;
    turn("Down", 5)?;
    assert_eq!(state().get_at(), 5.min(seen - 1));
    assert!(!wide || (name() == "Fri 25 Dec, 11:40" && !state().get_plotted()));
    turn("Down", 4)?;
    assert_eq!((stop(), state().get_at()), (8, seen - 1), "the list ends, and scrolls by a row");
    assert!(!wide || name() == "Drive 9");
    capture("drives-last")?;
    turn("Up", 4)?;
    assert_eq!((stop(), state().get_at()), (4, 3 - (8 - seen)));
    turn("Up", 4)?;
    assert_eq!((stop(), state().get_at()), (0, -1), "the way back");
    capture("drives-back")?;
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert_eq!((state().get_page(), state().get_title().as_str(), stop()), (DrivesPage::Drive, "Today, 17:58", 1));
    turn("Down", 55)?;
    assert!((state().get_cursor_x() - (left + across * 55.0 / 99.0)).abs() < 1.0);
    capture("one-drive")?;
    turn("Down", 2)?;
    assert_eq!(state().get_reading(), "--", "the hole in this drive");
    turn("Down", 60)?;
    assert!((state().get_cursor_x() - left - across).abs() < 0.1 && state().get_reading_left(), "the end");
    capture("one-drive-end")?;
    // (the CIC look: the page is right of its rail)
    let rail = ui.global::<Ui>().get_rail();
    touch_at(ui, rail + 200.0, l.get_plot_y() + 20.0);
    assert!((state().get_cursor_x() - 200.0).abs() <= 7.0);
    ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
    capture("one-drive-day")?;
    tap(ui, "Escape")?;
    assert_eq!((state().get_page(), stop()), (DrivesPage::Drives, 1));
    capture("drives-day")?;
    ui.global::<Theme>().set_dark(true);
    // A finger, on one with nothing but its summary.
    touch_at(ui, rail + 200.0, l.get_list_y() + l.get_row_h() * 3.5);
    assert_eq!((state().get_page(), state().get_plotted(), stop(), c.borrow().target_count(ui)), (DrivesPage::Drive, false, 0, 1));
    capture("one-drive-summary")?;
    touch_at(ui, rail + 60.0, 18.0);
    assert_eq!((state().get_page(), stop()), (DrivesPage::Drives, 4));
    capture("drives-summary")?;
    tap(ui, "Escape")?;
    open("Timers")?;
    assert_eq!((state().get_page(), stop(), state().get_best().as_str(), state().get_runs().row_count()), (DrivesPage::Timers, 1, "4.5", 5));
    capture("timers")?;
    tap(ui, "Enter")?;
    if wide {
        assert_eq!((state().get_page(), stop()), (DrivesPage::Timers, 1), "nothing to open");
    } else {
        assert_eq!((state().get_page(), stop()), (DrivesPage::Timer, 0));
        capture("one-timer")?;
        tap(ui, "Escape")?;
        assert_eq!((state().get_page(), stop()), (DrivesPage::Timers, 1));
    }
    ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
    capture("timers-day")?;
    ui.global::<Theme>().set_dark(true);
    turn("Down", 1)?;
    assert_eq!(state().get_best(), "11.8");
    capture("timers-two-digits")?;
    turn("Down", 1)?;
    assert!(state().get_empty());
    capture("timers-empty")?;
    ui.global::<Theme>().set_dark(dark);
    // Deleting: a page that asks, Cancel first.
    tap(ui, "Escape")?;
    open("Delete all drives")?;
    assert_eq!(title(), "Delete all drives?");
    capture("drives-delete")?;
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert_eq!((title().as_str(), c.borrow_mut().drives.drives().len()), ("Vehicle", 8), "Cancel");
    open("Delete all drives")?;
    turn("Down", 2)?;
    tap(ui, "Enter")?;
    assert_eq!((title().as_str(), c.borrow_mut().drives.drives().len()), ("Vehicle", 0));
    assert!(!dir.join("some/drives.dat").exists() && std::fs::read_dir(dir.join("some/drives"))?.next().is_none());
    if !was_ready {
        telemetry_setting::set_mcu(telemetry_setting::Mcu::Silent);
    }
    c.borrow_mut().telemetry_fitted(ui);
    tap(ui, "Home")?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
