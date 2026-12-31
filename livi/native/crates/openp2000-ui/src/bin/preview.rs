// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Render the actual Slint UI to a PNG without a display server or vehicle services.
//! Run with: cargo run -p openp2000-ui --features preview --bin openp2000-preview -- home /tmp/openp2000-home.png

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};

slint::include_modules!();

struct PreviewPlatform(Rc<MinimalSoftwareWindow>);

thread_local! {
    static PREVIEW_TIME: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

impl Platform for PreviewPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }

    fn duration_since_start(&self) -> Duration {
        PREVIEW_TIME.with(Cell::get)
    }
}

fn advance(milliseconds: u64) {
    PREVIEW_TIME.with(|clock| clock.set(clock.get() + Duration::from_millis(milliseconds)));
    slint::platform::update_timers_and_animations();
}

fn settle() {
    for _ in 0..60 {
        advance(16);
    }
}

fn icon(name: &str) -> slint::Image {
    slint::Image::load_from_path(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../livi-ui/ui/icons")
            .join(format!("{name}.svg")),
    )
    .unwrap_or_default()
}

fn click(ui: &AppWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

fn render_alpha(
    window: &MinimalSoftwareWindow,
    width: usize,
    height: usize,
) -> Vec<PremultipliedRgbaColor> {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut pixels = vec![PremultipliedRgbaColor::default(); width * height];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width);
    });
    pixels
}

fn save_frame(
    window: &MinimalSoftwareWindow,
    output: impl AsRef<Path>,
    width: u32,
    height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let pixels = render_alpha(window, width as usize, height as usize);
    let bytes: Vec<u8> = pixels
        .iter()
        .flat_map(|p| [p.red, p.green, p.blue, p.alpha])
        .collect();
    image::save_buffer(output, &bytes, width, height, image::ColorType::Rgba8)?;
    Ok(())
}

fn hit(
    ui: &AppWindow,
    action: &RefCell<Option<&'static str>>,
    x: f32,
    y: f32,
) -> Option<&'static str> {
    *action.borrow_mut() = None;
    click(ui, x, y);
    *action.borrow()
}

fn check_target(
    ui: &AppWindow,
    action: &RefCell<Option<&'static str>>,
    expected: &'static str,
    width: u32,
    height: u32,
    minimum: f32,
) -> (f32, f32) {
    let page = ui.get_page();
    let mut found = None;
    // Keep discovery below native chrome: clicking the emblem changes the page.
    let chrome = 62.0 * (width as f32 / 1600.0).min(height as f32 / 600.0).max(0.45);
    let start_y = if page == Page::Settings || matches!(expected, "phone" | "dab") {
        chrome.ceil() as u32 + 2
    } else {
        height / 2
    };
    'rows: for y in (start_y..height).step_by(12) {
        for x in (8..width).step_by(12) {
            if hit(ui, action, x as f32, y as f32) == Some(expected) {
                found = Some((x as f32, y as f32));
                break 'rows;
            }
        }
    }
    assert_eq!(ui.get_page(), page, "target discovery stays on its page");
    let (x, y) = found.unwrap_or_else(|| panic!("missing {expected} target at {width}x{height}"));
    let mut left = x;
    while left > 1.0 && hit(ui, action, left - 1.0, y) == Some(expected) {
        left -= 1.0;
    }
    let mut right = x;
    while right < width as f32 - 1.0 && hit(ui, action, right + 1.0, y) == Some(expected) {
        right += 1.0;
    }
    let center = (left + right) / 2.0;
    let mut top = y;
    while top > 1.0 && hit(ui, action, center, top - 1.0) == Some(expected) {
        top -= 1.0;
    }
    let mut bottom = y;
    while bottom < height as f32 - 1.0 && hit(ui, action, center, bottom + 1.0) == Some(expected) {
        bottom += 1.0;
    }
    assert!(
        right - left + 1.0 >= minimum && bottom - top + 1.0 >= minimum,
        "{expected} touch target is {}x{} at {width}x{height}",
        right - left + 1.0,
        bottom - top + 1.0
    );
    for (x, y) in [
        (left + 2.0, top + 2.0),
        (right - 2.0, top + 2.0),
        (left + 2.0, bottom - 2.0),
        (right - 2.0, bottom - 2.0),
    ] {
        assert_eq!(
            hit(ui, action, x, y),
            Some(expected),
            "{expected} accepts its corners"
        );
    }
    (center, (top + bottom) / 2.0)
}

