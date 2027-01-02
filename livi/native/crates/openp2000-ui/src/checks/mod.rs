// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The simulator's `--check`: goes through every page and holds it to what it should be.

use crate::*;

mod arc_checks;
mod home_checks;
mod look_checks;
mod media_checks;
mod phone_checks;
mod reverse_checks;
mod settings_checks;
mod setup_checks;
mod sound_checks;
mod vehicle_checks;

pub(crate) use arc_checks::*;
pub(crate) use home_checks::*;
pub(crate) use look_checks::*;
pub(crate) use media_checks::*;
pub(crate) use phone_checks::*;
pub(crate) use reverse_checks::*;
pub(crate) use settings_checks::*;
pub(crate) use setup_checks::*;
pub(crate) use sound_checks::*;
pub(crate) use vehicle_checks::*;

pub(crate) fn tap(ui: &AppWindow, name: &str) -> Result<(), String> {
    dispatch(ui, name, true)?;
    dispatch(ui, name, false)?;
    settle(ui);
    Ok(())
}

/// From the first tile of Home, the knob turned to `tile`.
pub(crate) fn turn_to(ui: &AppWindow, tile: HomeTile) -> Result<(), String> {
    let at = ui.get_home_tiles().iter().position(|t| t == tile).ok_or("no such tile")?;
    for _ in 0..at {
        tap(ui, "Right")?;
    }
    Ok(())
}

/// A finger on the panel at a pixel, down and up.
pub(crate) fn touch_at(ui: &AppWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    ui.window().dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    ui.window().dispatch_event(WindowEvent::PointerExited);
    settle(ui);
}

