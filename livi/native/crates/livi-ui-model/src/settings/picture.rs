// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Screen, the brightness, contrast and saturation
// of everything on the screen, and on its page Camera those of the reverse camera's
// picture. The camera's are on top of the screen's: the one makes up for the panel,
// the other for the camera. LIVI's own Contrast / Gamma and Color pages are for its
// compositor, which the unit does not run.
//
//   /var/lib/openp2000/picture.conf   `SCREEN_BRIGHTNESS=-20` and so on, percent,
//                                     -50 to 50; kept in the NAND state
//                                     (NAND_STATE_COPY)
//
// The LCD controller has one colour register for each layer: this UI is on OSD1, the
// gauges on OSD3, the phone (and films) on VIDEO2, the camera on VIDEO1. 0 % is what the
// device tree sets for all of them. The UI writes them when it starts and at every
// change (`registers`). OSD2 is not used.
//
// The camera's page also has Sharpness, which is not the LCD controller's but the
// camera decoder's: `camera_view` keeps it and hands it to the camera's driver.
//
// The file's path can be moved: OPENP2000_PICTURE_FILE.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::settings::{camera_view, car_setting};
use crate::settings::node::{Label, Node, Shown};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/picture.conf";
pub const FILE_ENV: &str = "OPENP2000_PICTURE_FILE";
/// The config object of the rows (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Picture";
/// The camera's page.
pub const CAMERA: &str = "cameraPicture";
/// Percent either way.
pub const MOST: i8 = 50;
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

/// (key in the file, key under `CONFIG_KEY`, path, label, icon); the screen's, then the
/// camera's, each in the order brightness, contrast, saturation.
const ROWS: [(&str, &str, &str, &str, &str); 6] = [
    ("SCREEN_BRIGHTNESS", "screenBrightness", "openp2000Picture.screenBrightness", "Brightness", "displayBrightness"),
    ("SCREEN_CONTRAST", "screenContrast", "openp2000Picture.screenContrast", "Contrast", "contrastGamma"),
    ("SCREEN_SATURATION", "screenSaturation", "openp2000Picture.screenSaturation", "Saturation", "displayColor"),
    ("CAMERA_BRIGHTNESS", "cameraBrightness", "openp2000Picture.cameraBrightness", "Brightness", "displayBrightness"),
    ("CAMERA_CONTRAST", "cameraContrast", "openp2000Picture.cameraContrast", "Contrast", "contrastGamma"),
    ("CAMERA_SATURATION", "cameraSaturation", "openp2000Picture.cameraSaturation", "Saturation", "displayColor"),
];

/// The colour registers (`VP_REG_1`) of the layers: this UI, the gauges, the phone.
const SCREEN_REGISTERS: [u32; 3] = [0xe050_0144, 0xe050_0154, 0xe050_0134];
const CAMERA_REGISTER: u32 = 0xe050_01d8;
/// `osd1-vp`, `osd3-vp`, `video1-vp` and `video2-vp` of the device tree, 0x0040807b: from the
/// low byte up contrast, brightness, saturation, hue (0).
const BRIGHTNESS: u32 = 0x80;
const CONTRAST: u32 = 0x7b;
const SATURATION: u32 = 0x40;

/// Percent, in the order of `ROWS`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picture([i8; 6]);

/// The camera's: brightness, contrast, saturation.
pub const CAMERA_ROWS: usize = 3;
const FIRST_OF_CAMERA: usize = 3;
/// One detent of the knob, percent.
const DETENT: i8 = 5;

impl Picture {
    /// One of the camera's: its name and percentage.
    pub fn camera(&self, at: usize) -> (&'static str, i8) {
        (ROWS[FIRST_OF_CAMERA + at].3, self.0[FIRST_OF_CAMERA + at])
    }

    /// Turns one of the camera's by so many detents; whether it changed.
    pub fn turn_camera(&mut self, at: usize, detents: i8) -> bool {
        let value = &mut self.0[FIRST_OF_CAMERA + at];
        let new = (*value + detents * DETENT).clamp(-MOST, MOST);
        std::mem::replace(value, new) != new
    }