fn check_media_touch(ui: &AppWindow, window: &MinimalSoftwareWindow) {
    let action = Rc::new(RefCell::new(None));
    let record = action.clone();
    ui.on_prev(move || *record.borrow_mut() = Some("previous"));
    let record = action.clone();
    ui.on_play_pause(move || *record.borrow_mut() = Some("play"));
    let record = action.clone();
    ui.on_next(move || *record.borrow_mut() = Some("next"));
    let record = action.clone();
    let sought = Rc::new(RefCell::new(0.0));
    let seek_record = sought.clone();
    ui.on_seek(move |share| {
        *record.borrow_mut() = Some("seek");
        *seek_record.borrow_mut() = share;
    });
    ui.set_page(Page::Media);
    ui.global::<DabState>().set_receiver(false);
    for (width, height, minimum) in [(1600, 600, 94.0), (800, 300, 54.0), (320, 300, 54.0)] {
        window.set_size(PhysicalSize::new(width, height));
        ui.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(width as f32, height as f32),
        });
        render_alpha(window, width as usize, height as usize);
        for target in ["previous", "play", "next"] {
            check_target(
                ui,
                &action,
                target,
                width,
                height,
                if target == "play" {
                    minimum + 6.0
                } else {
                    minimum
                },
            );
        }
        let x = width as f32 / 2.0;
        let ys: Vec<_> = (height / 2..height)
            .filter(|y| hit(ui, &action, x, *y as f32) == Some("seek"))
            .collect();
        let top = *ys.first().expect("seek band exists");
        let bottom = *ys.last().unwrap();
        assert!(
            bottom - top + 1 >= if width == 1600 { 60 } else { 40 },
            "seek band accepts touches away from the thin visual line"
        );
        assert_eq!(hit(ui, &action, x, (top + 2) as f32), Some("seek"));
        assert!(
            (*sought.borrow() - 0.5).abs() < 0.02,
            "seek retains normalized position"
        );
        ui.set_can_seek(false);
        assert_eq!(
            hit(ui, &action, x, (top + 2) as f32),
            None,
            "disabled seeking stays inactive"
        );
        ui.set_can_seek(true);
    }
    window.set_size(PhysicalSize::new(1600, 600));
    ui.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(1600.0, 600.0),
    });
    ui.global::<DabState>().set_receiver(true);
    let record = action.clone();
    ui.global::<DabState>()
        .on_resume(move || *record.borrow_mut() = Some("dab"));
    let record = action.clone();
    ui.global::<DabState>()
        .on_phone(move || *record.borrow_mut() = Some("phone"));
    let record = action.clone();
    ui.global::<DabState>()
        .on_toggle_favorite(move || *record.borrow_mut() = Some("favorite"));
    render_alpha(window, 1600, 600);
    check_target(ui, &action, "dab", 1600, 600, 60.0);
    ui.global::<DabState>().set_view_dab(true);
    ui.global::<DabState>().set_has_tuned(true);
    render_alpha(window, 1600, 600);
    check_target(ui, &action, "phone", 1600, 600, 60.0);
    for target in ["previous", "play", "next"] {
        check_target(ui, &action, target, 1600, 600, 94.0);
    }
    let (x, y) = check_target(ui, &action, "favorite", 1600, 600, 94.0);
    ui.global::<DabState>().set_has_tuned(false);
    assert_eq!(
        hit(ui, &action, x, y),
        None,
        "favorite requires a tuned station"
    );
    ui.global::<DabState>().set_view_dab(false);
    ui.global::<DabState>().set_receiver(false);
    println!(
        "Passed media touch checks: transport corners at 1600/800/320 widths, full seek band, source tabs, DAB and disabled actions"
    );
}

