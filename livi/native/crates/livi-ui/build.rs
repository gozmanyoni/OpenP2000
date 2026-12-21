// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::fmt::Write;

fn main() {
    livi_cfg::emit();
    println!("cargo::rustc-check-cfg=cfg(winit)");
    println!("cargo::rustc-check-cfg=cfg(kms)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if std::env::var_os("CARGO_CFG_LIVI_OS").is_some() {
        println!("cargo::rustc-cfg=kms");
    } else if os != "android" {
        println!("cargo::rustc-cfg=winit");
    }

    slint_build::compile("ui/app.slint").unwrap();

    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("ui/icons");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".svg").map(str::to_string))
        .collect();
    names.sort();
    let mut table = String::from("pub static ICONS: &[(&str, &[u8])] = &[\n");
    for n in &names {
        let path = dir.join(format!("{n}.svg"));
        writeln!(
            table,
            "    ({n:?}, include_bytes!({:?})),",
            path.display().to_string()
        )
        .unwrap();
    }
    table.push_str("];\n");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("icons.rs");
    std::fs::write(out, table).unwrap();

    // OpenP2000: the phone logos, where this machine has them (not in the
    // repository, ui/assets/README.md); without them the UI has icons of its own.
    let assets = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("ui/assets");
    println!("cargo:rerun-if-changed={}", assets.display());
    let mut logos = String::new();
    for (name, file) in [("CARPLAY", "carplay.png"), ("ANDROID_AUTO", "android-auto.png")] {
        let path = assets.join("local").join(file);
        let value = if path.is_file() {
            format!("Some(include_bytes!({:?}))", path.display().to_string())
        } else {
            "None".into()
        };
        writeln!(logos, "pub static {name}: Option<&[u8]> = {value};").unwrap();
    }
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("logos.rs");
    std::fs::write(out, logos).unwrap();
}
