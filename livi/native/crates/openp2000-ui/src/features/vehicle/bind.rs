// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The gauges' page in Slint (ui/openp2000/gauges.slint): the only place that knows both sides.

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::view_model::{Sheet, Shown};
use crate::{AppWindow, DrivesFigure, GaugesState};

fn figure(shown: &Shown) -> DrivesFigure {
    DrivesFigure { label: shown.label.as_str().into(), number: shown.number.as_str().into(), unit: shown.unit.into() }
}

/// Gives Slint what is not there yet. Whether something was.
pub fn show(ui: &AppWindow, sheet: &Sheet) -> bool {
    let g = ui.global::<GaugesState>();
    let (main, share) = (figure(&sheet.main), sheet.share.unwrap_or(-1.0));
    let (page, pages) = (sheet.page as i32, sheet.pages as i32);
    let mut new = false;
    let mut set = |other: bool, set: &dyn Fn()| {
        if other {
            set();
            new = true;
        }
    };
    set(g.get_page() != page, &|| g.set_page(page));
    set(g.get_pages() != pages, &|| g.set_pages(pages));
    set(g.get_main() != main, &|| g.set_main(main.clone()));
    set(g.get_share() != share, &|| g.set_share(share));
    set(g.get_note() != sheet.note, &|| g.set_note(sheet.note.into()));
    let old = g.get_values();
    if old.row_count() != sheet.values.len() {
        g.set_values(ModelRc::new(VecModel::from_iter(sheet.values.iter().map(figure))));
        return true;
    }
    for (at, value) in sheet.values.iter().map(figure).enumerate() {
        set(old.row_data(at).as_ref() != Some(&value), &|| old.set_row_data(at, value.clone()));
    }
    new
}