fn check_settings_touch(ui: &AppWindow, window: &MinimalSoftwareWindow) {
    let action = Rc::new(RefCell::new(None));
    let settings = ui.global::<SettingsState>();
    let record = action.clone();
    settings.on_back(move || *record.borrow_mut() = Some("back"));
    let record = action.clone();
    settings.on_apply(move || *record.borrow_mut() = Some("apply"));
    let record = action.clone();
    settings.on_press(move |_| *record.borrow_mut() = Some("setting-action"));
    let record = action.clone();
    settings.on_tool(move |_, _| *record.borrow_mut() = Some("setting-tool"));
    let record = action.clone();
    settings.on_toggle(move |_| *record.borrow_mut() = Some("setting-toggle"));
    settings.set_kind(ScreenKind::List);
    settings.set_title("Devices".into());
    settings.set_can_back(true);
    settings.set_show_apply(true);
    ui.global::<Focus>().set_zone(FocusZone::None);
    let rows = vec![
        RowData {
            kind: RowKind::Button,
            label: "Mobile device".into(),
            button: "Connect".into(),
            enabled: true,
            ..Default::default()
        },
        RowData {
            kind: RowKind::Info,
            label: "Device actions".into(),
            enabled: true,
            tools: ModelRc::from(Rc::new(VecModel::from(vec![ToolData {
                icon: icon("SettingsOutlined"),
                enabled: true,
                ..Default::default()
            }]))),
            ..Default::default()
        },
        RowData {
            kind: RowKind::Toggle,
            label: "Projection".into(),
            enabled: true,
            ..Default::default()
        },
    ];
    let rows = Rc::new(VecModel::from(rows));
    settings.set_rows(ModelRc::from(rows.clone()));
    ui.set_page(Page::Settings);
    for (width, height, minimum) in [(1600, 600, 62.0), (800, 300, 42.0)] {
        window.set_size(PhysicalSize::new(width, height));
        ui.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(width as f32, height as f32),
        });
        render_alpha(window, width as usize, height as usize);
        for target in [
            "back",
            "apply",
            "setting-action",
            "setting-tool",
            "setting-toggle",
        ] {
            check_target(ui, &action, target, width, height, minimum);
        }
    }
    // Disabled trailing actions must not activate the enclosing row instead.
    let (x, y) = check_target(ui, &action, "setting-tool", 800, 300, 42.0);
    use slint::Model;
    let mut row = rows.row_data(1).unwrap();
    let mut tool = row.tools.row_data(0).unwrap();
    tool.enabled = false;
    row.tools = ModelRc::from(Rc::new(VecModel::from(vec![tool])));
    rows.set_row_data(1, row);
    assert_eq!(hit(ui, &action, x, y), None);
    settings.set_rows(ModelRc::default());
    settings.set_can_back(false);
    settings.set_show_apply(false);
    window.set_size(PhysicalSize::new(1600, 600));
    ui.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(1600.0, 600.0),
    });
    println!(
        "Passed settings touch checks: action/toggle/tool/header corners and disabled actions"
    );
}

