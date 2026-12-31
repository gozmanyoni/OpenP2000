// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The stock "Car Setting" page of the P2000 head unit: the six vehicle
// choices the MCU needs for the reverse camera (docs/VEHICLE.md in the
// P2000 research tree). They are not LIVI core configuration. The values
// live in a small file that `p2000-mcu-ready` reads at boot:
//
//   /var/lib/openp2000/car-settings.conf   written here (kept in the NAND state)
//   /etc/openp2000/car-settings.conf       the root image's default
//
// one `0xID=choice-index` line per setting. A change writes the whole file
// (temporary file, then rename) and then applies it at once with
// `p2000-mcu-ready --settings-only --send --settings-file <file>` on a
// helper thread, so the UI thread never waits for the MCU.
//
// The P2000 settings tree (`settings::profile`) shows all six rows on Car,
// below the camera's automatic switch. The defaults in `ITEMS` are the values
// of the image's default file, so a missing file changes nothing.
//
// The page exists only where the tool does (`available()`) and the image has
// the default file (`node()`); on the desktop and in the simulator it is not
// part of the schema. Paths can be moved for
// tests: OPENP2000_CAR_SETTINGS_FILE, OPENP2000_CAR_SETTINGS_DEFAULT and
// OPENP2000_MCU_READY.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::settings::node::{Kind, Label, Node, number_choice};
use crate::settings::{buttons, camera_format, camera_view, car_picture, drives, faults, reverse_volume, telemetry, tyres, view::Change};

pub const VAR_FILE: &str = "/var/lib/openp2000/car-settings.conf";
pub const ETC_FILE: &str = "/etc/openp2000/car-settings.conf";
pub const TOOL: &str = "/run/p2000-modules/bin/p2000-mcu-ready";
/// The config object the page's rows read and write (never sent to core).
pub const CONFIG_KEY: &str = "mcuCar";
pub const ROUTE: &str = "carSetting";
const APPLY_TIMEOUT: Duration = Duration::from_secs(20);

struct Item {
    id: u8,
    key: &'static str,
    path: &'static str,
    icon: &'static str,
    label: &'static str,
    choices: &'static [&'static str],
    default: u8,
}

/// Stock order and labels (docs/vendor-system/VEHICLE.md), the same order the tool sends; only its
/// "After loading Track", a wrong translation, is "Aftermarket camera" here.
const ITEMS: [Item; 6] = [
    Item {
        id: 0x83,
        key: "reverseCamera",
        path: "mcuCar.reverseCamera",
        icon: "carReverseCamera",
        label: "Reverse camera",
        choices: &[
            "None",
            "Aftermarket camera",
            "OE Camera",
            "AfterMarket 360",
        ],
        default: 1,
    },
    Item {
        id: 0x8A,
        key: "reverseCondition",
        path: "mcuCar.reverseCondition",
        icon: "carReverseCondition",
        label: "Reverse condition",
        choices: &["Parking Key", "Reverse State", "Gear Position"],
        default: 2,
    },
    Item {
        id: 0x84,
        key: "frontCameraTimeout",
        path: "mcuCar.frontCameraTimeout",
        icon: "carFrontCameraTimeout",
        label: "Front camera time out",
        choices: &["0s", "5s", "10s", "15s", "20s", "25s", "30s"],
        default: 0,
    },
    Item {
        id: 0x87,
        key: "rightView",
        path: "mcuCar.rightView",
        icon: "carRightView",
        label: "Dedicated right view",
        choices: &["Off", "CAN Active", "12V Active"],
        default: 0,
    },
    Item {
        id: 0x93,
        key: "reverseGuidelines",
        path: "mcuCar.reverseGuidelines",
        icon: "carReverseGuidelines",
        label: "Reverse Guidelines",
        choices: &["Off", "On"],
        default: 1,
    },
    Item {
        id: 0x94,
        key: "reverseRadar",
        path: "mcuCar.reverseRadar",
        icon: "carReverseRadar",
        label: "Reverse radar",
        choices: &["Off", "On"],
        default: 1,
    },
];

