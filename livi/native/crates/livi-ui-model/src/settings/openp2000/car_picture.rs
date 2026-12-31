// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Car > Home picture, which car Home shows.
// Only a picture: nothing is sent to the car. After Thomas Hack's `tyres`,
// whose row is there only while the sports car, which has two sets of wheels,
// is shown.
//
//   /var/lib/openp2000/car-picture.conf   `picture=sedan`, `sports` or `none`;
//                                   kept in the NAND state (NAND_STATE_COPY).
//                                   Without it: the car's own (`of`).
//
// The file's path can be moved: OPENP2000_CAR_PICTURE_FILE.

use std::path::PathBuf;
use std::sync::Mutex;

use livi_core_proto::car::{self, Car};
use serde_json::{Value, json};

use crate::settings::node::{Label, Node, text_choice};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/car-picture.conf";
pub const FILE_ENV: &str = "OPENP2000_CAR_PICTURE_FILE";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000CarPicture";
const SHOWN: &str = "shown";
const PATH: &str = "openp2000CarPicture.shown";
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Sedan,
    Sports,
    /// OpenP2000's ring.
    None,
}

impl Picture {
    pub const ALL: [Self; 3] = [Self::Sedan, Self::Sports, Self::None];

    pub fn key(self) -> &'static str {
        match self {
            Self::Sedan => "sedan",
            Self::Sports => "sports",
            Self::None => "none",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sedan => "Sedan",
            Self::Sports => "Sports car",
            Self::None => "No car",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }

    /// The one a car has until its driver chooses.
    pub fn of(car: Car) -> Self {
        match car {
            Car::Cic => Self::Sedan,
            Car::Pcm30 => Self::Sports,
        }
    }
}

/// The driver's choice as this process has it: the file is read once.
static CHOSEN: Mutex<Option<Option<Picture>>> = Mutex::new(None);

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line counts.
pub fn parse(text: &str) -> Option<Picture> {
    if text.len() > MAX_BYTES {
        return None;
    }
    text.lines().filter_map(|line| Picture::from_key(line.strip_prefix("picture=")?)).next_back()
}

pub fn render(picture: Picture) -> String {
    format!(
        "# The picture on Home, written by Settings > Car > Home picture.\n\
         picture={}\n",
        picture.key()
    )
}

pub fn current() -> Picture {
    let mut chosen = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    chosen
        .get_or_insert_with(|| std::fs::read_to_string(file_path()).ok().and_then(|t| parse(&t)))
        .unwrap_or_else(|| Picture::of(car::current()))
}

/// The row, for the Car section.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test)).then(row)
}

fn row() -> Node {
    let choices = Picture::ALL.map(|p| text_choice(p.name(), p.key())).to_vec();
    Node::select(Label::plain("Home picture"), PATH, choices)
        .icon("homePicture")
        .display_value()
        .page(Label::plain("Home picture"))
}

/// Whether the node is the row or a page showing it: what needs the value.
pub fn is_page(node: &Node) -> bool {
    node.path == PATH || node.children().iter().any(|c| c.path == PATH)
}

/// What the row reads, under `config.<CONFIG_KEY>`.
pub fn value() -> Value {
    json!({ SHOWN: current().key() })
}

/// Takes the row's change out of `changes` (it is neither core's nor the
/// MCU's) and saves it. It counts for this run even if it cannot be saved.
pub fn take(changes: Vec<Change>) -> Vec<Change> {
    let (rest, chosen) = split(changes);
    if let Some(picture) = chosen {
        *CHOSEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(Some(picture));
        let path = file_path();
        match livi_base::fs::write_atomic(&path, render(picture), livi_base::fs::SHARED) {
            Ok(()) => println!("[ui] home picture: wrote {} ({})", path.display(), picture.key()),
            Err(e) => println!("[ui] home picture: cannot write {}: {e}", path.display()),
        }
    }
    rest
}

fn split(changes: Vec<Change>) -> (Vec<Change>, Option<Picture>) {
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
            chosen = ours.get(SHOWN).and_then(Value::as_str).and_then(Picture::from_key).or(chosen);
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
        for picture in Picture::ALL {
            assert_eq!(parse(&render(picture)), Some(picture));
        }
        assert_eq!(parse("picture=none\r\npicture=sedan\r\n"), Some(Picture::Sedan));
        assert_eq!(parse("picture=sports\npicture=van\n"), Some(Picture::Sports), "a bad line does not undo a good one");
        for bad in ["", "picture=", "picture=Sedan", "sedan", &format!("picture=sedan\n{}", "#".repeat(MAX_BYTES))] {
            assert_eq!(parse(bad), None, "{bad:.20}");
        }
    }

    #[test]
    fn each_car_has_its_own_until_one_is_chosen() {
        assert_eq!((Picture::of(Car::Cic), Picture::of(Car::Pcm30)), (Picture::Sedan, Picture::Sports));
    }

    #[test]
    fn the_change_is_not_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = |v: &str| Change::Config(json!({ CONFIG_KEY: { SHOWN: v } }));
        assert_eq!(split(vec![other.clone(), ours("none")]), (vec![other.clone()], Some(Picture::None)));
        assert_eq!(split(vec![ours("van"), other.clone()]), (vec![other.clone()], None));
        assert_eq!(split(vec![other.clone()]), (vec![other], None));
    }

    #[test]
    fn the_row_is_a_page_of_three() {
        let row = row();
        assert!(is_page(&row));
        assert!(is_page(&Node::route("car", Label::plain("Car"), vec![row])));
        assert!(!is_page(&Node::route("car", Label::plain("Car"), Vec::new())));
    }
}
