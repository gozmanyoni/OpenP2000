// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! PCM 3.0: 400x240, a touch panel and a knob.

use crate::look::Look;
use crate::profile::{Picture, Profile, SHARED};

pub const PROFILE: Profile = Profile {
    look: Look::Flat,
    picture: Picture::Sports,
    engines: super::engines::ALL,
    ..SHARED
};
