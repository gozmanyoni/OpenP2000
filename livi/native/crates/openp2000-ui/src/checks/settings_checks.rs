// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// From the settings root: open Appearance, push Dark Mode twice with the
/// controller and touch its box once (the P2000 tree has no such row: CarPlay,
/// Auto Connect there, and the file of kept settings is read back after). Each push flips the value, keeps the
/// page and the focus, and changes the drawn box; back on the root after.
pub(crate) fn toggle_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let (page, label) = if Profile::detect().p2000 { ("Android Auto & Apple CarPlay", "Auto Connect") } else { ("Appearance", "Dark Mode") };
    let appearance = index_of(page).ok_or("no page with a checkbox")?;
    // Back is focus stop 0 on every page: row i is focus stop i + 1.
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    for _ in 0..=appearance {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), page);
    let row = index_of(label).ok_or("no checkbox row")?;
    let checked = || c.borrow().rows[row].checked;
    let focus = row as i32 + 1; // Back is focus stop 0
    for _ in 0..focus {
        tap(ui, "Down")?;
    }
    assert_eq!(ui.global::<Focus>().get_main_index(), focus);
    let before = checked();
    let off = capture("toggle-before")?;
    tap(ui, "Enter")?;
    assert_eq!(checked(), !before, "a push on a checkbox flips it");
    assert_eq!(ui.global::<Focus>().get_main_index(), focus, "the focus stays on the row");
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), page);
    let on = capture("toggle-after")?;
    assert_ne!(
        off["frame_fingerprint"], on["frame_fingerprint"],
        "the box is drawn differently"
    );
    tap(ui, "Enter")?;
    assert_eq!(checked(), before, "a second push flips it back");
    let back = capture("toggle-again")?;
    assert_eq!(off["frame_fingerprint"], back["frame_fingerprint"]);
    ui.global::<SettingsState>().invoke_toggle(row as i32);
    assert_eq!(checked(), !before, "touching the box flips it");
    ui.global::<SettingsState>().invoke_toggle(row as i32);
    assert_eq!(checked(), before);
    if Profile::detect().p2000 {
        kept_checks(ui, c, row, capture)?;
    }
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// The back chevron of the main settings page, as on its child pages: the
/// first focus stop, where the page opens; a push on it, a touch on it and
/// the Back key all lead to Home. A child page's chevron, pushed or touched,
/// leads one page up. From and back to the settings root.
pub(crate) fn settings_back_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let s = ui.global::<SettingsState>();
    let f = ui.global::<Focus>();
    let open = |ui: &AppWindow| -> Result<(), String> {
        tap(ui, "Home")?;
        turn_to(ui, HomeTile::Settings)?;
        tap(ui, "Enter")
    };
    let at_root = || {
        assert_eq!(ui.get_page(), Page::Settings);
        assert!(c.borrow().route.is_empty());
        assert!(s.get_can_back(), "the main page has the chevron");
        assert_eq!(s.get_focus_base(), 1, "and it is a focus stop");
        assert_eq!(
            (f.get_zone(), f.get_main_index()),
            (FocusZone::Main, 0),
            "on Back, as every page starts"
        );
    };
    let at_home = |name: &str, capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>| -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!((ui.get_page(), f.get_main_index()), (Page::Home, 0));
        assert_eq!(capture(name)?["frame_fingerprint"], home["frame_fingerprint"]);
        Ok(())
    };
    // The knob: the chevron is where the page opens, the rows follow it,
    // and turning back stops on it. A push on it: Home.
    open(ui)?;
    at_root();
    let on_back = capture("settings-back-focused")?;
    tap(ui, "Down")?;
    assert_eq!(f.get_main_index(), 1, "the first row");
    let on_row = capture("settings-back-row")?;
    assert_ne!(on_back["frame_fingerprint"], on_row["frame_fingerprint"], "the chevron shows its focus");
    tap(ui, "Up")?;
    tap(ui, "Up")?;
    assert_eq!(f.get_main_index(), 0);
    tap(ui, "Enter")?;
    at_home("settings-back-push", capture)?;
    // A touch on it: Home, wherever the focus is.
    open(ui)?;
    tap(ui, "Down")?;
    tap(ui, "Down")?;
    s.invoke_back();
    at_home("settings-back-touch", capture)?;
    // The Back key: Home, as before.
    open(ui)?;
    tap(ui, "Down")?;
    tap(ui, "Escape")?;
    at_home("settings-back-key", capture)?;
    // A child page: its chevron, pushed or touched, leads one page up.
    open(ui)?;
    down_enter(ui, 1)?;
    assert!(!c.borrow().route.is_empty());
    assert_eq!(f.get_main_index(), 0);
    tap(ui, "Enter")?;
    at_root();
    down_enter(ui, 1)?;
    tap(ui, "Down")?;
    s.invoke_back();
    at_root();
    Ok(())
}

/// `--check`: the file of settings kept across a power-off, in the output directory.
pub(crate) fn kept_test_files(output: &Path) -> std::io::Result<()> {
    use livi_ui_model::settings::kept;
    let dir = output.join("kept-settings-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var(kept::FILE_ENV, dir.join("state/ui-settings.conf"));
        std::env::set_var(kept::DEBOUNCE_ENV, "200");
    }
    Ok(())
}

/// On the P2000's CarPlay page, focus on Auto Connect (row `auto`), after its
/// four pushes: the file of kept settings holds the switch as it is now, in
/// one write. Then the music volume, turned down ten steps on its own page:
/// one more write, with the last level. Back on the CarPlay page after.
pub(crate) fn kept_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    auto: usize,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::kept;
    let file = kept::file().ok_or("no kept settings test file")?;
    let lines = || -> Vec<String> {
        std::fs::read_to_string(&file).unwrap_or_default().lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect()
    };
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let labels: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    assert_eq!(labels, ["Wireless Android Auto", "Wireless CarPlay", "Auto Connect", "Phone Appearance", "Music volume", "Navigation volume", "Voice assistant volume", "Call volume", "Driving side"]);
    assert!(kept::wait_idle(Duration::from_secs(5)));
    let on = c.borrow().rows[auto].checked;
    assert_eq!(lines(), [format!("autoConn={on}")], "the four pushes, one line");
    let written = kept::writes();
    assert!((1..=4).contains(&written), "{written}");
    // Music volume: its own page, ten steps down.
    let music = index_of("Music volume").ok_or("no Music volume row")?;
    for _ in 0..(music - auto) {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Music volume");
    capture("settings-carplay-volume")?;
    let before = c.borrow().state["config"]["audioVolume"].as_f64();
    for _ in 0..10 {
        c.borrow_mut().adjust(ui, -1);
    }
    let level = c.borrow().state["config"]["audioVolume"].as_f64().ok_or("the knob does not change the level")?;
    assert_ne!(Some(level), before);
    assert!(kept::wait_idle(Duration::from_secs(5)));
    assert_eq!(lines(), [format!("autoConn={on}"), format!("audioVolume={level:.2}")]);
    assert_eq!(kept::writes(), written + 1, "ten steps, one write");
    assert!(!file.with_extension("conf.tmp").exists());
    tap(ui, "Escape")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Android Auto & Apple CarPlay");
    Ok(())
}

