// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the car the unit is in. What differs between cars and is not a setting (whether
//! there is a touch panel, whether the MCU reads parking sensors, the panel's size) hangs on it.
//!
//! The name comes from `OPENP2000_CAR`, else from the root image's `/etc/openp2000/car-profile`
//! (one word). Without a known name it is the BMW with CIC.

use std::sync::OnceLock;

pub const ENV: &str = "OPENP2000_CAR";
/// As core sees the root image, and as the UI does, which runs outside of it.
pub const FILES: [&str; 2] = [
    "/etc/openp2000/car-profile",
    "/newroot/etc/openp2000/car-profile",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Car {
    /// BMW with CIC: 1280x480, the iDrive knob, no touch panel.
    #[default]
    Cic,
    /// Porsche with PCM 3.0: 400x240, a touch panel and a knob.
    Pcm30,
}

static CURRENT: OnceLock<Car> = OnceLock::new();

impl Car {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "cic" => Some(Self::Cic),
            "pcm30" => Some(Self::Pcm30),
            _ => None,
        }
    }

    /// The MCU sends touches. Without it they are ignored and there is no calibration.
    pub fn touch(self) -> bool {
        self == Self::Pcm30
    }

    /// The panel in pixels, width and height.
    pub fn panel(self) -> (i32, i32) {
        match self {
            Self::Cic => (1280, 480),
            Self::Pcm30 => (400, 240),
        }
    }

    /// The interface's look: flat grey tiles and red, after Porsche's newer PCM; else amber.
    /// How big things are and where they lie follows the screen's size, not the car.
    pub fn flat(self) -> bool {
        self == Self::Pcm30
    }

    /// The gauges are made for its screen and engines, so the first-start setup asks for the engine.
    pub fn gauges(self) -> bool {
        self == Self::Cic
    }

    /// The MCU reads parking sensors. The PCM 3.0's reads none but reports "nothing near".
    pub fn parking_sensors(self) -> bool {
        self == Self::Cic
    }
}

/// The car, read once.
pub fn current() -> Car {
    *CURRENT.get_or_init(|| {
        let env = std::env::var(ENV).ok();
        let file = || FILES.iter().find_map(|f| std::fs::read_to_string(f).ok());
        named(env.or_else(file))
    })
}

/// Another car than the unit's, before the first `current` (a program's option).
pub fn choose(car: Car) {
    let _ = CURRENT.set(car);
}

fn named(name: Option<String>) -> Car {
    let Some(name) = name else {
        return Car::default();
    };
    Car::parse(&name).unwrap_or_else(|| {
        eprintln!("[car] unknown car profile, using cic");
        Car::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_name_changes_the_car() {
        assert_eq!(named(None), Car::Cic);
        assert_eq!(named(Some("cic\n".into())), Car::Cic);
        assert_eq!(named(Some(" pcm30\n".into())), Car::Pcm30);
        for bad in ["", "PCM30", "pcm31", "cic pcm30"] {
            assert_eq!(named(Some(bad.into())), Car::Cic, "{bad:?}");
        }
    }

    #[test]
    fn the_cic_has_parking_sensors_and_no_touch() {
        assert!(!Car::Cic.touch() && Car::Cic.parking_sensors());
        assert!(Car::Pcm30.touch() && !Car::Pcm30.parking_sensors());
        assert!(!Car::Cic.flat() && Car::Pcm30.flat());
        assert!(Car::Cic.gauges() && !Car::Pcm30.gauges());
    }
}
