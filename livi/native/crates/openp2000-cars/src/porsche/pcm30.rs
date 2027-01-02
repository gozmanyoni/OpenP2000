// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! PCM 3.0: 400x240, a touch panel and a knob.

use crate::profile::{Picture, Profile, SHARED, Style};

pub const PROFILE: Profile = Profile {
    style: Style { flat: true, cic: false, background: Some([0x0e, 0x0e, 0x12]), accent: Some([0xf0, 0x38, 0x32]) },
    picture: Picture::Sports,
    engines: super::engines::ALL,
    ..SHARED
};