/// The settings trees: LIVI's (`OPENP2000_PROFILE=full`), the P2000's and the
/// P2000's with the Developer page, from the model; then, on the screen, the
/// tree this system has (`Profile::detect`), each section drawn
/// (`settings-*.png`), and the Developer page with its flag. From and back
/// to the settings root, focus on its first stop (Back).
pub(crate) fn profile_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let root_labels = |settings: &Settings| -> Vec<String> {
        match settings.screen(&[], &Controller::stand_alone_state(), &Strings::new("en")) {
            Some(Screen::List { rows, .. }) => rows.into_iter().map(|r| r.label).collect(),
            _ => Vec::new(),
        }
    };
    let tree = |p: Profile| Settings::new(profile::apply_as(raw_schema(), p));
    let full = tree(Profile::FULL);
    let p2000 = tree(Profile { p2000: true, developer: false });
    let developer = tree(Profile { p2000: true, developer: true });
    let sections = ["Connections", "Android Auto & Apple CarPlay", "Car", "Media", "Audio", "Screen", "System"];
    assert_eq!(root_labels(&full), ["Devices", "General", "Car", "Audio", "Video", "Appearance", "System"]);
    assert!(full.find(&["general", "screenSettings"]).is_some());
    assert!(full.find(&["video", "clusterVideo"]).is_some());
    assert_eq!(root_labels(&p2000), sections);
    assert!(p2000.find(&["general"]).is_none() && p2000.find(&["appearance"]).is_none());
    for key in ["autoConn", "appearanceMode", "audioVolume", "navVolume", "voiceAssistantVolume", "callVolume", "hand"] {
        assert!(p2000.find(&["carplay", key]).is_some(), "{key} is on the CarPlay page");
    }
    assert!(p2000.find(&["car", "autoSwitchOnReverse"]).is_some());
    for at in [["screen", "openp2000Picture.screenBrightness"], ["screen", picture::CAMERA], ["car", "openp2000ReverseVolume.music"]] {
        assert!(p2000.find(&at).is_some(), "{at:?}");
    }
    assert!(p2000.find(&["car", "carType"]).is_none() && p2000.find(&["car", "speedUnit"]).is_none());
    let system = match p2000.find(&["system"]).and_then(|at| p2000.screen(&at, &Controller::stand_alone_state(), &Strings::new("en"))) {
        Some(Screen::List { rows, .. }) => rows.into_iter().map(|r| r.label).collect(),
        _ => Vec::new(),
    };
    assert_eq!(system.first().map(String::as_str), Some("About"), "{system:?}");
    assert_eq!(system.last().map(String::as_str), Some("Restart System"), "Restart is last: {system:?}");
    assert!(p2000.find(&["audio", "callAudio"]).is_none() && p2000.find(&["callAudio"]).is_none(), "no Call quality page");
    assert_eq!(p2000.find(&["audio", dsp_eq::ROUTE]).map(|_| ()), Some(()), "Audio holds the Equalizer");
    assert!(p2000.find(&["audio", "openp2000Volume.overall"]).is_some(), "and the overall volume");
    assert!(p2000.find(&[profile::DEVELOPER_ROUTE]).is_none());
    assert_eq!(root_labels(&developer), [&sections[..], &["Developer"][..]].concat());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "general", "keyBindings"]).is_some());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "video", "mainVideo"]).is_some());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "car", "hand"]).is_none(), "the driving side is on the CarPlay page");
    assert!(developer.find(&["carplay", "hand"]).is_some());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "general", "connections", "carName"]).is_some());

    // On the screen: the tree this system has.
    let detected = Profile::detect();
    let shown: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    assert_eq!(shown, root_labels(if detected.p2000 { if detected.developer { &developer } else { &p2000 } } else { &full }));
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    if !detected.p2000 {
        return Ok(());
    }
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    for (label, name) in [
        ("Connections", "settings-devices"),
        ("Android Auto & Apple CarPlay", "settings-carplay"),
        ("Car", "settings-car"),
        ("Audio", "settings-audio"),
        ("Screen", "settings-screen"),
        ("System", "settings-system"),
    ] {
        down_enter(ui, 1 + index_of(label).ok_or(label)?)?;
        assert_eq!(ui.global::<SettingsState>().get_title().as_str(), label);
        capture(name)?;
        if label == "Screen" {
            look_checks(ui, c, capture)?;
            picture_page_checks(ui, c, "Screen", "SCREEN", capture)?;
            let node = c.borrow().rows.iter().find(|r| r.label == "Camera").ok_or("no Camera row")?.node;
            c.borrow_mut().open_touch(ui, node);
            picture_page_checks(ui, c, "Camera", "CAMERA", capture)?;
            c.borrow_mut().back(ui);
            assert_eq!(ui.global::<SettingsState>().get_title().as_str(), label);
        }
        // Visit read-only choice and level pages without activating any option.
        if matches!(label, "Car" | "Android Auto & Apple CarPlay") {
            let children: Vec<_> = c.borrow().rows.iter().enumerate()
                .filter(|(_, row)| row.enabled && matches!(row.label.as_str(),
                    "Phone Appearance" | "Music volume" | "Navigation volume" |
                    "Voice assistant volume" | "Call volume" | "Driving side" |
                    "Reverse camera" | "Reverse condition" | "Front camera time out" |
                    "Dedicated right view" | "Reverse Guidelines" | "Reverse radar"))
                .map(|(i, row)| (i, row.label.to_ascii_lowercase().replace(' ', "-")))
                .collect();
            for (index, slug) in children {
                ui.global::<Focus>().set_main_index((index + 1) as i32);
                tap(ui, "Enter")?;
                assert!(matches!(ui.global::<SettingsState>().get_kind(), ScreenKind::Select | ScreenKind::Slider));
                // (with some themes a page opens on the choice that is set)
                if !look_setting::current().starts_on_rows() {
                    ui.global::<Focus>().set_main_index(1);
                }
                capture(&format!("amber-{slug}"))?;
                c.borrow_mut().back(ui);
                assert_eq!(ui.global::<SettingsState>().get_title().as_str(), label);
            }
        }
        tap(ui, "Escape")?;
        assert!(c.borrow().route.is_empty());
        for _ in 0..12 {
            tap(ui, "Up")?;
        }
    }
    // The Developer page, as with its flag: the tree swapped for this part.
    let live = c.borrow_mut().settings.take();
    c.borrow_mut().settings = std::cell::OnceCell::from(developer);
    c.borrow_mut().settings_screen(ui);
    down_enter(ui, 1 + index_of("Developer").ok_or("no Developer row")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Developer");
    capture("settings-developer")?;
    // Developer > Car: what is set once for the car; no MCU rows (they are on Car).
    down_enter(ui, 1 + index_of("Car").ok_or("no Developer > Car row")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Car");
    let car: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    for label in ["Fuel Type", "CarPlay Dock"] {
        assert!(car.iter().any(|l| l == label), "{label} is on Developer > Car: {car:?}");
    }
    for label in ["Car Setting", "Reverse camera", "Reverse condition", "Steering Wheel Position", "Driving side"] {
        assert!(car.iter().all(|l| l != label), "{label} is not on Developer > Car: {car:?}");
    }
    capture("settings-developer-car")?;
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    c.borrow_mut().settings = live.map_or_else(std::cell::OnceCell::new, std::cell::OnceCell::from);
    c.borrow_mut().settings_screen(ui);
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    assert_eq!(index_of("Developer").is_some(), detected.developer, "the tree this system has again");
    Ok(())
}

/// What Settings > System > About says about this build: LIVI's credits and
/// version from the crate, OpenP2000's own version (`OPENP2000_VERSION`, default
/// 0.2.0), our commit and its date from `platform/p2000/build.sh`
/// (`OPENP2000_BUILD_SHA`, `OPENP2000_BUILD_DATE`; "dev" and a dash without), and
/// the placeholder source address (`OPENP2000_SOURCE_URL`, see `view.rs`).
pub(crate) fn about_facts() -> livi_ui_model::settings::view::Facts {
    let year = option_env!("OPENP2000_BUILD_DATE").and_then(|d| d.get(..4)).filter(|y| *y > "2025");
    livi_ui_model::settings::view::Facts {
        name: env!("CARGO_PKG_DESCRIPTION").into(),
        homepage: livi_ui_model::settings::view::OPENP2000_SOURCE_URL.into(),
        source: livi_ui_model::settings::view::OPENP2000_SOURCE_URL.into(),
        copyright: year.map_or("© 2025 Lasse Heitgres".into(), |y| format!("© 2025–{y} Lasse Heitgres")),
        license: env!("CARGO_PKG_LICENSE").into(),
        version: env!("CARGO_PKG_VERSION").into(),
        sha: option_env!("OPENP2000_BUILD_SHA").unwrap_or("dev").into(),
        build_date: option_env!("OPENP2000_BUILD_DATE").unwrap_or_default().into(),
        openp2000_version: option_env!("OPENP2000_VERSION").unwrap_or("0.2.0").into(),
        openp2000_copyright: match year.filter(|y| *y > "2026") {
            Some(y) => format!("© 2026–{y} Yoni Gozman (OpenP2000)"),
            None => "© 2026 Yoni Gozman (OpenP2000)".into(),
        },
        ..Default::default()
    }
}

/// `--check`: a mock of the files About reads (`OPENP2000_INFO_ROOT`), written
/// into the output directory the way the unit has them.
pub(crate) fn info_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("info-test");
    let _ = std::fs::remove_dir_all(&dir);
    let put = |path: &str, content: &str| -> std::io::Result<()> {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, content)
    };
    put("proc/sys/kernel/osrelease", "6.12.118-p2000\n")?;
    put("proc/device-tree/p2000,kernel-id", "eb99c8a1e4f992db7a3e6540bec54a2b97f8f3b7b58b5e003957c2a0028acde9\0")?;
    put(
        "newroot/etc/p2000-root-nand",
        "variant=nand\nsource_sha256=896c25c4037999390826ca361bd2c739576ef5b53611d3981985ca53d91fc161\nmodules_sha256=8f1ced09\nkernel_ids=ae9ee292 eb99c8a1 \nmcu_ready=1\nstate_flash=1\n",
    )?;
    put(
        "var/log/mcu.log",
        "listening on /dev/ttyS2 (receive only), GPIO 5 reverse input off\n   2.047 rx 13/32 seq 00: fa 00 13 32 10 62 6d 77 43 af  version \"bmwCIC_250707B000..\"\n   2.100 rx 13/30 seq 01: fa 01 13 30 00 af  end of announcements\n",
    )?;
    put(
        "dev/kmsg",
        "6,120,5000000,-;Bluetooth: hci0: RTL: examining hci_ver=0a hci_rev=000b lmp_ver=0a lmp_subver=8761\n6,122,5200000,-;Bluetooth: hci0: RTL: loading rtl_bt/rtl8761b_fw.bin\n6,124,5400000,-;Bluetooth: hci0: RTL: fw version 0xdfc6d922\n6,200,9000000,-;rtw_8821cu 2-1:1.0: Firmware version 24.11.0, H2C version 12\n",
    )?;
    put("newroot/var/lib/dpkg/status", "Package: bluez\nStatus: install ok installed\nVersion: 5.82-1\n\n")?;
    // a fake passphrase: shown only on Web interface after "Show Wi-Fi password"
    put("carry/hostapd.conf", "interface=wlan0\nssid=OpenP2000-CIC\nwpa_passphrase=FAKE-not-shown-1234\n")?;
    put("proc/uptime", "7512.31 14000.00\n")?;
    std::fs::create_dir_all(dir.join("sys/class/net/wlan0/device"))?;
    std::os::unix::fs::symlink(
        "../../../../../bus/usb/drivers/rtw_8821cu",
        dir.join("sys/class/net/wlan0/device/driver"),
    )?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe { std::env::set_var("OPENP2000_INFO_ROOT", &dir) };
    Ok(())
}

