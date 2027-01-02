// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// OpenP2000 (fork only): the settings tree of the P2000 head unit.
//
// The unit has one small screen (PCM 3.0: 400x240) with touch, a knob, no
// cluster or second screen, no Wi-Fi settings of its own and no GPS, so most
// of LIVI's desktop settings either do nothing there or can break the unit.
// `apply` rewrites the tree LIVI builds (`settings::raw_schema`) from the
// lists below instead of editing LIVI's schema files, so that the upstream
// files stay as they are:
//
// - DROP: not shown on the unit.
// - DEVELOPER: moved to a hidden "Developer" page, shown only when
//   `/etc/openp2000/developer.enable` or `/var/lib/openp2000/developer.enable`
//   exists or `OPENP2000_DEVELOPER=1`. The page mirrors where each row came
//   from (Developer > General > Key Bindings, ...).
// - MOVE: shown elsewhere (the reverse camera's automatic switch and the six
//   MCU reverse rows, under Car; what the phone's session uses, the driving
//   side among it, on the unit's own CarPlay page).
// - PAGES: the unit's own top-level pages (CarPlay, Media), filled by MOVE.
// - LAST and LABELS: a row put last on its page; a row named differently.
//
// The tree the unit shows (2026-12-09, research/settings-simplify-and-persist.md
// in the P2000 tree; the driving side since 2026-12-16): Connections (LIVI's Devices); CarPlay (auto
// connect, phone appearance, four volumes, driving side); Car (camera on reverse gear, then the six rows of the stock Car
// Setting page); Media (since 2026-12-23: the AirPlay switch); Audio (Equalizer, where the unit has it); Screen (brightness, contrast, saturation, and the camera's); System (About, Web interface, SSH access,
// Restart). The Call quality page of r5 is gone: echo cancellation is fixed to the light profile.
//
// Everything else stays where it is. A hidden row's configuration key is
// untouched: core still reads its value, only the page to change it is gone.
//
// The profile is active on the P2000 (`p2000-mcu-ready` is installed, the
// same test as the Car Setting page) or with `OPENP2000_PROFILE=p2000`;
// `OPENP2000_PROFILE=full` keeps the whole tree.
//
// A row is named by its address: the route keys from the root's children
// down, joined by `/`, and for a row that is not a page `:` and its key:
// the configuration path, `bindings.<name>` for a key binding, or
// `page=<CustomPage>` for a custom page (`general/connections:oemName`,
// `general/keyBindings:bindings.home`, `car:page=CarReadings`). An address
// that names a page covers everything on it.

use std::path::Path;

use crate::settings::node::{Kind, Label, Node, OptionValue};

/// Not shown on the P2000.
pub const DROP: &[&str] = &[
    // Windows and screens: one fixed screen, no cluster, no aux.
    "general/screenSettings",
    "general/tabSettings/dashboard",
    "general/tabSettings/media",
    "general/tabSettings/camera:camera.main",
    "general/tabSettings/camera:camera.cluster",
    "general/tabSettings/camera:camera.aux",
    "general/keyBindings:bindings.clusterLayout",
    "general/keyBindings:bindings.clusterContent",
    "video/clusterVideo",
    "general:uiZoomPercent",
    // For LIVI's own compositor; the unit has the page Screen (settings::picture).
    "appearance:displayBrightness",
    "appearance:displayBrightnessAuto",
    "appearance/display-contrast-gamma",
    "appearance/display-color",
    // Fixed audio devices; the volume is the car's.
    "audio:audioOutputDevice",
    "audio:audioInputDevice",
    "audio:huVolumeLinkSystem",
    // Fixed radios.
    "general/connections/wifi",
    // The vehicle API is not served on the unit (core's LIVI_API).
    "general/connections/api",
    "general/gps",
    // No CD drive or line input; the radio's stations and scan are on the Media page, and gain and
    // correction are an RTL-SDR's, which the unit is too slow for; the clock is the car's (LIVI 6f08c8c8).
    "general/dab",
    "general/fm",
    "general/cd",
    "audio:lineInDevice",
    "general/dateTime",
    // LIVI's software equalizer and its audio report: the P2000's equalizer is the
    // MCU's DSP (the Equalizer page under Audio).
    "audio/eq",
    "audio/info",
    // No dashboard gauges.
    "car:maxSpeedKph",
    "car:speedScaleStep",
    "car:maxRpm",
    "car:redlineRpm",
    "car:carPlayVehicleClimate",
    // The cluster's overlays (LIVI 6f08c8c8): no cluster.
    "car:clusterOverlays",
    "car:carPlayClusterCompass",
    "car:carPlayClusterEta",
    "car:carPlayClusterSpeedLimit",
    // Nothing on this unit reads them: no gauges, no climate, one start page, English only, no system sounds,
    // one (dark) look, no overlay messages.
    "car:speedUnit",
    "car:temperatureUnit",
    "general:startPage",
    "general:language",
    "audio:systemSoundsVolume",
    "appearance:darkMode",
    "appearance:overlayMessages",
    // No keyboard for addresses worth the name, and no KUKSA databroker (LIVI 11).
    "car/destinations",
    "car:kuksaUri",
    // The unit is updated and switched off by other means.
    "system/softwareUpdate",
    "system/poweroff",
];

