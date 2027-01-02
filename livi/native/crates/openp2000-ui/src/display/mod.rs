// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What puts pixels on the panel and takes touches from it.

/// `--core`: album artwork from core's state, decoded once and scaled down.
pub mod artwork;
/// The spinner's pictures (one for each step).
pub mod spinner;
pub mod touch;
/// OpenP2000: the media host's first-picture mark
pub mod picture_mark;
pub mod notice;
pub mod art;
/// The car's look, or another by OPENP2000_LOOK.
pub mod look;
/// The owner's own pictures of the car, from the web interface.
pub mod home_picture;
pub mod banner;
pub mod frame;
pub mod framebuffer;
pub mod input;
