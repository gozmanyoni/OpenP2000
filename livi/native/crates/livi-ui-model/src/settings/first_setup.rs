// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// OpenP2000 (fork only): the first-start setup on the P2000 (welcome, the
// Wi-Fi country, the clock; the flow itself is the P2000 UI's,
// examples/openp2000/setup.rs). This is its record and its Settings page.
//
//   /var/lib/openp2000/setup.conf   `done=1` once the setup has been finished;
//                                   kept in the NAND state like the other
//                                   settings (NAND_STATE_COPY). Without it the
//                                   setup shows at the start.
//
// Settings > System > Setup shows the Wi-Fi country in use and runs the setup
// again ("Run again": a change `openp2000Setup.run` that `take` hands to the
// UI, never to core).
//
// The setup exists where the in-car table does (`wifi_country::available`:
// the P2000's NAND kernel); OPENP2000_SETUP=1 or 0 forces it on or off.
// The record's path can be moved for tests: OPENP2000_SETUP_FILE.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::settings::custom::info;
use crate::settings::node::{CustomPage, Kind, Label, Node};
use crate::settings::view::{Change, Row, RowKind};
use crate::settings::wifi_country;

pub const FILE: &str = "/newroot/var/lib/openp2000/setup.conf";
/// The config object of the page's button (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Setup";
pub const ROUTE: &str = "setup";

pub fn file_path() -> PathBuf {
    std::env::var_os("OPENP2000_SETUP_FILE")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// Whether this system has the setup.
pub fn available() -> bool {
    match std::env::var("OPENP2000_SETUP").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => wifi_country::available(),
    }
}

/// `done=1` on a line of its own.
pub fn parse(text: &str) -> bool {
    text.lines().any(|l| l.trim_end_matches('\r') == "done=1")
}

/// Whether the setup has been finished on this unit.
pub fn done() -> bool {
    std::fs::read_to_string(file_path()).is_ok_and(|t| parse(&t))
}

pub fn render() -> String {
    "# Written by the OpenP2000 first-start setup; without it the setup shows at the start.\n\
     # Settings > System > Setup runs it again.\n\
     done=1\n"
        .into()
}

/// Records the setup as finished (a new file in the same directory, flushed, renamed).
pub fn mark_done() -> std::io::Result<()> {
    write_to(&file_path())
}

fn write_to(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".new");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(render().as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The page, for the System section; `None` where there is no setup.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test) && available()).then(page)
}

pub fn page() -> Node {
    Node::route(
        ROUTE,
        Label::plain("Setup"),
        vec![Node::new(
            Kind::Custom(CustomPage::FirstSetup),
            Label::plain("Setup"),
            "",
        )],
    )
    .icon("wifiCountry")
}

/// The page's rows (`custom::rows` for `CustomPage::FirstSetup`).
pub fn rows() -> Vec<Row> {
    let table = wifi_country::load_table();
    let mut rows = vec![info(
        "Wi-Fi country".into(),
        None,
        wifi_country::describe(&table, &wifi_country::saved()),
    )];
    if let Some(now) = wifi_country::running() {
        rows.push(info(
            "Wi-Fi now".into(),
            None,
            format!("{} channel {}", now.band.text(), now.channel),
        ));
    }
    rows.push(Row {
        kind: RowKind::Button,
        label: "First-start setup".into(),
        button: "Run again".into(),
        outlined: true,
        enabled: true,
        change: Some(Change::Config(json!({ CONFIG_KEY: { "run": true } }))),
        ..Row::default()
    });
    rows
}

/// Takes the page's changes out of `changes` (they are not core's); the
/// second value says whether the setup was asked for.
pub fn take(changes: Vec<Change>) -> (Vec<Change>, bool) {
    let mut run = false;
    let rest = changes
        .into_iter()
        .filter(|change| {
            let Change::Config(patch) = change else {
                return true;
            };
            match patch.get(CONFIG_KEY) {
                Some(ours) => {
                    run |= ours.get("run").and_then(Value::as_bool) == Some(true);
                    false
                }
                None => true,
            }
        })
        .collect();
    (rest, run)
}

/// Whether the node is the page.
pub fn is_page(node: &Node) -> bool {
    matches!(&node.kind, Kind::Route { route, .. } if *route == ROUTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_is_one_line() {
        assert!(parse(&render()));
        assert!(parse("done=1\r\n"));
        assert!(!parse("done=0\n"));
        assert!(!parse("# done=1\n"));
        assert!(!parse(""));
    }

    #[test]
    fn the_record_is_written_whole() {
        let dir = std::env::temp_dir().join(format!("first-setup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("var/lib/openp2000/setup.conf");
        write_to(&path).unwrap();
        assert!(parse(&std::fs::read_to_string(&path).unwrap()));
        assert!(!dir.join("var/lib/openp2000/setup.conf.new").exists());
        write_to(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_again_is_taken_and_never_reaches_core() {
        let mine = Change::Config(json!({ CONFIG_KEY: { "run": true } }));
        let other = Change::Config(json!({ "darkMode": true }));
        let (rest, run) = take(vec![other.clone(), mine]);
        assert!(run);
        assert_eq!(rest, vec![other.clone()]);
        let (rest, run) = take(vec![other.clone()]);
        assert!(!run);
        assert_eq!(rest, vec![other]);
    }

    #[test]
    fn the_page_has_the_button_last() {
        let rows = rows();
        let last = rows.last().unwrap();
        assert_eq!(
            (last.kind, last.button.as_str()),
            (RowKind::Button, "Run again")
        );
        assert!(matches!(&last.change, Some(Change::Config(p)) if p[CONFIG_KEY]["run"] == true));
        assert!(is_page(&page()));
    }
}
