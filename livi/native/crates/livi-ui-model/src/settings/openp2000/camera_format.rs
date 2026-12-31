// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Car > Camera format, what the reverse
// camera's driver is loaded with. It reserves its memory when it is loaded, so
// a choice counts from the next start.
//
//   /var/lib/openp2000/revcam.conf   the driver's settings, `KEY=value` lines
//                                    read by install/p2000-autostart; kept in
//                                    the NAND state (NAND_STATE_COPY)
//
//             REVCAM  _CAMERA  _AHD  _DETECT   reserved
//   Auto        1     ntsc      1      1       9 MB   (without a file)
//   NTSC        1     ntsc      0      0       5 MB
//   PAL         1     pal       0      0       5 MB
//   AHD 720p    1     720p25    1      1       9 MB   (25 or 30 pictures)
//   Off         0                              nothing
//
// The same file is the copy of the last stick's p2000-revcam.conf, which wins
// over a choice made here before. A choice changes only these four keys, the
// others (REVCAM_PRIO, ...) stay.
//
// The file's path can be moved: OPENP2000_REVCAM_FILE.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::settings::car_setting;
use crate::settings::node::{Label, Node, text_choice};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/revcam.conf";
pub const FILE_ENV: &str = "OPENP2000_REVCAM_FILE";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Camera";
const FORMAT: &str = "format";
const PATH: &str = "openp2000Camera.format";
const KEYS: [&str; 4] = ["REVCAM", "REVCAM_CAMERA", "REVCAM_AHD", "REVCAM_DETECT"];
const HEADER: &str = "# REVCAM, _CAMERA, _AHD and _DETECT: Settings > Car > Camera format";
/// Settings that are none of the choices: a stick's.
const OTHER: &str = "From a stick";
/// A file longer than this is not taken over.
const MAX_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Auto,
    Ntsc,
    Pal,
    Ahd,
    Off,
}

const ALL: [(Format, &str, &str); 5] = [
    (Format::Auto, "auto", "Auto"),
    (Format::Ntsc, "ntsc", "NTSC"),
    (Format::Pal, "pal", "PAL"),
    (Format::Ahd, "ahd", "AHD 720p"),
    (Format::Off, "off", "Off"),
];

impl Format {
    pub fn key(self) -> &'static str {
        ALL.iter().find(|(f, _, _)| *f == self).map_or("", |(_, key, _)| key)
    }

    fn from_key(key: &str) -> Option<Self> {
        ALL.iter().find(|(_, k, _)| *k == key).map(|(f, _, _)| *f)
    }

    /// The values of `KEYS`.
    fn values(self) -> [&'static str; 4] {
        match self {
            Self::Auto => ["1", "ntsc", "1", "1"],
            Self::Ntsc => ["1", "ntsc", "0", "0"],
            Self::Pal => ["1", "pal", "0", "0"],
            Self::Ahd => ["1", "720p25", "1", "1"],
            Self::Off => ["0", "ntsc", "1", "1"],
        }
    }
}

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The key of a line the driver's settings know as one of `KEYS`.
fn ours(line: &str) -> Option<(usize, &str)> {
    let (key, value) = line.split_once('=')?;
    KEYS.iter().position(|k| *k == key).map(|i| (i, value.trim_end_matches('\r')))
}

/// What the settings amount to, read as p2000-autostart does: the last valid
/// line of a key counts. `None`: none of the choices.
pub fn parse(text: &str) -> Option<Format> {
    let mut now = Format::Auto.values();
    for (i, value) in text.lines().filter_map(ours) {
        let known: &[&'static str] = if i == 1 { &["ntsc", "pal", "720p25", "720p30"] } else { &["0", "1"] };
        if let Some(value) = known.iter().find(|v| **v == value) {
            now[i] = value;
        }
    }
    if now[0] == "0" {
        return Some(Format::Off);
    }
    if now[1] == "720p30" {
        now[1] = "720p25";
    }
    ALL.iter().map(|(f, _, _)| *f).find(|f| f.values() == now)
}

/// The file with the choice in it; what else `old` says stays.
pub fn render(old: &str, format: Format) -> String {
    let old = if old.len() > MAX_BYTES { "" } else { old };
    let mut text: String = old
        .lines()
        .filter(|line| ours(line).is_none() && *line != HEADER)
        .map(|line| format!("{line}\n"))
        .collect();
    text += HEADER;
    text.push('\n');
    for (key, value) in KEYS.iter().zip(format.values()) {
        text += &format!("{key}={value}\n");
    }
    text
}

/// The row, for the Car section; `None` where there is no MCU to report reverse.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test) && car_setting::available()).then(row)
}

