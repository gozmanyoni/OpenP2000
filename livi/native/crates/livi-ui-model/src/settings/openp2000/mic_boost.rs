// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Audio > Call microphone boost, how much louder
// the other side of a call hears the car: the fixed gain after the echo
// canceller, with a limiter behind it. `openp2000-call-aec` reads it when a
// call starts, so a choice counts from the next call. Only phone calls go through
// it: Siri, dictation and voice messages take the microphone as it is.
//
//   /var/lib/openp2000/mic-boost.conf   `MIC_BOOST_DB=N`; kept in the NAND
//                                       state (NAND_STATE_COPY)
//
// Without a file the image's 12 dB count (/etc/openp2000/call-audio.conf).
//
// The file's path can be moved: OPENP2000_MIC_BOOST_FILE.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::settings::dsp_eq;
use crate::settings::node::{Label, Node, text_choice};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/mic-boost.conf";
pub const FILE_ENV: &str = "OPENP2000_MIC_BOOST_FILE";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000MicBoost";
const BOOST: &str = "boost";
const PATH: &str = "openp2000MicBoost.boost";
/// The helper takes no more.
const MAX_DB: u8 = 24;
const DEFAULT_DB: u8 = 12;
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

/// (gain in dB, key, label)
const CHOICES: [(u8, &str, &str); 4] = [
    (6, "low", "Low (+6 dB)"),
    (DEFAULT_DB, "normal", "Normal (+12 dB)"),
    (18, "high", "High (+18 dB)"),
    (MAX_DB, "maximum", "Maximum (+24 dB)"),
];

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line counts, as in the helper.
fn parse(text: &str) -> u8 {
    if text.len() > MAX_BYTES {
        return DEFAULT_DB;
    }
    text.lines()
        .filter_map(|line| line.strip_prefix("MIC_BOOST_DB=")?.parse().ok())
        .rfind(|db| *db <= MAX_DB)
        .unwrap_or(DEFAULT_DB)
}

fn render(db: u8) -> String {
    format!("# Written by Settings > Audio > Call microphone boost; counts from the next call.\nMIC_BOOST_DB={db}\n")
}

/// The row, for the Audio section; `None` where this is not the unit.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test) && dsp_eq::available()).then(row)
}

fn row() -> Node {
    Node::select(
        Label::plain("Call microphone boost"),
        PATH,
        CHOICES.iter().map(|(_, key, label)| text_choice(label, key)).collect(),
    )
    .icon("audioInput")
    .display_value()
    .page(Label::plain("Call microphone boost (next call)"))
}

/// Whether the node is the row or a page showing it: what needs the value.
pub fn is_page(node: &Node) -> bool {
    node.path == PATH || node.children().iter().any(|c| c.path == PATH)
}

/// `state` with the choice under `config.<CONFIG_KEY>`; a gain that is none of
/// the choices reads as a number.
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    if !out.is_object() {
        out = json!({});
    }
    if !out["config"].is_object() {
        out["config"] = json!({});
    }
    let db = parse(&std::fs::read_to_string(file_path()).unwrap_or_default());
    let shown = CHOICES
        .iter()
        .find(|(v, ..)| *v == db)
        .map_or_else(|| format!("+{db} dB"), |(_, key, _)| (*key).to_string());
    out["config"][CONFIG_KEY] = json!({ BOOST: shown });
    out
}

/// Takes the row's change out of `changes` (it is not core's) and saves it.
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, chosen) = split(changes);
    if let Some(db) = chosen {
        let path = file_path();
        match livi_base::fs::write_atomic(&path, render(db), livi_base::fs::SHARED) {
            Ok(()) => println!("[ui] microphone boost: wrote {} ({db} dB)", path.display()),
            Err(e) => println!("[ui] microphone boost: cannot write {}: {e}", path.display()),
        }
    }
    rest
}

fn split(changes: Vec<Change>) -> (Vec<Change>, Option<u8>) {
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
            let key = ours.get(BOOST).and_then(Value::as_str);
            chosen = CHOICES.iter().find(|(_, k, _)| key == Some(*k)).map(|(db, ..)| *db).or(chosen);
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
        for (db, ..) in CHOICES {
            assert_eq!(parse(&render(db)), db);
        }
        assert_eq!(parse(""), DEFAULT_DB);
        assert_eq!(parse("MIC_BOOST_DB=18\nMIC_BOOST_DB=25\nMIC_BOOST_DB=x\n"), 18);
        assert_eq!(parse(&format!("MIC_BOOST_DB=18\n{}", "#".repeat(MAX_BYTES))), DEFAULT_DB);
    }

    #[test]
    fn the_change_is_not_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = |v: &str| Change::Config(json!({ CONFIG_KEY: { BOOST: v } }));
        assert_eq!(split(vec![other.clone(), ours("high")]), (vec![other.clone()], Some(18)));
        assert_eq!(split(vec![ours("loud"), other.clone()]), (vec![other], None));
        assert!(is_page(&row()));
    }
}
