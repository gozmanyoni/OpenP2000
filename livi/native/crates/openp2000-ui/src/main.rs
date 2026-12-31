// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Native OpenP2000 software framebuffer, using the existing Slint screens.
//! No phone, vehicle, network, or audio services are started by this binary.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use livi_ui_model::i18n::Strings;
use livi_ui_model::keys::{Context, Focused, Outcome, Zone, decide};
use livi_ui_model::settings::profile::{self, Profile};
use livi_core_proto::car::{self, Car};
use livi_core_proto::input::{Input, Phase, Point};
use livi_core_proto::message::{Action, MediaControl};
use livi_core_proto::state::Screen as CoreScreen;
use livi_ui_model::settings::{
    camera_format, camera_view, car_picture, car_picture::Picture, drives as drives_setting, dsp_eq, faults as faults_setting, first_setup, mic_boost, overall_volume, picture, raw_schema, reverse_volume, schema, ssh_access, telemetry as telemetry_setting, touch_panel, tyres, web_setting, wifi_country,
};
use livi_ui_model::settings::buttons::{self, Act, Holds};
use livi_ui_model::settings::view::{
    Change, Local, Presence, Row, RowKind as ModelRowKind, Screen, Settings,
};
use serde_json::{Value, json};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Key, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, VecModel};

slint::include_modules!();

mod checks;
mod controller;
mod display;
mod features;
mod navigation;
mod run;
#[cfg(test)]
mod run_tests;
mod services;

use openp2000_cars::{decoder as cardata, porsche::can as porsche, profile as car_profile};
use display::{artwork, notice, picture_mark, spinner, touch};
use services::{clock, core_link, core_state, frame_log, night, night_wire, mcu, trace};
use features::media::{bind as media_ui, checks as media_checks, demo as media_demo, menu as media};
use features::phone::{connecting, pairing, phones};
use features::reverse::{camera_bar, view as reverse};
use features::setup::{calibrate, flow as setup};
use features::vehicle::{drives, drives_bind as drives_ui, faults, gauges as telemetry, laps, timers, wheel};

