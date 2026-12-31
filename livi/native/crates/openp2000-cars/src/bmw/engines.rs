// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! BMW's engines of the CIC's time (E60 to E93).

use crate::engines::{Fuel, Groups, engine};

/// CIC.
pub const ALL: Groups = &[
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
