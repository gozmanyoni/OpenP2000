// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Home > Vehicle: gauges, drive recorder, timers, fault codes, the wheel's buttons.

/// `--core`: the demo gauges on a display layer of their own.
pub mod gauges;
pub mod drives;
pub mod drives_bind;
/// `--core`: the car's own messages, and its warnings over the phone's picture.
pub mod engine;
pub mod timers;
pub mod laps;
pub mod faults;
pub mod wheel;
pub mod control;
