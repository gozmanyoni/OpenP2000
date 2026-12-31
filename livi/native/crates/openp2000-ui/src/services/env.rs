// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What a reducer or a view model may know besides its own state, read once for each step. A
//! test makes one of its own, so none of them reads a clock, a file or a setting itself.

use std::sync::OnceLock;
use std::time::Instant;

use livi_ui_model::settings::telemetry::{self, Blower};
use openp2000_cars::decoder::Offers;

#[derive(Clone, Copy, Debug)]
pub struct Env {
    pub now: Instant,
    /// What the car has.
    pub offers: &'static Offers,
    /// The supercharger and the most it gives, psi.
    pub blower: Option<(Blower, u8)>,
    /// The engine's redline, 1/min.
    pub red: Option<u16>,
    /// Made-up values, and for how many seconds by now.
    pub made_up: Option<f32>,
}

impl Env {
    /// As it is on this unit.
    pub fn at(now: Instant) -> Self {
        static BEGUN: OnceLock<Instant> = OnceLock::new();
        Self {
            now,
            offers: telemetry::offers(),
            blower: telemetry::blower(),
            red: telemetry::engine().and_then(|e| e.red),
            made_up: telemetry::demo().then(|| now.saturating_duration_since(*BEGUN.get_or_init(|| now)).as_secs_f32()),
        }
    }
}