/// Moved to the Developer page.
pub const DEVELOPER: &[&str] = &[
    "general/connections:oemName",
    // Set once for the car (the boot script writes the dock and the name into
    // core's configuration at every start; the driving side is on the CarPlay
    // page and kept, settings::kept).
    "general/connections:carName",
    "car:carType",
    "car:carPlayDockPosition",
    "general/tabSettings/camera:cameraMirror",
    "general/tabSettings/camera:cameraRotation",
    "general/tabSettings/camera:cameraId",
    "general/keyBindings",
    "general:visualAudioDelayMs",
    "general/mfi",
    "car:page=CarReadings",
    "car/theme",
    "audio:huVolume",
    "audio:samplingFrequency",
    "audio:disableAudioOutput",
    "video/mainVideo",
    "appearance/ui-colors",
    "appearance/ui-icon",
    "system/logs",
];

/// The unit's own top-level pages: (route, label, icon, the page it follows).
/// They hold what MOVE sends them.
pub const PAGES: &[(&str, &str, &str, &str)] = &[
    ("carplay", "Android Auto & Apple CarPlay", "wirelessCp", "devices"),
    ("media", "Media", "media", "car"),
    ("screen", "Screen", "appearance", "audio"),
];

/// Shown elsewhere: (row, the top-level page it goes to). The rows come first
/// on that page, in this order.
pub const MOVE: &[(&str, &str)] = &[
    ("general/connections:wirelessAaEnabled", "carplay"),
    // Off: an iPhone only by cable, and the unit does not look for one.
    ("general/connections:wirelessCpEnabled", "carplay"),
    ("general/connections:autoConn", "carplay"),
    ("appearance:appearanceMode", "carplay"),
    ("audio:audioVolume", "carplay"),
    ("audio:navVolume", "carplay"),
    ("audio:voiceAssistantVolume", "carplay"),
    ("audio:callVolume", "carplay"),
    // Where the phone puts its side dock (the driver's side). A change ends
    // the session (core's restart list); the phone connects again.
    ("car:hand", "carplay"),
    // OpenP2000's own (settings::look, settings::picture).
    ("appearance:openp2000Theme.chosen", "screen"),
    ("appearance:openp2000Picture.screenBrightness", "screen"),
    ("appearance:openp2000Picture.screenContrast", "screen"),
    ("appearance:openp2000Picture.screenSaturation", "screen"),
    ("appearance/cameraPicture", "screen"),
    ("general/tabSettings/camera:autoSwitchOnReverse", "car"),
    // The stock Car Setting rows, all of them, in the stock order.
    ("car/carSetting:mcuCar.reverseCamera", "car"),
    ("car/carSetting:mcuCar.reverseCondition", "car"),
    ("car/carSetting:mcuCar.frontCameraTimeout", "car"),
    ("car/carSetting:mcuCar.rightView", "car"),
    ("car/carSetting:mcuCar.reverseGuidelines", "car"),
    ("car/carSetting:mcuCar.reverseRadar", "car"),
    // What the Media page plays besides the phone.
    ("general/connections:airplayEnabled", "media"),
];

