// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Car > Camera size and Camera shape, how
// the reverse camera's picture lies on the screen. Kept in the file of
// `camera_format` (revcam.conf, keys below; the others stay) and handed to the
// running driver, so a choice counts at once.
//
//   Camera size                      REVCAM_OUT    _PANEL  _PRIO
//     Beside parking display         848,480,0,0     1       1    (without a file)
//     Full screen                    1280,480,0,0    0       1
//     Full screen, parking on top    1280,480,0,0    1       1
//   (A car without parking sensors has no choice: the picture fills its panel.)
//   Camera shape                     REVCAM_FIT
//     Stretched                      stretch                      (without a file)
//     Original                       shape         black beside the picture
//     Cropped                        crop          cut at the top and bottom
//
// And the row Sharpness of Settings > Screen > Camera (its page is `picture`'s):
// REVCAM_SHARPNESS, 0 to 100 percent of what the camera's decoder can sharpen;
// 0, also without a file, is as the original firmware has it.
//
// REVCAM_PRIO=1 (the picture under the UI) counts only from the next start if
// a stick's file had it 0.
//
// The driver's files can be moved: OPENP2000_REVCAM_VIEW, OPENP2000_REVCAM_SHARPNESS.

use std::path::PathBuf;

use livi_core_proto::car::{self, Car};
use serde_json::{Value, json};

use crate::settings::camera_format::file_path;
use crate::settings::car_setting;
use crate::settings::node::{Label, Node, Shown, text_choice};
use crate::settings::view::Change;

/// The driver's area and fit, "width height x y fit".
pub const DRIVER: &str = "/sys/devices/platform/p2000-revcam/view";
pub const DRIVER_ENV: &str = "OPENP2000_REVCAM_VIEW";
/// The driver's sharpening, percent.
pub const DRIVER_SHARPNESS: &str = "/sys/devices/platform/p2000-revcam/sharpness";
pub const DRIVER_SHARPNESS_ENV: &str = "OPENP2000_REVCAM_SHARPNESS";
/// Shows the picture also without the reverse input.
pub const DRIVER_FORCE: &str = "/sys/devices/platform/p2000-revcam/force";
pub const DRIVER_FORCE_ENV: &str = "OPENP2000_REVCAM_FORCE";
/// The config object of the rows (never sent to core).
pub const CONFIG_KEY: &str = "openp2000CameraView";
const SIZE: &str = "size";
const SHAPE: &str = "shape";
const SHARPNESS: &str = "sharpness";
pub const SHARPNESS_PATH: &str = "openp2000CameraView.sharpness";
const SIZE_PATH: &str = "openp2000CameraView.size";
const SHAPE_PATH: &str = "openp2000CameraView.shape";
const HEADER: &str = "# REVCAM_OUT, _PANEL, _PRIO and _FIT: Settings > Car > Camera size, Camera shape";
/// An area that is none of the choices: a stick's.
const OTHER: &str = "From a stick";
/// The camera area beside the parking display, and the whole screen.
const BESIDE: [i32; 4] = [848, 480, 0, 0];
const FULL: [i32; 4] = [1280, 480, 0, 0];
/// A file longer than this is not taken over.
const MAX_BYTES: usize = 4096;

/// (key, label, area, parking display)
const SIZES: [(&str, &str, [i32; 4], bool); 3] = [
    ("beside", "Beside parking display", BESIDE, true),
    ("full", "Full screen", FULL, false),
    ("over", "Full screen, parking on top", FULL, true),
];
/// (key, label, the driver's `fit`), the key as in the file
const SHAPES: [(&str, &str, i32); 3] =
    [("stretch", "Stretched", 0), ("shape", "Original", 1), ("crop", "Cropped", 2)];

/// How the picture lies on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// Width, height, x, y.
    pub out: [i32; 4],
    pub panel: bool,
    /// Index into `SHAPES`.
    shape: usize,
    /// Percent.
    sharpness: u8,
}

