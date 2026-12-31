// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): the calibration of a touch panel behind the MCU (the
// PCM 3.0) and its Settings page. The four crosses themselves are the P2000
// UI's, openp2000-ui, features/setup/calibrate.rs.
//
//   /var/lib/openp2000/touch.conf   `matrix=a,b,c,d,e,f` once calibrated, or
//                                   `matrix=default` after a Reset; kept in
//                                   the NAND state (NAND_STATE_COPY). Without
//                                   it the calibration opens at the start.
//
// Not one of `settings::kept`'s lines: those are core's own configuration,
// which the boot script copies into config.json. Core never sees this one.
//
// Settings > System > Touch has "Calibrate" and "Reset": changes that `take`
// hands to the UI, never to core.
//
// The file's path can be moved: OPENP2000_TOUCH_FILE. OPENP2000_TOUCH_CALIBRATE=1
// opens the calibration at the start in any case (the boot stick's
// `touch-calibrate`), 0 never.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::super::custom::touch::{TARGETS, solve};
use crate::settings::custom::info;
use crate::settings::node::{CustomPage, Kind, Label, Node};
use crate::settings::view::{Change, Row, RowKind};

pub const FILE: &str = "/newroot/var/lib/openp2000/touch.conf";
pub const FILE_ENV: &str = "OPENP2000_TOUCH_FILE";
pub const CALIBRATE_ENV: &str = "OPENP2000_TOUCH_CALIBRATE";
/// The config object of the page's buttons (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Touch";
pub const ROUTE: &str = "touchPanel";
/// How far a touch may lie from its cross once the matrix is applied, as a
/// fraction of the screen. One touch that is off by d leaves d/4 at each of
/// the four, so this refuses a touch about a tenth of the screen off.
pub const MAX_ERROR: f64 = 0.025;
/// By how much the matrix may shrink or stretch the panel's area.
pub const AREA: std::ops::RangeInclusive<f64> = 0.25..=4.0;
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

static AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Said once by the UI at its start: whether this unit has a touch panel to
/// calibrate, and so the page. Never set on the desktop.
pub fn set_available(on: bool) {
    AVAILABLE.store(on, Ordering::Relaxed);
}

pub fn available() -> bool {
    AVAILABLE.load(Ordering::Relaxed)
}

/// What the file says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Saved {
    /// No file, or nothing valid in it.
    Nothing,
    /// Reset: the panel as it is.
    Default,
    Matrix([f64; 6]),
}

impl Saved {
    pub fn matrix(self) -> Option<[f64; 6]> {
        match self {
            Self::Matrix(m) => Some(m),
            _ => None,
        }
    }
}

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// `a,b,c,d,e,f`: screen x = a*x + b*y + c and y = d*x + e*y + f, all as
/// fractions (0 to 1) of the raw range and of the screen.
pub fn parse_matrix(text: &str) -> Option<[f64; 6]> {
    let values: Vec<f64> = text
        .split(',')
        .map(|v| v.trim().parse().ok().filter(|v: &f64| v.is_finite()))
        .collect::<Option<_>>()?;
    values.try_into().ok()
}

/// Whether a matrix can be a panel's: neither squashed flat nor blown up.
/// A damaged file must not leave a unit that cannot be touched.
pub fn plausible(m: &[f64; 6]) -> bool {
    m.iter().all(|v| v.is_finite()) && AREA.contains(&(m[0] * m[4] - m[1] * m[3]).abs())
}

pub fn parse(text: &str) -> Saved {
    if text.len() > MAX_BYTES {
        return Saved::Nothing;
    }
    let mut saved = Saved::Nothing;
    for line in text.lines() {
        let Some(value) = line.trim_end_matches('\r').strip_prefix("matrix=") else {
            continue;
        };
        if value == "default" {
            saved = Saved::Default;
        } else if let Some(m) = parse_matrix(value).filter(plausible) {
            saved = Saved::Matrix(m);
        }
    }
    saved
}