/// The six choice indexes, in stock order.
pub type Values = [u8; 6];

pub fn defaults() -> Values {
    ITEMS.map(|i| i.default)
}

fn env_path(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(default), PathBuf::from)
}

pub fn var_file() -> PathBuf {
    env_path("OPENP2000_CAR_SETTINGS_FILE", VAR_FILE)
}

fn etc_file() -> PathBuf {
    env_path("OPENP2000_CAR_SETTINGS_DEFAULT", ETC_FILE)
}

fn tool() -> PathBuf {
    env_path("OPENP2000_MCU_READY", TOOL)
}

/// Whether this system has the tool that talks to the MCU.
pub fn available() -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(tool()).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The tool's own strict format (`p2000-mcu-ready.c`): `0xID=decimal`, only
/// the six IDs, no duplicates, `#` comments and blank lines; a value above
/// the stock choice count is an error. IDs the file lacks stay `None`.
pub fn parse(text: &str) -> Option<[Option<u8>; 6]> {
    let mut out = [None; 6];
    for line in text.split('\n') {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (id, value) = line.split_once('=')?;
        let hex = id.strip_prefix("0x")?;
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let id = u32::from_str_radix(hex, 16).ok()?;
        let i = ITEMS.iter().position(|it| u32::from(it.id) == id)?;
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v: u8 = value.parse().ok()?;
        if usize::from(v) >= ITEMS[i].choices.len() || out[i].is_some() {
            return None;
        }
        out[i] = Some(v);
    }
    Some(out)
}

/// The tool's lookup order: the persistent file if it exists (the tool does
/// not merge), else the image's default, else `defaults()`. A file the
/// tool would refuse is not believed either.
pub fn load() -> Values {
    let mut out = defaults();
    for path in [var_file(), etc_file()] {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(found) = parse(&text) {
            for (o, f) in out.iter_mut().zip(found) {
                if let Some(v) = f {
                    *o = v;
                }
            }
        }
        break;
    }
    out
}

/// What the reverse view is to draw: the guide lines, the parking sensors.
pub fn reverse_drawn() -> (bool, bool) {
    let values = load();
    let on = |id| ITEMS.iter().zip(values).any(|(item, v)| item.id == id && v != 0);
    (on(0x93), on(0x94))
}

pub fn render(values: &Values) -> String {
    let mut text = String::from(
        "# Car settings written by the OpenP2000 Car Setting page (docs/VEHICLE.md).\n\
         # Read by p2000-mcu-ready at boot; format 0xID=choice index.\n",
    );
    for (item, v) in ITEMS.iter().zip(values) {
        text += &format!("0x{:02X}={v}\n", item.id);
    }
    text
}