/// Put last on their page.
pub const LAST: &[&str] = &["system/restart"];

/// Named differently (the row and its own page): on LIVI's Audio page "Music"
/// is a volume by its place, on the CarPlay page it has to say so. Devices
/// is Connections (forget phones there; the owner's name for it, 2026-12-23).
pub const LABELS: &[(&str, &str)] = &[
    ("devices", "Connections"),
    ("audio:audioVolume", "Music volume"),
    ("audio:navVolume", "Navigation volume"),
    ("audio:voiceAssistantVolume", "Voice assistant volume"),
    ("audio:callVolume", "Call volume"),
    ("car:hand", "Driving side"),
];

/// Choices not offered: (row, option values). None now (the start page, the
/// one row that had some, is not shown).
pub const OPTIONS_DROPPED: &[(&str, &[&str])] = &[];

pub const DEVELOPER_ROUTE: &str = "developer";
pub const DEVELOPER_FLAGS: [&str; 2] = [
    "/etc/openp2000/developer.enable",
    "/var/lib/openp2000/developer.enable",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// The P2000 tree instead of LIVI's.
    pub p2000: bool,
    /// The Developer page (P2000 tree only).
    pub developer: bool,
}

impl Profile {
    pub const FULL: Self = Self {
        p2000: false,
        developer: false,
    };

    /// From the environment and the files of this system.
    pub fn detect() -> Self {
        let p2000 = match std::env::var("OPENP2000_PROFILE").as_deref() {
            Ok("p2000") => true,
            Ok("full") => false,
            _ => crate::settings::car_setting::available(),
        };
        let developer = std::env::var("OPENP2000_DEVELOPER").as_deref() == Ok("1")
            || DEVELOPER_FLAGS.iter().any(|f| Path::new(f).exists());
        Self { p2000, developer }
    }
}

/// The tree for this system (`Profile::detect`). This crate's own tests
/// keep LIVI's tree: some of them point the Car Setting tool at a test file,
/// which would switch the profile on for the tests running beside them.
pub fn apply(root: Node) -> Node {
    if cfg!(test) {
        return root;
    }
    apply_as(root, Profile::detect())
}

/// The tree for `profile`; LIVI's own tree when it is not the P2000.
pub fn apply_as(mut root: Node, profile: Profile) -> Node {
    if !profile.p2000 {
        return root;
    }
    let mut developer = Vec::new();
    let mut moved = Vec::new();
    if let Kind::Route { children, .. } = &mut root.kind {
        let taken = std::mem::take(children);
        *children = sift(taken, "", &mut developer, &mut moved);
        for &(route, text, icon, after) in PAGES {
            let at = children
                .iter()
                .position(|c| c.route_key() == Some(after))
                .map_or(children.len(), |i| i + 1);
            children.insert(at, Node::route(route, Label::plain(text), Vec::new()).icon(icon));
        }
        // First on their page, in MOVE's order (MOVE names only PAGES and
        // pages `sift` keeps: `filled_later`).
        moved.sort_by_key(|(order, _)| std::cmp::Reverse(*order));
        for (order, node) in moved {
            if let Some(page) = children
                .iter_mut()
                .find(|c| c.route_key() == Some(MOVE[order].1))
                && let Kind::Route { children, .. } = &mut page.kind
            {
                children.insert(0, node);
            }
        }
        // (its rows are there only on the unit)
        children.retain(|c| c.route_key() != Some("screen") || !c.children().is_empty());
        if profile.developer && !developer.is_empty() {
            children.push(
                Node::route(DEVELOPER_ROUTE, Label::plain("Developer"), developer)
                    .icon("debugLogging"),
            );
        }
    }
    root
}

