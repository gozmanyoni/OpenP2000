// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: everything that differs between the cars, a folder for each brand. The rest of the
//! code never asks which car it is, but what its [`profile`] says and what its [`decoder`] offers.
//!
//! For another brand: a folder here with its messages, engines and a profile for each head unit, a
//! line in [`by_platform`] and [`profile::of`], one in livi-core-proto's `car.rs`, and a folder in
//! `kernel-boot/k612/cars`.

pub mod bmw;
pub mod calendar;
pub mod decoder;
pub mod engines;
pub mod look;
pub mod porsche;
pub mod profile;
pub mod testing;

use decoder::Decoder;

/// By the name the MCU gives itself: maker, then head unit.
pub fn by_platform(platform: &str) -> Option<Box<dyn Decoder>> {
    match platform {
        bmw if bmw.starts_with("bmw-") => Some(Box::new(bmw::Bmw::default())),
        porsche::PLATFORM => Some(Box::new(porsche::Porsche::default())),
        _ => None,
    }
}
