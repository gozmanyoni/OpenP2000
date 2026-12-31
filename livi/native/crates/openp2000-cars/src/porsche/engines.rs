// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Porsche's engines of the PCM 3.0's and 3.1's time.

use crate::engines::{Fuel, Groups, engine};

/// PCM 3.0 and 3.1.
pub const ALL: Groups = &[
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
