// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What a car sets that is not a setting: a car names only what differs from [`SHARED`]. Screen,
//! touch panel and parking sensors, which LIVI's core needs too, are in livi-core-proto's `car.rs`.

use livi_core_proto::car::{self, Car};

use crate::engines::Groups;
use crate::look::Look;

/// The car on Home.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Sedan,
    Sports,
    /// OpenP2000's ring.
    None,
}

impl Picture {
    pub const ALL: [Self; 3] = [Self::Sedan, Self::Sports, Self::None];

    pub fn key(self) -> &'static str {
        match self {
            Self::Sedan => "sedan",
            Self::Sports => "sports",
            Self::None => "none",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sedan => "Sedan",
            Self::Sports => "Sports car",
            Self::None => "No car",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }

    /// The one a car has until its driver chooses.
    pub fn of(car: Car) -> Self {
        of(car).picture
    }
}

pub struct Profile {
    /// The theme, until the driver chooses another. How big things are follows the screen's size.
    pub look: Look,
    /// On Home, until the driver chooses another.
    pub picture: Picture,
    /// To choose from in Settings > Car > Engine.
    pub engines: Groups,
    /// The gauges use the engine's data, so the first-start setup asks for the engine.
    pub asks_engine: bool,
}

/// What a car has that says nothing else.
pub const SHARED: Profile = Profile {
    look: Look::Amber,
    picture: Picture::Sedan,
    engines: &[],
    asks_engine: false,
};

pub fn of(car: Car) -> &'static Profile {
    match car {
        Car::Cic => &crate::bmw::cic::PROFILE,
        Car::Pcm30 => &crate::porsche::pcm30::PROFILE,
    }
}

/// The car this unit is in.
pub fn current() -> &'static Profile {
    of(car::current())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_differs() {
        let (cic, pcm) = (of(Car::Cic), of(Car::Pcm30));
        assert_eq!((cic.look, pcm.look), (Look::Amber, Look::Flat));
        assert!(cic.asks_engine && !pcm.asks_engine);
        assert_eq!((cic.picture, pcm.picture), (Picture::Sedan, Picture::Sports));
    }
}
