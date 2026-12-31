// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! BMW: the E series with CIC.

pub mod can;
pub mod cic;
pub mod engine_log;
pub mod engines;

pub use can::{Bmw, CONTROLLER, button_name};

/// The car's own messages: number, severity, text.
pub const MESSAGES: &str = include_str!("messages.tsv");
/// Texts of fault codes: unit, code, engines, text, hint.
pub const FAULT_TEXTS: &str = include_str!("fault_texts.tsv");