/// Settings > System > About on the mock tree: every value shown, the credits
/// kept, then scrolled with the knob to the end.
pub(crate) fn about_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("About").ok_or("About")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "About");
    let value = |label: &str| {
        c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone())
    };
    assert_eq!(value("Kernel").as_deref(), Some("6.12.118-p2000"));
    assert_eq!(value("Kernel image").as_deref(), Some("eb99c8a1"));
    assert_eq!(value("Root image").as_deref(), Some("nand · 896c25c4"));
    assert_eq!(value("MCU firmware").as_deref(), Some("bmwCIC_250707B000"));
    assert_eq!(value("Bluetooth chip").as_deref(), Some("RTL8761B"));
    assert_eq!(value("Bluetooth firmware").as_deref(), Some("0xdfc6d922"));
    assert_eq!(value("BlueZ").as_deref(), Some("5.82"));
    assert_eq!(value("Wi-Fi driver").as_deref(), Some("rtw_8821cu"));
    assert_eq!(value("Wi-Fi firmware").as_deref(), Some("24.11.0"));
    assert_eq!(value("Wi-Fi network").as_deref(), Some("OpenP2000-CIC"));
    assert_eq!(value("Uptime").as_deref(), Some("2 h 5 min"));
    assert!(c.borrow().rows.iter().any(|r| r.value.contains("Lasse Heitgres")), "the LIVI credit stays");
    assert_eq!(value("OpenP2000").map(|v| v.starts_with("0.2.0")), Some(true), "OpenP2000's own version");
    assert_eq!(value("LIVI").as_deref(), Some(env!("CARGO_PKG_VERSION")), "LIVI's version beside it");
    assert_eq!(value("Copyright").as_deref(), Some("© 2026 Yoni Gozman (OpenP2000)"));
    assert!(value("LIVI copyright").is_some_and(|v| v.contains("Lasse Heitgres")));
    assert_eq!(value("URL").as_deref(), Some("https://github.com/gozmanyoni/OpenP2000"), "OpenP2000's own (placeholder) address");
    assert_eq!(value("Source code").as_deref(), Some("https://github.com/gozmanyoni/OpenP2000"));
    assert_eq!(value("Based on").as_deref(), Some("LIVI by Lasse Heitgres (https://github.com/f-io/LIVI)"));
    assert_eq!(value("License").as_deref(), Some(env!("CARGO_PKG_LICENSE")));
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "no passphrase");
    let top = capture("about-1")?;
    let n = c.borrow().rows.len();
    for _ in 0..n / 2 {
        tap(ui, "Down")?;
    }
    let middle = capture("about-2")?;
    for _ in 0..n {
        tap(ui, "Down")?;
    }
    // Every row is a knob stop (Back is 0) and the list scrolls with the focus: the
    // last row is reached and drawn (`focus-rows`), not left below the screen.
    assert_eq!(ui.global::<Focus>().get_main_index(), n as i32, "the focus is on the last row");
    assert_eq!(ui.global::<SettingsState>().get_focus_rows().row_count(), n, "one stop per row");
    let end = capture("about-3")?;
    assert_ne!(top["frame_fingerprint"], middle["frame_fingerprint"], "scrolled half way");
    assert_ne!(middle["frame_fingerprint"], end["frame_fingerprint"], "scrolled to the end");
    tap(ui, "Escape")?;
    for _ in 0..n + 2 {
        tap(ui, "Up")?;
    }
    tap(ui, "Escape")?;
    Ok(())
}

/// `--check`: a fake `openp2000-services` (it writes the pairing code like the server) and a fake
/// server file in the output directory, so that Settings > System > Web interface exists and its
/// effects can be read back. The page is hidden where the server is not installed.
pub(crate) fn web_setting_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("web-setting-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let ctl = dir.join("openp2000-services");
    std::fs::write(
        &ctl,
        "echo \"$@\" >> \"$0.calls\"\nif [ \"$1\" = start ]; then mkdir -p \"$0.run\"; echo 482913 > \"$0.run/pair-code\"; else rm -rf \"$0.run\"; fi\n",
    )?;
    std::fs::write(dir.join("openp2000-webui"), "")?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_WEBUI_CTL", &ctl);
        std::env::set_var("OPENP2000_WEBUI_BIN", dir.join("openp2000-webui"));
        std::env::set_var("OPENP2000_WEBUI_FILE", dir.join("state/webui.conf"));
        std::env::set_var("OPENP2000_WEBUI_PAIR", dir.join("openp2000-services.run/pair-code"));
    }
    Ok(())
}