/// A row's address under the page at `route` (see the top of this file).
pub fn address(route: &str, node: &Node) -> String {
    let join = |key: &str| {
        if route.is_empty() {
            key.to_string()
        } else {
            format!("{route}/{key}")
        }
    };
    match &node.kind {
        Kind::Route { route: key, .. } => join(key),
        Kind::KeyBinding { binding } => format!("{route}:bindings.{binding}"),
        Kind::Custom(page) => format!("{route}:page={page:?}"),
        _ => format!("{route}:{}", node.path),
    }
}

/// Keeps what stays; takes the Developer rows into `developer` (as copies of
/// their pages holding only them) and the moved rows into `moved` (with
/// their place in MOVE). A page left empty is dropped, unless rows are still
/// to come to it (`filled_later`).
fn sift(
    nodes: Vec<Node>,
    route: &str,
    developer: &mut Vec<Node>,
    moved: &mut Vec<(usize, Node)>,
) -> Vec<Node> {
    let mut kept = Vec::new();
    for mut node in nodes {
        let at = address(route, &node);
        if let Some(&(_, text)) = LABELS.iter().find(|(row, _)| *row == at) {
            node.label = Label::plain(text);
            if node.page_title.is_some() {
                node.page_title = Some(Label::plain(text));
            }
        }
        if DROP.contains(&at.as_str()) {
            continue;
        }
        if DEVELOPER.contains(&at.as_str()) {
            developer.push(only_kept(node, route));
            continue;
        }
        if let Some(order) = MOVE.iter().position(|(row, _)| *row == at) {
            moved.push((order, node));
            continue;
        }
        if let Some((_, values)) = OPTIONS_DROPPED.iter().find(|(row, _)| *row == at)
            && let Kind::Select { options, .. } = &mut node.kind
        {
            options.retain(|o| !matches!(o.value, OptionValue::Text(v) if values.contains(&v)));
        }
        if let Kind::Route { children, .. } = &mut node.kind {
            let page = at.clone();
            let mut inner = Vec::new();
            let taken = std::mem::take(children);
            let rest = sift(taken, &page, &mut inner, moved);
            if !inner.is_empty() {
                developer.push(with_children(node.clone(), inner));
            }
            if rest.is_empty() && !filled_later(&at) {
                continue;
            }
            if let Kind::Route { children, .. } = &mut node.kind {
                *children = rest;
            }
        }
        kept.push(node);
    }
    let (mut kept, last): (Vec<_>, Vec<_>) = kept
        .into_iter()
        .partition(|n| !LAST.contains(&address(route, n).as_str()));
    kept.extend(last);
    kept
}

/// Top-level pages that get rows after `sift`: MOVE's targets. (Audio is
/// kept only where it holds the Equalizer.)
fn filled_later(at: &str) -> bool {
    MOVE.iter().any(|(_, to)| *to == at)
}

/// A page moved as a whole keeps only what is not dropped on it.
fn only_kept(mut node: Node, route: &str) -> Node {
    let page = address(route, &node);
    if let Kind::Route { children, .. } = &mut node.kind {
        let taken = std::mem::take(children);
        *children = taken
            .into_iter()
            .filter(|c| !DROP.contains(&address(&page, c).as_str()))
            .map(|c| only_kept(c, &page))
            .collect();
    }
    node
}

