// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Media: the sources, their lists, now playing and the video page.

/// Media: the sources (phone, USB drives, radio, AirPlay), their lists, now
/// playing and the video page: the model, and what puts it on the screen.
pub mod menu;
/// How far the phone's song is.
pub mod phone_time;
pub mod bind;
pub mod checks;
pub mod demo;
pub mod control;
