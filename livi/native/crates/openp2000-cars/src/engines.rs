// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000 (fork only, test build): the engines to choose from in Settings >
//! Car > Engine, by the head unit the car had: BMW's of the CIC's time (E60 to
//! E93), Porsche's of the PCM 3.0's and 3.1's. The engine, not the car, since
//! engines are swapped. The gauges take the scale of the engine's speed from it.
//!
//! The redlines are published ones (Wikipedia's page on each BMW engine,
//! Porsche's own data sheets; the N45 2.0, M47 and Cayenne Turbo from weaker
//! sources). Where none was found there is none here, and no red on the scale.

use livi_core_proto::car::{self, Car};

use crate::profile;

/// The key of no choice.
pub const NONE: &str = "none";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fuel {
    Petrol,
    Diesel,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Engine {
    /// In the settings file: never changed.
    pub key: &'static str,
    pub name: &'static str,
    pub fuel: Fuel,
    /// rpm, if known.
    pub red: Option<u16>,
}

pub(crate) const fn engine(key: &'static str, name: &'static str, fuel: Fuel, red: u16) -> Engine {
    Engine { key, name, fuel, red: if red == 0 { None } else { Some(red) } }
}

/// The petrol engines that come with a turbo or a supercharger (the hybrids).
const FORCED: &[&str] = &[
    "n20", "n54", "n55", "n63", "s63", "997t", "991t", "caye48t", "cayehy", "caye36t", "pana48t", "pana30t", "panahy", "macan20", "macan30", "macan36",
];

impl Engine {
    /// It has boost of its own, as every diesel here. What it is cannot be told
    /// from engine speed and pedal, so there is no supercharger to choose for it.
    pub fn forced(&self) -> bool {
        self.fuel == Fuel::Diesel || FORCED.contains(&self.key)
    }
}

pub type Groups = &'static [(&'static str, &'static [Engine])];

/// The lists for a car, with their titles.
pub fn of(car: Car) -> Groups {
    profile::of(car).engines
}

/// The lists for this unit, with their titles.
pub fn groups() -> Groups {
    of(car::current())
}

pub fn find(key: &str) -> Option<&'static Engine> {
    groups().iter().flat_map(|g| g.1).find(|e| e.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists() {
        for car in [Car::Cic, Car::Pcm30] {
            let all: Vec<&Engine> = of(car).iter().flat_map(|g| g.1).collect();
            for (at, e) in all.iter().enumerate() {
                assert!(all[..at].iter().all(|o| o.key != e.key && o.name != e.name), "{e:?} twice");
                assert!(e.key != NONE && !e.key.is_empty() && e.key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()), "{e:?}");
                let range = if e.fuel == Fuel::Diesel { 4000..=5500 } else { 6000..=9000 };
                assert!(e.red.is_none_or(|red| range.contains(&red)), "{e:?}");
            }
        }
        let all = || [Car::Cic, Car::Pcm30].into_iter().flat_map(|car| of(car).iter().flat_map(|g| g.1));
        assert!(FORCED.iter().all(|key| all().any(|e| e.key == *key)));
        assert!(all().all(|e| e.forced() || !e.name.to_lowercase().contains("turbo")));
        assert!(["s65", "s85", "n52b30", "n62"].iter().all(|key| !find(key).unwrap().forced()));
        assert_eq!(find("s65").and_then(|e| e.red), Some(8400));
        assert!(find("997c").is_none(), "not a BMW's");
    }
}
