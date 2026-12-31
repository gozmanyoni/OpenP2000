// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Home > Vehicle: gauges, drive recorder, timers, fault codes, the wheel's buttons.

/// `--core`: the demo gauges on a display layer of their own.
pub mod gauges;
/// The gauges as a page: what is known, what can happen.
pub mod state;
/// What that page shows.
pub mod view_model;
/// That page and Slint.
pub mod bind;
pub mod drives;
pub mod drives_bind;
pub mod timers;
pub mod laps;
pub mod faults;
pub mod wheel;
pub mod control;