/// Temporary file in the same directory, flushed, then renamed over the file.
pub fn write_atomic(path: &Path, values: &Values) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("conf.tmp");
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(render(values).as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The page, for the Car section; `None` where the tool is not installed or
/// the image has no default file (`CAR_SETTINGS=0`, the PCM 3.0): a change
/// sends all six values, and the BMW ones in `ITEMS` are not checked there.
pub fn node() -> Option<Node> {
    (available() && etc_file().is_file()).then(page)
}

pub fn page() -> Node {
    Node::route(
        ROUTE,
        Label::plain("Car Setting"),
        ITEMS
            .iter()
            .map(|item| {
                Node::select(
                    Label::plain(item.label),
                    item.path, // `mcuCar.<key>`: filled by `with_values`, never core's config
                    item.choices
                        .iter()
                        .enumerate()
                        .map(|(i, text)| number_choice(text, i as f64))
                        .collect(),
                )
                .icon(item.icon)
                .display_value()
                .page(Label::plain(item.label))
            })
            .collect(),
    )
    .icon("car")
}

/// Whether the node is the page, a page showing some of its rows (the P2000
/// tree has two of them on Car) or one of its rows: what needs the values.
pub fn is_page(node: &Node) -> bool {
    match &node.kind {
        Kind::Route { route, children, .. } => {
            *route == ROUTE || children.iter().any(|c| c.path.starts_with("mcuCar."))
        }
        _ => node.path.starts_with("mcuCar."),
    }
}

/// `state` with the current values under `config.mcuCar`, and those of rows
/// of the same page: the car and the tyres in Home's picture (`settings::tyres`) and the
/// camera's format and picture (`settings::camera_format`, `camera_view`).
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    let values = load();
    let mut object = serde_json::Map::new();
    for (item, v) in ITEMS.iter().zip(values) {
        object.insert(item.key.to_string(), json!(v));
    }
    if !out.is_object() {
        out = json!({});
    }
    if !out["config"].is_object() {
        out["config"] = json!({});
    }
    out["config"][CONFIG_KEY] = Value::Object(object);
    out["config"][car_picture::CONFIG_KEY] = car_picture::value();
    if tyres::available() {
        out["config"][tyres::CONFIG_KEY] = tyres::value();
    }
    out["config"][camera_format::CONFIG_KEY] = camera_format::value();
    out["config"][camera_view::CONFIG_KEY] = camera_view::value();
    out["config"][reverse_volume::CONFIG_KEY] = reverse_volume::value();
    out["config"][telemetry::CONFIG_KEY] = telemetry::value();
    out["config"][buttons::CONFIG_KEY] = telemetry::buttons_value();
    out["config"][drives::CONFIG_KEY] = drives::value();
    out["config"][faults::CONFIG_KEY] = faults::value();
    out
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    Applying,
    Applied,
    Failed(String),
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
static APPLY: Mutex<()> = Mutex::new(());

pub fn status() -> Status {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set_status(s: Status) {
    if let Ok(mut g) = STATUS.lock() {
        *g = s;
    }
}

/// What the page's title says after a change ("Car Setting - sent"); nothing before one.
pub fn title_note() -> Option<String> {
    match status() {
        Status::Idle => None,
        Status::Applying => Some("sending...".into()),
        Status::Applied => Some("sent".into()),
        Status::Failed(why) => Some(format!("not sent: {why}")),
    }
}

fn exit_reason(code: Option<i32>) -> String {
    match code {
        Some(1) => "not (all) sent".into(),
        Some(3) => "the port cannot transmit".into(),
        Some(4) => "the transmit gate reported an error".into(),
        Some(5) => "the settings file is invalid".into(),
        Some(n) => format!("p2000-mcu-ready exit {n}"),
        None => "p2000-mcu-ready was stopped".into(),
    }
}

/// Runs the tool once and waits for it (bounded). Called on a helper thread.
fn run_tool(file: &Path) -> Result<(), String> {
    let mut child = Command::new(tool())
        .args(["--settings-only", "--send", "--settings-file"])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start p2000-mcu-ready: {e}"))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < APPLY_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("p2000-mcu-ready did not finish".into());
            }
            Err(e) => return Err(format!("p2000-mcu-ready: {e}")),
        }
    };
    if status.success() {
        return Ok(());
    }
    let mut err = String::new();
    if let Some(mut s) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut s, &mut err);
    }
    let err = err.trim();
    if !err.is_empty() {
        println!(
            "[ui] car setting: p2000-mcu-ready: {}",
            err.replace('\n', " | ")
        );
    }
    Err(exit_reason(status.code()))
}

/// Applies the saved file to the MCU on a helper thread; `done` is called
/// from that thread afterwards (to redraw the page).
pub fn apply(done: impl Fn() + Send + 'static) {
    set_status(Status::Applying);
    let file = var_file();
    let spawned = std::thread::Builder::new()
        .name("car-setting".into())
        .spawn(move || {
            let _one_at_a_time = APPLY.lock();
            match run_tool(&file) {
                Ok(()) => {
                    println!("[ui] car setting: sent {} to the MCU", file.display());
                    set_status(Status::Applied);
                }
                Err(why) => {
                    println!("[ui] car setting: not sent: {why}");
                    set_status(Status::Failed(why));
                }
            }
            done();
        });
    if let Err(e) = spawned {
        set_status(Status::Failed(format!("no thread: {e}")));
    }
}