/// Down `n` times then Enter.
pub(crate) fn down_enter(ui: &AppWindow, n: usize) -> Result<(), String> {
    for _ in 0..n {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")
}

pub(crate) fn check(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    c: &Rc<RefCell<Controller>>,
    out: &Path,
    width: u32,
    height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut checks = Vec::new();
    let mut capture = |name: &str| -> Result<Value, Box<dyn std::error::Error>> {
        let result = snapshot(ui, window, &c.borrow(), out, width, height, Some(name))?;
        checks.push(json!({"scenario":name,"state":result}));
        Ok(result)
    };
    let zone = || ui.global::<Focus>().get_zone();
    let index = || ui.global::<Focus>().get_main_index();
    c.borrow_mut().from_back = true;
    c.borrow_mut().home(ui);
    let first = capture("home")?;
    assert_eq!(ui.get_page(), Page::Home);
    let compact = ui.global::<Ui>().get_compact();
    let tiles: Vec<HomeTile> = ui.get_home_tiles().iter().collect();
    if ui.global::<Theme>().get_style().home_more {
        let mut menu = vec![HomeTile::Phone, HomeTile::Media, HomeTile::Connections];
        menu.extend(ui.get_home_audio().then_some(HomeTile::Audio));
        menu.push(HomeTile::Settings);
        assert_eq!(tiles, menu, "the longer menu");
    } else {
        assert_eq!(tiles, [HomeTile::Phone, HomeTile::Media, HomeTile::Settings], "one bar");
    }
    let last_tile = tiles.len() as i32 - 1;
    assert_eq!(index(), 0, "the first tile has the focus");
    assert_eq!(zone(), FocusZone::Main);
    dispatch(ui, "Right", true)?;
    assert_eq!(index(), 1, "Slint KeyPressed must move native focus");
    dispatch(ui, "Right", false)?;
    assert_eq!(index(), 1, "release must not activate navigation");
    let media_focus = capture("home-media")?;
    assert_ne!(media_focus["frame_fingerprint"], first["frame_fingerprint"]);
    tap(ui, "Right")?;
    assert_eq!(index(), 2);
    for _ in 2..=last_tile {
        tap(ui, "Right")?;
    }
    assert_eq!(index(), last_tile, "no second page: the focus stops at Settings");
    capture("home-settings")?;
    assert_eq!(ui.get_page(), Page::Home);
    for _ in 0..=last_tile + 1 {
        tap(ui, "Left")?;
    }
    assert_eq!(index(), 0);
    tap(ui, "Down")?;
    assert_eq!(index(), 1);
    tap(ui, "Up")?;
    assert_eq!(index(), 0);
    // Back on Home does nothing (no side menu).
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), zone(), index()), (Page::Home, FocusZone::Main, 0));
    assert_eq!(capture("home-back")?["frame_fingerprint"], first["frame_fingerprint"]);
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Settings);
    capture("settings")?;
    profile_checks(ui, c, &mut capture)?;
    toggle_checks(ui, c, &mut capture)?;
    car_setting_checks(ui, c, &mut capture)?;
    // (with one that says what the car does Home has a Vehicle entry: `drives_checks`)
    telemetry_setting::set_mcu(telemetry_setting::Mcu::Silent);
    c.borrow_mut().telemetry_fitted(ui);
    dsp_eq_checks(ui, c, &mut capture)?;
    if Profile::detect().p2000 {
        about_checks(ui, c, &mut capture)?;
    }
    web_setting_checks(ui, c, &mut capture)?;
    ssh_access_checks(ui, c, &mut capture)?;
    tap(ui, "Down")?; // Back is focus stop 0; the first row
    tap(ui, "Enter")?;
    assert!(
        !c.borrow().route.is_empty(),
        "native settings model opens selected route"
    );
    capture("settings-nested")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    settings_back_checks(ui, c, &mut capture, &first)?;
    tap(ui, "Home")?;
    assert_eq!((ui.get_page(), index()), (Page::Home, 0));
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Projection, "the first tile");
    assert_eq!(ui.get_phone(), PhoneState::None);
    capture("projection-disconnected")?;
    // No phone: the back chevron is the one knob stop, and a push on it goes Home.
    assert_eq!((index(), c.borrow().target_count(ui)), (0, 1), "CarPlay's page: Back only");
    tap(ui, "Right")?;
    assert_eq!(index(), 0);
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), index()), (Page::Home, 0), "the chevron leads Home");
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Projection);
    ui.invoke_projection_back();
    assert_eq!(ui.get_page(), Page::Home, "touching the chevron as well");
    tap(ui, "Enter")?;
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), index()), (Page::Home, 0));
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Media, "the Media tile");
    capture("media-disconnected")?;
    media_checks(ui, c, &mut capture)?;
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Media);
    tap(ui, "Home")?;
    dispatch(ui, "Enter", true)?;
    let activations = c.borrow().activations;
    dispatch(ui, "Enter", true)?;
    assert_eq!(
        c.borrow().activations,
        activations,
        "held select cannot repeatedly launch a destination"
    );
    dispatch(ui, "Enter", false)?;
    for _ in 0..10 {
        tap(ui, "Home")?;
        turn_to(ui, HomeTile::Media)?;
        tap(ui, "Enter")?;
        tap(ui, "Escape")?;
    }
    tap(ui, "Home")?;
    let last = capture("home-final")?;
    assert_eq!(
        first["frame_fingerprint"], last["frame_fingerprint"],
        "repeated enter/back leaves no stale image"
    );
    assert_eq!(
        c.borrow().held.len(),
        0,
        "all key press/release pairs balanced"
    );
    // Touch: a tile opens its page by what it is, and the emblem's way
    // back (page-chosen Home) leaves the focus on the first tile.
    ui.invoke_home_open(HomeTile::Settings);
    assert_eq!(ui.get_page(), Page::Settings);
    ui.invoke_page_chosen(Page::Home);
    assert_eq!((ui.get_page(), index()), (Page::Home, 0));
    assert_eq!(capture("home-touch-back")?["frame_fingerprint"], first["frame_fingerprint"]);
    if !car::current().touch() {
        no_touch_checks(ui, c);
    }
    if look_setting::current() == look_setting::Look::Arc {
        arc_checks(ui, c, &mut capture)?;
    }
    phone_name_checks(ui, c, &mut capture)?;
    drives_checks(ui, c, &mut capture)?;
    if compact {
        compact_checks(ui, c, &mut capture)?;
    }
    if car::current().touch() {
        calibration_checks(ui, c, &mut capture)?;
        phone_touch_checks(ui, c)?;
    }
    artwork_checks(ui, c, &mut capture)?;
    pairing_checks(ui, c, &mut capture)?;
    phones_checks(ui, c, &mut capture)?;
    features::media::checks::run(ui, c, &mut capture)?;
    tap(ui, "Home")?;
    no_sensor_checks(ui, &mut capture, &last)?;
    let with_sensors = reverse::Config { sensors: true, ..reverse::Config::default() };
    setup_reverse(ui, &with_sensors);
    reverse_checks(ui, with_sensors, &mut capture, &last)?;
    if !compact {
        camera_view_checks(ui, with_sensors, &mut capture)?;
    }
    setup_reverse(ui, &reverse::Config::default());
    reverse_auto_checks(ui, c, &mut capture, &last)?;
    tap(ui, "Home")?;
    setup_checks(ui, c, &mut capture, &last)?;
    let report = json!({"result":"pass","width":width,"height":height,"input":"real Slint WindowEvent KeyPressed/KeyReleased through FocusScope and native keys::decide","checks":checks,"pressed_events":c.borrow().pressed,"released_events":c.borrow().released,"hardware_decode_qualified":false});
    atomic(
        &out.join("dpad-checks.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!(
        "{}",
        json!({"ok":true,"check":"pass","report":out.join("dpad-checks.json")})
    );
    Ok(())
}