impl View {
    /// Without a file: the driver's own defaults in that car.
    fn of(car: Car) -> Self {
        let (w, h) = car.panel();
        let panel = car.parking_sensors();
        Self { out: if panel { BESIDE } else { [w, h, 0, 0] }, panel, shape: 0, sharpness: 0 }
    }

    /// The camera has the whole width: the parking display is on top of it, or
    /// not shown. Else it stands beside.
    pub fn wide(&self) -> bool {
        self.out[0] > BESIDE[0]
    }

    fn size(&self) -> Option<&'static str> {
        SIZES
            .iter()
            .find(|(_, _, out, panel)| *out == self.out && (*panel == self.panel || !self.wide()))
            .map(|(key, ..)| *key)
    }

    fn driver_line(&self) -> String {
        let [w, h, x, y] = self.out;
        format!("{w} {h} {x} {y} {}\n", SHAPES[self.shape].2)
    }
}

/// A rectangle on the car's panel, as p2000-autostart takes it.
fn area(value: &str, car: Car) -> Option<[i32; 4]> {
    let v: Vec<i32> = value
        .split(',')
        .map(|n| n.bytes().all(|b| b.is_ascii_digit()).then(|| n.parse().ok()).flatten())
        .collect::<Option<_>>()?;
    let out: [i32; 4] = v.try_into().ok()?;
    let [w, h, x, y] = out;
    let (pw, ph) = car.panel();
    let fits = (16..=pw).contains(&w) && (16..=ph).contains(&h) && x <= pw - w && y <= ph - h;
    fits.then_some(out)
}

/// What the file says, read as p2000-autostart does: the last valid line of a
/// key counts.
pub fn parse(text: &str) -> View {
    parse_in(text, car::current())
}

fn parse_in(text: &str, car: Car) -> View {
    let mut view = View::of(car);
    for (key, value) in text.lines().filter_map(|l| l.trim_end_matches('\r').split_once('=')) {
        match key {
            "REVCAM_OUT" => view.out = area(value, car).unwrap_or(view.out),
            "REVCAM_PANEL" if value == "0" || value == "1" => view.panel = value == "1",
            "REVCAM_FIT" => {
                view.shape = SHAPES.iter().position(|(k, ..)| *k == value).unwrap_or(view.shape);
            }
            "REVCAM_SHARPNESS" => {
                let percent = value.bytes().all(|b| b.is_ascii_digit()).then(|| value.parse().ok()).flatten();
                view.sharpness = percent.filter(|p| *p <= 100).unwrap_or(view.sharpness);
            }
            _ => {}
        }
    }
    view
}

pub fn current() -> View {
    parse(&std::fs::read_to_string(file_path()).unwrap_or_default())
}

/// The file with `keys` set; what else `old` says stays.
fn render(old: &str, keys: &[(&str, String)]) -> String {
    let old = if old.len() > MAX_BYTES { "" } else { old };
    let ours = |line: &str| line.split_once('=').is_some_and(|(k, _)| keys.iter().any(|(key, _)| *key == k));
    let mut text: String = old
        .lines()
        .filter(|line| !ours(line) && *line != HEADER)
        .map(|line| format!("{line}\n"))
        .collect();
    text += HEADER;
    text.push('\n');
    for (key, value) in keys {
        text += &format!("{key}={value}\n");
    }
    text
}

/// The rows, for the Car section; none where there is no MCU to report
/// reverse. A car without a parking display has no size to choose.
pub fn nodes() -> Vec<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    if cfg!(test) || !car_setting::available() {
        return Vec::new();
    }
    let mut rows = rows();
    if !car::current().parking_sensors() {
        rows.remove(0);
    }
    rows
}

fn rows() -> Vec<Node> {
    vec![
        Node::select(
            Label::plain("Camera size"),
            SIZE_PATH,
            SIZES.iter().map(|(key, label, ..)| text_choice(label, key)).collect(),
        )
        .icon("carCameraSize")
        .display_value(),
        Node::select(
            Label::plain("Camera shape"),
            SHAPE_PATH,
            SHAPES.iter().map(|(key, label, _)| text_choice(label, key)).collect(),
        )
        .icon("carCameraShape")
        .display_value(),
    ]
}

