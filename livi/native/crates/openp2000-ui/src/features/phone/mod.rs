// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The phones: pairing, the list of them, the "Connecting" card.

pub mod pairing;
/// Settings > Phones: forget a phone, or all of them.
pub mod phones;
/// `--core`: the "Connecting to <phone>" overlay's timing.
pub mod connecting;
pub mod control;
#[cfg(test)]
mod tests;
