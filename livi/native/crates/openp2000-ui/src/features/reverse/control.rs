// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What puts the reverse view on the screen.

use crate::*;

/// "Automatic on reverse gear" (core's `autoSwitchOnReverse`, as the
/// settings pages show it: core's configuration, or what was changed here
/// without a core). On when nothing says otherwise, as core's default.
/// Music down in reverse gear (Settings > Car > Music in reverse), whether the
/// reverse view is shown or not. `told` is what this core was last told: a new
/// one hears it again, also that the car is not in reverse.
pub(crate) fn tell_reverse_volume(core: Option<&livi_core_client::Client>, gear: bool, told: &mut Option<f64>) {
    let Some(core) = core else { return };
    let level = reverse_volume::level(gear);
    if *told != Some(level) {
        core.act(Action::ReverseVolume { level });
        *told = Some(level);
    }
}

/// Writes the colours of all layers: the menus, the gauges, the phone and the camera. Only on the real
/// display; one that refuses them keeps the picture it has.
pub(crate) fn show_picture(picture: picture::Picture) {
    FRAMEBUFFER.with(|fb| {
        if let Some(fb) = fb.borrow().as_ref()
            && let Err(e) = fb.set_registers(&picture.registers())
        {
            println!("[ui] picture: the display refused it: {e}");
        }
    });
}

pub(crate) fn reverse_auto(c: &Controller) -> bool {
    c.state["config"]["autoSwitchOnReverse"].as_bool().unwrap_or(true)
}

/// A computed path box as the view's struct.
pub(crate) fn reverse_path(b: &reverse::PathBox) -> ReversePath {
    ReversePath {
        x: b.x,
        y: b.y,
        w: b.w,
        h: b.h,
        commands: b.commands.as_str().into(),
    }
}

/// Tells the reverse view what changed (`reverse::Reverse::changes`).
/// Returns whether anything did, i.e. whether a frame is to be drawn. The
/// zones and obstacles are rows of models made once
/// (`setup_reverse`); only rows that differ are set, so only their items
/// are redrawn.
pub(crate) fn apply_reverse(ui: &AppWindow, reverse: &mut reverse::Reverse) -> bool {
    let state = ui.global::<ReverseState>();
    if reverse.on() && !state.get_shown() {
        // As Settings > Car has them now; its pages are out of reach while the view is up.
        let (guides, radar) = livi_ui_model::settings::car_setting::reverse_drawn();
        reverse.set_drawn(guides, radar);
    }
    let radar = reverse.on() && state.get_radar() != reverse.radar();
    if radar {
        state.set_radar(reverse.radar());
    }
    let changes = reverse.changes();
    if let Some(guides) = &changes.guides {
        state.set_red(reverse_path(&guides.red));
        state.set_yellow(reverse_path(&guides.yellow));
        state.set_green(reverse_path(&guides.green));
    }
    let set_rows = |model: ModelRc<ReverseShape>, shapes: &[reverse::Shape]| {
        for (row, s) in shapes.iter().enumerate() {
            let new = ReverseShape {
                path: reverse_path(&s.path),
                level: i32::from(s.level),
            };
            if model.row_data(row).as_ref() != Some(&new) {
                model.set_row_data(row, new);
            }
        }
    };
    if let Some(zones) = &changes.zones {
        set_rows(state.get_zones(), zones);
    }
    if let Some(obstacles) = &changes.obstacles {
        set_rows(state.get_obstacles(), obstacles);
    }
    if let Some(front) = changes.front {
        state.set_front(front);
    }
    if let Some(shown) = changes.shown {
        if shown {
            // As the settings (or a stick's file) have it now.
            let view = camera_view::current();
            state.set_wide(view.wide());
            state.set_panel(view.panel);
        }
        state.set_shown(shown);
    }
    radar || !changes.is_empty()
}

/// Where the driver has the camera's picture (panel pixels), for the guide lines.
pub(crate) fn place_picture(ui: &AppWindow, picture: Option<[i32; 4]>) {
    let state = ui.global::<ReverseState>();
    let scale = ui.window().scale_factor();
    let [x, y, w, h] = picture.unwrap_or_default().map(|n| n as f32 / scale);
    state.set_picture_x(x);
    state.set_picture_y(y);
    state.set_picture_width(w);
    state.set_picture_height(h);
}

/// Draws the bar with which the knob sets the camera's picture, or takes it away.
pub(crate) fn show_camera_bar(ui: &AppWindow, bar: &camera_bar::Bar) {
    let state = ui.global::<ReverseState>();
    if let Some((name, percent)) = bar.shown() {
        state.set_bar_name(name.into());
        state.set_bar_percent(percent.into());
    }
    state.set_bar_shown(bar.shown().is_some());
}

/// The reverse view's fixed settings and geometry, once at start-up.
pub(crate) fn setup_reverse(ui: &AppWindow, cfg: &reverse::Config) {
    let state = ui.global::<ReverseState>();
    state.set_see_through(cfg.see_through);
    state.set_sensors(cfg.sensors);
    state.set_view_width(reverse::VIEW_W as f32);
    state.set_view_height(reverse::VIEW_H as f32);
    state.set_panel_view_width(reverse::PANEL_W as f32);
    state.set_panel_view_height(reverse::PANEL_H as f32);
    state.set_px_per_m(reverse::PX_PER_M as f32);
    let unlit: Vec<ReversePath> = reverse::unlit().iter().map(reverse_path).collect();
    state.set_unlit(ModelRc::from(Rc::new(VecModel::from(unlit))));
    let empty = |n| ModelRc::from(Rc::new(VecModel::from(vec![ReverseShape::default(); n])));
    state.set_zones(empty(8));
    state.set_obstacles(empty(4));
}
