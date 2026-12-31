// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// OpenP2000 (fork only): the first-start setup on the P2000 (welcome, the
// Wi-Fi country, the clock; the flow itself is the P2000 UI's,
// openp2000-ui, features/setup/flow.rs). This is its record and its Settings page.
//
//   /var/lib/openp2000/setup.conf   kept in the NAND state like the other
//                                   settings (NAND_STATE_COPY)
//     done=1    the setup has been finished; without it, it shows at the start
//     mcu=N     the driver accepted the notice about a modified MCU, in its
//               wording N (`MCU_NOTICE`); without the one of this build
//               nothing is asked of such an MCU, and the notice shows
//     mcu_build=X  the build of that MCU, as it names itself; with another
//               one the notice shows again
//     engine=1  the setup has asked for the engine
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

/// The wording of the notice about a modified MCU. Raised when such an MCU may
/// do more than the driver has agreed to: then it is asked for again.
/// 2: it can ask the car for its fault codes, and clear them.
pub const MCU_NOTICE: u32 = 2;

/// What the file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub done: bool,
    /// The wording of the notice that was accepted; 0: none.
    pub mcu: u32,
    /// The MCU it was accepted for (`mcu_build`).
    pub mcu_build: String,
    pub engine: bool,
}

impl Record {
    /// Accepted in this build's wording, for the MCU that is there now.
    pub fn mcu_accepted(&self, build: &str) -> bool {
        self.mcu == MCU_NOTICE && self.mcu_build == build
    }
}

/// Each on a line of its own; what is not known is left out.
pub fn parse(text: &str) -> Record {
    let mut record = Record::default();
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        match line.split_once('=') {
            Some(("done", v)) => record.done = v == "1",
            Some(("mcu", v)) => record.mcu = v.parse().unwrap_or(0),
            Some(("mcu_build", v)) => record.mcu_build = v.to_string(),
            Some(("engine", v)) => record.engine = v == "1",
            _ => {}
        }
    }
    record
}

/// The record of this unit.
pub fn record() -> Record {
    std::fs::read_to_string(file_path()).map_or_else(|_| Record::default(), |t| parse(&t))
}

/// Whether the setup has been finished on this unit.
pub fn done() -> bool {
    record().done
}

/// Whether what a modified MCU can do may be used. Where there is no setup
/// (a computer) nobody could accept it.
pub fn mcu_accepted(build: &str) -> bool {
    !available() || record().mcu_accepted(build)
}

pub fn render(record: &Record) -> String {
    format!(
        "# Written by the OpenP2000 first-start setup; without done=1 it shows at the start.\n\
         # Settings > System > Setup runs it again.\n\
         done={}\nmcu={}\nmcu_build={}\nengine={}\n",
        u8::from(record.done),
        record.mcu,
        record.mcu_build,
        u8::from(record.engine)
    )
}

/// Changes the record (a new file in the same directory, flushed, renamed).
pub fn update(change: impl FnOnce(&mut Record)) -> std::io::Result<()> {
    let before = record();
    let mut now = before.clone();
    change(&mut now);
    if now == before {
        return Ok(());
    }
    write_to(&file_path(), &now)
}

fn write_to(path: &Path, record: &Record) -> std::io::Result<()> {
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
        f.write_all(render(record).as_bytes())?;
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
    fn the_record_is_read_back() {
        for record in [
            Record::default(),
            Record { done: true, ..Record::default() },
            Record { done: true, mcu: MCU_NOTICE, mcu_build: "bmw-cic 2.1.5".into(), engine: true },
            Record { mcu: 7, ..Record::default() },
        ] {
            assert_eq!(parse(&render(&record)), record);
        }
        assert!(parse("done=1\r\n").done);
        for not in ["done=0\n", "# done=1\n", "done=yes\n", ""] {
            assert!(!parse(not).done, "{not:?}");
        }
    }

    #[test]
    fn a_unit_from_before_the_notice_has_not_accepted_it() {
        let old = parse("# Written by the OpenP2000 first-start setup\ndone=1\n");
        assert_eq!(old, Record { done: true, ..Record::default() });
        assert!(!old.mcu_accepted("") && !old.mcu_accepted("bmw-cic 2.1.5"));
        assert!(!parse("mcu=x\n").mcu_accepted("") && !parse("mcu=0\n").mcu_accepted(""));
        assert!(!parse("mcu=99\nmcu_build=a 1\n").mcu_accepted("a 1"), "another wording");
    }

    #[test]
    fn it_is_accepted_for_one_build_of_the_mcu() {
        let five = parse(&format!("done=1\nmcu={MCU_NOTICE}\nmcu_build=bmw-cic 2.1.5\nengine=1\n"));
        assert!(five.mcu_accepted("bmw-cic 2.1.5"));
        assert!(!five.mcu_accepted("bmw-cic 2.1.6") && !five.mcu_accepted(""));
        assert!(!parse(&format!("mcu={MCU_NOTICE}\n")).mcu_accepted("bmw-cic 2.1.5"), "recorded without its build");
        assert!(!parse("mcu=1\nmcu_build=bmw-cic 2.1.5\n").mcu_accepted("bmw-cic 2.1.5"), "the wording before it could ask the car");
    }

    #[test]
    fn the_record_is_written_whole() {
        let dir = std::env::temp_dir().join(format!("first-setup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("var/lib/openp2000/setup.conf");
        let record = Record { done: true, ..Record::default() };
        write_to(&path, &record).unwrap();
        assert_eq!(parse(&std::fs::read_to_string(&path).unwrap()), record);
        assert!(!dir.join("var/lib/openp2000/setup.conf.new").exists());
        write_to(&path, &Record::default()).unwrap();
        assert_eq!(parse(&std::fs::read_to_string(&path).unwrap()), Record::default());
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
