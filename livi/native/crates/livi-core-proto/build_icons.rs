// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): the picture of CarPlay's button back to the car. The
// owner's own (`livi-ui/ui/assets/local/carplay-icon-{120,180,256}.png`, not in
// the repository, livi-ui/ui/assets/README.md) if all three are there, else
// the ones in `res/`.

use std::fmt::Write as _;
use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};

pub fn write() {
    let here = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let assets = Path::new(&here).join("../livi-ui/ui/assets");
    // The folder too: a file that is not there yet cannot be watched.
    println!("cargo:rerun-if-changed={}", assets.display());
    println!("cargo:rerun-if-changed=build_icons.rs");
    let own: Vec<_> = [120, 180, 256]
        .iter()
        .map(|size| assets.join(format!("local/carplay-icon-{size}.png")))
        .filter_map(|path| std::fs::read(path).ok())
        .map(|png| STANDARD.encode(png))
        .collect();
    let mut code = String::new();
    for (i, size) in [120, 180, 256].iter().enumerate() {
        let value = if own.len() == 3 {
            format!("{:?}", own[i])
        } else {
            let path = Path::new(&here).join(format!("res/icon-{size}.b64"));
            println!("cargo:rerun-if-changed={}", path.display());
            format!("include_str!({:?})", path.display().to_string())
        };
        writeln!(code, "pub const DEFAULT_{size}: &str = {value};").unwrap();
    }
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(Path::new(&out).join("icons.rs"), code).unwrap();
}