fn check_interactions(ui: &AppWindow, window: &MinimalSoftwareWindow) {
    check_media_touch(ui, window);
    check_settings_touch(ui, window);
    ui.set_page(Page::Home);
    let mut pixels = vec![Rgb8Pixel::default(); 1600 * 600];
    let mut render = || {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1600);
        });
    };
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = opened.clone();
    ui.on_home_open(move |tile| record.borrow_mut().push(tile));
    render();
    for y in [183.0, 331.0, 478.0] {
        click(ui, 320.0, y);
    }
    assert_eq!(
        *opened.borrow(),
        vec![HomeTile::Phone, HomeTile::Media, HomeTile::Settings],
        "the three home tiles"
    );
    click(ui, 1530.0, 330.0);
    assert_eq!(opened.borrow().len(), 3, "no paging arrow right of the tiles");
    ui.set_home_media_enabled(false);
    render();
    click(ui, 320.0, 331.0);
    assert_eq!(opened.borrow().len(), 3, "disabled media must not activate");
    ui.set_home_media_enabled(true);

    ui.set_page(Page::Settings);
    render();
    click(ui, 45.0, 30.0);
    assert_eq!(ui.get_page(), Page::Home, "the emblem returns to Home");
    click(ui, 45.0, 30.0);
    render();
    assert_eq!(ui.get_page(), Page::Home, "the emblem on Home opens no menu");
    assert_eq!(ui.global::<Focus>().get_zone(), FocusZone::None);

    let touches = Rc::new(RefCell::new(Vec::new()));
    let record = touches.clone();
    ui.on_touch(move |phase, x, y| record.borrow_mut().push((phase, x, y)));
    ui.set_phone(PhoneState::Streaming);
    ui.set_stream_width(1600);
    ui.set_stream_height(600);
    ui.set_page(Page::Projection);
    render();
    for (x, y) in [(10.0, 10.0), (800.0, 300.0), (1590.0, 590.0)] {
        click(ui, x, y);
        let events = touches.borrow();
        let &(phase, normalized_x, normalized_y) =
            events.last().expect("projection receives touches");
        assert_eq!(phase, TouchPhase::Up);
        assert!(
            (normalized_x - x / 1600.0).abs() < 0.001,
            "projection width includes hidden native navigation"
        );
        assert!(
            (normalized_y - y / 600.0).abs() < 0.001,
            "projection height includes hidden native chrome"
        );
    }
    assert_eq!(
        touches.borrow().len(),
        6,
        "all projection press/release pairs arrive"
    );
    println!(
        "Passed native UI pointer smoke checks: home tile actions, disabled media, emblem, full-screen CarPlay touches"
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let requested_page = args.next().unwrap_or_else(|| "home".into());
    let light = requested_page.ends_with("-light");
    let page = requested_page
        .strip_suffix("-light")
        .unwrap_or(&requested_page);
    let output = args
        .next()
        .unwrap_or_else(|| format!("/tmp/openp2000-{page}.png"));
    let width: u32 = args.next().map_or(Ok(1600), |v| v.parse())?;
    let height: u32 = args.next().map_or(Ok(600), |v| v.parse())?;
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(PreviewPlatform(window.clone())))?;
    let ui = AppWindow::new()?;
    window.set_size(PhysicalSize::new(width, height));
    ui.set_clock("10:08".into());
    ui.set_calendar_day("31".into());
    ui.set_calendar_month("October".into());
    ui.set_calendar_year("2026".into());
    ui.set_track_title("Midnight City".into());
    ui.set_artist("M83".into());
    ui.set_album("Hurry Up, We're Dreaming".into());
    ui.set_app("Music".into());
    ui.set_playing(true);
    ui.set_total_ms(243_000.0);
    ui.set_elapsed_ms(61_000.0);
    ui.set_progress(61.0 / 243.0);
    ui.set_can_seek(true);
    ui.set_phone(PhoneState::Connected);
    ui.set_projection_icon(icon("CropPortraitOutlined"));
    ui.set_tabs(ModelRc::from(Rc::new(VecModel::from(vec![
        TabData {
            page: Page::Home,
            icon: icon("HomeOutlined"),
        },
        TabData {
            page: Page::Projection,
            icon: icon("CropPortraitOutlined"),
        },
        TabData {
            page: Page::Media,
            icon: icon("PlayCircleOutlined"),
        },
        TabData {
            page: Page::Dashboard,
            icon: icon("SpeedOutlined"),
        },
        TabData {
            page: Page::Settings,
            icon: icon("SettingsOutlined"),
        },
    ]))));
    ui.global::<Theme>().set_dark(!light);
    ui.set_page(match page {
        "home" | "check" => Page::Home,
        "media" | "dab" => Page::Media,
        "settings" => Page::Settings,
        "projection" => Page::Projection,
        "dashboard" | "telemetry" => Page::Dashboard,
        "camera" => Page::Camera,
        _ => return Err(format!("unknown preview page: {page}").into()),
    });
    if page == "dab" {
        let dab = ui.global::<DabState>();
        dab.set_receiver(true);
        dab.set_view_dab(true);
        dab.set_has_tuned(true);
        dab.set_playing(true);
        dab.set_title("BBC Radio 6 Music".into());
        dab.set_text("Music beyond the mainstream".into());
        dab.set_ensemble("BBC National DAB".into());
        dab.set_initials("6".into());
        dab.set_badge(slint::Color::from_rgb_u8(56, 58, 64));
    }
    if page == "settings" {
        use livi_ui_model::i18n::Strings;
        use livi_ui_model::settings::{
            schema,
            view::{Screen, Settings},
        };

        let model = Settings::new(schema());
        let Some(Screen::List { title, rows, .. }) = model.screen(
            &[],
            &serde_json::json!({ "config": {} }),
            &Strings::new("en"),
        ) else {
            return Err("settings root is not a list".into());
        };
        let settings = ui.global::<SettingsState>();
        settings.set_title(title.into());
        settings.set_rows(ModelRc::from(Rc::new(VecModel::from(
            rows.into_iter()
                .enumerate()
                .map(|(i, row)| RowData {
                    label: row.label.into(),
                    icon: row.icon.map(icon).unwrap_or_default(),
                    has_icon: row.icon.is_some(),
                    kind: RowKind::Route,
                    enabled: row.enabled,
                    node: row.node as i32,
                    focus_at: i as i32,
                    tool_offset: -1,
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ))));
        ui.global::<Focus>().set_zone(FocusZone::Main);
        ui.global::<Focus>().set_main_index(0);
    }
    ui.show()?;
    settle();
    if page == "check" {
        if (width, height) != (1600, 600) {
            return Err("pointer smoke checks require 1600x600".into());
        }
        check_interactions(&ui, &window);
        return Ok(());
    }
    save_frame(&window, &output, width, height)?;
    println!("Rendered {page} at {width}x{height}: {output}");
    Ok(())
}
