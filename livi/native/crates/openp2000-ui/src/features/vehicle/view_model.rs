// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the gauges' page shows, ready to be drawn: made of the state and nothing else. Which
//! values are on a page is the car's ([`Offers::pages`]) or, for a car that has them all, below.

use livi_ui_model::settings::telemetry::Blower;
use openp2000_cars::decoder::{Gauge, GaugePage};

use crate::env::Env;
use crate::telemetry::{Values, shown_of, tenths, whole};
use crate::timers::Board;
use crate::vehicle::State;

/// A label, a number and a unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub label: String,
    pub number: String,
    pub unit: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub page: usize,
    pub pages: usize,
    pub main: Shown,
    /// How far its bar reaches, if it has one.
    pub share: Option<f32>,
    pub values: Vec<Shown>,
    /// Why there is nothing to see, or what the driver should know.
    pub note: &'static str,
}

/// For a car that has everything. As the panel beside the phone: boost leads where there is a
/// supercharger, else power, with the pedal's bar.
fn shared(wide: bool, boosted: bool) -> &'static [GaugePage] {
    use Gauge::*;
    const TRIP: GaugePage = GaugePage { main: Range, others: &[Fuel, Outside, Battery] };
    const ENGINE: GaugePage = GaugePage { main: Coolant, others: &[Oil, Battery, Outside] };
    match (wide, boosted) {
        (true, true) => &[GaugePage { main: Boost, others: &[Torque, Oil, Power, Coolant, Battery, Outside] }, TRIP],
        (true, false) => &[GaugePage { main: Power, others: &[Torque, Oil, Pedal, Coolant, Battery, Outside] }, TRIP],
        (false, true) => &[ENGINE, GaugePage { main: Boost, others: &[Power, Torque, Oil] }, TRIP],
        (false, false) => &[ENGINE, GaugePage { main: Power, others: &[Torque, Pedal, Oil] }, TRIP],
    }
}

pub fn pages(wide: bool, env: &Env) -> &'static [GaugePage] {
    if env.offers.pages.is_empty() { shared(wide, env.blower.is_some()) } else { env.offers.pages }
}

fn value(gauge: Gauge, v: &Values) -> (&'static str, String, &'static str) {
    const DEGREES: &str = "\u{b0}C";
    match gauge {
        Gauge::Oil => ("Oil", whole(v.oil), DEGREES),
        Gauge::OilPressure => ("Oil pressure", tenths(v.pressure), "bar"),
        Gauge::Coolant => ("Coolant", whole(v.coolant), DEGREES),
        Gauge::Gear => ("Gear", v.gear.map_or_else(|| "--".into(), |g| g.to_string()), ""),
        Gauge::Battery => ("Battery", tenths(v.battery), "V"),
        Gauge::Outside => ("Outside", tenths(v.outside), DEGREES),
        Gauge::Power => ("Power est.", whole(v.power), "hp"),
        Gauge::Torque => ("Torque", whole(v.torque), "Nm"),
        Gauge::Pedal => ("Pedal", whole(v.throttle), "%"),
        Gauge::Boost => ("Boost est.", tenths(v.boost), "psi"),
        Gauge::Range => ("Range", whole(v.range), "km"),
        Gauge::Fuel => ("Fuel", whole(v.fuel), "L"),
        Gauge::EngineSpeed => ("Engine speed", whole(v.rpm), "rpm"),
        Gauge::Consumption => ("Consumption", tenths(v.consumption), "L/100 km"),
        Gauge::Distance => ("Since start", whole(v.distance), "km"),
    }
}

/// How far the bar of a large value reaches.
fn share(gauge: Gauge, v: &Values, blower: Option<(Blower, u8)>, tank: f32) -> Option<f32> {
    let part = |v: Option<f32>, all: f32| Some((v.unwrap_or(0.0) / all).clamp(0.0, 1.0));
    match gauge {
        Gauge::Oil => part(v.oil, 150.0),
        Gauge::OilPressure => part(v.pressure, 5.0),
        Gauge::Coolant => part(v.coolant.map(|c| c - 40.0), 90.0),
        Gauge::Power => part(v.throttle, 100.0),
        Gauge::Boost => part(v.boost, f32::from(blower.map_or(1, |b| b.1))),
        Gauge::Fuel => part(v.fuel, tank),
        _ => None,
    }
}

