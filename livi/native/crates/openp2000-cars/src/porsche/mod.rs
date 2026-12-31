// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Porsche: the 997.2 with PCM 3.0.

pub mod can;
pub mod engines;
pub mod pcm30;

pub use can::{PLATFORM, Porsche, button_name};
