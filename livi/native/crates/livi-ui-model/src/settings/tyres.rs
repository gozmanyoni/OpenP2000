// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Car > Tyres, which of the owner's two
// pictures of the car Home shows. Only a picture: nothing is sent to the car.
//
//   /var/lib/openp2000/tyres.conf   `tyres=summer` or `tyres=winter`; kept in
//                                   the NAND state (NAND_STATE_COPY). Without
//                                   it: winter.
//
// Neither core's configuration (`settings::kept`) nor the MCU's
// (`car_setting`): `take` keeps the change from both. The row is there only
// where the build has both pictures (`set_available`).
//
// The file's path can be moved: OPENP2000_TYRES_FILE.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::settings::node::{Label, Node, text_choice};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/tyres.conf";
pub const FILE_ENV: &str = "OPENP2000_TYRES_FILE";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Tyres";
const FITTED: &str = "fitted";
const PATH: &str = "openp2000Tyres.fitted";
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tyres {
    Summer,
    #[default]
    Winter,
}

impl Tyres {
    pub fn key(self) -> &'static str {
        match self {
            Self::Summer => "summer",
            Self::Winter => "winter",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        [Self::Summer, Self::Winter].into_iter().find(|t| t.key() == key)
    }
}

static AVAILABLE: AtomicBool = AtomicBool::new(false);
/// The choice as this process has it: the file is read once.
static CURRENT: Mutex<Option<Tyres>> = Mutex::new(None);

/// Said once by the UI at its start: whether it has a picture for both.
pub fn set_available(on: bool) {
    AVAILABLE.store(on, Ordering::Relaxed);
}

pub fn available() -> bool {
    AVAILABLE.load(Ordering::Relaxed)
}

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line counts; winter without one.
pub fn parse(text: &str) -> Tyres {
    if text.len() > MAX_BYTES {
        return Tyres::default();
    }
    text.lines()
        .filter_map(|line| Tyres::from_key(line.strip_prefix("tyres=")?))
        .next_back()
        .unwrap_or_default()
}

pub fn render(tyres: Tyres) -> String {
    format!(
        "# The tyres in the picture on Home, written by Settings > Car > Tyres.\n\
         tyres={}\n",
        tyres.key()
    )
}

pub fn current() -> Tyres {
    let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    *current.get_or_insert_with(|| std::fs::read_to_string(file_path()).map_or_else(|_| Tyres::default(), |t| parse(&t)))
}

/// The row, for the Car section; `None` without the pictures.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test) && available()).then(row)
}

fn row() -> Node {
    Node::select(
        Label::plain("Tyres"),
        PATH,
        vec![text_choice("Summer", Tyres::Summer.key()), text_choice("Winter", Tyres::Winter.key())],
    )
    .icon("tyres")
    .display_value()
    .page(Label::plain("Tyres"))
}

/// Whether the node is the row or a page showing it: what needs the value.
pub fn is_page(node: &Node) -> bool {
    node.path == PATH || node.children().iter().any(|c| c.path == PATH)
}

/// What the row reads, under `config.<CONFIG_KEY>`.
pub fn value() -> Value {
    json!({ FITTED: current().key() })
}

/// Takes the row's change out of `changes` (it is neither core's nor the
/// MCU's) and saves it. It counts for this run even if it cannot be saved.
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, chosen) = split(changes);
    if let Some(tyres) = chosen {
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(tyres);
        let path = file_path();
        match livi_base::fs::write_atomic(&path, render(tyres), livi_base::fs::SHARED) {
            Ok(()) => println!("[ui] tyres: wrote {} ({})", path.display(), tyres.key()),
            Err(e) => println!("[ui] tyres: cannot write {}: {e}", path.display()),
        }
    }
    rest
}

fn split(changes: Vec<Change>) -> (Vec<Change>, Option<Tyres>) {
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
            chosen = ours.get(FITTED).and_then(Value::as_str).and_then(Tyres::from_key).or(chosen);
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
        for tyres in [Tyres::Summer, Tyres::Winter] {
            assert_eq!(parse(&render(tyres)), tyres);
        }
        assert_eq!(parse("tyres=winter\r\ntyres=summer\r\n"), Tyres::Summer);
        assert_eq!(parse("tyres=summer\ntyres=slicks\n"), Tyres::Summer, "a bad line does not undo a good one");
        for bad in ["", "tyres=", "tyres=Summer", "summer", &format!("tyres=summer\n{}", "#".repeat(MAX_BYTES))] {
            assert_eq!(parse(bad), Tyres::Winter, "{bad:.20}");
        }
    }

    #[test]
    fn the_change_is_not_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = |v: &str| Change::Config(json!({ CONFIG_KEY: { FITTED: v } }));
        assert_eq!(split(vec![other.clone(), ours("summer")]), (vec![other.clone()], Some(Tyres::Summer)));
        assert_eq!(split(vec![ours("slicks"), other.clone()]), (vec![other.clone()], None));
        assert_eq!(split(vec![other.clone()]), (vec![other], None));
    }

    #[test]
    fn the_row_is_a_page_of_two() {
        let row = row();
        assert!(is_page(&row));
        assert!(is_page(&Node::route("car", Label::plain("Car"), vec![row])));
        assert!(!is_page(&Node::route("car", Label::plain("Car"), Vec::new())));
    }
}