    /// The registers (physical address, value) that show it.
    pub fn registers(&self) -> [(u32, u32); 4] {
        // (what both together ask for may be more than a register holds)
        let word = |camera: [i8; 3]| {
            let part = |base: u32, i: usize| {
                let of = |percent: i8| (100 + i32::from(percent)) as u32;
                ((base * of(self.0[i]) * of(camera[i]) + 5000) / 10_000).min(0xff)
            };
            part(CONTRAST, 1) | part(BRIGHTNESS, 0) << 8 | part(SATURATION, 2) << 16
        };
        let screen = word([0; 3]);
        let [ui, gauges, phone] = SCREEN_REGISTERS.map(|r| (r, screen));
        [ui, gauges, phone, (CAMERA_REGISTER, word([self.0[3], self.0[4], self.0[5]]))]
    }
}

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line of a key counts.
pub fn parse(text: &str) -> Picture {
    let mut out = Picture::default();
    if text.len() > MAX_BYTES {
        return out;
    }
    for (key, value) in text.lines().filter_map(|l| l.trim_end_matches('\r').split_once('=')) {
        if let (Some(i), Ok(percent)) = (ROWS.iter().position(|r| r.0 == key), value.parse::<i8>())
            && (-MOST..=MOST).contains(&percent)
        {
            out.0[i] = percent;
        }
    }
    out
}

fn render(picture: Picture) -> String {
    let lines: String = ROWS.iter().zip(picture.0).map(|(r, v)| format!("{}={v}\n", r.0)).collect();
    format!("# Written by Settings > Screen; percent, -50 to 50.\n{lines}")
}

pub fn current() -> Picture {
    parse(&std::fs::read_to_string(file_path()).unwrap_or_default())
}

fn sliders(rows: std::ops::Range<usize>) -> Vec<Node> {
    let slider = |&(_, _, path, label, icon): &(&str, &str, &'static str, &'static str, &'static str)| {
        Node::slider(Label::plain(label), path)
            .icon(icon)
            .display_value()
            .shown(Shown::Around)
            .page(Label::plain(label))
    };
    ROWS[rows].iter().map(slider).collect()
}

/// What `profile` puts on the page Screen; nothing where this is not the unit.
pub fn nodes() -> Vec<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    if cfg!(test) || !car_setting::available() { Vec::new() } else { rows() }
}

pub(crate) fn rows() -> Vec<Node> {
    let mut out = sliders(0..3);
    let mut camera = sliders(3..6);
    camera.push(camera_view::sharpness_row());
    out.push(Node::route(CAMERA, Label::plain("Camera"), camera).icon("camera"));
    out
}

pub fn is_row(node: &Node) -> bool {
    node.path == camera_view::SHARPNESS_PATH || ROWS.iter().any(|r| r.2 == node.path)
}

/// Whether the node is a row or a page showing it: what needs the values.
pub fn is_page(node: &Node) -> bool {
    is_row(node) || node.children().iter().any(is_row)
}

/// One detent of the knob: 5 %.
pub fn step() -> f32 {
    f32::from(DETENT) / 100.0
}

/// The slider's position, 0 to 1; the middle is 0 %.
fn level(percent: i8) -> f64 {
    f64::from(percent + MOST) / f64::from(2 * i32::from(MOST))
}

fn percent_at(level: f64) -> i8 {
    (level.clamp(0.0, 1.0) * f64::from(2 * i32::from(MOST))).round() as i8 - MOST
}

/// `state` with the values under `config.<CONFIG_KEY>`.
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    if !out.is_object() {
        out = json!({});
    }
    if !out["config"].is_object() {
        out["config"] = json!({});
    }
    let values: serde_json::Map<String, Value> =
        ROWS.iter().zip(current().0).map(|(r, v)| (r.1.to_string(), json!(level(v)))).collect();
    out["config"][CONFIG_KEY] = Value::Object(values);
    out["config"][camera_view::CONFIG_KEY] = camera_view::value();
    out
}

/// Takes the rows' changes out of `changes` (they are not core's) and saves
/// them; the picture to show, if it is another one.
pub fn take(changes: Vec<Change>) -> (Vec<Change>, Option<Picture>) {
    let before = current();
    let (rest, after) = split(changes, before);
    if after == before {
        return (rest, None);
    }
    save(after);
    (rest, Some(after))
}

