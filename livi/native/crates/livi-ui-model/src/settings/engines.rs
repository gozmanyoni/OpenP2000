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

const fn engine(key: &'static str, name: &'static str, fuel: Fuel, red: u16) -> Engine {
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

/// CIC.
const BMW: Groups = &[
    ("Petrol, 4 cylinders", &[
        engine("n43b16", "N43 1.6", Fuel::Petrol, 0),
        engine("n43b20", "N43 2.0", Fuel::Petrol, 0),
        engine("n45b16", "N45 1.6", Fuel::Petrol, 0),
        engine("n45b20s", "N45 2.0 (320si)", Fuel::Petrol, 7300),
        engine("n46", "N46 2.0", Fuel::Petrol, 6500),
        engine("n20", "N20 2.0 turbo", Fuel::Petrol, 7000),
    ]),
    ("Petrol, 6 cylinders", &[
        engine("m54", "M54 2.2, 2.5, 3.0", Fuel::Petrol, 6500),
        engine("n52b25", "N52 2.5", Fuel::Petrol, 7000),
        engine("n52b30", "N51, N52 3.0", Fuel::Petrol, 7000),
        engine("n53", "N53 2.5, 3.0", Fuel::Petrol, 7000),
        engine("n54", "N54 3.0 twin turbo", Fuel::Petrol, 7000),
        engine("n55", "N55 3.0 turbo", Fuel::Petrol, 7000),
    ]),
    ("Petrol, V8 and V10", &[
        engine("n62", "N62 4.0, 4.4, 4.8 V8", Fuel::Petrol, 6500),
        engine("n63", "N63 4.4 V8 twin turbo", Fuel::Petrol, 0),
        engine("s63", "S63 4.4 V8 (X5 M, X6 M)", Fuel::Petrol, 6800),
        engine("s65", "S65 4.0 V8 (M3)", Fuel::Petrol, 8400),
        engine("s65b44", "S65 4.4 V8 (M3 GTS)", Fuel::Petrol, 8400),
        engine("s85", "S85 5.0 V10 (M5, M6)", Fuel::Petrol, 8250),
    ]),
    ("Diesel", &[
        engine("m47", "M47 2.0", Fuel::Diesel, 4750),
        engine("n47", "N47 2.0", Fuel::Diesel, 0),
        engine("n47top", "N47 2.0 twin turbo (23d)", Fuel::Diesel, 0),
        engine("m57", "M57 2.5, 3.0", Fuel::Diesel, 4750),
        engine("n57", "N57 3.0 (E9x 25d, 30d)", Fuel::Diesel, 5000),
        engine("n57x", "N57 3.0 (X5, X6 30d)", Fuel::Diesel, 5400),
        engine("n57top", "N57 3.0 twin turbo (40d)", Fuel::Diesel, 5000),
        engine("n57s", "N57S 3.0 triple turbo (M50d)", Fuel::Diesel, 5400),
    ]),
];

/// PCM 3.0 and 3.1.
const PORSCHE: Groups = &[
    ("911", &[
        engine("997c", "997.2 Carrera 3.6", Fuel::Petrol, 7500),
        engine("997s", "997.2 Carrera S 3.8", Fuel::Petrol, 7500),
        engine("997gt3", "997.2 GT3 3.8", Fuel::Petrol, 8500),
        engine("997rs4", "997.2 GT3 RS 4.0", Fuel::Petrol, 0),
        engine("997t", "997.2 Turbo, GT2 RS", Fuel::Petrol, 0),
        engine("991c", "991 Carrera 3.4", Fuel::Petrol, 7800),
        engine("991s", "991 Carrera S 3.8", Fuel::Petrol, 7800),
        engine("991gt3", "991 GT3", Fuel::Petrol, 0),
        engine("991t", "991 Turbo 3.8", Fuel::Petrol, 0),
    ]),
    ("Boxster and Cayman", &[
        engine("987", "987.2 2.9", Fuel::Petrol, 7500),
        engine("987s", "987.2 S 3.4", Fuel::Petrol, 7500),
        engine("981", "981 2.7", Fuel::Petrol, 7800),
        engine("981s", "981 S, GTS 3.4", Fuel::Petrol, 7800),
        engine("981gt4", "981 GT4, Spyder 3.8", Fuel::Petrol, 0),
    ]),
    ("Cayenne", &[
        engine("caye36", "Cayenne 3.6 V6", Fuel::Petrol, 6700),
        engine("caye48", "Cayenne S, GTS 4.8 V8", Fuel::Petrol, 6700),
        engine("caye48t", "Cayenne Turbo 4.8 V8", Fuel::Petrol, 6700),
        engine("cayehy", "Cayenne S Hybrid 3.0", Fuel::Petrol, 6500),
        engine("caye36t", "Cayenne S, GTS 3.6 twin turbo", Fuel::Petrol, 0),
        engine("cayed", "Cayenne 3.0 V6 diesel", Fuel::Diesel, 4600),
        engine("cayesd", "Cayenne S 4.2 V8 diesel", Fuel::Diesel, 0),
    ]),
    ("Panamera", &[
        engine("pana36", "Panamera 3.6 V6", Fuel::Petrol, 0),
        engine("pana48", "Panamera S, GTS 4.8 V8", Fuel::Petrol, 0),
        engine("pana48t", "Panamera Turbo 4.8 V8", Fuel::Petrol, 6700),
        engine("pana30t", "Panamera S 3.0 twin turbo", Fuel::Petrol, 0),
        engine("panahy", "Panamera S Hybrid 3.0", Fuel::Petrol, 0),
        engine("panad", "Panamera 3.0 V6 diesel", Fuel::Diesel, 0),
    ]),
    ("Macan", &[
        engine("macan20", "Macan 2.0 turbo", Fuel::Petrol, 0),
        engine("macan30", "Macan S, GTS 3.0 twin turbo", Fuel::Petrol, 6700),
        engine("macan36", "Macan Turbo 3.6", Fuel::Petrol, 6700),
        engine("macand", "Macan S 3.0 V6 diesel", Fuel::Diesel, 0),
    ]),
];

/// The lists for a car, with their titles.
pub fn of(car: Car) -> Groups {
    match car {
        Car::Cic => BMW,
        Car::Pcm30 => PORSCHE,
    }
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
