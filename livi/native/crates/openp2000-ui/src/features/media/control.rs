// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The controller: artwork and the media buttons.

use crate::*;

impl Controller {
    pub(crate) fn apply_cover(ui: &AppWindow, update: artwork::Update) {
        match update {
            artwork::Update::Keep => {}
            artwork::Update::Clear => {
                ui.set_has_artwork(false);
                ui.set_artwork(slint::Image::default());
            }
            artwork::Update::Show(cover) => {
                ui.set_artwork(cover.image());
                ui.set_has_artwork(true);
            }
        }
    }

    /// The cover thread's part, once a pass: a cover waiting for a page that
    /// shows it is handed over, and a decoded one is put on the screen. The
    /// cover is on every page but the phone's; not decoded while a new
    /// session waits for its picture either (`art_hold`).
    pub(crate) fn art_step(&mut self, ui: &AppWindow) {
        if !self.artwork.busy() {
            return;
        }
        let t = std::time::Instant::now();
        let visible = ui.get_page() != Page::Projection && !self.art_hold;
        if let Some((update, ms)) = self.artwork.step(visible) {
            Self::apply_cover(ui, update);
            self.detail.cover_worker_ms = Some(ms);
        }
        self.detail.cover_us += t.elapsed().as_micros() as u64;
    }

    /// A Media page button (knob push or touch): the phone's media command,
    /// sent to core as LIVI's own media page sends it on a unit without a
    /// radio (`media_ui::act`: `Action::PhoneMedia`), which core passes to the
    /// active CarPlay session. Without a core it is counted as not available.
    pub(crate) fn media(&mut self, control: MediaControl) {
        self.media_sent.push(control);
        self.media_ask_seek();
        let local = match (&self.core, control) {
            (Some(core), MediaControl::Next) => media::wheel(&core.mirror().json, true),
            (Some(core), MediaControl::Prev) => media::wheel(&core.mirror().json, false),
            _ => None,
        };
        if let (Some(core), Some(action)) = (&self.core, local) {
            return core.act(action);
        }
        let action = Action::PhoneMedia { control };
        if let Some(core) = &self.core {
            core.act(action);
        } else if !self.media_demo_phone(&action) {
            self.unavailable_actions += 1;
        }
    }
}