/// Waits (tests) until no apply is running.
pub fn wait_idle(limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if status() != Status::Applying {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Takes the page's changes out of `changes` (they are not core's): writes
/// the file with the new values, then applies it. The rest goes on.
pub fn take(changes: Vec<Change>, done: impl Fn() + Send + 'static) -> Vec<Change> {
    let mut values = load();
    let mut touched = false;
    let mut rest = Vec::new();
    for change in changes {
        let Change::Config(patch) = &change else {
            rest.push(change);
            continue;
        };
        let Some(ours) = patch.get(CONFIG_KEY).and_then(Value::as_object) else {
            rest.push(change);
            continue;
        };
        for (key, v) in ours {
            let i = ITEMS.iter().position(|it| it.key == key);
            let v = v.as_u64().and_then(|v| u8::try_from(v).ok());
            match (i, v) {
                (Some(i), Some(v)) if usize::from(v) < ITEMS[i].choices.len() => {
                    values[i] = v;
                    touched = true;
                }
                _ => println!("[ui] car setting: ignored {key}={v:?}"),
            }
        }
    }
    if touched {
        let path = var_file();
        match write_atomic(&path, &values) {
            Ok(()) => {
                println!(
                    "[ui] car setting: wrote {} ({})",
                    path.display(),
                    render(&values)
                        .lines()
                        .skip(2)
                        .collect::<Vec<_>>()
                        .join(" ")
                );
                apply(done);
            }
            Err(e) => {
                println!("[ui] car setting: cannot write {}: {e}", path.display());
                set_status(Status::Failed(format!("cannot save: {e}")));
            }
        }
    }
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_match_the_stock_ids_and_bounds() {
        let ids: Vec<u8> = ITEMS.iter().map(|i| i.id).collect();
        assert_eq!(ids, [0x83, 0x8A, 0x84, 0x87, 0x93, 0x94]);
        let max: Vec<usize> = ITEMS.iter().map(|i| i.choices.len() - 1).collect();
        assert_eq!(max, [3, 2, 6, 2, 1, 1]);
        // The image's default file (rootfs-nand/car-settings.conf in the P2000 tree).
        assert_eq!(defaults(), [1, 2, 0, 0, 1, 1]);
    }

    #[test]
    fn the_written_file_is_what_the_tool_reads() {
        let v = [2, 2, 6, 1, 0, 1];
        let text = render(&v);
        assert_eq!(parse(&text), Some(v.map(Some)));
        assert!(text.contains("0x8A=2\n") && text.ends_with("0x94=1\n"));
        assert_eq!(text.lines().filter(|l| l.starts_with("0x")).count(), 6);
    }

    #[test]
    fn invalid_files_are_refused_like_the_tool_does() {
        for bad in [
            "0x85=1\n",
            "131=1\n",
            "0x83=1\n0x83=1\n",
            "0x83=4\n",
            "0x8A=3\n",
            "0x84=7\n",
            "0x87=3\n",
            "0x93=2\n",
            "0x94=2\n",
            "0x83=-1\n",
            "0x83=\n",
            "0x83 = 1\n",
            "0x83=1 \n",
            "0x83=1\r\n",
            "0x83\n",
            "volume=3\n",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        assert_eq!(
            parse("# c\n\n0x94=0\n0x83=2\n"),
            Some([Some(2), None, None, None, None, Some(0)])
        );
    }

    #[test]
    fn the_page_has_the_six_stock_rows() {
        let page = page();
        let labels: Vec<_> = page.children().iter().map(|c| c.label.text).collect();
        assert_eq!(
            labels,
            [
                "Reverse camera",
                "Reverse condition",
                "Front camera time out",
                "Dedicated right view",
                "Reverse Guidelines",
                "Reverse radar"
            ]
        );
        assert!(is_page(&page) && page.children().iter().all(is_page));
    }

    /// Env, files and a fake tool: one test only (the process environment is shared).
    #[test]
    fn a_choice_is_saved_atomically_and_sent_with_settings_only() {
        use crate::i18n::Strings;
        use crate::settings::{schema, view::Settings};
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("car-setting-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("p2000-mcu-ready");
        std::fs::write(
            &tool,
            "#!/bin/sh\necho \"$@\" >> \"$0.calls\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --settings-file ] && f=$2; shift; done\ncp \"$f\" \"$0.seen\"\n",
        )
        .unwrap();
        let var = dir.join("state/var/car-settings.conf");
        std::fs::write(
            dir.join("etc.conf"),
            "0x83=2\n0x8A=2\n0x84=0\n0x87=0\n0x93=1\n0x94=1\n",
        )
        .unwrap();
        unsafe {
            std::env::set_var("OPENP2000_MCU_READY", &tool);
            std::env::set_var("OPENP2000_CAR_SETTINGS_FILE", &var);
            std::env::set_var("OPENP2000_CAR_SETTINGS_DEFAULT", dir.join("etc.conf"));
        }
        std::fs::rename(dir.join("etc.conf"), dir.join("etc.aside")).unwrap();
        assert_eq!(load(), defaults(), "neither file");
        std::fs::rename(dir.join("etc.aside"), dir.join("etc.conf")).unwrap();
        assert!(!available(), "not executable yet");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(available());
        assert!(node().is_some());
        std::fs::rename(dir.join("etc.conf"), dir.join("etc.aside")).unwrap();
        assert!(node().is_none(), "no page without the image default");
        std::fs::rename(dir.join("etc.aside"), dir.join("etc.conf")).unwrap();
        assert_eq!(
            load(),
            [2, 2, 0, 0, 1, 1],
            "the image default before any change"
        );

        let s = Settings::new(schema());
        let stack = s
            .find(&["car", ROUTE, "mcuCar.reverseCondition"])
            .expect("the page is in Car");
        let state = json!({"config": {}});
        let Some(crate::settings::view::Screen::Select { options, .. }) =
            s.screen(&stack, &state, &Strings::default())
        else {
            panic!("a choice list");
        };
        assert_eq!(options.len(), 3);
        assert!(
            options[2].selected,
            "Gear Position is shown selected from the default file"
        );
        let changes = s.pick(&stack, 1, &state, &Strings::default());
        assert_eq!(
            changes,
            vec![Change::Config(json!({"mcuCar": {"reverseCondition": 1}}))]
        );
        let other = Change::Act(livi_core_proto::message::Action::Quit);
        let rest = take(vec![changes[0].clone(), other.clone()], || {});
        assert_eq!(rest, vec![other], "only the page's change is taken");
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(status(), Status::Applied);
        let text = std::fs::read_to_string(&var).unwrap();
        assert_eq!(parse(&text), Some([2, 1, 0, 0, 1, 1].map(Some)), "{text}");
        assert!(!var.with_extension("conf.tmp").exists());
        assert_eq!(load(), [2, 1, 0, 0, 1, 1]);
        let calls = std::fs::read_to_string(dir.join("p2000-mcu-ready.calls")).unwrap();
        assert_eq!(
            calls.trim(),
            format!("--settings-only --send --settings-file {}", var.display())
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("p2000-mcu-ready.seen")).unwrap(),
            text
        );

        // a failing tool is reported
        std::fs::write(&tool, "#!/bin/sh\nexit 3\n").unwrap();
        take(
            vec![Change::Config(json!({"mcuCar": {"reverseRadar": 0}}))],
            || {},
        );
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(status(), Status::Failed("the port cannot transmit".into()));
        assert_eq!(
            load(),
            [2, 1, 0, 0, 1, 0],
            "saved although the MCU did not take it"
        );
        // a value out of range is ignored, nothing written
        let before = std::fs::read(&var).unwrap();
        take(
            vec![Change::Config(json!({"mcuCar": {"reverseRadar": 2}}))],
            || {},
        );
        assert_eq!(std::fs::read(&var).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
