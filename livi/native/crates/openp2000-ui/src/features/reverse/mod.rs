// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The view while reversing, and its picture settings.

/// The listener's reverse, steering and radar signals as the reverse view.
pub mod view;
/// The listener's touch lines as pointer events.
pub mod camera_bar;
/// The front or the rear camera, asked of the MCU.
pub mod camera_switch;
pub mod control;
