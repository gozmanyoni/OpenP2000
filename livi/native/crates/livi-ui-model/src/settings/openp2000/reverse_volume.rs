// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Car > Music in reverse, how loud music is
// while the car is in reverse. The UI tells core (`Action::ReverseVolume`),
// which turns music down as it does under a navigation prompt; calls, Siri and
// prompts stay as they are. No saved volume changes and the MCU's level is not
// touched, so nothing can stay quiet over a restart.
//
//   /var/lib/openp2000/reverse-volume.conf   `volume=100|50|25|0`; kept in the
//                                            NAND state (NAND_STATE_COPY)
//
// The file's path can be moved: OPENP2000_REVERSE_VOLUME_FILE.

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::settings::car_setting;
use crate::settings::node::{Label, Node, text_choice};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/reverse-volume.conf";
pub const FILE_ENV: &str = "OPENP2000_REVERSE_VOLUME_FILE";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000ReverseVolume";
const MUSIC: &str = "music";
const PATH: &str = "openp2000ReverseVolume.music";
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

/// (percent, key, label); the first is without a file.
const CHOICES: [(u8, &str, &str); 4] =
    [(100, "normal", "Not changed"), (50, "lower", "Lower"), (25, "low", "Much lower"), (0, "off", "Off")];

/// What the file says, once read: the UI asks at every event.
static KNOWN: Mutex<Option<u8>> = Mutex::new(None);

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line counts.
fn parse(text: &str) -> u8 {
    if text.len() > MAX_BYTES {
        return CHOICES[0].0;
    }
    text.lines()
        .filter_map(|line| line.trim_end_matches('\r').strip_prefix("volume=")?.parse().ok())
        .rfind(|v| CHOICES.iter().any(|(percent, ..)| percent == v))
        .unwrap_or(CHOICES[0].0)
}

fn render(percent: u8) -> String {
    format!("# Written by Settings > Car > Music in reverse; percent.\nvolume={percent}\n")
}

/// The file may have come since.
pub fn read_again() {
    *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn current() -> u8 {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    *known.get_or_insert_with(|| parse(&std::fs::read_to_string(file_path()).unwrap_or_default()))
}

/// What music is multiplied by, 0 to 1.
pub fn level(reversing: bool) -> f64 {
    if reversing { f64::from(current()) / 100.0 } else { 1.0 }
}

/// The row, for the Car section; `None` where there is no MCU to report reverse.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test) && car_setting::available()).then(row)
}

fn row() -> Node {
    Node::select(
        Label::plain("Music in reverse"),
        PATH,
        CHOICES.iter().map(|(_, key, label)| text_choice(label, key)).collect(),
    )
    .icon("huVolume")
    .display_value()
}

/// Whether the node is the row or a page showing it: what needs the value.
pub fn is_page(node: &Node) -> bool {
    node.path == PATH || node.children().iter().any(|c| c.path == PATH)
}

/// What the row reads, under `config.<CONFIG_KEY>`.
pub fn value() -> Value {
    let now = current();
    json!({ MUSIC: CHOICES.iter().find(|(v, ..)| *v == now).map(|(_, key, _)| *key) })
}

/// Takes the row's change out of `changes` (it is not core's) and saves it.
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, chosen) = split(changes);
    if let Some(percent) = chosen {
        *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(percent);
        let path = file_path();
        match livi_base::fs::write_atomic(&path, render(percent), livi_base::fs::SHARED) {
            Ok(()) => println!("[ui] music in reverse: wrote {} ({percent} %)", path.display()),
            Err(e) => println!("[ui] music in reverse: cannot write {}: {e}", path.display()),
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
            let key = ours.get(MUSIC).and_then(Value::as_str);
            chosen = CHOICES.iter().find(|(_, k, _)| key == Some(*k)).map(|(v, ..)| *v).or(chosen);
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
        for (percent, ..) in CHOICES {
            assert_eq!(parse(&render(percent)), percent);
        }
        assert_eq!(parse("volume=25\r\nvolume=26\r\nvolume=x\r\n"), 25);
        for bad in ["", "volume=", "volume=101", "volume=-1", &format!("volume=0\n{}", "#".repeat(MAX_BYTES))] {
            assert_eq!(parse(bad), 100, "{bad:.20}");
        }
    }

    #[test]
    fn music_is_only_turned_down_in_reverse() {
        assert_eq!(level(false), 1.0);
    }

    #[test]
    fn the_change_is_not_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = |v: &str| Change::Config(json!({ CONFIG_KEY: { MUSIC: v } }));
        assert_eq!(split(vec![other.clone(), ours("low")]), (vec![other.clone()], Some(25)));
        assert_eq!(split(vec![ours("loud"), other.clone()]), (vec![other], None));
        assert!(is_page(&row()));
    }
}
