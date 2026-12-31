// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The world outside this program: LIVI's core, the headlights, the time.

/// `--core`: this UI as a client of a running livi-core (P2000).
pub mod core_link;
/// `--core`: the settings pages and the status from core's state.
pub mod core_state;
/// `--core`: the listener's headlight signal as core's nightMode. The request
/// itself is the one `openp2000-keys` makes, from that crate's source.
pub mod night;
/// `--core`: the top bar's clock, from the phone's time and offset.
pub mod clock;
#[path = "../../../openp2000-keys/src/night.rs"]
pub mod night_wire;
/// What reducers and view models may know of the unit.
pub mod env;
/// Asks the MCU for the car's messages.
pub mod mcu;
pub mod frame_log;
pub mod trace;