/// The row Sharpness, for the page `picture` makes.
pub(crate) fn sharpness_row() -> Node {
    Node::slider(Label::plain("Sharpness"), SHARPNESS_PATH)
        .icon("cameraSharpness")
        .display_value()
        .shown(Shown::Percent)
        .page(Label::plain("Sharpness"))
}

/// Whether the node is a row or a page showing it: what needs the values
/// (Sharpness: `picture::is_page`).
pub fn is_page(node: &Node) -> bool {
    let ours = |n: &Node| n.path == SIZE_PATH || n.path == SHAPE_PATH;
    ours(node) || node.children().iter().any(ours)
}

/// What the rows read, under `config.<CONFIG_KEY>`.
pub fn value() -> Value {
    let view = current();
    json!({ SIZE: view.size().unwrap_or(OTHER), SHAPE: SHAPES[view.shape].0, SHARPNESS: f64::from(view.sharpness) / 100.0 })
}

/// Takes the rows' changes out of `changes` (they are neither core's nor the
/// MCU's), saves them and hands them to the driver.
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, keys) = split(changes);
    if !keys.is_empty() {
        let path = file_path();
        let text = render(&std::fs::read_to_string(&path).unwrap_or_default(), &keys);
        match livi_base::fs::write_atomic(&path, &text, livi_base::fs::SHARED) {
            Ok(()) => println!("[ui] camera view: wrote {}", path.display()),
            Err(e) => {
                println!("[ui] camera view: cannot write {}: {e}", path.display());
                return rest;
            }
        }
        let view = parse(&text);
        let changed = |sharpness: bool| keys.iter().any(|(k, _)| (*k == "REVCAM_SHARPNESS") == sharpness);
        if changed(false) {
            tell_driver(DRIVER_ENV, DRIVER, &view.driver_line());
        }
        if changed(true) {
            tell_driver(DRIVER_SHARPNESS_ENV, DRIVER_SHARPNESS, &format!("{}\n", view.sharpness));
        }
    }
    rest
}

/// The front or side camera is (no longer) to be shown.
pub fn show_other(on: bool) {
    tell_driver(DRIVER_FORCE_ENV, DRIVER_FORCE, if on { "1\n" } else { "0\n" });
}

/// No driver (off, or not loaded): the file counts at the next start.
fn tell_driver(env: &str, path: &str, line: &str) {
    let file = std::env::var_os(env).filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(path), PathBuf::from);
    if file.exists()
        && let Err(e) = std::fs::write(&file, line)
    {
        println!("[ui] camera view: the driver refused it: {e}");
    }
}