fn row() -> Node {
    Node::select(
        Label::plain("Camera format"),
        PATH,
        ALL.iter().map(|(_, key, label)| text_choice(label, key)).collect(),
    )
    .icon("carCameraFormat")
    .display_value()
    .page(Label::plain("Camera format (next start)"))
}

/// Whether the node is the row or a page showing it: what needs the value.
pub fn is_page(node: &Node) -> bool {
    node.path == PATH || node.children().iter().any(|c| c.path == PATH)
}

/// What the row reads, under `config.<CONFIG_KEY>`.
pub fn value() -> Value {
    let text = std::fs::read_to_string(file_path()).unwrap_or_default();
    json!({ FORMAT: parse(&text).map_or(OTHER, Format::key) })
}

/// Takes the row's change out of `changes` (it is neither core's nor the
/// MCU's) and saves it for the next start.
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, chosen) = split(changes);
    if let Some(format) = chosen {
        let path = file_path();
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        match livi_base::fs::write_atomic(&path, render(&old, format), livi_base::fs::SHARED) {
            Ok(()) => println!("[ui] camera format: wrote {} ({})", path.display(), format.key()),
            Err(e) => println!("[ui] camera format: cannot write {}: {e}", path.display()),
        }
    }
    rest
}

fn split(changes: Vec<Change>) -> (Vec<Change>, Option<Format>) {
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
            chosen = ours.get(FORMAT).and_then(Value::as_str).and_then(Format::from_key).or(chosen);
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
        for (format, _, _) in ALL {
            assert_eq!(parse(&render("", format)), Some(format));
        }
        assert_eq!(parse(""), Some(Format::Auto), "the driver's own defaults");
        assert_eq!(parse("REVCAM=0\r\n"), Some(Format::Off));
        assert_eq!(parse("REVCAM_CAMERA=720p30\n"), Some(Format::Ahd));
        assert_eq!(parse("REVCAM_CAMERA=pal\nREVCAM_CAMERA=secam\nREVCAM_AHD=0\nREVCAM_DETECT=0\n"), Some(Format::Pal));
        assert_eq!(parse("REVCAM_CAMERA=pal\n"), None, "a stick's own mixture");
    }

    #[test]
    fn a_choice_leaves_the_other_settings_alone() {
        let stick = "# mine\r\nREVCAM_PRIO=0\r\nREVCAM_CAMERA=pal\r\nREVCAM=0\r\n";
        let text = render(stick, Format::Ntsc);
        assert_eq!(
            text,
            format!("# mine\nREVCAM_PRIO=0\n{HEADER}\nREVCAM=1\nREVCAM_CAMERA=ntsc\nREVCAM_AHD=0\nREVCAM_DETECT=0\n")
        );
        assert_eq!(render(&render(&text, Format::Off), Format::Ntsc), text, "nothing piles up");
        assert!(!render(&"#".repeat(MAX_BYTES + 1), Format::Pal).contains("##"));
    }

    #[test]
    fn the_change_is_not_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = |v: &str| Change::Config(json!({ CONFIG_KEY: { FORMAT: v } }));
        assert_eq!(split(vec![other.clone(), ours("pal")]), (vec![other.clone()], Some(Format::Pal)));
        assert_eq!(split(vec![ours("secam"), other.clone()]), (vec![other], None));
    }

    #[test]
    fn the_row_is_a_page_of_five() {
        let row = row();
        assert!(is_page(&row));
        assert!(is_page(&Node::route("car", Label::plain("Car"), vec![row])));
        assert!(!is_page(&Node::route("car", Label::plain("Car"), Vec::new())));
    }
}