fn with_children(mut node: Node, rows: Vec<Node>) -> Node {
    if let Kind::Route { children, .. } = &mut node.kind {
        *children = rows;
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::raw_schema;

    const P2000: Profile = Profile {
        p2000: true,
        developer: false,
    };
    const P2000_DEV: Profile = Profile {
        p2000: true,
        developer: true,
    };

    /// Every row (not page) of the tree as (address, node).
    fn rows<'a>(n: &'a Node, route: &str, out: &mut Vec<(String, &'a Node)>) {
        for c in n.children() {
            let at = address(route, c);
            if matches!(c.kind, Kind::Route { .. }) {
                rows(c, &at, out);
            } else {
                out.push((at, c));
            }
        }
    }

    fn pages(n: &Node, route: &str, out: &mut Vec<String>) {
        for c in n.children() {
            if matches!(c.kind, Kind::Route { .. }) {
                let at = address(route, c);
                pages(c, &at, out);
                out.push(at);
            }
        }
    }

    fn all_rows(n: &Node) -> Vec<(String, &Node)> {
        let mut out = Vec::new();
        rows(n, "", &mut out);
        out
    }

    fn addresses(n: &Node) -> Vec<String> {
        let mut out: Vec<String> = all_rows(n).into_iter().map(|(a, _)| a).collect();
        pages(n, "", &mut out);
        out
    }

    /// The rows the P2000 shows (the approved design of 2026-12-09), in tree
    /// order; the unit's own pages (Car's MCU rows, Equalizer,
    /// Web interface, SSH access) are checked by their own tests.
    const VISIBLE: &[&str] = &[
        "devices:bluetoothPairedDevices",
        "carplay:wirelessAaEnabled",
        "carplay:wirelessCpEnabled",
        "carplay:autoConn",
        "carplay:appearanceMode",
        "carplay:audioVolume",
        "carplay:navVolume",
        "carplay:voiceAssistantVolume",
        "carplay:callVolume",
        "carplay:hand",
        "car:autoSwitchOnReverse",
        "media:airplayEnabled",
        "system/about:page=About",
        "system/restart:page=Restart",
    ];

    /// LIVI's tree with the Car Setting page and the rows of Screen (there only where the
    /// tool is).
    fn raw_with_car_setting() -> Node {
        let mut raw = raw_schema();
        if let Kind::Route { children, .. } = &mut raw.kind
            && let Some(car) = children.iter_mut().find(|c| c.route_key() == Some("car"))
            && let Kind::Route { children, .. } = &mut car.kind
            && !children.iter().any(|c| c.route_key() == Some(crate::settings::car_setting::ROUTE))
        {
            children.push(crate::settings::car_setting::page());
        }
        if let Kind::Route { children, .. } = &mut raw.kind
            && let Some(look) = children.iter_mut().find(|c| c.route_key() == Some("appearance"))
            && let Kind::Route { children, .. } = &mut look.kind
        {
            children.extend(crate::settings::picture::rows());
            children.push(crate::settings::look::row(&crate::settings::look::Look::ALL));
        }
        raw
    }

    /// Where a row of the P2000 tree is in LIVI's: the Developer page
    /// mirrors the routes, a MOVE row is named by its new page.
    fn origin(at: &str) -> String {
        let at = at.strip_prefix("developer/").unwrap_or(at);
        for (row, to) in MOVE {
            let key = row.rsplit_once(':').map_or("", |(_, k)| k);
            if at == format!("{to}:{key}") {
                return row.to_string();
            }
        }
        at.to_string()
    }

    #[test]
    fn the_full_profile_is_livis_tree() {
        assert_eq!(apply_as(raw_schema(), Profile::FULL), raw_schema());
        let dev_only = Profile {
            p2000: false,
            developer: true,
        };
        assert_eq!(apply_as(raw_schema(), dev_only), raw_schema());
    }

    #[test]
    fn every_listed_address_exists_in_livis_tree() {
        let raw = addresses(&raw_with_car_setting());
        let listed = DROP
            .iter()
            .chain(DEVELOPER)
            .chain(MOVE.iter().map(|(r, _)| r))
            .chain(LAST)
            .chain(LABELS.iter().map(|(r, _)| r))
            .chain(OPTIONS_DROPPED.iter().map(|(r, _)| r));
        let missing: Vec<_> = listed.filter(|a| !raw.contains(&a.to_string())).collect();
        assert!(missing.is_empty(), "stale addresses: {missing:?}");
        // A moved row goes to one of the unit's pages or to a page that stays.
        for (row, to) in MOVE {
            assert!(
                PAGES.iter().any(|p| p.0 == *to) || raw.contains(&to.to_string()),
                "{row} goes to {to}, which is no page"
            );
        }
        for (route, _, _, after) in PAGES {
            assert!(!raw.contains(&route.to_string()), "{route} is LIVI's page already");
            assert!(raw.contains(&after.to_string()), "{route} follows {after}, which is no page");
        }
        // No row is listed twice.
        let mut all: Vec<_> = DROP.iter().chain(DEVELOPER).chain(MOVE.iter().map(|(r, _)| r)).collect();
        all.sort();
        let n = all.len();
        all.dedup();
        assert_eq!(all.len(), n, "a row is in two of DROP, DEVELOPER and MOVE");
    }

    #[test]
    fn the_p2000_tree_shows_exactly_the_approved_rows() {
        let tree = apply_as(raw_schema(), P2000);
        let shown: Vec<String> = all_rows(&tree)
            .into_iter()
            .map(|(a, _)| a)
            .filter(|a| !a.contains(":mcuCar."))
            .filter(|a| !a.starts_with("audio/dspEq"))
            .filter(|a| !a.starts_with("system/webInterface"))
            .collect();
        assert_eq!(shown, VISIBLE);
        assert!(
            all_rows(&tree).iter().all(|(a, _)| !a.contains("callAudio")),
            "no Call quality page (echo cancellation is fixed to the light profile)"
        );
        let mut top: Vec<_> = tree.children().iter().filter_map(Node::route_key).collect();
        // Audio holds only the Equalizer, which is there only where the unit's DSP tool is
        // (the dsp_eq test points its paths at a fake one while this runs): without it the
        // page is empty and gone.
        if let Some(audio) = tree.children().iter().find(|c| c.route_key() == Some("audio")) {
            let pages: Vec<_> = audio.children().iter().filter_map(Node::route_key).collect();
            assert_eq!(pages, [crate::settings::dsp_eq::ROUTE], "Audio holds the Equalizer only");
            top.retain(|r| *r != "audio");
        }
        assert_eq!(
            top,
            ["devices", "carplay", "car", "media", "system"],
            "General, Video, Appearance and an empty Audio are gone; no Developer page without the flag"
        );
        let phones = tree.children().iter().find(|c| c.route_key() == Some("devices")).unwrap();
        assert_eq!(phones.label.text, "Connections");
    }

    #[test]
    fn the_p2000_tree_has_no_cluster_aux_window_wifi_or_gps_rows() {
        for profile in [P2000, P2000_DEV] {
            let tree = apply_as(raw_schema(), profile);
            for at in addresses(&tree) {
                let lower = at.to_ascii_lowercase();
                for word in [
                    "cluster", "aux", "window", "wifi", "gps", "dashboard",
                    "uizoom", "brightness", "poweroff", "softwareupdate", "btadapter",
                ] {
                    assert!(!lower.contains(word), "{at} contains {word}");
                }
            }
        }
    }

    /// What does nothing on this unit is on no page, with or without the
    /// Developer flag; core keeps the values it has.
    #[test]
    fn the_p2000_tree_hides_what_this_unit_has_no_use_for() {
        for profile in [P2000, P2000_DEV] {
            let tree = apply_as(raw_with_car_setting(), profile);
            let shown = addresses(&tree);
            for hidden in [
                ":speedUnit",
                ":temperatureUnit",
                ":startPage",
                ":language",
                "dab",
                ":systemSoundsVolume",
                ":darkMode",
                ":overlayMessages",
            ] {
                let found: Vec<_> = shown.iter().filter(|a| a.contains(hidden)).collect();
                assert!(found.is_empty(), "{hidden} is shown: {found:?}");
            }
        }
    }

    /// The CarPlay page is the unit's own: nine of LIVI's rows, unchanged but
    /// for the volumes' and the driving side's names.
    #[test]
    fn the_carplay_page_has_the_session_rows_with_volume_names() {
        let tree = apply_as(raw_schema(), P2000);
        let page = &tree.children()[1];
        assert_eq!(page.route_key(), Some("carplay"));
        assert_eq!((page.label.text, page.icon), ("Android Auto & Apple CarPlay", Some("wirelessCp")));
        let labels: Vec<_> = page.children().iter().map(|c| c.label.text).collect();
        assert_eq!(
            labels,
            [
                "Wireless Android Auto",
                "Wireless CarPlay",
                "Auto Connect",
                "Phone Appearance",
                "Music volume",
                "Navigation volume",
                "Voice assistant volume",
                "Call volume",
                "Driving side"
            ]
        );
        for row in &page.children()[4..8] {
            assert!(matches!(row.kind, Kind::Slider));
            assert_eq!(row.page_title.map(|l| l.text), Some(row.label.text));
        }
        let hand = &page.children()[8];
        assert_eq!(hand.path, "hand");
        assert_eq!(hand.page_title.map(|l| l.text), Some("Driving side"));
        let Kind::Select { options, .. } = &hand.kind else {
            panic!("the driving side is a choice: {:?}", hand.kind);
        };
        let choices: Vec<_> = options.iter().map(|o| (o.label.text, o.value.clone())).collect();
        assert_eq!(
            choices,
            [
                ("Left-Hand Drive", OptionValue::Number(0.0)),
                ("Right-Hand Drive", OptionValue::Number(1.0))
            ]
        );
        // LIVI's own tree keeps its names.
        let full = apply_as(raw_schema(), Profile::FULL);
        let audio = full.children().iter().find(|c| c.route_key() == Some("audio")).unwrap();
        assert!(audio.children().iter().any(|c| c.label.text == "Music"));
    }

    /// Car: the camera's automatic switch and all six MCU rows in the stock
    /// order, with or without the Developer flag; none of them is on the
    /// Developer page; the Car Setting page itself is gone from Car.
    #[test]
    fn the_car_page_has_all_the_reverse_rows_and_developer_has_none() {
        let tree = apply_as(raw_with_car_setting(), P2000);
        let car = tree.children().iter().find(|c| c.route_key() == Some("car")).unwrap();
        let keys: Vec<_> = car.children().iter().map(|c| address("car", c)).collect();
        assert_eq!(
            keys,
            [
                "car:autoSwitchOnReverse",
                "car:mcuCar.reverseCamera",
                "car:mcuCar.reverseCondition",
                "car:mcuCar.frontCameraTimeout",
                "car:mcuCar.rightView",
                "car:mcuCar.reverseGuidelines",
                "car:mcuCar.reverseRadar",
            ]
        );
        let labels: Vec<_> = car.children().iter().map(|c| c.label.text).collect();
        assert_eq!(
            labels,
            [
                "Automatic on reverse gear",
                "Reverse camera",
                "Reverse condition",
                "Front camera time out",
                "Dedicated right view",
                "Reverse Guidelines",
                "Reverse radar"
            ]
        );
        assert!(crate::settings::car_setting::is_page(car), "Car is given the MCU values");
        let stock = crate::settings::car_setting::page();
        assert_eq!(&car.children()[1..], stock.children(), "the stock rows, unchanged");

        let dev = apply_as(raw_with_car_setting(), P2000_DEV);
        assert_eq!(
            dev.children().iter().find(|c| c.route_key() == Some("car")),
            Some(car),
            "the same Car page with the flag"
        );
        let page = dev.children().last().unwrap();
        assert!(all_rows(page).iter().all(|(a, _)| !a.contains("mcuCar.")));
        let rows: Vec<_> = all_rows(page)
            .into_iter()
            .map(|(a, _)| a)
            .filter(|a| a.starts_with("car"))
            .collect();
        assert_eq!(
            rows,
            [
                "car:carType",
                "car:carPlayDockPosition",
                "car:page=CarReadings",
                "car/theme:carPlayTheme",
                "car/theme:carPlayVehicleModel",
            ]
        );
        assert!(all_rows(page).iter().any(|(a, _)| a == "general/connections:carName"));

        // Without the tool (the simulator, a desktop): the automatic switch alone.
        let tree = apply_as(raw_schema(), P2000);
        let car = tree.children().iter().find(|c| c.route_key() == Some("car")).unwrap();
        if !car.children().iter().any(|c| c.path.starts_with("mcuCar.")) {
            assert_eq!(car.children().len(), 1);
        }
    }

    #[test]
    fn developer_rows_are_reachable_only_with_the_flag() {
        let plain = apply_as(raw_schema(), P2000);
        let dev = apply_as(raw_schema(), P2000_DEV);
        assert!(plain.children().iter().all(|c| c.route_key() != Some(DEVELOPER_ROUTE)));
        let page = dev.children().last().unwrap();
        assert_eq!(page.route_key(), Some(DEVELOPER_ROUTE));
        // Outside the Developer page both trees are the same.
        let mut without = dev.clone();
        if let Kind::Route { children, .. } = &mut without.kind {
            children.pop();
        }
        assert_eq!(without, plain);
        // On it: every DEVELOPER entry, under the route it came from.
        let mut on_page = addresses(page);
        on_page.extend(all_rows(page).into_iter().map(|(a, _)| a));
        for entry in DEVELOPER {
            assert!(on_page.contains(&entry.to_string()), "{entry} not on the Developer page: {on_page:?}");
        }
        // ...and nothing dropped came back with a moved page.
        for (at, _) in all_rows(page) {
            assert!(!DROP.contains(&at.as_str()), "{at}");
        }
        let bindings: Vec<_> = all_rows(page)
            .into_iter()
            .filter(|(a, _)| a.starts_with("general/keyBindings:"))
            .map(|(a, _)| a)
            .collect();
        assert_eq!(bindings.len(), 39, "41 bindings less the two cluster ones");
        let sections: Vec<_> = page.children().iter().filter_map(Node::route_key).collect();
        assert_eq!(sections, ["general", "car", "audio", "video", "appearance", "system"]);
    }

    #[test]
    fn every_visible_row_still_maps_to_its_config_key() {
        let raw = all_rows(&raw_schema())
            .into_iter()
            .map(|(a, n)| (a, n.path))
            .collect::<Vec<_>>();
        let tree = apply_as(raw_schema(), P2000_DEV);
        for (at, node) in all_rows(&tree) {
            // the unit's own pages (their tests set files up in the same process)
            if at.starts_with("system/webInterface") || at.contains(":mcuCar.") {
                continue;
            }
            assert!(!node.path.is_empty(), "{at} has no config key");
            let was = origin(&at);
            assert!(
                raw.iter().any(|(a, p)| *a == was && *p == node.path),
                "{at} ({}) is not LIVI's row {was}",
                node.path
            );
        }
    }

    /// OpenP2000 SSH access (`settings::ssh_access`): System > SSH access on the
    /// unit, after LIVI's System rows, kept whole by the P2000 profile.
    #[test]
    fn the_ssh_access_page_stays_when_it_exists() {
        let mut raw = raw_schema();
        if let Kind::Route { children, .. } = &mut raw.kind
            && let Some(system) = children.iter_mut().find(|c| c.route_key() == Some("system"))
            && let Kind::Route { children, .. } = &mut system.kind
        {
            children.push(crate::settings::ssh_access::page());
        }
        for profile in [P2000, P2000_DEV] {
            let tree = apply_as(raw.clone(), profile);
            let system = tree.children().iter().find(|c| c.route_key() == Some("system")).unwrap();
            let keys: Vec<_> = system.children().iter().map(|c| address("system", c)).collect();
            assert_eq!(keys, ["system/about", "system/sshAccess", "system/restart"], "Restart is last");
            let page = &system.children()[1];
            assert_eq!(page, &crate::settings::ssh_access::page(), "the page, unchanged");
            let rows: Vec<_> = all_rows(page).into_iter().map(|(a, _)| a).collect();
            assert_eq!(rows, [":page=SshAccess"]);
        }
    }
}
