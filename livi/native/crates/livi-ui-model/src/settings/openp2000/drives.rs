// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Record, Timers, Drives and "Delete all drives" under Home > Vehicle,
// once the MCU passes on the car's messages (`telemetry::Mcu::Ready`). Nothing is recorded
// unless the driver starts it on the Record page. The recorder itself, its files and its
// pages: the P2000 UI's, drives.rs and drives_ui.rs.

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::settings::telemetry;
use crate::settings::node::{Kind, Label, Node, text_choice};

/// The config object of the rows (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Drives";
const PREFIX: &str = "openp2000Drives.";
/// A line of text: no value.
const LINE_PATH: &str = "openp2000Drives.line";
const DELETE: &str = "delete";
const DELETE_PATH: &str = "openp2000Drives.delete";
const NOW: &str = "now";
/// The pages the P2000 UI draws itself.
pub const RECORD: &str = "record";
pub const DRIVES: &str = "drives";
pub const TIMERS: &str = "timers";
pub const GAUGES: &str = "gauges";

/// The driver chose "Delete all".
static ASKED: AtomicBool = AtomicBool::new(false);
/// The recorder's word: it records now.
static RECORDING: AtomicBool = AtomicBool::new(false);

/// The gauges are a page: this screen has no room for them beside the phone.
static GAUGES_PAGE: AtomicBool = AtomicBool::new(false);

/// Said once by the UI at its start.
pub fn set_gauges_page(on: bool) {
    GAUGES_PAGE.store(on, Ordering::Relaxed);
}

pub fn gauges_page() -> bool {
    GAUGES_PAGE.load(Ordering::Relaxed)
}

/// Home > Vehicle > Gauges, Record, Timers and Drives, as far as the car has them.
pub fn pages() -> Vec<Node> {
    [(GAUGES, "Gauges", "telemetry"), (RECORD, "Record", "telemetry"), (TIMERS, "Timers", "car"), (DRIVES, "Drives", "car")]
        .into_iter()
        .filter(|page| if page.0 == GAUGES { telemetry::gauges_fitted() } else { telemetry::drives_fitted() })
        .map(|(route, title, icon)| Node::route(route, Label::plain(title), Vec::new()).icon(icon))
        .collect()
}

/// The last rows of Home > Vehicle.
pub fn delete() -> [Node; 2] {
    // ("Cancel" is a choice that changes nothing)
    let choices = vec![text_choice("Cancel", ""), text_choice("Delete all", NOW)];
    [
        Node::select(Label::plain("Delete all drives"), DELETE_PATH, choices).icon("car").page(Label::plain("Delete all drives?")),
        Node::select(Label::plain("Deleting cannot be undone. Timer results are deleted too."), LINE_PATH, Vec::new()),
    ]
}

pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

/// True if that is news.
pub fn set_recording(on: bool) -> bool {
    RECORDING.swap(on, Ordering::Relaxed) != on
}

pub fn is_page(node: &Node) -> bool {
    let ours = |n: &Node| n.path.starts_with(PREFIX);
    ours(node) || node.children().iter().any(ours)
}

pub fn is_info(node: &Node) -> bool {
    node.path == LINE_PATH && matches!(node.kind, Kind::Select { .. })
}

pub fn value() -> Value {
    json!({ DELETE: "" })
}

pub fn take(ours: &Value) {
    if ours.get(DELETE).and_then(Value::as_str) == Some(NOW) {
        ASKED.store(true, Ordering::Relaxed);
    }
}

/// Whether all is to be deleted; asked once.
pub fn delete_asked() -> bool {
    ASKED.swap(false, Ordering::Relaxed)
}

/// The recorder's file, whole or not at all.
pub fn save(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    livi_base::fs::write_atomic(path, bytes, livi_base::fs::SHARED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_delete_all_deletes() {
        let asked = |ours: &Value| {
            take(ours);
            (delete_asked(), delete_asked())
        };
        assert_eq!(asked(&json!({DELETE: ""})), (false, false), "Cancel");
        assert_eq!(asked(&value()), (false, false), "what the rows read is not what they send");
        assert_eq!(asked(&json!({DELETE: NOW})), (true, false));
        let [delete, line] = delete();
        let Kind::Select { options, .. } = &delete.kind else { panic!() };
        assert_eq!(options.len(), 2);
        assert!(is_page(&delete) && is_info(&line) && !is_info(&delete));
    }
}