pub fn render(saved: Saved) -> String {
    let value = match saved {
        Saved::Matrix(m) => m.map(|v| format!("{v:.6}")).join(","),
        _ => "default".into(),
    };
    format!(
        "# The touch panel's calibration, written by the OpenP2000 UI.\n\
         # Settings > System > Touch does it again; without this file it opens at the start.\n\
         matrix={value}\n"
    )
}

pub fn load() -> Saved {
    load_from(&file_path())
}

fn load_from(path: &Path) -> Saved {
    std::fs::read_to_string(path).map_or(Saved::Nothing, |t| parse(&t))
}

pub fn save(saved: Saved) -> std::io::Result<()> {
    livi_base::fs::write_atomic(&file_path(), render(saved), livi_base::fs::SHARED)
}

/// Whether the calibration opens at this start.
pub fn due_at_start() -> bool {
    due(available(), std::env::var(CALIBRATE_ENV).ok().as_deref(), load())
}

fn due(available: bool, asked: Option<&str>, saved: Saved) -> bool {
    available
        && match asked {
            Some("1") => true,
            Some("0") => false,
            _ => saved == Saved::Nothing,
        }
}

/// The matrix for the raw points touched at `TARGETS`; `None` where they do
/// not lie as the crosses do.
pub fn calibrate(touched: &[(f64, f64)]) -> Option<[f64; 6]> {
    let m = solve(touched).filter(plausible)?;
    let near = touched.iter().zip(&TARGETS).all(|(&at, &target)| off(&m, at, target) <= MAX_ERROR);
    near.then_some(m)
}

/// How far the raw point `at` lands from `target` (the larger axis).
pub fn off(m: &[f64; 6], (u, v): (f64, f64), (x, y): (f64, f64)) -> f64 {
    let dx = m[0] * u + m[1] * v + m[2] - x;
    let dy = m[3] * u + m[4] * v + m[5] - y;
    dx.abs().max(dy.abs())
}

/// The page, for the System section; `None` where there is no panel.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test) && available()).then(page)
}

pub fn page() -> Node {
    Node::route(
        ROUTE,
        Label::plain("Touchscreen"),
        vec![Node::new(
            Kind::Custom(CustomPage::TouchPanel),
            Label::plain("Touchscreen"),
            "",
        )],
    )
    .icon("touch")
}

/// The page's rows (`custom::rows` for `CustomPage::TouchPanel`).
pub fn rows() -> Vec<Row> {
    rows_for(load())
}