/// Saves the camera's three as they are here; the screen's stay as the file has them.
pub fn save_camera(picture: Picture) {
    let mut all = current();
    all.0[FIRST_OF_CAMERA..].copy_from_slice(&picture.0[FIRST_OF_CAMERA..]);
    save(all);
}

fn save(picture: Picture) {
    let path = file_path();
    if let Err(e) = livi_base::fs::write_atomic(&path, render(picture), livi_base::fs::SHARED) {
        // (shown all the same: it holds until the next start)
        println!("[ui] picture: cannot write {}: {e}", path.display());
    }
}

fn split(changes: Vec<Change>, mut picture: Picture) -> (Vec<Change>, Picture) {
    let rest = changes
        .into_iter()
        .filter(|change| {
            let Change::Config(patch) = change else {
                return true;
            };
            let Some(ours) = patch.get(CONFIG_KEY) else {
                return true;
            };
            for (i, row) in ROWS.iter().enumerate() {
                if let Some(level) = ours.get(row.1).and_then(Value::as_f64) {
                    picture.0[i] = percent_at(level);
                }
            }
            false
        })
        .collect();
    (rest, picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_chosen_is_the_device_trees_picture() {
        let all = [0xe050_0144, 0xe050_0154, 0xe050_0134, 0xe050_01d8];
        assert_eq!(Picture::default().registers(), all.map(|r| (r, 0x0040_807b)));
    }

    #[test]
    fn the_screens_is_for_all_and_the_cameras_on_top() {
        let words = |text: &str| parse(text).registers().map(|r| r.1);
        assert_eq!(words("SCREEN_BRIGHTNESS=-20\nSCREEN_CONTRAST=20\nSCREEN_SATURATION=30\n"), [0x0053_6694; 4]);
        assert_eq!(words("CAMERA_BRIGHTNESS=40\nCAMERA_CONTRAST=40\n"), [0x0040_807b, 0x0040_807b, 0x0040_807b, 0x0040_b3ac]);
        assert_eq!(words("SCREEN_BRIGHTNESS=-20\nCAMERA_BRIGHTNESS=25\n"), [0x0040_667b, 0x0040_667b, 0x0040_667b, 0x0040_807b]);
    }

    #[test]
    fn no_value_runs_into_the_next_byte() {
        for v in [-MOST, MOST] {
            let words = Picture([v; 6]).registers().map(|r| r.1.to_le_bytes());
            assert!(words.iter().all(|w| w[..3].iter().all(|b| *b > 0) && w[3] == 0), "{words:x?}");
            assert_eq!((words[0][1], words[3][1]), if v > 0 { (0xc0, 0xff) } else { (0x40, 0x20) });
        }
    }

    #[test]
    fn the_file_says_what_was_saved() {
        let picture = Picture([-50, 50, 0, 5, -5, 30]);
        assert_eq!(parse(&render(picture)), picture);
        assert!(render(picture).len() < MAX_BYTES);
        for bad in ["", "SCREEN_BRIGHTNESS=51", "SCREEN_BRIGHTNESS=-51", "SCREEN_BRIGHTNESS=x", "BRIGHTNESS=5"] {
            assert_eq!(parse(bad), Picture::default(), "{bad}");
        }
        assert_eq!(parse("SCREEN_CONTRAST=5\r\nSCREEN_CONTRAST=90\r\n").0[1], 5, "a bad line does not undo a good one");
    }

    #[test]
    fn every_step_can_be_reached() {
        for percent in -MOST..=MOST {
            // `Settings::level` rounds to hundredths.
            assert_eq!(percent_at((level(percent) * 100.0).round() / 100.0), percent);
        }
    }

    #[test]
    fn a_change_is_not_passed_on_and_leaves_the_others() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = Change::Config(json!({ CONFIG_KEY: { "cameraContrast": 0.9 } }));
        let (rest, picture) = split(vec![other.clone(), ours], Picture([1, 2, 3, 4, 5, 6]));
        assert_eq!((rest, picture), (vec![other], Picture([1, 2, 3, 4, 40, 6])));
let rows = rows();
        assert!(rows[..3].iter().all(is_row) && is_page(&rows[3]) && !is_row(&rows[3]));
    }
}
