// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

// `DEFAULT_120`, `DEFAULT_180` and `DEFAULT_256`, base64: the owner's pictures
// where the build has them, else `res/` (build.rs).
include!(concat!(env!("OUT_DIR"), "/icons.rs"));

pub const SIZES: [(&str, u32); 3] = [
    ("carplayIcon120", 120),
    ("carplayIcon180", 180),
    ("carplayIcon256", 256),
];

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn the_default_pictures_have_their_sizes() {
        for ((key, size), b64) in SIZES.iter().zip([DEFAULT_120, DEFAULT_180, DEFAULT_256]) {
            let png = STANDARD.decode(b64.trim()).unwrap();
            let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "{key}");
            assert_eq!((side(16), side(20)), (*size, *size), "{key}");
        }
    }
}