fn rows_for(saved: Saved) -> Vec<Row> {
    let button = |label: &str, button: &str, ask: &str, enabled| Row {
        kind: RowKind::Button,
        label: label.into(),
        button: button.into(),
        outlined: true,
        enabled,
        change: Some(Change::Config(json!({ CONFIG_KEY: { ask: true } }))),
        ..Row::default()
    };
    let calibrated = saved.matrix().is_some();
    vec![
        info("Calibrated".into(), None, if calibrated { "Yes" } else { "No" }.into()),
        button("Touch the crosses", "Calibrate", "calibrate", true),
        button("Panel as delivered", "Reset", "reset", calibrated),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Calibrate,
    Reset,
}

/// Takes the page's changes out of `changes` (they are not core's), and says
/// what was asked for.
pub fn take(changes: Vec<Change>) -> (Vec<Change>, Option<Ask>) {
    let mut ask = None;
    let rest = changes
        .into_iter()
        .filter(|change| {
            let Change::Config(patch) = change else {
                return true;
            };
            let Some(ours) = patch.get(CONFIG_KEY) else {
                return true;
            };
            let on = |key: &str| ours.get(key).and_then(Value::as_bool) == Some(true);
            if on("calibrate") {
                ask = Some(Ask::Calibrate);
            } else if on("reset") {
                ask = Some(Ask::Reset);
            }
            false
        })
        .collect();
    (rest, ask)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURNED: [f64; 6] = [-1.1, 0.0, 1.05, 0.0, 0.9, 0.04];

    #[test]
    fn the_file_says_what_was_saved() {
        for saved in [Saved::Default, Saved::Matrix(TURNED)] {
            assert_eq!(parse(&render(saved)), saved);
        }
        assert_eq!(parse("matrix=default\r\n"), Saved::Default);
        assert_eq!(parse("matrix=1,0,0,0,1,0\nmatrix=1,0\n"), Saved::Matrix([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
        for bad in [
            "",
            "# matrix=default\n",
            "matrix=\n",
            "matrix=1,0,0,0,1\n",
            "matrix=1,0,NaN,0,1,0\n",
            // every touch on one line, or a screen's width per step
            "matrix=1,0,0,1,0,0\n",
            "matrix=9,0,0,0,9,0\n",
        ] {
            assert_eq!(parse(bad), Saved::Nothing, "{bad:?}");
        }
        assert_eq!(parse(&"matrix=default\n".repeat(100)), Saved::Nothing, "too long: not ours");
    }

    #[test]
    fn it_opens_at_the_start_until_it_is_saved_or_when_asked() {
        let matrix = Saved::Matrix(TURNED);
        assert!(due(true, None, Saved::Nothing));
        assert!(due(true, Some(""), Saved::Nothing), "an empty variable asks nothing");
        assert!(!due(true, None, Saved::Default) && !due(true, None, matrix));
        assert!(due(true, Some("1"), matrix), "the stick's file");
        assert!(!due(true, Some("0"), Saved::Nothing));
        assert!(!due(false, Some("1"), Saved::Nothing), "no panel, no calibration");
    }

    #[test]
    fn any_panel_is_put_right_and_a_wrong_touch_is_refused() {
        // Turned, mirrored, shifted, axes swapped: raw values for a screen point.
        let panels: [fn(f64, f64) -> (f64, f64); 4] = [
            |x, y| (x, y),
            |x, y| (0.95 - x * 0.85, y * 0.8 + 0.12),
            |x, y| (1.0 - x, 1.0 - y),
            |x, y| (y * 0.9 + 0.05, x * 0.9 + 0.02),
        ];
        for (n, panel) in panels.iter().enumerate() {
            // The MCU's 8 bits per axis.
            let raw = |x, y| {
                let (u, v) = panel(x, y);
                ((u * 255.0).round() / 255.0, (v * 255.0).round() / 255.0)
            };
            let mut touched: Vec<_> = TARGETS.iter().map(|&(x, y)| raw(x, y)).collect();
            let m = calibrate(&touched).unwrap_or_else(|| panic!("panel {n}"));
            for (x, y) in [(0.0, 0.0), (0.5, 0.5), (1.0, 0.3), (0.2, 1.0)] {
                assert!(off(&m, raw(x, y), (x, y)) < 0.01, "panel {n} at {x},{y}");
            }
            touched[2].0 -= 0.2;
            assert_eq!(calibrate(&touched), None, "panel {n}: one touch beside its cross");
        }
        assert_eq!(calibrate(&[(0.5, 0.5); 4]), None);
        assert_eq!(calibrate(&TARGETS[..3]), None);
        let close = TARGETS.map(|(x, y)| (0.5 + x * 0.1, 0.5 + y * 0.1));
        assert_eq!(calibrate(&close), None, "all in one place");
        let crossed = [TARGETS[0], TARGETS[2], TARGETS[1], TARGETS[3]];
        assert_eq!(calibrate(&crossed), None, "in the wrong order");
    }

    #[test]
    fn the_buttons_are_taken_and_never_reach_core() {
        let rows = rows_for(Saved::Matrix(TURNED));
        let other = Change::Config(json!({ "darkMode": true }));
        for (row, ask) in rows[1..].iter().zip([Ask::Calibrate, Ask::Reset]) {
            assert!(row.enabled);
            let (rest, got) = take(vec![other.clone(), row.change.clone().unwrap()]);
            assert_eq!((rest, got), (vec![other.clone()], Some(ask)));
        }
        assert!(!rows_for(Saved::Default)[2].enabled, "nothing to reset");
        assert_eq!(take(vec![other.clone()]), (vec![other], None));
    }
}