impl Sheet {
    pub fn of(state: &State, env: &Env) -> Self {
        let (live, v) = shown_of(state.heard, env.now, env.made_up);
        let v = v.boosted(env.blower, env.red);
        let all = pages(state.wide, env);
        let Some(page) = all.get(state.page).or(all.last()) else {
            return Self::default();
        };
        let shown = |gauge: Gauge, large: bool| {
            let (label, number, unit) = value(gauge, &v);
            let label = match gauge {
                Gauge::Oil if large => "Oil temperature".into(),
                _ => label.into(),
            };
            Shown { label, number, unit }
        };
        let nothing = Values { board: Board::default(), ..v } == Values::default();
        let oil = v.oil.zip(env.offers.oil);
        let note = match () {
            () if v.flat => "Flat tyre",
            () if !live => "Demo",
            () if v.off => "Engine off",
            () if nothing => "No car data",
            () if oil.is_some_and(|(is, (cold, _))| is < cold) => "Oil is cold",
            () if oil.is_some_and(|(is, (_, hot))| is >= hot) => "Oil is hot",
            () => "",
        };
        Self {
            page: state.page,
            pages: all.len(),
            main: shown(page.main, true),
            share: share(page.main, &v, env.blower, env.offers.tank),
            values: page.others.iter().map(|gauge| shown(*gauge, false)).collect(),
            note,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drives::pretended;
    use openp2000_cars::decoder::{ALL, Decoder, For};
    use openp2000_cars::porsche::Porsche;
    use openp2000_cars::testing::message;
    use std::time::Instant;

    fn says(sheet: &Sheet) -> String {
        let one = |s: &Shown| format!("{} {}{}", s.label, s.number, s.unit);
        let others: Vec<_> = sheet.values.iter().map(one).collect();
        format!("{} | {} | {}", one(&sheet.main), others.join(", "), sheet.note)
    }

    #[test]
    fn a_car_that_has_everything() {
        let now = Instant::now();
        let env = Env { now, offers: &ALL, blower: None, red: None, made_up: None };
        let all = |wide, env: &Env| -> Vec<String> {
            let state = State { heard: Some((pretended(now), Board::default())), wide, ..State::default() };
            (0..state.pages(env)).map(|page| says(&Sheet::of(&State { page, ..state }, env))).collect()
        };
        assert_eq!(all(false, &env), [
            "Coolant 92\u{b0}C | Oil 104\u{b0}C, Battery 14.2V, Outside 18.5\u{b0}C | ",
            "Power est. 286hp | Torque 386Nm, Pedal 78%, Oil 104\u{b0}C | ",
            "Range 387km | Fuel 41L, Outside 18.5\u{b0}C, Battery 14.2V | ",
        ]);
        assert_eq!(all(true, &env).len(), 2);
        let boosted = all(false, &Env { blower: Some((Blower::Flat, 6)), ..env });
        assert!(boosted[1].starts_with("Boost est. ") && boosted[1].contains("| Power est. 286hp, Torque 386Nm, Oil"), "{}", boosted[1]);
        let none = Sheet::of(&State::default(), &env);
        assert_eq!((none.main.number.as_str(), none.share, none.note), ("--", Some(0.0), "No car data"));
        assert_eq!(Sheet::of(&State::default(), &Env { made_up: Some(3.0), ..env }).note, "Demo");
    }

    #[test]
    fn a_porsche() {
        let now = Instant::now();
        let mut car = Porsche::default();
        let env = Env { now, offers: car.offers(), blower: None, red: None, made_up: None };
        let mut heard = |oil: u8, page| {
            for (id, hex) in [(0x311, format!("00 80 71 80 00 {:02x} 55 28", oil + 60)), (0x211, "bc 10 53 00 b4 00 a0 00".into()), (0x300, "75 00 79 65 35 18 8e 00".into()), (0x240, "1c 46 60 71 b4 00 03 00".into()), (0x66d, "41 44 06 00 18 0a d0 04".into())] {
                car.hear(&message(0, id, 0, &hex, now), now);
            }
            Sheet::of(&State { heard: Some((car.readings(), Board::default())), page, ..State::default() }, &env)
        };
        assert_eq!(says(&heard(95, 0)), "Oil temperature 95\u{b0}C | Oil pressure 3.4bar, Coolant 87\u{b0}C, Gear D3 | ");
        assert_eq!(says(&heard(95, 1)), "Oil pressure 3.4bar | Oil 95\u{b0}C, Engine speed 1071rpm, Battery 14.2V | ");
        assert_eq!(says(&heard(95, 2)), "Fuel 48L | Consumption 10.9L/100 km, Outside 6.5\u{b0}C, Since start 32km | ");
        assert_eq!(heard(95, 2).share, Some(48.0 / 67.0));
        assert_eq!([79, 80, 119, 120].map(|c| heard(c, 0).note), ["Oil is cold", "", "", "Oil is hot"]);
        assert_eq!([75, 170].map(|c| heard(c, 0).share), [Some(0.5), Some(1.0)]);
        assert!(car.list(For::default(), now).len() > 3);
    }
}
