// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! CIC: 1280x480, the iDrive knob.

use crate::profile::{Profile, SHARED};

pub const PROFILE: Profile = Profile { engines: super::engines::ALL, asks_engine: true, ..SHARED };
