// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! CIC: 1280x480, the iDrive knob.

use crate::profile::{Profile, SHARED, Style};

/// The frame's red-orange and the near-black behind the lists, as the original draws them.
const STYLE: Style = Style { flat: false, cic: true, background: Some([0x0c, 0x0a, 0x0b]), accent: Some([0xe8, 0x5a, 0x38]) };

pub const PROFILE: Profile = Profile { style: STYLE, engines: super::engines::ALL, asks_engine: true, ..SHARED };
