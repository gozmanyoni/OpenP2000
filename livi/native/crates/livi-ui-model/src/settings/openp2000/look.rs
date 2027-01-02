// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Screen > Theme, how the interface looks
// (`openp2000_cars::look`). The row is there only where more than one theme is
// drawn for the screen.
//
//   /var/lib/openp2000/theme.conf   `theme=amber` or another theme's key;
//                                   kept in the NAND state (NAND_STATE_COPY).
//                                   Without it, or with one that this version or
//                                   this screen does not have: the car's own.
//
// The file's path can be moved: OPENP2000_THEME_FILE. OPENP2000_THEME names a
// theme for one run; then there is nothing to choose.

use std::path::PathBuf;
use std::sync::Mutex;

use livi_core_proto::car;
use serde_json::{Value, json};

use crate::settings::car_setting;
use crate::settings::node::{Label, Node, text_choice};
use crate::settings::view::Change;

pub use openp2000_cars::look::Look;

pub const FILE: &str = "/newroot/var/lib/openp2000/theme.conf";
pub const FILE_ENV: &str = "OPENP2000_THEME_FILE";
/// A theme for one run.
pub const ENV: &str = "OPENP2000_THEME";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Theme";
const CHOSEN_KEY: &str = "chosen";
const PATH: &str = "openp2000Theme.chosen";
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

/// The driver's choice as this process has it: the file is read once.
static CHOSEN: Mutex<Option<Option<Look>>> = Mutex::new(None);
/// The window's size, which is the panel's on a unit.
static SCREEN: Mutex<Option<(u32, u32)>> = Mutex::new(None);

pub fn set_screen(width: u32, height: u32) {
    *SCREEN.lock().unwrap_or_else(|e| e.into_inner()) = Some((width, height));
}

fn fits(look: Look) -> bool {
    let size = *SCREEN.lock().unwrap_or_else(|e| e.into_inner());
    let (width, height) = size.unwrap_or_else(|| {
        let (width, height) = car::current().panel();
        (width.unsigned_abs(), height.unsigned_abs())
    });
    look.fits(width, height)
}

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line counts.
pub fn parse(text: &str) -> Option<Look> {
    if text.len() > MAX_BYTES {
        return None;
    }
    text.lines().filter_map(|line| Look::from_key(line.strip_prefix("theme=")?)).next_back()
}

pub fn render(look: Look) -> String {
    format!(
        "# The interface's theme, written by Settings > Screen > Theme.\n\
         theme={}\n",
        look.key()
    )
}

fn named() -> Option<Look> {
    std::env::var(ENV).ok().and_then(|key| Look::from_key(&key))
}

/// The one shown: of those named, chosen and the car's the first that is drawn for this screen.
fn first(named: Option<Look>, chosen: Option<Look>, own: Look, fits: impl Fn(Look) -> bool) -> Look {
    [named, chosen, Some(own)].into_iter().flatten().find(|look| fits(*look)).unwrap_or_default()
}

pub fn current() -> Look {
    let mut chosen = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    let chosen = *chosen.get_or_insert_with(|| std::fs::read_to_string(file_path()).ok().and_then(|t| parse(&t)));
    first(named(), chosen, openp2000_cars::profile::current().look, fits)
}

/// What `profile` puts on the page Screen; nothing where this is not the unit, or for a run with
/// a theme of its own.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    if cfg!(test) || !car_setting::available() || named().is_some() {
        return None;
    }
    let offered: Vec<Look> = Look::ALL.into_iter().filter(|look| fits(*look)).collect();
    (offered.len() > 1).then(|| row(&offered))
}

pub(crate) fn row(offered: &[Look]) -> Node {
    let choices = offered.iter().map(|l| text_choice(l.name(), l.key())).collect();
    Node::select(Label::plain("Theme"), PATH, choices)
        .icon("appearance")
        .display_value()
        .page(Label::plain("Theme"))
}

/// Whether the node is the row or a page showing it: what needs the value.
pub fn is_page(node: &Node) -> bool {
    node.path == PATH || node.children().iter().any(|c| c.path == PATH)
}

/// `state` with what the row reads, under `config.<CONFIG_KEY>`.
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    out["config"][CONFIG_KEY] = json!({ CHOSEN_KEY: current().key() });
    out
}

/// Takes the row's change out of `changes` (it is neither core's nor the
/// MCU's) and saves it. It counts for this run even if it cannot be saved.
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, chosen) = split(changes);
    if let Some(look) = chosen {
        *CHOSEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(Some(look));
        let path = file_path();
        match livi_base::fs::write_atomic(&path, render(look), livi_base::fs::SHARED) {
            Ok(()) => println!("[ui] theme: wrote {} ({})", path.display(), look.key()),
            Err(e) => println!("[ui] theme: cannot write {}: {e}", path.display()),
        }
    }
    rest
}

fn split(changes: Vec<Change>) -> (Vec<Change>, Option<Look>) {
    let mut chosen = None;
    let rest = changes
        .into_iter()
        .filter(|change| {
            let Change::Config(patch) = change else {
                return true;
            };
            let Some(ours) = patch.get(CONFIG_KEY) else {
                return true;
            };
            chosen = ours.get(CHOSEN_KEY).and_then(Value::as_str).and_then(Look::from_key).or(chosen);
            false
        })
        .collect();
    (rest, chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_says_what_was_saved() {
        for look in Look::ALL {
            assert_eq!(parse(&render(look)), Some(look));
        }
        assert_eq!(parse("theme=flat\ntheme=a later version's\n"), Some(Look::Flat), "a bad line does not undo a good one");
        for bad in ["", "theme=", "theme=Amber", "amber", &format!("theme=amber\n{}", "#".repeat(MAX_BYTES))] {
            assert_eq!(parse(bad), None, "{bad:.20}");
        }
    }

    #[test]
    fn a_theme_that_does_not_fit_the_screen_is_passed_over() {
        let all = |_| true;
        assert_eq!(first(None, None, Look::Flat, all), Look::Flat, "the car's own");
        assert_eq!(first(None, Some(Look::Amber), Look::Flat, all), Look::Amber, "the driver's");
        assert_eq!(first(Some(Look::Flat), Some(Look::Amber), Look::Amber, all), Look::Flat, "this run's");
        assert_eq!(first(None, Some(Look::Flat), Look::Amber, |l| l != Look::Flat), Look::Amber);
        assert_eq!(first(None, None, Look::Flat, |_| false), Look::Amber, "never none");
    }

    #[test]
    fn the_change_is_not_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = |v: &str| Change::Config(json!({ CONFIG_KEY: { CHOSEN_KEY: v } }));
        assert_eq!(split(vec![other.clone(), ours("flat")]), (vec![other.clone()], Some(Look::Flat)));
        assert_eq!(split(vec![ours("none"), other.clone()]), (vec![other], None));
    }

    #[test]
    fn the_row_shows_what_is_chosen() {
        let row = row(&Look::ALL);
        assert!(is_page(&row) && is_page(&Node::route("screen", Label::plain("Screen"), vec![row])));
        assert_eq!(with_values(&json!({"config": {"hand": 1}}))["config"]["hand"], 1);
    }
}
