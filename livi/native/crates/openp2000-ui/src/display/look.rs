// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Puts a theme on the interface: at the start, and again when the driver chooses another.

use crate::*;
use livi_ui_model::settings::look::Look;

/// The font weights: running text, strong, bold.
const fn weights(look: Look) -> [i32; 3] {
    match look {
        Look::Arc => [500; 3],
        Look::ArcModern => [400, 400, 500],
        // (theme.slint's; Flat has its font's own)
        Look::Amber | Look::Flat => [500, 600, 700],
    }
}

pub(crate) fn apply(ui: &AppWindow, look: Look) {
    let theme = ui.global::<Theme>();
    theme.set_name(match look {
        Look::Amber => ThemeName::Amber,
        Look::Flat => ThemeName::Flat,
        Look::Arc => ThemeName::Arc,
        Look::ArcModern => ThemeName::ArcModern,
    });
    if look == Look::Flat {
        set_font(ui);
    } else {
        theme.set_font("Roboto".into());
        let [text, strong, bold] = weights(look);
        theme.set_weight_text(text);
        theme.set_weight_strong(strong);
        theme.set_weight_bold(bold);
    }
    // (transparent: the interface's own)
    let colour = |rgb: Option<[u8; 3]>| rgb.map_or_else(slint::Color::default, |[r, g, b]| slint::Color::from_rgb_u8(r, g, b));
    theme.set_background_override(colour(look.background()));
    let accent = named_accent().unwrap_or_else(|| colour(look.accent()));
    theme.set_primary_override(accent);
    theme.set_highlight_override(accent);
    livi_ui_model::settings::faults::set_line(look.row_letters());
    set_theme_art(ui, look);
}

/// `OPENP2000_ACCENT`, which goes before the theme's.
fn named_accent() -> Option<slint::Color> {
    let value = std::env::var("OPENP2000_ACCENT").ok()?;
    let colour = accent(&value);
    if colour.is_none() {
        eprintln!("OPENP2000_ACCENT expects amber, ice, red, white or RRGGBB");
    }
    colour
}