/// Settings > System > Web interface: off by default with "-" for address and code, the switch
/// writes the file and starts the server (the code and the addresses then show), off again, and
/// a start that fails (the reason shows in the Status row).
pub(crate) fn web_setting_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::web_setting;
    let dir = std::env::var_os("OPENP2000_WEBUI_CTL")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("no web setting test files")?;
    let file = dir.join("state/webui.conf");
    let calls = || std::fs::read_to_string(dir.join("openp2000-services.calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    let title = || ui.global::<SettingsState>().get_title().to_string();
    // root -> System -> Web interface
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("Web interface").ok_or("no Web interface row (the server is there)")?)?;
    assert_eq!(title(), "Web interface");
    let labels: Vec<String> = c.borrow().rows.iter().filter(|r| r.kind != ModelRowKind::Info).map(|r| r.label.clone()).collect();
    assert_eq!(labels, ["Web interface", "Show Wi-Fi password", "Status", "Address", "Or by number", "Pairing code"]);
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "no passphrase before the push");
    assert_eq!(value_of("Status").as_deref(), Some("Off"));
    assert_eq!(value_of("Address").as_deref(), Some("-"), "off by default: nothing to show");
    assert_eq!(value_of("Pairing code").as_deref(), Some("-"));
    assert!(!file.exists() && calls().is_empty(), "nothing written or started before a change");
    capture("web-interface-off")?;
    // the switch is the first row (Back is focus stop 0)
    down_enter(ui, 1)?;
    assert!(web_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(std::fs::read_to_string(&file)?, web_setting::render(true));
    assert!(!file.with_extension("conf.tmp").exists(), "temporary file renamed away");
    assert_eq!(calls(), "start web\n");
    assert_eq!(value_of("Status").as_deref(), Some("On"));
    assert_eq!(value_of("Address").as_deref(), Some("http://openp2000.local  (not https)"));
    assert_eq!(value_of("Or by number").as_deref(), Some("http://192.168.43.1"));
    assert_eq!(value_of("Pairing code").as_deref(), Some("482913"));
    assert_eq!(title(), "Web interface", "no status text after a good start");
    capture("web-interface-on")?;
    tap(ui, "Enter")?;
    assert!(web_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(std::fs::read_to_string(&file)?, web_setting::render(false));
    assert_eq!(calls(), "start web\nstop web\n");
    assert_eq!(value_of("Pairing code").as_deref(), Some("-"), "the code goes with the server");
    assert_eq!(value_of("Status").as_deref(), Some("Off"));
    // a start that fails is shown with the script's reason (here the unit's of 2026-12-09)
    std::fs::write(
        dir.join("openp2000-services"),
        "mkdir -p \"$0.run\"; echo 'nice: not found' > \"$0.run/error\"\necho \"openp2000-services: web: could not start: nice: not found (log /run/openp2000-webui.log)\" >&2; exit 1\n",
    )?;
    tap(ui, "Enter")?;
    assert!(web_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Web interface - could not start");
    assert_eq!(value_of("Status").as_deref(), Some("Failed: nice: not found"));
    assert_eq!(value_of("Pairing code").as_deref(), Some("-"));
    capture("web-interface-error")?;
    // Show Wi-Fi password: a knob stop; the push shows the network and its passphrase
    // (the fixture's fake one) until the page is left.
    let show = index_of("Show Wi-Fi password").ok_or("no Show Wi-Fi password row")?;
    ui.global::<Focus>().set_main_index(1 + show as i32);
    capture("web-interface-wifi-hidden")?;
    tap(ui, "Enter")?;
    assert!(web_setting::wifi_shown());
    assert_eq!(value_of("Wi-Fi network").as_deref(), Some("OpenP2000-CIC"));
    assert_eq!(value_of("Wi-Fi password").as_deref(), Some("FAKE-not-shown-1234"));
    assert_eq!(index_of("Hide Wi-Fi password"), Some(show), "the focus stays on the button, now Hide");
    assert_eq!(ui.global::<Focus>().get_main_index(), 1 + show as i32);
    capture("web-interface-wifi-shown")?;
    // leaving the page hides it again; back in, the button is there again
    tap(ui, "Escape")?;
    assert!(!web_setting::wifi_shown(), "hidden once the page is left");
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "not on System");
    down_enter(ui, 1 + index_of("Web interface").ok_or("Web interface")?)?;
    assert_eq!(title(), "Web interface - could not start");
    assert!(index_of("Show Wi-Fi password").is_some() && index_of("Wi-Fi password").is_none());
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "hidden on re-entry");
    // leave: Back twice to the root
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// `--check`: a fake `p2000-mcu-ready` and the car settings files in the
/// output directory, so that the Car Setting page exists and its effects can
/// be read back. The page is hidden where the tool is not installed.
pub(crate) fn car_setting_test_files(output: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = output.join("car-setting-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let tool = dir.join("p2000-mcu-ready");
    std::fs::write(
        &tool,
        "#!/bin/sh\necho \"$@\" >> \"$0.calls\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --settings-file ] && f=$2; shift; done\ngrep '^0x' \"$f\" | tr '\\n' ' ' >> \"$0.calls\"; echo >> \"$0.calls\"\n",
    )?;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(
        dir.join("etc-car-settings.conf"),
        "0x83=1\n0x8A=2\n0x84=0\n0x87=0\n0x93=1\n0x94=1\n",
    )?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_MCU_READY", &tool);
        std::env::set_var("OPENP2000_CAR_SETTINGS_FILE", dir.join("state/car-settings.conf"));
        std::env::set_var("OPENP2000_CAR_SETTINGS_DEFAULT", dir.join("etc-car-settings.conf"));
        std::env::set_var(tyres::FILE_ENV, dir.join("state/tyres.conf"));
        std::env::set_var(car_picture::FILE_ENV, dir.join("state/car-picture.conf"));
        std::env::set_var(look_setting::FILE_ENV, dir.join("state/theme.conf"));
        std::env::set_var(telemetry_setting::FILE_ENV, dir.join("state/telemetry.conf"));
        std::env::set_var(camera_format::FILE_ENV, dir.join("state/revcam.conf"));
        std::env::set_var(camera_view::DRIVER_ENV, dir.join("revcam-view"));
        std::env::set_var(camera_view::DRIVER_SHARPNESS_ENV, dir.join("revcam-sharpness"));
        std::env::set_var(picture::FILE_ENV, dir.join("state/picture.conf"));
        std::env::set_var(reverse_volume::FILE_ENV, dir.join("state/reverse-volume.conf"));
        std::env::set_var(faults_setting::TEXTS_ENV, dir.join("fault-texts.txt"));
    }
    Ok(())
}

/// Settings > Car > Car Setting: the six stock rows with the image's values,
/// choose Gear Position -> Reverse State with the controller and Front camera
/// time out -> 15S, then read back the file written (atomically, all six
/// lines) and the tool's one call each (`--settings-only --send`).
/// The P2000 tree has no such page: `car_rows_checks`.
pub(crate) fn car_setting_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::car_setting;
    let dir = std::env::var_os("OPENP2000_MCU_READY")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("no car setting test files")?;
    let file = dir.join("state/car-settings.conf");
    let calls = || std::fs::read_to_string(dir.join("p2000-mcu-ready.calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| {
        c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone())
    };
    let down = |ui: &AppWindow, n: usize| -> Result<(), String> {
        for _ in 0..n {
            tap(ui, "Down")?;
        }
        Ok(())
    };
    // root -> Car -> Car Setting
    let car = index_of("Car").ok_or("no Car row")?;
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    down(ui, car + 1)?; // Back is focus stop 0
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Car");
    if Profile::detect().p2000 {
        return car_rows_checks(ui, c, capture);
    }
    let page = index_of("Car Setting").ok_or("no Car Setting row (the tool is there)")?;
    down(ui, page + 1)?; // Back is focus stop 0
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Car Setting");
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let labels: Vec<String> = c.borrow().rows.iter().filter(|r| r.kind != ModelRowKind::Info).map(|r| r.label.clone()).collect();
    assert_eq!(
        labels,
        ["Reverse camera", "Reverse condition", "Front camera time out", "Dedicated right view", "Reverse Guidelines", "Reverse radar"]
    );
    let shown: Vec<_> = labels.iter().map(|l| value_of(l).unwrap_or_default()).collect();
    assert_eq!(
        shown,
        ["Aftermarket camera", "Gear Position", "0s", "Off", "On", "On"],
        "the image's default file is shown"
    );
    assert!(!file.exists() && calls().is_empty(), "nothing written or sent before a change");
    capture("car-setting")?;
    // Reverse condition: open the list, Down to Reverse State (option 1), push
    let cond = index_of("Reverse condition").ok_or("no Reverse condition row")?;
    let focus = cond as i32 + 1;
    down(ui, focus as usize)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Reverse condition");
    capture("car-setting-choice")?;
    tap(ui, "Down")?; // option 0 is the first stop after Back
    tap(ui, "Down")?; // Reverse State
    tap(ui, "Enter")?;
    assert!(title().starts_with("Car Setting"), "back on the list");
    assert!(car_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(value_of("Reverse condition").as_deref(), Some("Reverse State"));
    assert_eq!(std::fs::read_to_string(&file)?.lines().filter(|l| l.starts_with("0x")).collect::<Vec<_>>(),
        ["0x83=1", "0x8A=1", "0x84=0", "0x87=0", "0x93=1", "0x94=1"]);
    assert!(!file.with_extension("conf.tmp").exists(), "temporary file renamed away");
    assert_eq!(calls().lines().count(), 2, "one call: argument line and its settings line");
    assert!(calls().starts_with(&format!("--settings-only --send --settings-file {}\n", file.display())), "{}", calls());
    assert_eq!(title(), "Car Setting - sent", "status in the title");
    // Front camera time out: 15S is option 3 of 7
    let t = index_of("Front camera time out").ok_or("no timeout row")?;
    let to_row = (t as i32 + 1) - ui.global::<Focus>().get_main_index();
    for _ in 0..(to_row.max(0)) {
        tap(ui, "Down")?;
    }
    for _ in 0..(-to_row).max(0) {
        tap(ui, "Up")?;
    }
    tap(ui, "Enter")?;
    for _ in 0..4 {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert!(car_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(value_of("Front camera time out").as_deref(), Some("15s"));
    let text = std::fs::read_to_string(&file)?;
    assert!(text.contains("0x84=3\n") && text.contains("0x8A=1\n") && text.ends_with("0x94=1\n"), "{text}");
    assert_eq!(calls().lines().count(), 4, "a second call");
    capture("car-setting-changed")?;
    // a failing tool is shown, the choice stays saved
    std::fs::write(dir.join("p2000-mcu-ready"), "#!/bin/sh\nexit 3\n")?;
    let radar = index_of("Reverse radar").ok_or("no radar row")?;
    let from = ui.global::<Focus>().get_main_index();
    for _ in 0..((radar as i32 + 1) - from).max(0) {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    tap(ui, "Down")?; // Off
    tap(ui, "Enter")?;
    assert!(car_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(value_of("Reverse radar").as_deref(), Some("Off"));
    assert_eq!(title(), "Car Setting - not sent: the port cannot transmit");
    capture("car-setting-error")?;
    // leave: Back twice to the root
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// The page Screen and its page Camera: three rows at 0 %, 5 % a detent, clamped at
/// 50 % either way, written to the file. Begins and ends on the page.
pub(crate) fn picture_page_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    page: &str,
    keys: &str,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let s = ui.global::<SettingsState>();
    let slug = keys.to_ascii_lowercase();
    let text = || ui.global::<SettingsState>().get_level_text().to_string();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    // (the page Screen may begin with the theme: `look_checks`)
    let theme = usize::from(c.borrow().rows.first().is_some_and(|r| r.label == "Theme"));
    let shown = || -> Vec<(String, String)> { c.borrow().rows.iter().skip(theme).map(|r| (r.label.clone(), r.value.clone())).collect() };
    let row = |label: &str, value: &str| (label.to_string(), value.to_string());
    assert_eq!(title(), page);
    let mut rows = vec![row("Brightness", "0 %"), row("Contrast", "0 %"), row("Saturation", "0 %")];
    if keys == "SCREEN" {
        rows.push(row("Camera", ""));
    } else {
        rows.push(row("Sharpness", "0 %"));
    }
    assert_eq!(shown(), rows);
    capture(&format!("picture-{slug}"))?;
    ui.global::<Focus>().set_main_index(theme as i32 + 2);
    tap(ui, "Enter")?;
    assert_eq!((s.get_kind(), title(), text()), (ScreenKind::Slider, "Contrast".into(), "0 %".into()));
    tap(ui, "Down")?;
    tap(ui, "Enter")?;
    assert!(ui.global::<Focus>().get_editing());
    for want in ["+5 %", "+10 %"] {
        tap(ui, "Right")?;
        assert_eq!(text(), want, "one detent");
    }
    capture(&format!("picture-{slug}-contrast"))?;
    assert!(std::fs::read_to_string(picture::file_path())?.contains(&format!("{keys}_CONTRAST=10\n")));
    for _ in 0..25 {
        tap(ui, "Left")?;
    }
    assert_eq!(text(), "-50 %", "clamped");
    for _ in 0..10 {
        tap(ui, "Right")?;
    }
    assert_eq!(text(), "0 %");
    assert_eq!(picture::current(), picture::Picture::default());
    let leave = || {
        c.borrow_mut().back(ui);
        if title() != page {
            c.borrow_mut().back(ui);
        }
        assert_eq!(title(), page);
    };
    leave();
    if keys == "CAMERA" {
        // The decoder's sharpening: kept with the camera's settings, and at once the driver's.
        let driver = std::path::PathBuf::from(std::env::var_os(camera_view::DRIVER_SHARPNESS_ENV).ok_or("env")?);
        std::fs::write(&driver, "0\n")?;
        ui.global::<Focus>().set_main_index(4);
        tap(ui, "Enter")?;
        assert_eq!((s.get_kind(), title(), text()), (ScreenKind::Slider, "Sharpness".into(), "0 %".into()));
        tap(ui, "Down")?;
        tap(ui, "Enter")?;
        for want in ["5 %", "10 %"] {
            tap(ui, "Right")?;
            assert_eq!(text(), want, "one detent");
        }
        capture("picture-camera-sharpness")?;
        assert_eq!(std::fs::read_to_string(&driver)?, "10\n");
        assert!(std::fs::read_to_string(camera_format::file_path())?.contains("REVCAM_SHARPNESS=10\n"));
        assert_eq!(picture::current(), picture::Picture::default(), "not the display's");
        for _ in 0..3 {
            tap(ui, "Left")?;
        }
        assert_eq!((text().as_str(), std::fs::read_to_string(&driver)?.as_str()), ("0 %", "0\n"), "clamped");
        leave();
        std::fs::remove_file(&driver)?;
        std::fs::remove_file(camera_format::file_path())?;
    }
    Ok(())
}

/// The P2000 tree, on Settings > Car: the camera's automatic switch and all
/// six MCU rows with the image's values, no Car Setting page. The knob goes
/// through the seven rows in order and stops on the last. Reverse condition,
/// then Guidelines changed with the controller: the file holds all six lines
/// and the tool is called once each; then a failing tool. Back on the root
/// after.
pub(crate) fn car_rows_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::car_setting;
    let dir = std::env::var_os("OPENP2000_MCU_READY")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("no car setting test files")?;
    let file = dir.join("state/car-settings.conf");
    let calls = || std::fs::read_to_string(dir.join("p2000-mcu-ready.calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    let title = || ui.global::<SettingsState>().get_title().to_string();
    // Move to a row of the list (focus stop 0 is Back), open it, push choice `at`
    // (the focus on the choice page starts on Back).
    let choose = |label: &str, at: usize| -> Result<(), Box<dyn std::error::Error>> {
        let row = index_of(label).ok_or("no such row")? as i32 + 1;
        let from = ui.global::<Focus>().get_main_index();
        for _ in 0..(row - from).max(0) {
            tap(ui, "Down")?;
        }
        for _ in 0..(from - row).max(0) {
            tap(ui, "Up")?;
        }
        tap(ui, "Enter")?;
        assert!(title().starts_with(label), "{}", title());
        for _ in 0..=at {
            tap(ui, "Down")?; // choice 0 is the first stop after Back
        }
        tap(ui, "Enter")?;
        assert!(car_setting::wait_idle(Duration::from_secs(10)));
        c.borrow_mut().redraw_settings(ui);
        Ok(())
    };
    // The gauges' row: only once the MCU has said that it has car data.
    assert!(c.borrow().rows.iter().all(|r| !r.label.starts_with("Telemetry")), "no row for any other MCU");
    // One that speaks another format: a line that says what to do about it, and no more.
    for (mcu, note) in [
        (telemetry_setting::Mcu::OtherCar, "Not for this car yet"),
        (telemetry_setting::Mcu::TooNew, "Update OpenP2000"),
        (telemetry_setting::Mcu::TooOld, "Update the MCU"),
    ] {
        assert!(telemetry_setting::set_mcu(mcu));
        c.borrow_mut().telemetry_fitted(ui);
        assert_eq!(c.borrow().rows.last().map(|r| r.label.to_string()).as_deref(), Some("Telemetry"));
        assert_eq!(value_of("Telemetry").as_deref(), Some(note));
        assert!(!telemetry_setting::on() && value_of("Engine").is_none());
    }
    capture("telemetry-old-mcu")?;
    assert!(telemetry_setting::set_mcu(telemetry_setting::Mcu::Ready));
    c.borrow_mut().telemetry_fitted(ui);
    let mut labels: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    let stops = labels.len() as i32;
    assert_eq!(labels.pop().as_deref(), Some("Car warnings"));
    assert_eq!(labels.pop().as_deref(), Some("Wheel buttons"));
    for (row, value) in [("Maximum boost", "6 psi"), ("Supercharger", "None"), ("Engine", "Not chosen")] {
        assert_eq!(labels.pop().as_deref(), Some(row));
        assert_eq!(value_of(row).as_deref(), Some(value), "the choice without a file");
    }
    if !drives_setting::gauges_page() {
        assert_eq!(labels.pop().as_deref(), Some("Telemetry"));
    }
    if tyres::available() {
        assert_eq!(labels.pop().as_deref(), Some("Tyres"));
        assert_eq!(value_of("Tyres").as_deref(), Some("Winter"), "the choice without a file");
    }
    assert_eq!(labels.pop().as_deref(), Some("Home picture"));
    assert_eq!(value_of("Home picture").as_deref(), Some(Picture::of(car::current()).name()), "the car's own without a file");
    assert_eq!(labels.pop().as_deref(), Some("Music in reverse"));
    assert_eq!(value_of("Music in reverse").as_deref(), Some("Not changed"), "the choice without a file");
    assert_eq!(labels.pop().as_deref(), Some("Camera shape"));
    assert_eq!(value_of("Camera shape").as_deref(), Some("Stretched"), "the choice without a file");
    if car::current().parking_sensors() {
        assert_eq!(labels.pop().as_deref(), Some("Camera size"));
        assert_eq!(value_of("Camera size").as_deref(), Some("Beside parking display"), "the choice without a file");
    }
    assert_eq!(labels.pop().as_deref(), Some("Camera format"));
    assert_eq!(value_of("Camera format").as_deref(), Some("Auto"), "the choice without a file");
    assert_eq!(
        labels,
        ["Automatic on reverse gear", "Reverse camera", "Reverse condition", "Front camera time out", "Dedicated right view", "Reverse Guidelines", "Reverse radar"]
    );
    let shown: Vec<_> = labels[1..].iter().map(|l| value_of(l).unwrap_or_default()).collect();
    assert_eq!(shown, ["Aftermarket camera", "Gear Position", "0s", "Off", "On", "On"], "the image's default file is shown");
    assert!(!file.exists() && calls().is_empty(), "nothing written or sent before a change");
    capture("car-setting")?;
    // The knob: one stop a row after Back, in order, the last one the end.
    for stop in 1..=stops {
        tap(ui, "Down")?;
        assert_eq!(ui.global::<Focus>().get_main_index(), stop);
        if stop == 1 {
            capture("car-setting-first-row")?;
        }
    }
    tap(ui, "Down")?;
    assert_eq!(ui.global::<Focus>().get_main_index(), stops);
    capture("car-setting-last-row")?;
    // The demo gauges: a switch and its file.
    assert!(!telemetry_setting::on(), "off without a file");
    let beside = !drives_setting::gauges_page();
    for _ in 0..if beside { 5 } else { 0 } {
        tap(ui, "Up")?; // Car warnings, Wheel buttons, Maximum boost, Supercharger, Engine
    }
    let switch = || c.borrow().rows.iter().find(|r| r.label == "Telemetry").map(|r| r.checked);
    for on in [true, false].into_iter().filter(|_| beside) {
        tap(ui, "Enter")?;
        assert_eq!(telemetry_setting::on(), on);
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        assert!(text.ends_with(if on { "telemetry=on\n" } else { "telemetry=off\n" }), "{text}");
        assert_eq!(switch(), Some(on), "the switch is drawn as it is");
        if on {
            capture("car-setting-telemetry-on")?;
        }
    }
    for (row, at, name, line) in [
        ("Supercharger", 2, "Rising with revs (ESS VT, Vortech)", "blower=rising\n"),
        ("Supercharger", 1, "Even boost (Harrop, twin screw)", "blower=flat\n"),
        ("Maximum boost", 3, "8 psi", "boost=8\n"),
        ("Supercharger", 0, "None", "blower=off\n"),
    ] {
        choose(row, at)?;
        assert_eq!(value_of(row).as_deref(), Some(name));
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        assert!(text.contains(line) && text.contains("panel=glass\n"), "{text}");
    }
    // Music in reverse: a file, and what core is to be told.
    for (at, name, percent) in [(1, "Lower", 50u8), (2, "Much lower", 25), (3, "Off", 0), (0, "Not changed", 100)] {
        choose("Music in reverse", at)?;
        assert_eq!(value_of("Music in reverse").as_deref(), Some(name));
        assert!(std::fs::read_to_string(reverse_volume::file_path())?.ends_with(&format!("\nvolume={percent}\n")));
        assert_eq!((reverse_volume::level(true), reverse_volume::level(false)), (f64::from(percent) / 100.0, 1.0));
    }
    // The wheel's buttons: pressed for the row, then what it does.
    let open = |label: &str| -> Result<(), Box<dyn std::error::Error>> {
        let node = c.borrow().rows.iter().find(|r| r.label == label).ok_or_else(|| label.to_string())?.node;
        c.borrow_mut().open_touch(ui, node);
        Ok(())
    };
    let press = livi_ui_model::settings::buttons::Button { id: 0x1d6, byte: 1, bit: 0x10 };
    for (fits, radio) in [(Holds::None, Some("Gets it too (needs a newer MCU)")), (Holds::Wheel, None)] {
        let holds = fits != Holds::None;
        telemetry_setting::set_holds(fits);
        c.borrow_mut().telemetry_fitted(ui);
        assert!(!c.borrow().on_buttons(ui), "Car's page is not one of them");
        open("Wheel buttons")?;
        assert!(c.borrow().on_buttons(ui));
        assert_eq!(value_of("Button 1").as_deref(), Some(if holds { "Next telemetry page" } else { "Not set" }));
        capture(if holds { "wheel-buttons-set" } else { "wheel-buttons" })?;
        // An empty one waits at once, and goes on with the action; one that is set waits for a push.
        open("Button 1")?;
        assert_eq!(telemetry_setting::wheel_buttons().learning(), !holds);
        if holds {
            open("Button")?;
        }
        assert_eq!(value_of("Button").as_deref(), Some("Press the button now..."));
        capture("wheel-button-waits")?;
        if !holds {
            // No press: it says so after its time, not before, and a push tries again.
            let (start, wait) = (std::time::Instant::now(), |s| Duration::from_secs(s));
            c.borrow_mut().follow_learning(ui, start);
            c.borrow_mut().follow_learning(ui, start + wait(14));
            assert!(telemetry_setting::wheel_buttons().learning());
            c.borrow_mut().follow_learning(ui, start + wait(15));
            assert!(!telemetry_setting::wheel_buttons().learning());
            assert_eq!(value_of("Button").as_deref(), Some("None heard, push to retry"));
            assert!(value_of("What to check").is_some());
            capture("wheel-button-unheard")?;
            open("Button")?;
            assert!(telemetry_setting::wheel_buttons().learning() && value_of("What to check").is_none());
        }
        c.borrow_mut().button_learned(ui, press);
        assert_eq!(title(), if holds { "Button 1" } else { "Action" });
        if !holds {
            capture("wheel-button-action")?;
            assert!(c.borrow().on_buttons(ui), "held while the action is chosen");
            tap(ui, "Down")?;
            tap(ui, "Down")?;
            tap(ui, "Enter")?;
        }
        assert_eq!(value_of("Button").as_deref(), Some("Button 1D6-1-10"));
        assert_eq!(value_of("Action").as_deref(), Some("Next telemetry page"));
        assert_eq!(value_of("Original radio").as_deref(), radio);
        capture(if holds { "wheel-button-held" } else { "wheel-button-passed" })?;
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        assert!(text.contains("button1=1d6:1:10:next-page\n"), "{text}");
        // Left while it waits: the button it had stays.
        open("Button")?;
        assert!(telemetry_setting::wheel_buttons().learning());
        tap(ui, "Escape")?;
        assert!(!telemetry_setting::wheel_buttons().learning() && title() == "Wheel buttons");
        assert_eq!(telemetry_setting::wheel_buttons().slots[0].button, Some(press));
        tap(ui, "Escape")?;
    }
    // One is cleared at once, all of them on a page that asks. The rows are there only with something to clear.
    open("Wheel buttons")?;
    open("Button 1")?;
    open("Clear this button")?;
    assert_eq!((title().as_str(), value_of("Button").as_deref(), value_of("Action").as_deref()), ("Button 1", Some("Not set"), Some("Nothing")));
    assert!(value_of("Clear this button").is_none() && ui.global::<Focus>().get_main_index() <= 3);
    capture("wheel-button-cleared")?;
    let saved = || std::fs::read_to_string(telemetry_setting::file_path());
    assert!(!saved()?.contains("button1="));
    open("Button")?;
    telemetry_setting::learned(press);
    c.borrow_mut().redraw_settings(ui);
    tap(ui, "Escape")?;
    open("Clear all buttons")?;
    capture("wheel-buttons-clear-all")?;
    tap(ui, "Escape")?;
    assert!(saved()?.contains("button1="), "only looked at");
    choose("Clear all buttons", 0)?;
    assert_eq!((title().as_str(), value_of("Button 1").as_deref()), ("Wheel buttons", Some("Not set")));
    assert!(value_of("Clear all buttons").is_none() && !saved()?.contains("button1="));
    tap(ui, "Escape")?;
    // One of the controller's, with an MCU that knows them: it ends a call.
    telemetry_setting::set_holds(Holds::Controller);
    c.borrow_mut().telemetry_fitted(ui);
    open("Wheel and controller buttons")?;
    open("Button 2")?;
    telemetry_setting::learned(livi_ui_model::settings::buttons::Button { id: 0x267, byte: 5, bit: 8 });
    c.borrow_mut().redraw_settings(ui);
    choose("Action", 11)?;
    assert_eq!((value_of("Button").as_deref(), value_of("Action").as_deref()), (Some("Controller button 08"), Some("Answer or end call")));
    capture("controller-button-call")?;
    // (further down the list: what opens on the phone)
    open("Action")?;
    for _ in 0..11 {
        tap(ui, "Down")?;
    }
    capture("controller-button-actions")?;
    tap(ui, "Escape")?;
    assert!(saved()?.contains("button2=267:5:08:call\n"));
    tap(ui, "Escape")?;
    capture("controller-buttons")?;
    // The front camera: with an MCU that can switch the cameras, and not before.
    assert!(value_of("Front camera fitted").is_none());
    assert!(telemetry_setting::set_cameras(true));
    c.borrow_mut().telemetry_fitted(ui);
    // Nor before the driver says that there is one.
    tap(ui, "Escape")?;
    assert!(value_of("Front camera after reverse").is_none() && !telemetry_setting::front_fitted());
    capture("front-camera-not-fitted")?;
    open("Front camera fitted")?;
    c.borrow_mut().telemetry_fitted(ui);
    assert!(telemetry_setting::front_fitted() && saved()?.contains("frontfitted=yes\n"));
    assert!(value_of("Front camera after reverse").is_some());
    open("Wheel and controller buttons")?;
    open("Button 2")?;
    choose("Action", 13)?;
    assert_eq!(value_of("Action").as_deref(), Some("Front camera"));
    capture("controller-button-front-camera")?;
    assert!(saved()?.contains("button2=267:5:08:front-camera\n") && telemetry_setting::front_camera());
    tap(ui, "Escape")?;
    choose("Clear all buttons", 0)?;
    tap(ui, "Escape")?;
    assert!(!telemetry_setting::front_camera() && !telemetry_setting::front_after_reverse(), "off without a choice");
    open("Front camera after reverse")?;
    assert!(telemetry_setting::front_after_reverse() && saved()?.contains("frontcamera=after-reverse\n"));
    capture("front-camera-after-reverse")?;
    open("Front camera after reverse")?;
    assert!(!telemetry_setting::front_after_reverse() && saved()?.contains("frontcamera=off\n"));
    open("Front camera fitted")?;
    c.borrow_mut().telemetry_fitted(ui);
    assert!(!telemetry_setting::front_fitted() && value_of("Front camera after reverse").is_none());
    telemetry_setting::set_cameras(false);
    telemetry_setting::set_holds(Holds::None);
    c.borrow_mut().telemetry_fitted(ui);
    // The fault codes: only with an MCU that can ask the car, and only when pushed.
    {
        let car_page = c.borrow().route.clone();
        let three = ui.get_home_tiles().row_count() - 1;
        assert!(ui.get_home_vehicle(), "the drive recorder is there");
        telemetry_setting::set_mcu(telemetry_setting::Mcu::Silent);
        c.borrow_mut().telemetry_fitted(ui);
        assert!(ui.get_home_tiles().iter().all(|t| t != HomeTile::Vehicle), "nor does it say anything of the car");
        c.borrow_mut().home(ui);
        turn_to(ui, HomeTile::Settings)?;
        telemetry_setting::set_mcu(telemetry_setting::Mcu::Ready);
        faults_setting::set_fitted(true);
        c.borrow_mut().telemetry_fitted(ui);
        assert_eq!(home_tile(ui, ui.global::<Focus>().get_main_index()), Some(HomeTile::Settings), "the focus is where it was");
        assert_eq!(ui.get_home_tiles().row_count(), three + 1);
        tap(ui, "Enter")?;
        assert!(title() == "Settings" && index_of("Vehicle").is_none(), "not in the list of Settings");
        c.borrow_mut().home(ui);
        turn_to(ui, HomeTile::Vehicle)?;
        capture("home-vehicle")?;
        tap(ui, "Enter")?;
        assert_eq!(title(), "Vehicle");
        assert_eq!(value_of("Fault codes").as_deref(), Some("Not read yet"));
        open("Fault codes")?;
        let there = || c.borrow().rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
        let asked = || c.borrow_mut().faults_ask.take();
        assert_eq!((title().as_str(), there().len(), asked()), ("Fault codes", 3, None));
        capture("fault-codes-new")?;
        open("Read fault codes")?;
        assert_eq!((title().as_str(), asked()), ("Fault codes", Some(faults_setting::Ask::Read)));
        // (a list of the owner's own has a text for one of them)
        let texts = std::env::var_os(faults_setting::TEXTS_ENV).ok_or("no test files")?;
        std::fs::write(&texts, "60:2A87 A text from the owner's own list, long enough to see where it ends on the row\n")?;
        assert!(faults_setting::begin("Reading 1 of 8: Airbags") && !faults_setting::begin("twice"));
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(value_of("Result").as_deref(), Some("Reading 1 of 8: Airbags"));
        use faults_setting::{Fault, Found, UNITS};
        let fault = |code, status| Fault { code, status };
        for at in 0..UNITS.len() {
            faults_setting::found(at, match UNITS[at].address {
                0x60 => Found::Codes(vec![fault(0x29f4, 0x24), fault(0x2a87, 0x20)]),
                0x01 => Found::Codes(vec![fault(0x93f0, 0x24)]),
                0x20 => Found::NoAnswer,
                0x78 => Found::Unreadable,
                _ => Found::Codes(Vec::new()),
            });
            c.borrow_mut().redraw_settings(ui);
            assert_eq!(title(), "Fault codes");
        }
        faults_setting::end(None);
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(value_of("Result").as_deref(), Some("3 faults, 6 units answered"));
        for (unit, value) in [("Instrument cluster", "2 faults"), ("Tyre pressure", "No answer"), ("Airbags", "1 fault"), ("Climate control", "Cannot be read"), ("Car access", "No faults")] {
            assert_eq!(value_of(unit).as_deref(), Some(value), "{unit}");
        }
        capture("fault-codes")?;
        open("Instrument cluster")?;
        assert_eq!((title().as_str(), there()), ("Instrument cluster", vec!["Code 29F4".into(), "2A87 A text from the owner's own list, long enough to see where it ends on the row".into(), "Clear this unit".to_string()]));
        assert_eq!(value_of("Code 29F4").as_deref(), Some(""));
        capture("fault-codes-unit")?;
        // Looked at and left: nothing is cleared. Then chosen on the page that asks.
        open("Clear this unit")?;
        capture("fault-codes-clear")?;
        tap(ui, "Escape")?;
        assert_eq!((title().as_str(), asked()), ("Instrument cluster", None));
        choose("Clear this unit", 0)?;
        assert_eq!((title().as_str(), asked()), ("Instrument cluster", Some(faults_setting::Ask::Clear(3))));
        // (read again afterwards, with this page open)
        use faults_setting::Cleared;
        faults_setting::found(3, Found::Codes(vec![fault(0x29f4, 0x64)]));
        faults_setting::cleared(3, Cleared::Done(vec![0x29f4]));
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(value_of("Last clearing").as_deref(), Some("Cleared, 1 still there"));
        capture("fault-codes-still-there")?;
        tap(ui, "Escape")?;
        assert_eq!(value_of("Instrument cluster").as_deref(), Some("1 fault, still there"));
        capture("fault-codes-after")?;
        open("Instrument cluster")?;
        faults_setting::found(3, Found::Codes(Vec::new()));
        faults_setting::cleared(3, Cleared::Done(Vec::new()));
        c.borrow_mut().redraw_settings(ui);
        assert_eq!((title().as_str(), value_of("Result").as_deref(), value_of("Last clearing").as_deref(), there().len()), ("Instrument cluster", Some("No faults"), Some("Cleared"), 2));
        tap(ui, "Escape")?;
        open("Airbags")?;
        assert_eq!((value_of("Clearing").as_deref(), there().len()), (Some("Not from here"), 2));
        capture("fault-codes-airbags")?;
        tap(ui, "Escape")?;
        assert_eq!(there().iter().rev().nth(1).map(String::as_str), Some("Tyre pressure"), "only the airbags' are left: nothing to clear from here");
        faults_setting::found(1, Found::Codes(vec![fault(0xa0b2, 0x64)]));
        c.borrow_mut().redraw_settings(ui);
        // What a code means: on its row, and whole on a page of its own.
        open("Car access")?;
        capture("fault-codes-access")?;
        let row = there()[0].clone();
        assert!(row.starts_with("A0B2 CAS reports"), "{row}");
        open(&row)?;
        assert_eq!((title().as_str(), there().last().map(String::as_str), value_of("Status").as_deref()), ("Code A0B2", Some("Status"), Some("Present now (64)")));
        capture("fault-code")?;
        // (only Back can be pushed there)
        tap(ui, "Enter")?;
        assert_eq!((title().as_str(), asked()), ("Car access", None));
        tap(ui, "Escape")?;
        // (the longest there is, turned to its end; then the code is gone while it is open)
        let was = faults_setting::get(2);
        faults_setting::found(2, Found::Codes(vec![fault(0xa731, 0x24)]));
        c.borrow_mut().redraw_settings(ui);
        open("Junction box")?;
        let row = there()[0].clone();
        open(&row)?;
        capture("fault-code-long")?;
        for _ in 0..there().len() {
            tap(ui, "Down")?;
        }
        capture("fault-code-long-end")?;
        faults_setting::found(2, was);
        c.borrow_mut().redraw_settings(ui);
        assert_ne!(title(), "Code A731");
        while title() != "Fault codes" {
            tap(ui, "Escape")?;
        }
        choose("Clear all units", 0)?;
        assert_eq!((title().as_str(), asked()), ("Fault codes", Some(faults_setting::Ask::ClearAll)));
        tap(ui, "Escape")?;
        assert_eq!(value_of("Fault codes").as_deref(), Some("3 faults, 6 units answered"), "as it was said last");
        capture("vehicle")?;
        tap(ui, "Escape")?;
        assert_eq!(ui.get_page(), Page::Home, "Back leads Home");
        faults_setting::set_fitted(false);
        c.borrow_mut().telemetry_fitted(ui);
        assert_eq!(ui.get_home_tiles().row_count(), three + 1, "the recorder is still there");
        // (and on where the checks were)
        c.borrow_mut().open_page(ui, Page::Settings);
        c.borrow_mut().route = car_page;
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(title(), "Car");
    }
    // The engine: a list for each kind, all of them one choice.
    let node = c.borrow().rows.iter().find(|r| r.label == "Engine").ok_or("Engine")?.node;
    c.borrow_mut().open_touch(ui, node);
    assert_eq!(title(), "Engine");
    capture("telemetry-engine")?;
    let lists: Vec<(String, String)> = c.borrow().rows.iter().map(|r| (r.label.clone(), r.value.clone())).collect();
    assert!(lists.len() > 2 && lists.iter().all(|(_, value)| value == "Not chosen"), "{lists:?}");
    for (list, _) in lists.iter().rev() {
        choose(list, 1)?;
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        let key = telemetry_setting::engine().ok_or("no engine")?;
        assert!(text.contains(&format!("engine={}\n", key.key)), "{text}");
        let shown: Vec<String> = c.borrow().rows.iter().filter(|r| !r.value.is_empty()).map(|r| format!("{}: {}", r.label, r.value)).collect();
        assert_eq!(shown, [format!("{list}: {}", key.name)], "only the list that has it says so");
    }
    capture("telemetry-engine-chosen")?;
    // The last list is the diesels: no supercharger rows with one of them.
    let there = || [value_of("Supercharger").is_some(), value_of("Maximum boost").is_some()];
    let engines_page = || -> Result<(), Box<dyn std::error::Error>> {
        let node = c.borrow().rows.iter().find(|r| r.label == "Engine").ok_or("Engine")?.node;
        c.borrow_mut().open_touch(ui, node);
        Ok(())
    };
    tap(ui, "Escape")?;
    assert_eq!(there(), [true, true]);
    engines_page()?;
    choose(&lists.last().ok_or("lists")?.0, 1)?;
    assert!(telemetry_setting::engine().is_some_and(|e| e.forced()));
    tap(ui, "Escape")?;
    assert_eq!((title().as_str(), there()), ("Car", [false, false]), "no supercharger for an engine with a turbo");
    capture("telemetry-rows-turbo")?;
    engines_page()?;
    choose(&lists[0].0, 0)?;
    assert!(telemetry_setting::engine().is_none());
    tap(ui, "Escape")?;
    assert_eq!(value_of("Engine").as_deref(), Some("Not chosen"));
    assert_eq!(there(), [true, true]);
    {
        let home = || ui.global::<Art>().get_home().to_rgba8().map(|p| p.as_bytes().to_vec());
        // The car on Home; the tyres are the sports car's.
        let own = Picture::ALL.iter().position(|p| *p == Picture::of(car::current())).ok_or("own")?;
        let (before, route) = (home(), c.borrow().route.clone());
        let mut seen = Vec::new();
        for (at, picture) in (0..).zip(Picture::ALL) {
            choose("Home picture", at)?;
            assert_eq!(value_of("Home picture").as_deref(), Some(picture.name()));
            assert_eq!(car_picture::parse(&std::fs::read_to_string(car_picture::file_path())?), Some(picture));
            assert_eq!(value_of("Tyres").is_some(), picture == Picture::Sports, "{picture:?}");
            seen.push(home());
            c.borrow_mut().open_page(ui, Page::Home);
            settle(ui);
            capture(&format!("home-picture-{}", picture.key()))?;
            c.borrow_mut().open_page(ui, Page::Settings);
            c.borrow_mut().route.clone_from(&route);
            c.borrow_mut().settings_screen(ui);
            c.borrow_mut().enter_main(ui);
        }
        assert!(seen[0].is_some() && seen[1].is_some() && seen[0] != seen[1] && seen[2] != seen[0]);
        choose("Home picture", 1)?;
        let winter = home();
        assert!(winter.is_some());
        choose("Tyres", 0)?;
        assert_eq!(value_of("Tyres").as_deref(), Some("Summer"));
        assert_ne!(home(), winter, "Home has the other picture");
        assert_eq!(tyres::parse(&std::fs::read_to_string(tyres::file_path())?), tyres::Tyres::Summer);
        choose("Tyres", 1)?;
        assert_eq!(home(), winter);
        // The same by touch: the row, then the option where it is drawn.
        for (at, name) in [(0, "Summer"), (1, "Winter")].into_iter().filter(|_| ui.global::<Ui>().get_compact()) {
            let node = c.borrow().rows.iter().find(|r| r.label == "Tyres").ok_or("Tyres")?.node;
            c.borrow_mut().open_touch(ui, node);
            assert_eq!(title(), "Tyres");
            touch_at(ui, 200.0, 60.0 + 40.0 * at as f32);
            assert_eq!(value_of("Tyres").as_deref(), Some(name), "touched, and back on the page before");
            assert_eq!(home() == winter, name == "Winter");
        }
        assert!(!file.exists() && calls().is_empty(), "the tyres are not the car's");
        choose("Home picture", own)?;
        assert_eq!(home(), before);
    }
    // The warnings.
    {
        let last = c.borrow().rows.len() as i32;
        while ui.global::<Focus>().get_main_index() < last {
            tap(ui, "Down")?;
        }
        assert_eq!(c.borrow().rows.last().map(|r| (r.label.to_string(), r.checked)), Some(("Car warnings".into(), true)), "on without a choice");
        for on in [false, true] {
            tap(ui, "Enter")?;
            assert_eq!((telemetry_setting::warnings(), c.borrow().rows.last().map(|r| r.checked)), (on, Some(on)));
            assert!(std::fs::read_to_string(telemetry_setting::file_path())?.contains(if on { "warnings=on\n" } else { "warnings=off\n" }));
        }
    }
    assert!(!file.exists() && calls().is_empty(), "the warnings are not the car's");
    capture("telemetry-rows")?;
    // The camera's format: a stick's own setting stays, nothing goes to the car.
    let camera = camera_format::file_path();
    if let Some(dir) = camera.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&camera, "REVCAM_PRIO=0\n")?;
    for (at, name) in ["Auto", "NTSC", "PAL", "AHD 720p", "Off"].into_iter().enumerate().rev() {
        choose("Camera format", at)?;
        assert_eq!(value_of("Camera format").as_deref(), Some(name));
        let text = std::fs::read_to_string(&camera)?;
        assert!(text.starts_with("REVCAM_PRIO=0\n") && text.lines().count() == 6, "{text}");
    }
    assert!(!file.exists() && calls().is_empty(), "the camera's format is not the car's");
    capture("camera-format")?;
    // Its size and shape: the same file, and at once the driver's when one is loaded.
    let driver = dir.join("revcam-view");
    choose("Camera shape", 2)?;
    assert_eq!(value_of("Camera shape").as_deref(), Some("Cropped"));
    assert!(!driver.exists(), "no driver: only the file");
    std::fs::write(&driver, "")?;
    if car::current().parking_sensors() {
        for (at, name, line) in [
            (2, "Full screen, parking on top", "1280 480 0 0 2\n"),
            (1, "Full screen", "1280 480 0 0 2\n"),
            (0, "Beside parking display", "848 480 0 0 2\n"),
        ] {
            choose("Camera size", at)?;
            assert_eq!(value_of("Camera size").as_deref(), Some(name));
            assert_eq!(std::fs::read_to_string(&driver)?, line);
        }
    }
    choose("Camera shape", 0)?;
    let line = if car::current().parking_sensors() { "848 480 0 0 0\n" } else { "400 240 0 0 0\n" };
    assert_eq!(std::fs::read_to_string(&driver)?, line);
    assert_eq!(value_of("Camera format").as_deref(), Some("Auto"), "the format stays");
    assert!(!file.exists() && calls().is_empty(), "the camera's picture is not the car's");
    capture("camera-view")?;
    std::fs::remove_file(&driver)?;
    std::fs::remove_file(&camera)?;
    choose("Reverse condition", 1)?;
    assert_eq!(value_of("Reverse condition").as_deref(), Some("Reverse State"));
    assert_eq!(std::fs::read_to_string(&file)?.lines().filter(|l| l.starts_with("0x")).collect::<Vec<_>>(),
        ["0x83=1", "0x8A=1", "0x84=0", "0x87=0", "0x93=1", "0x94=1"]);
    assert_eq!(calls().lines().count(), 2, "one call: argument line and its settings line");
    choose("Reverse Guidelines", 0)?;
    assert_eq!(value_of("Reverse Guidelines").as_deref(), Some("Off"));
    assert_eq!(std::fs::read_to_string(&file)?.lines().filter(|l| l.starts_with("0x")).collect::<Vec<_>>(),
        ["0x83=1", "0x8A=1", "0x84=0", "0x87=0", "0x93=0", "0x94=1"], "all six lines");
    assert!(!file.with_extension("conf.tmp").exists(), "temporary file renamed away");
    assert_eq!(calls().lines().count(), 4, "a second call");
    assert!(calls().starts_with(&format!("--settings-only --send --settings-file {}\n", file.display())), "{}", calls());
    assert_eq!(title(), "Car - sent", "status in the title");
    capture("car-setting-changed")?;
    // The reverse view follows it the next time it comes up.
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    let mut lines = |on: bool| {
        rev.heard(reverse::signal(&json!({"signal":"reverse","on":on})).expect("a signal"));
        apply_reverse(ui, &mut rev);
        !ui.global::<ReverseState>().get_red().commands.is_empty()
    };
    assert!(!lines(true), "off: no guide lines");
    capture("reverse-no-guidelines")?;
    lines(false);
    let text = std::fs::read_to_string(&file)?;
    std::fs::write(&file, text.replace("0x93=0", "0x93=1"))?;
    assert!(lines(true), "on again: lines");
    lines(false);
    std::fs::write(&file, text)?;
    // a failing tool is shown, the choice stays saved
    std::fs::write(dir.join("p2000-mcu-ready"), "#!/bin/sh\nexit 3\n")?;
    choose("Reverse radar", 0)?;
    assert_eq!(value_of("Reverse radar").as_deref(), Some("Off"));
    assert!(std::fs::read_to_string(&file)?.ends_with("0x93=0\n0x94=0\n"));
    assert_eq!(title(), "Car - not sent: the port cannot transmit");
    capture("car-setting-error")?;
    // Both off: with the car's sensors the view has neither lines nor zones, and the
    // sensor panel's place is empty.
    let cfg = reverse::Config { sensors: true, ..reverse::Config::default() };
    setup_reverse(ui, &cfg);
    let mut rev = reverse::Reverse::new(cfg);
    let mut say = |line: Value| {
        rev.heard(reverse::signal(&line).expect("a signal"));
        apply_reverse(ui, &mut rev);
    };
    say(json!({"signal":"reverse","on":true}));
    say(json!({"signal":"radar","d":[0,0,0,0,0,2,0,2]}));
    let state = ui.global::<ReverseState>();
    assert!(!state.get_radar() && state.get_red().commands.is_empty());
    assert!(state.get_zones().iter().chain(state.get_obstacles().iter()).all(|s| s.path.commands.is_empty()));
    capture("reverse-radar-off")?;
    say(json!({"signal":"reverse","on":false}));
    setup_reverse(ui, &reverse::Config { sensors: car::current().parking_sensors(), ..reverse::Config::default() });
    // (the checks of the reverse view want both: the image's own choices again)
    std::fs::remove_file(&file)?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// `--check`: a fake `/bin/p2000-ssh` answering like the real one (state in
/// files next to it), so that Settings > System > SSH access exists.
pub(crate) fn ssh_access_test_files(output: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = output.join("ssh-access-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let helper = dir.join("p2000-ssh");
    std::fs::write(
        &helper,
        r#"#!/bin/sh
d=$(dirname "$0"); echo "$*" >> "$d/calls"
[ $# = 1 ] || exit 2
en=$(cat "$d/en" 2>/dev/null || echo off); pw=$(cat "$d/pw" 2>/dev/null || echo none)
case $1 in
status) ;;
on) [ "$pw" = none ] && { echo "p2000-ssh: on: refused, no login yet" >&2; exit 3; }; echo on > "$d/en" ;;
off) echo off > "$d/en" ;;
newpass) echo set > "$d/pw"; n=$(cat "$d/n" 2>/dev/null || echo 2); echo $((n + 1)) > "$d/n"; echo "abcd-efgh-ijkm-23$n$n"; exit 0 ;;
*) exit 2 ;;
esac
en=$(cat "$d/en" 2>/dev/null || echo off); pw=$(cat "$d/pw" 2>/dev/null || echo none)
r=no; [ "$en" = on ] && r=yes
[ "$1" = status ] && printf 'enabled=%s\nrunning=%s\nreason=settings\nchoice=%s\nsaved=yes\npassword=%s\nkeys=0\npassword_login=yes\nhostkey=state\nfingerprint=SHA256:fakeFingerprint0123456789abcdefABCDEF01234\naddress=root@192.168.43.1\navailable=yes\n' "$en" "$r" "$en" "$pw"
exit 0
"#,
    )?;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755))?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe { std::env::set_var("OPENP2000_SSH_HELPER", &helper) };
    Ok(())
}

/// Settings > System > SSH access, as on the unit: the status is read when
/// the page opens ("Checking…", then the switch, host key and address, not
/// "Not known yet"); switched on without a password, one is made and shown;
/// Generate makes another; leaving the page forgets it.
pub(crate) fn ssh_access_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let helper = std::env::var_os("OPENP2000_SSH_HELPER").map(PathBuf::from).ok_or("no SSH test files")?;
    let dir = helper.parent().map(Path::to_path_buf).ok_or("no SSH test dir")?;
    let calls = || std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let settle = |c: &Rc<RefCell<Controller>>| {
        assert!(ssh_access::wait_idle(Duration::from_secs(10)));
        c.borrow_mut().redraw_settings(ui);
    };
    // root -> System -> SSH access
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("SSH access").ok_or("no SSH access row (the helper is there)")?)?;
    assert_eq!(title(), "SSH access");
    // the first draw: read in the background
    let first = value_of("SSH access").unwrap_or_default();
    assert!(first == "Checking…" || c.borrow().rows.len() > 1, "{first}");
    settle(c);
    assert_eq!(calls().lines().next(), Some("status"), "the status is read when the page opens");
    let rows = c.borrow().rows.clone();
    assert!(rows.iter().all(|r| r.value != "Not known yet" && r.value != "Checking…"));
    assert_eq!(rows[0].kind, ModelRowKind::Switch);
    assert!(!rows[0].checked && rows[0].enabled, "off by default, can be switched");
    assert_eq!(value_of("Status").as_deref(), Some("Off"));
    assert_eq!(value_of("Host key").as_deref(), Some("SHA256:fakeFingerprint0123456789abcdefABCDEF01234"));
    assert_eq!(value_of("Log in as").as_deref(), Some("root@192.168.43.1"));
    assert_eq!(value_of("Password").as_deref(), Some("None yet"));
    capture("ssh-access")?;
    // on, without a password: one is made first and shown once
    down_enter(ui, 1)?;
    settle(c);
    assert_eq!(calls(), "status\nstatus\nnewpass\non\nstatus\n");
    assert!(c.borrow().rows[0].checked);
    assert_eq!(value_of("Status").as_deref(), Some("On"));
    assert_eq!(value_of("Password").as_deref(), Some("abcd-efgh-ijkm-2322"));
    assert_eq!(ui.global::<Focus>().get_main_index(), 1, "the focus stays on the switch");
    capture("ssh-access-newpass")?;
    // Hide (a button row): pushed with the knob, in place
    let hide = index_of("Password on screen").ok_or("no Hide row")?;
    for _ in 0..hide {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert_eq!(value_of("Password").as_deref(), Some("••••-••••-••••-••••"));
    assert_eq!(title(), "SSH access", "the page stays");
    // Generate (touch): another password replaces it, shown
    let generate = index_of("New password").ok_or("no Generate row")?;
    ui.global::<SettingsState>().invoke_press(generate as i32);
    settle(c);
    assert_eq!(value_of("Password").as_deref(), Some("abcd-efgh-ijkm-2333"));
    assert_eq!(calls().matches("newpass").count(), 2);
    capture("ssh-access-generate")?;
    // leaving the page forgets the password; coming back only says it is set
    tap(ui, "Escape")?;
    assert_eq!(title(), "System");
    assert_eq!(ssh_access::shown_password(), None, "forgotten when the page is left");
    let again = index_of("SSH access").ok_or("SSH access")?;
    down_enter(ui, 1 + again)?;
    assert_eq!(value_of("Password").as_deref(), Some("Set (shown only right after it is made)"));
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}