fn split(changes: Vec<Change>) -> (Vec<Change>, Vec<(&'static str, String)>) {
    let mut keys = Vec::new();
    let rest = changes
        .into_iter()
        .filter(|change| {
            let Change::Config(patch) = change else {
                return true;
            };
            let Some(ours) = patch.get(CONFIG_KEY) else {
                return true;
            };
            let chosen = |key: &str| ours.get(key).and_then(Value::as_str);
            if let Some((.., out, panel)) = SIZES.iter().find(|(k, ..)| chosen(SIZE) == Some(*k)) {
                keys.push(("REVCAM_OUT", out.map(|n| n.to_string()).join(",")));
                keys.push(("REVCAM_PANEL", u8::from(*panel).to_string()));
                keys.push(("REVCAM_PRIO", "1".into()));
            }
            if let Some((key, ..)) = SHAPES.iter().find(|(k, ..)| chosen(SHAPE) == Some(*k)) {
                keys.push(("REVCAM_FIT", (*key).into()));
            }
            if let Some(level) = ours.get(SHARPNESS).and_then(Value::as_f64) {
                keys.push(("REVCAM_SHARPNESS", format!("{:.0}", level.clamp(0.0, 1.0) * 100.0)));
            }
            false
        })
        .collect();
    (rest, keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(old: &str, key: &str, value: &str) -> String {
        let (rest, keys) = split(vec![Change::Config(json!({ CONFIG_KEY: { key: value } }))]);
        assert!(rest.is_empty(), "not passed on");
        render(old, &keys)
    }

    #[test]
    fn the_file_says_what_was_chosen() {
        assert_eq!((parse("").size(), parse("").shape), (Some("beside"), 0), "the driver's own defaults");
        for (size, ..) in SIZES {
            for (at, (shape, _, fit)) in SHAPES.iter().enumerate() {
                let view = parse(&pick(&pick("", SIZE, size), SHAPE, shape));
                assert_eq!((view.size(), view.shape), (Some(size), at));
                assert_eq!(view.wide(), size != "beside");
                let area = if view.wide() { "1280 480 0 0" } else { "848 480 0 0" };
                assert_eq!(view.driver_line(), format!("{area} {fit}\n"));
            }
        }
    }

    #[test]
    fn a_choice_leaves_the_other_settings_alone() {
        let stick = "# mine\r\nREVCAM_PRIO=0\r\nREVCAM_CAMERA=pal\r\nREVCAM_FIT=crop\r\n";
        let text = pick(stick, SIZE, "over");
        assert_eq!(
            text,
            format!("# mine\nREVCAM_CAMERA=pal\nREVCAM_FIT=crop\n{HEADER}\nREVCAM_OUT=1280,480,0,0\nREVCAM_PANEL=1\nREVCAM_PRIO=1\n")
        );
        assert_eq!(pick(&text, SIZE, "over"), text, "nothing piles up");
        let format = crate::settings::camera_format::render(&text, crate::settings::camera_format::Format::Pal);
        assert_eq!(parse(&format), parse(&text), "the format's choice keeps it");
    }

    #[test]
    fn the_sharpness_is_kept_in_percent() {
        assert_eq!(parse("").sharpness, 0, "the original firmware's");
        for percent in 0..=100u8 {
            let change = Change::Config(json!({ CONFIG_KEY: { SHARPNESS: f64::from(percent) / 100.0 } }));
            let text = render("REVCAM_FIT=crop\n", &split(vec![change]).1);
            assert_eq!((parse(&text).sharpness, parse(&text).shape), (percent, 2), "{text}");
        }
        for bad in ["101", "-1", "+5", "x", ""] {
            assert_eq!(parse(&format!("REVCAM_SHARPNESS=40\nREVCAM_SHARPNESS={bad}\n")).sharpness, 40, "{bad}");
        }
    }

    #[test]
    fn a_sticks_own_area() {
        assert_eq!(parse("REVCAM_OUT=640,480,320,0\r\n").size(), None);
        assert_eq!(parse("REVCAM_OUT=1280,480,0,0\n").size(), Some("over"));
        for bad in ["1280,480,10,0", "1280,480,0", "a,b,c,d", "8,8,0,0", "-1,480,0,0", "", "+848,480,0,0"] {
            assert_eq!(parse(&format!("REVCAM_OUT={bad}\nREVCAM_FIT=round\nREVCAM_PANEL=2\n")), View::of(Car::Cic), "{bad}");
        }
    }

    #[test]
    fn a_small_panel_is_filled_whatever_the_shape() {
        for (key, _, fit) in SHAPES {
            let view = parse_in(&pick("", SHAPE, key), Car::Pcm30);
            assert_eq!(view.driver_line(), format!("400 240 0 0 {fit}\n"));
            assert!(!view.wide() && !view.panel, "no parking display to put beside or on top");
        }
        let stick = |out: &str| parse_in(&format!("REVCAM_OUT={out}\n"), Car::Pcm30).out;
        assert_eq!(stick("320,240,40,0"), [320, 240, 40, 0]);
        assert_eq!(stick("848,480,0,0"), [400, 240, 0, 0], "the wide screen's does not fit");
    }

    #[test]
    fn other_changes_are_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        assert_eq!(split(vec![other.clone()]), (vec![other], Vec::new()));
        assert!(rows().iter().all(is_page));
    }
}