use checks::*;
use controller::*;
use display::{art::*, banner::*, frame::*, framebuffer::*, input::*};
use features::{phone::control::*, reverse::control::*, settings::control::*, setup::control::*, vehicle::control::*};
use navigation::*;
use run::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut width = 1280;
    let mut height = 480;
    let mut output = PathBuf::from("/tmp/openp2000-ui");
    let mut interactive = false;
    let mut checking = false;
    let mut partial = false;
    let mut framebuffer = None;
    let mut bake = None;
    let mut with_core = false;
    let mut raw_framebuffer = None;
    let mut core_wait = core_link::CORE_WAIT;
    let mut keep_black = false;
    let mut full_repaint = false;
    let mut headlight_night = true;
    let mut reverse_cfg = reverse::Config::default();
    let mut reverse_camera: Option<PathBuf> = None;
    let mut touch_matrix = None;
    let mut exit_with_input = false;
    trace::init(
        std::env::var_os("OPENP2000_STARTUP_TRACE").is_some()
            || std::env::args().any(|a| a == "--startup-trace"),
    );
    frame_log::init(std::env::var_os("OPENP2000_FRAME_LOG").is_some());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--width" => width = args.next().ok_or("--width needs value")?.parse()?,
            "--height" => height = args.next().ok_or("--height needs value")?.parse()?,
            "--output" => output = args.next().ok_or("--output needs directory")?.into(),
            "--framebuffer" => {
                framebuffer = Some(PathBuf::from(
                    args.next().ok_or("--framebuffer needs device path")?,
                ))
            }
            "--interactive" => interactive = true,
            // The real display's interactive repaint path (persistent buffer,
            // changed regions only, no frame dumps) without a device, so that
            // render cost can be measured off the unit.
            "--partial-repaint" => partial = true,
            "--check" => checking = true,
            // Be a client of the running livi-core (its socket comes from
            // LIVI_CORE_SOCKET or XDG_RUNTIME_DIR): follow which side has the
            // screen, ask for the projection or the UI, and pass the phone
            // its keys. stdin carries the MCU listener's key lines.
            "--core" => with_core = true,
            // `--core` start-up: how long the display is left untouched while
            // core has not yet said which side is in front (0: do not wait).
            "--core-wait" => {
                let ms = args.next().ok_or("--core-wait needs milliseconds")?;
                core_wait = Duration::from_millis(ms.parse()?)
            }
            // `--core`: the listener's headlight signal is passed to core as
            // nightMode (lights on = night) unless this is given.
            "--no-headlight-night" => headlight_night = false,
            // Reverse view (`openp2000/reverse.rs`); the defaults are the
            // unproven assumptions, each flipped by one of these.
            // The MCU steering side that means left (default 0).
            "--steering-left-side" => {
                reverse_cfg.left_side = match args.next().as_deref() {
                    Some("0") => 0,
                    Some("1") => 1,
                    _ => return Err("--steering-left-side needs 0 or 1".into()),
                }
            }
            // Draw the car's parking sensors also where the car's profile has none
            // (PCM 3.0: its MCU reads none and its radar lines are ignored).
            "--parking-sensors" => reverse_cfg.sensors = true,
            // The car's profile (`livi_core_proto::car`) in place of the unit's.
            "--car" => {
                let name = args.next().ok_or("--car needs a name")?;
                car::choose(Car::parse(&name).ok_or("--car needs cic or pcm30")?);
            }
            // The first four radar bytes are the front zones (the default,
            // seen on the unit); --radar-rear-first for the other way.
            "--radar-front-first" => reverse_cfg.radar.front_first = true,
            "--radar-rear-first" => reverse_cfg.radar.front_first = false,
            // The zone position of each byte of a group (0 outer-left,
            // 1 inner-left, 2 inner-right, 3 outer-right; default 0,1,3,2).
            "--radar-order" => {
                let text = args.next().ok_or("--radar-order needs four positions")?;
                reverse_cfg.radar.order = reverse::parse_order(&text)
                    .ok_or("--radar-order needs four distinct positions 0..3, e.g. 0,1,3,2")?;
            }
            // A larger radar value is closer (default smaller).
            "--radar-larger-closer" => reverse_cfg.radar.smaller_is_closer = false,
            // The far end of the radar scale (default 6: 2 red, 6+ green).
            "--radar-max" => {
                let max: u8 = args.next().ok_or("--radar-max needs a value")?.parse()?;
                reverse_cfg.radar.max = max.max(1);
            }
            // Centimetres per radar step for the obstacles drawn on the
            // ground (default 25).
            "--radar-step-cm" => {
                let cm: u8 = args.next().ok_or("--radar-step-cm needs a value")?.parse()?;
                reverse_cfg.radar.step_cm = cm.max(1);
            }
            // Touch: raw fractions to screen fractions (`openp2000/touch.rs`;
            // default: as they are) as long as no calibration is saved.
            "--touch-matrix" => {
                let text = args.next().ok_or("--touch-matrix needs a,b,c,d,e,f")?;
                touch_matrix = Some(
                    touch_panel::parse_matrix(&text)
                        .ok_or("--touch-matrix needs six numbers, e.g. 1,0,0,0,1,0")?,
                );
            }
            // Leave the camera area transparent (a camera on the video layer
            // under the UI); default opaque black.
            "--reverse-see-through" => reverse_cfg.see_through = true,
            // `--core`: the camera driver's "showing" file; while reversing
            // the camera area is see-through only while it reads 1.
            "--reverse-camera" => {
                reverse_camera = Some(PathBuf::from(
                    args.next().ok_or("--reverse-camera needs a file")?,
                ))
            }
            // `--core`: write near-black pixels as they are; by default they
            // are kept off the UI layer's black colour key (`KEY_FLOOR`).
            "--keep-black" => keep_black = true,
            // `--core`: end when stdin closes, for a program that starts this
            // one (the desktop window). The unit's UI runs on without keys.
            "--exit-with-input" => exit_with_input = true,
            // Tests: draw every frame as a whole, as the reference for what
            // the partial repaint of the same input must leave on the display.
            "--full-repaint" => full_repaint = true,
            // Tests: a plain file standing for a 32-bit BGRA framebuffer of
            // the window's size, written exactly as the device would be.
            "--raw-framebuffer" => {
                raw_framebuffer = Some(PathBuf::from(
                    args.next().ok_or("--raw-framebuffer needs a file")?,
                ))
            }
            // Build-time tool: write the home artwork as ready pixels and exit.
            "--bake-art" => {
                bake = Some(PathBuf::from(args.next().ok_or("--bake-art needs a directory")?))
            }
            // Print monotonic start-up phase timestamps to stderr
            // (also enabled by the environment variable OPENP2000_STARTUP_TRACE).
            "--startup-trace" => {}
            "--help" => {
                println!(
                    "openp2000-ui --width 1280 --height 480 --output DIR [--check] [--interactive [--partial-repaint]] [--core [--core-wait MS] [--keep-black] [--no-headlight-night] [--exit-with-input]] [--steering-left-side 0|1] [--radar-front-first|--radar-rear-first] [--radar-order A,B,C,D] [--radar-larger-closer] [--radar-max N] [--radar-step-cm N] [--car cic|pcm30] [--parking-sensors] [--reverse-see-through] [--reverse-camera FILE] [--touch-matrix A,B,C,D,E,F] [--framebuffer /dev/fb0 | --raw-framebuffer FILE] [--startup-trace] | --bake-art DIR\nstdin JSON: {{\"key\":\"Right\",\"pressed\":true}}, {{\"snapshot\":\"home\"}}, {{\"advance_ms\":160}}, {{\"action\":\"home\"}}, {{\"action\":\"quit\"}}, {{\"signal\":\"reverse\",\"on\":true}}, {{\"signal\":\"steering\",\"side\":0,\"step\":10}}, {{\"signal\":\"radar\",\"d\":[0,0,0,0,6,6,0,0]}}, {{\"signal\":\"touch\",\"pressed\":true,\"x\":32512,\"y\":32512}}, {{\"signal\":\"touch\",\"pressed\":false}}"
                );
                return Ok(());
            }
            _ => return Err(format!("unknown argument {arg}").into()),
        }
    }
    if width < 320 || height < 200 || width > 1920 || height > 1200 {
        return Err("dimensions outside supported320x200 through1920x1200".into());
    }
    reverse_cfg.sensors |= car::current().parking_sensors();
    trace::mark("args parsed");
    prefetch_baked_art();
    std::fs::create_dir_all(&output)?;
    // Connect to core before the UI is built, so that its state is usually
    // there when the first frame is; until then nothing is written (`Hold`).
    let link = if with_core {
        let (tx, rx) = std::sync::mpsc::channel();
        core_link::connect(livi_core_client::socket_path(), tx.clone())?;
        if let Ok(mut wake) = WAKE.lock() {
            *wake = Some(tx.clone());
        }
        Some((tx, rx))
    } else {
        None
    };
    let hold = core_link::Hold::new(
        std::time::Instant::now(),
        if with_core { core_wait } else { Duration::ZERO },
    );
    HOLD.with(|h| h.set(hold.held()));
    let fast = (interactive || with_core)
        && (framebuffer.is_some() || raw_framebuffer.is_some() || partial)
        && !full_repaint;
    OVER_VIDEO.with(|o| o.set(with_core && !keep_black));
    DUMP_FRAMES.with(|dump| dump.set(!fast && !full_repaint));
    FAST.with(|f| f.set(fast));
    if let Some(path) = framebuffer {
        FRAMEBUFFER.with(|fb| -> Result<(), Box<dyn std::error::Error>> {
            *fb.borrow_mut() = Some(LinuxFramebuffer::open(&path, width, height)?);
            Ok(())
        })?;
        trace::mark("framebuffer opened");
        // (the driver starts with the device tree's colours)
        show_picture(picture::current());
    } else if let Some(path) = raw_framebuffer {
        FRAMEBUFFER.with(|fb| -> std::io::Result<()> {
            *fb.borrow_mut() = Some(LinuxFramebuffer::raw(&path, width, height)?);
            Ok(())
        })?;
    }
    // On the real display, repaint only what changed since the last frame; the
    // diagnostic modes keep whole-frame repaints and whole-frame fingerprints.
    let window = MinimalSoftwareWindow::new(if fast {
        RepaintBufferType::ReusedBuffer
    } else {
        RepaintBufferType::NewBuffer
    });
    slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone())))?;
    trace::mark("platform and window created");
    let ui = AppWindow::new()?;
    trace::mark("AppWindow::new");
    let theme = ui.global::<Theme>();
    // Deterministic captures compare final states, independent of input timing.
    theme.set_motion(!checking && std::env::var("OPENP2000_MOTION").as_deref() != Ok("0"));
    if let Ok(value) = std::env::var("OPENP2000_ACCENT") {
        if let Some(color) = accent(&value) {
            theme.set_primary_override(color);
            theme.set_highlight_override(color);
        } else {
            eprintln!("OPENP2000_ACCENT expects amber, ice, red, white or RRGGBB");
        }
    }
    window.set_size(PhysicalSize::new(width, height));
    // Known before the window's own handlers run: the small panel has layouts,
    // tiles and colours of its own.
    let size = ui.global::<Ui>();
    size.set_width(width as f32);
    size.set_height(height as f32);
    // A car's touch panel is read by the MCU and wants a calibration.
    touch_panel::set_available(car::current().touch());
    // Where the gauges have no place beside the phone they are a page of Vehicle.
    drives_setting::set_gauges_page(!size.get_gauges_beside());
    // The look is the car's, whatever the size.
    let style = car_profile::current().style;
    let colour = |[r, g, b]: [u8; 3]| slint::Color::from_rgb_u8(r, g, b);
    if style.flat {
        theme.set_flat(true);
        set_font(&ui);
    }
    if let Some(background) = style.background {
        theme.set_background_override(colour(background));
    }
    if let Some(accent) = style.accent.map(colour).filter(|_| theme.get_primary_override().alpha() == 0) {
        theme.set_primary_override(accent);
        theme.set_highlight_override(accent);
    }
    {
        set_logos(&ui);
        // Those of these icons that Home shows; the others: `set_late_icons`.
        let icons = ui.global::<Icons>();
        icons.set_settings(icon("SettingsOutlined"));
        icons.set_phone(icon("SmartphoneOutlined"));
        icons.set_car(icon("DirectionsCarOutlined"));
        icons.set_link_phone(icon(if icon_bytes("link-phone").is_some() { "link-phone" } else { "SmartphoneOutlined" }));
        icons.set_bluetooth(icon("BluetoothOutlined"));
        icons.set_usb(icon("Usb"));
        icons.set_link_usb(icon(if icon_bytes("link-usb").is_some() { "link-usb" } else { "Usb" }));
        if icon_bytes("bar-music").is_some() {
            icons.set_music(icon("bar-music"));
        }
        if ["bar-carplay", "bar-android-auto"].iter().all(|name| icon_bytes(name).is_some()) {
            let art = ui.global::<Art>();
            art.set_carplay_bar(icon("bar-carplay"));
            art.set_android_auto_bar(icon("bar-android-auto"));
            art.set_bar_lines(true);
        }
    }
    ui.set_product_name("OpenP2000".into());
    ui.set_app("OpenP2000".into());
    // `--core`: the phone's time once it has set it (`clock`), blank before.
    // The other modes keep a fixed time, for repeatable pictures.
    ui.set_clock(if with_core { "" } else { "11:05" }.into());
    ui.set_phone(PhoneState::None);
    ui.set_track_title("No media playing".into());
    ui.set_artist("".into());
    ui.set_playing(false);
    ui.set_can_seek(false);
    // Every page but Home has the back chevron as its first knob stop.
    ui.set_media_can_back(true);
    ui.set_media_art_stop(false);
    ui.set_projection_can_back(true);
    ui.set_stream_width(width as i32);
    ui.set_stream_height(height as i32);
    setup_reverse(&ui, &reverse_cfg);
    let mut reversing = reverse::Reverse::new(reverse_cfg);
    let mut touch = touch::Touch::new(touch_matrix, (width, height));
    trace::mark("window size and plain properties");
    if checking {
        car_setting_test_files(&output)?;
        kept_test_files(&output)?;
        dsp_eq_test_files(&output)?;
        web_setting_test_files(&output)?;
        ssh_access_test_files(&output)?;
        info_test_files(&output)?;
        setup_test_files(&output)?;
        calibration_test_files(&output)?;
    }
    if touch_panel::available() {
        touch.set_matrix(touch_panel::load().matrix());
    }
    let controller = Rc::new(RefCell::new(Controller::new()));
    trace::mark("Controller::new (settings schema)");
    if !checking && Controller::demo_state().is_some() {
        controller.borrow_mut().follow_core_state(&ui);
    }
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.on_platform_key(move |text, down| {
        weak.upgrade()
            .is_some_and(|ui| c.borrow_mut().key(&ui, text.as_str(), down))
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    // Touching a tile: the same route as the knob's push on it.
    ui.on_home_open(move |tile| {
        if let Some(ui) = weak.upgrade()
            && let Some(at) = ui.get_home_tiles().iter().position(|t| t == tile)
        {
            ui.global::<Focus>().set_main_index(at as i32);
            c.borrow_mut().activate(&ui);
        }
    });
    // Touching the header's back chevron: the same way as the Back key
    // (one page up; from the main settings page to Home).
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_back(move || {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().back(&ui);
        }
    });
    // Touching a checkbox (SettingsRow's Switch) toggles it like a push.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_toggle(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().toggle(&ui, i.max(0) as usize);
        }
    });
    // Touching a row that opens a page opens it (Settings > Phones, ...).
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_open(move |node| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().open_touch(&ui, node.max(0) as usize);
        }
    });
    // The drive recorder's pages: the way back, a row, a place along a drive.
    let d = ui.global::<DrivesState>();
    let (weak, c) = (ui.as_weak(), controller.clone());
    d.on_back(move || {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().back(&ui);
        }
    });
    let (weak, c) = (ui.as_weak(), controller.clone());
    d.on_open(move |row| {
        if let Some(ui) = weak.upgrade() {
            let stop = c.borrow().drive_pages.touched(row.max(0) as usize);
            c.borrow_mut().drives_push(&ui, stop);
        }
    });
    let (weak, c) = (ui.as_weak(), controller.clone());
    d.on_move_to(move |x| {
        if let Some(ui) = weak.upgrade() {
            let stop = c.borrow().drive_pages.along(x);
            ui.global::<Focus>().set_main_index(stop as i32);
            c.borrow_mut().drives_moved(&ui);
        }
    });
    let live = |what| {
        let (weak, c) = (ui.as_weak(), controller.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                c.borrow_mut().live_touch(&ui, what);
            }
        }
    };
    let l = ui.global::<LiveState>();
    l.on_lap(live(Some(drives_ui::Offer::Lap)));
    l.on_stop(live(Some(drives_ui::Offer::Stop)));
    l.on_turn_over(live(None));
    // A tap on the gauges: the next page of them, and after the last the first.
    let (weak, c) = (ui.as_weak(), controller.clone());
    ui.global::<GaugesState>().on_next(move || {
        if let Some(ui) = weak.upgrade() {
            let mut c = c.borrow_mut();
            if c.drive_pages.turn_gauges(true).is_none() {
                c.drive_pages.gauges_from(true);
            }
            c.enter_main(&ui);
        }
    });
    // Touching an option of a choice (Tyres, Gear, ...) or a number's minus and plus.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_pick(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().pick_touch(&ui, i.max(0) as usize);
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_number_set(move |value| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().number_touch(&ui, value);
        }
    });
    // Touching a button row with its own change (SSH access) presses it.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_press(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().press(&ui, i.max(0) as usize);
        }
    });
    // Touch on a slider's page (Overall volume).
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_level_moved(move |level| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().slider_touch(&ui, level);
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_level_done(move |level| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().slider_touch(&ui, level);
        }
    });
    // Touch on the Equalizer graph: a band selected, dragged to a value;
    // Preset and Reset to flat open their pages.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_eq_band(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().equalizer_touch(&ui, i.max(0) as usize, None);
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_eq_drag(move |i, y| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().equalizer_touch(&ui, i.max(0) as usize, Some(y));
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_eq_open(move |child| {
        if let Some(ui) = weak.upgrade()
            && ui.global::<SettingsState>().get_kind() == ScreenKind::Equalizer
        {
            c.borrow_mut().open_child(&ui, child.max(0) as usize);
        }
    });
    // Media and CarPlay's page: a touch on the back chevron goes Home, as the Back key.
    let back = |c: Rc<RefCell<Controller>>, weak: slint::Weak<AppWindow>| {
        move || {
            if let Some(ui) = weak.upgrade() {
                c.borrow_mut().back(&ui);
            }
        }
    };
    ui.on_media_back(back(controller.clone(), ui.as_weak()));
    ui.on_projection_back(back(controller.clone(), ui.as_weak()));
    let c = controller.clone();
    ui.on_touch(move |phase, x, y| c.borrow_mut().touch_phone(phase, x, y));
    // Media buttons touched: the same commands as the knob's push on them.
    let media = |c: Rc<RefCell<Controller>>, control: MediaControl| move || c.borrow_mut().media(control);
    ui.on_prev(media(controller.clone(), MediaControl::Prev));
    ui.on_play_pause(media(controller.clone(), MediaControl::PlayPause));
    ui.on_next(media(controller.clone(), MediaControl::Next));
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<CarState>().on_open(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Focus>().set_main_index(ui.get_home_tiles().row_count() as i32);
            c.borrow_mut().activate(&ui);
        }
    });
    let (c, weak) = (controller.clone(), ui.as_weak());
    ui.on_page_chosen(move |page| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().open_page(&ui, page);
        }
    });
    // The first-start setup touched: the buttons and rows, the letters, the
    // back chevron (`Controller::setup_touch`).
    let setup_touch = |c: Rc<RefCell<Controller>>, weak: slint::Weak<AppWindow>, f: fn(i32) -> SetupTouch| {
        move |i: i32| {
            if let Some(ui) = weak.upgrade() {
                c.borrow_mut().setup_touch(&ui, f(i));
            }
        }
    };
    let s = ui.global::<SetupState>();
    s.on_button(setup_touch(controller.clone(), ui.as_weak(), |i| SetupTouch::Stop(i.max(0) as usize)));
    s.on_choose(setup_touch(controller.clone(), ui.as_weak(), |i| SetupTouch::Stop(i.max(0) as usize)));
    s.on_letter(setup_touch(controller.clone(), ui.as_weak(), |i| SetupTouch::Letter(i.max(0) as usize)));
    let back = setup_touch(controller.clone(), ui.as_weak(), |_| SetupTouch::Back);
    s.on_back(move || back(0));
    media_ui::wire(&ui, &controller);
    // A phone's pairing request: its buttons (`Controller::pairing_touch`).
    let (c, weak) = (controller.clone(), ui.as_weak());
    ui.global::<InteractionState>().on_choose(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().pairing_touch(&ui, i.max(0) as usize);
        }
    });
    trace::mark("callbacks");
    controller.borrow_mut().home(&ui);
    if !checking {
        controller.borrow_mut().setup_at_start(&ui);
    }
    // Over the setup: that one wants to be touched too.
    if with_core && touch_panel::due_at_start() {
        controller.borrow_mut().start_calibration(&ui, std::time::Instant::now());
    }
    trace::mark("controller.home");
    ui.show()?;
    trace::mark("show");
    prerender_art(&ui);
    trace::mark("prerender_art total");
    if let Some(dir) = bake {
        return bake_art(&ui, &dir);
    }
    if checking {
        set_late_icons(&ui);
        check(&ui, &window, &controller, &output, width, height)?;
    }
    frame_log::reason("first");
    let status = snapshot(
        &ui,
        &window,
        &controller.borrow(),
        &output,
        width,
        height,
        None,
    )?;
    trace::mark("first snapshot() done");
    println!("{}", json!({"ok":true,"ready":true,"state":status}));
    std::io::stdout().flush()?;
    trace::mark("ready printed");
    if !checking {
        set_late_icons(&ui);
    }
    trace::memory("after first frame");
    if trace::enabled() {
        // Attribution only: a second full render with every cache warm. The
        // difference to the first render is the one-time work inside it
        // (font loading, glyph rasterisation, lazily decoded images).
        window.request_redraw();
        let mut shadow = vec![PremultipliedRgbaColor::default(); width as usize * height as usize];
        let mut painted = 0;
        window.draw_if_needed(|r| {
            r.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
            painted = r.render(&mut shadow, width as usize).iter().map(|(_, s)| s.width * s.height).sum::<u32>();
        });
        trace::mark(&format!("warm full re-render ({painted} px, trace only)"));
    }
    if let Some(link) = link {
        let size = (width, height);
        let night = night::Night::new(headlight_night);
        let with = CoreRun {
            link,
            hold,
            night,
            reverse: reversing,
            camera: reverse::Camera::new(reverse_camera),
            touch,
            exit_with_input,
        };
        return run_with_core(&ui, &window, &controller, &output, size, with);
    }
    if interactive {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let result = (|| -> Result<Value, Box<dyn std::error::Error>> {
                let command: Value = serde_json::from_str(&line)?;
                if command["action"] == "quit" {
                    return Ok(json!({"quit":true}));
                }
                if command["action"] == "home" {
                    controller.borrow_mut().home(&ui);
                }
                if let Some(ms) = command["advance_ms"].as_u64() {
                    advance(ms.min(10_000));
                }
                if let Some(path) = command["replay_frame"].as_str() {
                    let protocol = match command["protocol"].as_str().unwrap_or("CarPlay") {
                        "CarPlay" => "CarPlay",
                        "Android Auto" | "AA" => "Android Auto",
                        _ => return Err("protocol must be CarPlay or Android Auto".into()),
                    };
                    let image = image::open(path)?.into_rgba8();
                    if image.width() == 0
                        || image.height() == 0
                        || image.width() > 1920
                        || image.height() > 1200
                    {
                        return Err("replay image dimensions outside supported limit".into());
                    }
                    let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        image.as_raw(),
                        image.width(),
                        image.height(),
                    );
                    ui.set_simulator_replay_image(slint::Image::from_rgba8(pixels));
                    ui.set_simulator_replay_label(format!("{protocol} · simulator replay").into());
                    ui.set_page(Page::Projection);
                    ui.set_simulator_replay_active(true);
                }
                // The connecting overlay, for screenshots:
                // {"connecting":"iPhone","frame":2}; null hides it; "alpha"
                // (0..1) draws a step of its fade.
                if let Some(obj) = command.get("connecting") {
                    let frame = command["frame"].as_i64().unwrap_or(0) as i32;
                    let alpha = if obj.is_null() {
                        0.0
                    } else {
                        command["alpha"].as_f64().unwrap_or(1.0) as f32
                    };
                    show_connecting(&ui, alpha, obj.as_str().unwrap_or(""), frame);
                }
                if let Some(key) = command["key"].as_str() {
                    dispatch(&ui, key, command["pressed"].as_bool().unwrap_or(true))?;
                }
                if let Some(signal) = touch::signal(&command) {
                    hear_touch(&ui, &controller, &mut touch, signal, reversing.on(), std::time::Instant::now());
                }
                follow_calibration(&ui, &controller, &mut touch, reversing.on(), std::time::Instant::now());
                // The listener's reversing lines, as `--core` takes them;
                // the automatic switch as the settings pages now have it.
                if let Some(signal) = reverse::signal(&command) {
                    reversing.heard(signal);
                }
                reversing.set_auto(reverse_auto(&controller.borrow()));
                apply_reverse(&ui, &mut reversing);
                frame_log::reason("command");
                snapshot(
                    &ui,
                    &window,
                    &controller.borrow(),
                    &output,
                    width,
                    height,
                    command["snapshot"].as_str(),
                )
            })();
            match result {
                Ok(value) => {
                    let quit = value["quit"] == true;
                    println!("{}", json!({"ok":true,"state":value}));
                    std::io::stdout().flush()?;
                    if quit {
                        break;
                    }
                }
                Err(e) => {
                    println!("{}", json!({"ok":false,"error":e.to_string()}));
                    std::io::stdout().flush()?;
                }
            }
        }
    }
    Ok(())
}
