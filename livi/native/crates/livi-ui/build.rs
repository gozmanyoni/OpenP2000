// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::fmt::Write;

/// OpenP2000: the owner's icons (`ui/assets/local/icons/`, not in the
/// repository) for LIVI's names, by what the P2000's pages use each one for.
const LOCAL_ICONS: &[(&str, &str)] = &[
    ("ArrowBackIosOutlined", "arrow-head-left"),
    ("ChevronRight", "arrow-head-right"),
    ("ExpandLess", "arrow-head-up"),
    ("ExpandMore", "arrow-head-down"),
    ("HomeOutlined", "home"),
    ("SettingsOutlined", "configurate"),
    ("SmartphoneOutlined", "mobile"),
    // Media and its settings: a stick's folders, the radio, AirPlay
    ("FolderOutlined", "folder"),
    ("RadioOutlined", "radio"),
    ("TvOutlined", "airplay"),
    // Settings > Connections
    ("LinkOutlined", "mobile"),
    ("DeleteOutlined", "delete"),
    ("Check", "check"),
    ("OpenInFull", "external"),
    ("SkipPrevious", "skip-backward"),
    ("PlayArrow", "play"),
    ("Pause", "pause"),
    ("SkipNext", "skip-forward"),
    // Settings
    ("PhoneIphoneOutlined", "logo-apple-carplay"),
    // Media, as on Home's bar
    ("PlayCircleOutlined", "music-note"),
    ("DirectionsCarOutlined", "coupe"),
    ("VolumeUpOutlined", "volume-up"),
    ("MemoryOutlined", "configurate"),
    // Android Auto & Apple CarPlay
    ("AutorenewOutlined", "refresh"),
    ("BrightnessAutoOutlined", "theme"),
    ("MusicNoteOutlined", "volume-up"),
    ("NavigationOutlined", "north-arrow"),
    ("RecordVoiceOverOutlined", "microphone"),
    ("CallOutlined", "phone"),
    ("SwapHorizOutlined", "steering-wheel"),
    // Car
    ("UTurnLeftOutlined", "return"),
    ("CameraAltOutlined", "camera"),
    ("LinearScaleOutlined", "switch"),
    ("ScheduleOutlined", "stopwatch"),
    ("VisibilityOutlined", "view"),
    ("Route", "road"),
    ("SettingsInputAntennaOutlined", "radar"),
    ("Tyre", "tire"),
    // Audio, System
    ("GraphicEqOutlined", "adjust"),
    ("InfoOutlined", "information"),
    ("WifiOutlined", "wifi"),
    ("KeyOutlined", "lock"),
    ("PublicOutlined", "globe"),
    ("TouchAppOutlined", "trigger-finger"),
    ("RestartAltOutlined", "reset"),
    // Connections in the top row; drawn for this set, which has none
    ("BluetoothOutlined", "bluetooth"),
    ("Usb", "usb"),
    ("AndroidOutlined", "android"),
];

/// The bar on the small panel's Home, and the phone in its top row, under names
/// of their own: LIVI has no icon for the first two, its music note stands for a
/// volume above, and the top row's phone and USB are drawn for 18 pixels: each
/// line lies in one row or column of them.
const BAR_ICONS: &[(&str, &str)] = &[
    ("bar-android-auto", "logo-android-auto"),
    ("bar-carplay", "logo-apple-carplay"),
    ("bar-music", "music-note"),
    // Media: a film on a stick; LIVI has a monitor there, which stands for other things too.
    ("film", "video"),
    ("link-phone", "mobile-status"),
    ("link-usb", "usb-status"),
];

/// The small panel's font weights (text, strong, bold) from `theme.conf`: ours,
/// then the owner's in `local/`, which need not have every line.
fn font_weights(assets: &std::path::Path) -> [i32; 3] {
    const KEYS: [&str; 3] = ["font-weight-text", "font-weight-strong", "font-weight-bold"];
    let mut weights = [0; 3];
    for path in [assets.join("theme.conf"), assets.join("local/theme.conf")] {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let known = line.split_once('=').and_then(|(key, value)| {
                let weight = value.trim().parse().ok().filter(|w| (100..=900).contains(w))?;
                Some((KEYS.iter().position(|k| *k == key.trim())?, weight))
            });
            let Some((i, weight)) = known else {
                panic!("{}: {line:?} is not one of {KEYS:?} with 100 to 900", path.display());
            };
            weights[i] = weight;
        }
    }
    assert!(!weights.contains(&0), "ui/assets/theme.conf lacks one of {KEYS:?}");
    weights
}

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
        let local = LOCAL_ICONS
            .iter()
            .find(|(name, _)| name == n)
            .map(|(_, file)| dir.join("../assets/local/icons").join(format!("{file}.svg")))
            .filter(|path| path.is_file());
        let path = local.unwrap_or_else(|| dir.join(format!("{n}.svg")));
        println!("cargo:rerun-if-changed={}", path.display());
        writeln!(
            table,
            "    ({n:?}, include_bytes!({:?})),",
            path.display().to_string()
        )
        .unwrap();
    }
    for (name, file) in BAR_ICONS {
        let path = dir.join("../assets/local/icons").join(format!("{file}.svg"));
        if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
            writeln!(table, "    ({name:?}, include_bytes!({:?})),", path.display().to_string()).unwrap();
        }
    }
    table.push_str("];\n");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("icons.rs");
    std::fs::write(out, table).unwrap();

    // OpenP2000: the phone logos, the pictures on Home and the font, where this
    // machine has its own (not in the repository, ui/assets/README.md); without
    // them the UI has icons, its own pictures of a car and Roboto.
    let assets = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("ui/assets");
    println!("cargo:rerun-if-changed={}", assets.display());
    let mut logos = String::new();
    for (name, file) in [
        ("CARPLAY", "carplay.png"),
        ("ANDROID_AUTO", "android-auto.png"),
        ("HOME_SEDAN", "home-sedan.png"),
        ("HOME_SUMMER", "home-summer.png"),
        ("HOME_WINTER", "home-winter.png"),
    ] {
        let own = assets.join("local").join(file);
        let path = if own.is_file() { own } else { assets.join(file) };
        let value = if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
            format!("Some(include_bytes!({:?}))", path.display().to_string())
        } else {
            "None".into()
        };
        writeln!(logos, "pub static {name}: Option<&[u8]> = {value};").unwrap();
    }
    writeln!(logos, "pub static FONT_WEIGHTS: [i32; 3] = {:?};", font_weights(&assets)).unwrap();
    // One family, a file for each weight.
    let mut fonts: Vec<_> = std::fs::read_dir(assets.join("local"))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "ttf"))
        .collect();
    fonts.sort();
    logos.push_str("pub static FONTS: &[&[u8]] = &[\n");
    for path in fonts {
        println!("cargo:rerun-if-changed={}", path.display());
        writeln!(logos, "    include_bytes!({:?}),", path.display().to_string()).unwrap();
    }
    logos.push_str("];\n");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("logos.rs");
    std::fs::write(out, logos).unwrap();
}
