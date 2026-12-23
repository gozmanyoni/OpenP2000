// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// OpenP2000 (fork only): the few settings of core's configuration that the
// P2000 keeps across a power-off.
//
// On the unit core's config.json is written anew at every start (it holds the
// access point's passphrase and is deliberately not in the NAND state), so a
// row changed on a settings page was back at its default after the next
// start. The rows of the P2000 tree that are core's (`settings::profile`:
// CarPlay with the driving side and Android Auto's switch, the camera's automatic switch on
// Car, and AirPlay's switch on Media) are therefore also
// written here, to a small file of their own:
//
//   $OPENP2000_UI_SETTINGS_FILE     /newroot/var/lib/openp2000/ui-settings.conf on the unit
//
// one `key=value` line per setting that was ever changed on a page, in the
// order of KEYS. The boot script (`carplay-config.sh` in the P2000 tree)
// puts the lines it finds valid into config.json; it has the same list and
// the same ranges, so nothing else can get into core's configuration this
// way. The file is in the NAND state (`NAND_STATE_COPY`).
//
// The driving side (`hand`) is also the boot stick's `CP_HAND`: the script
// takes this file's `hand=` line when it is valid, the stick's value only when
// the file has none. The web interface (Settings > Driving side) rewrites only
// that line of the file.
//
// Without the environment variable (a desktop, the simulator: core keeps its
// own config.json there) nothing is read or written.
//
// The flash is written as little as possible: the file is written a moment
// after the last change (DEBOUNCE: turning a volume is one write, not one
// per step), only if its text differs from the file's, with a temporary
// file, a flush and a rename. No command is run.
//
// The file has another writer, the web interface (its hand= line), so this
// process keeps only the keys changed on its pages since its last write and
// lays them over the file as it is at the moment of writing: a line the web
// interface wrote in the meantime stays. Only two writes within the same few
// milliseconds can still lose one of them (both rename over the file).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::settings::view::Change;

pub const FILE_ENV: &str = "OPENP2000_UI_SETTINGS_FILE";
/// How long after the last change the file is written.
pub const DEBOUNCE: Duration = Duration::from_millis(1500);
/// Tests: another wait, in milliseconds.
pub const DEBOUNCE_ENV: &str = "OPENP2000_UI_SETTINGS_DEBOUNCE_MS";
/// A file longer than this is not ours (the boot script's limit too).
pub const MAX_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// `true` or `false`.
    Switch,
    /// `auto`, `day` or `night`.
    Appearance,
    /// 0.00 to 1.00, two decimals.
    Level,
    /// The driving side: `0` (left-hand drive) or `1` (right-hand drive).
    Hand,
}

/// Core's configuration keys that are kept, and what a value looks like.
/// The same list, in the same order, is in `carplay-config.sh`.
pub const KEYS: [(&str, Form); 11] = [
    ("autoConn", Form::Switch),
    ("appearanceMode", Form::Appearance),
    ("audioVolume", Form::Level),
    ("navVolume", Form::Level),
    ("voiceAssistantVolume", Form::Level),
    ("callVolume", Form::Level),
    ("hand", Form::Hand),
    ("wirelessAaEnabled", Form::Switch),
    ("wirelessCpEnabled", Form::Switch),
    ("autoSwitchOnReverse", Form::Switch),
    ("airplayEnabled", Form::Switch),
];

/// The file's text for a value of core's configuration; `None` for a value
/// that is not what the key takes.
pub fn text_of(form: Form, value: &Value) -> Option<String> {
    match form {
        Form::Switch => value.as_bool().map(|b| b.to_string()),
        Form::Appearance => value
            .as_str()
            .filter(|s| ["auto", "day", "night"].contains(s))
            .map(str::to_string),
        Form::Level => value
            .as_f64()
            .filter(|v| (0.0..=1.0).contains(v))
            .map(|v| format!("{v:.2}")),
        Form::Hand => value.as_u64().filter(|v| *v <= 1).map(|v| v.to_string()),
    }
}

/// Whether a line's value is what the boot script takes for the key.
pub fn valid(form: Form, text: &str) -> bool {
    match form {
        Form::Switch => text == "true" || text == "false",
        Form::Appearance => ["auto", "day", "night"].contains(&text),
        Form::Hand => text == "0" || text == "1",
        Form::Level => {
            let b = text.as_bytes();
            let digits = |d: &[u8]| !d.is_empty() && d.len() <= 2 && d.iter().all(u8::is_ascii_digit);
            match b {
                [b'0'] | [b'1'] => true,
                [b'0', b'.', rest @ ..] => digits(rest),
                [b'1', b'.', rest @ ..] => digits(rest) && rest.iter().all(|&c| c == b'0'),
                _ => false,
            }
        }
    }
}

/// One value per key, `None` where the file has none.
pub type Values = [Option<String>; 11];

/// The valid lines of a file; anything else in it is left out (as the boot
/// script ignores it). The last valid line of a key counts.
pub fn parse(text: &str) -> Values {
    let mut out = Values::default();
    if text.len() > MAX_BYTES {
        return out;
    }
    for line in text.split('\n') {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if let Some(i) = KEYS.iter().position(|(k, _)| *k == key)
            && valid(KEYS[i].1, value)
        {
            out[i] = Some(value.to_string());
        }
    }
    out
}

pub fn render(values: &Values) -> String {
    let mut text = String::from(
        "# Settings kept across power-offs, written by the OpenP2000 settings pages.\n\
         # carplay-config.sh puts the valid lines into LIVI's config.json at start.\n",
    );
    for ((key, _), value) in KEYS.iter().zip(values) {
        if let Some(value) = value {
            text += &format!("{key}={value}\n");
        }
    }
    text
}

/// The file, where one is kept (the unit).
pub fn file() -> Option<PathBuf> {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn debounce() -> Duration {
    std::env::var(DEBOUNCE_ENV)
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(DEBOUNCE, Duration::from_millis)
}

struct Pending {
    /// The keys changed on a page since the last write, with their new text.
    changes: Values,
    /// When to write; `None`: nothing to write.
    due: Option<Instant>,
    /// A thread is waiting to write.
    waiting: bool,
}

static PENDING: Mutex<Pending> = Mutex::new(Pending {
    changes: [None, None, None, None, None, None, None, None, None, None, None],
    due: None,
    waiting: false,
});
static WRITES: AtomicUsize = AtomicUsize::new(0);

/// How often the file was written by this process.
pub fn writes() -> usize {
    WRITES.load(Ordering::SeqCst)
}

/// Looks at the changes on their way to core (they are not taken out): a
/// kept key's new value is noted and the file written a moment later.
pub fn observe(changes: &[Change]) {
    let Some(path) = file() else {
        return;
    };
    let mut found = Vec::new();
    for change in changes {
        let Change::Config(patch) = change else {
            continue;
        };
        let Some(object) = patch.as_object() else {
            continue;
        };
        for (i, (key, form)) in KEYS.iter().enumerate() {
            let Some(value) = object.get(*key) else {
                continue;
            };
            match text_of(*form, value) {
                Some(text) => found.push((i, text)),
                None => println!("[ui] kept settings: {key}={value} is not kept (not a value it takes)"),
            }
        }
    }
    if found.is_empty() {
        return;
    }
    let Ok(mut pending) = PENDING.lock() else {
        return;
    };
    for (i, text) in found {
        pending.changes[i] = Some(text);
    }
    pending.due = Some(Instant::now() + debounce());
    if pending.waiting {
        return;
    }
    pending.waiting = true;
    drop(pending);
    let spawned = std::thread::Builder::new()
        .name("kept-settings".into())
        .spawn(move || write_when_due(&path));
    if let Err(e) = spawned {
        println!("[ui] kept settings: no thread: {e}");
        if let Ok(mut pending) = PENDING.lock() {
            pending.waiting = false;
        }
    }
}

/// Sleeps until no change has come for the debounce time, then writes once.
fn write_when_due(path: &Path) {
    loop {
        let wait = {
            let Ok(mut pending) = PENDING.lock() else {
                return;
            };
            let now = Instant::now();
            match pending.due {
                Some(due) if due > now => due - now,
                _ => {
                    pending.due = None;
                    let changes = std::mem::take(&mut pending.changes);
                    // Written under the lock: a change that comes meanwhile
                    // waits and starts a thread of its own after.
                    save(path, &changes);
                    pending.waiting = false;
                    return;
                }
            }
        };
        std::thread::sleep(wait);
    }
}

/// Lays the changes over the file's valid lines as they are now and writes
/// the result unless the file already has this text.
fn save(path: &Path, changes: &Values) {
    let now = std::fs::read_to_string(path).ok();
    let mut values = now.as_deref().map(parse).unwrap_or_default();
    for (value, change) in values.iter_mut().zip(changes) {
        if change.is_some() {
            value.clone_from(change);
        }
    }
    let text = render(&values);
    if now.is_some_and(|now| now == text) {
        return;
    }
    match write_atomic(path, &text) {
        Ok(()) => {
            WRITES.fetch_add(1, Ordering::SeqCst);
            println!(
                "[ui] kept settings: wrote {} ({})",
                path.display(),
                text.lines().skip(2).collect::<Vec<_>>().join(" ")
            );
        }
        Err(e) => println!("[ui] kept settings: cannot write {}: {e}", path.display()),
    }
}

/// Temporary file in the same directory, flushed, then renamed over the file.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("conf.tmp");
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Waits (tests) until nothing is left to write.
pub fn wait_idle(limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if PENDING.lock().is_ok_and(|p| !p.waiting) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_keys_are_cores_and_shown_on_the_p2000_pages() {
        use crate::settings::profile::{Profile, apply_as};
        // every key is a field of core's configuration, with a value this file can hold
        let config = serde_json::to_value(livi_core_proto::config::defaults()).unwrap();
        for (key, form) in KEYS {
            let value = &config[key];
            let text = text_of(form, value).unwrap_or_else(|| panic!("{key}: {value}"));
            assert!(valid(form, &text), "{key}={text}");
        }
        // and a row of the P2000 tree: CarPlay's nine, Car's switch and Media's AirPlay switch,
        // nothing else of core's (in any order: the file's lines are read by name)
        let tree = apply_as(
            crate::settings::raw_schema(),
            Profile {
                p2000: true,
                developer: false,
            },
        );
        let rows = |route: &str| -> Vec<&'static str> {
            let page = tree.children().iter().find(|c| c.route_key() == Some(route)).unwrap();
            page.children()
                .iter()
                .map(|c| c.path)
                .filter(|p| !p.starts_with("mcuCar."))
                .collect()
        };
        let mut shown: Vec<_> = ["carplay", "car", "media"].into_iter().flat_map(rows).collect();
        let mut kept: Vec<_> = KEYS.iter().map(|(k, _)| *k).collect();
        shown.sort_unstable();
        kept.sort_unstable();
        assert_eq!(shown, kept);
    }

    #[test]
    fn values_are_what_the_boot_script_takes() {
        assert_eq!(text_of(Form::Switch, &json!(false)).as_deref(), Some("false"));
        assert_eq!(text_of(Form::Switch, &json!(1)), None);
        assert_eq!(text_of(Form::Appearance, &json!("night")).as_deref(), Some("night"));
        assert_eq!(text_of(Form::Appearance, &json!("pink")), None);
        assert_eq!(text_of(Form::Level, &json!(0.65)).as_deref(), Some("0.65"));
        assert_eq!(text_of(Form::Level, &json!(1)).as_deref(), Some("1.00"));
        assert_eq!(text_of(Form::Level, &json!(0.0)).as_deref(), Some("0.00"));
        assert_eq!(text_of(Form::Level, &json!(1.01)), None);
        assert_eq!(text_of(Form::Level, &json!(-0.1)), None);
        assert_eq!(text_of(Form::Level, &json!("0.5")), None);
        for good in ["0", "1", "0.5", "0.05", "1.0", "1.00", "0.00"] {
            assert!(valid(Form::Level, good), "{good}");
        }
        for bad in ["", "2", "1.5", "1.01", "0.", ".5", "0.555", "-0.5", "0,5", "1e0", " 0.5", "0.5 ", "0.5\r"] {
            assert!(!valid(Form::Level, bad), "{bad:?}");
        }
        assert!(!valid(Form::Switch, "True") && !valid(Form::Switch, "1"));
        assert!(!valid(Form::Appearance, "Auto"));
        assert_eq!(text_of(Form::Hand, &json!(0)).as_deref(), Some("0"));
        assert_eq!(text_of(Form::Hand, &json!(1)).as_deref(), Some("1"));
        for bad in [json!(2), json!(-1), json!(0.5), json!("1"), json!("rhd"), json!(true)] {
            assert_eq!(text_of(Form::Hand, &bad), None, "{bad}");
        }
        assert!(valid(Form::Hand, "0") && valid(Form::Hand, "1"));
        for bad in ["", "2", "01", "1.0", "rhd", "1 ", "1\r", "true"] {
            assert!(!valid(Form::Hand, bad), "{bad:?}");
        }
    }

    #[test]
    fn a_file_keeps_only_valid_lines_of_listed_keys() {
        let text = "# c\n\nautoConn=false\nwifiPassword=x\ncallVolume=7\nnavVolume=0.4\nnavVolume=0.30\nappearanceMode=night\"\nhand=rhd\nhand=1\nhand=2\n";
        let v = parse(text);
        assert_eq!(
            v,
            [Some("false".into()), None, None, Some("0.30".into()), None, None, Some("1".into()), None, None, None, None]
        );
        assert_eq!(
            render(&v).lines().skip(2).collect::<Vec<_>>(),
            ["autoConn=false", "navVolume=0.30", "hand=1"]
        );
        assert_eq!(parse(&render(&v)), v);
        assert_eq!(parse(&"autoConn=false\n".repeat(200)), Values::default(), "too long: not ours");
        let all = KEYS.map(|(_, form)| {
            Some(match form {
                Form::Switch => "false".to_string(),
                Form::Appearance => "night".to_string(),
                Form::Level => "0.00".to_string(),
                Form::Hand => "1".to_string(),
            })
        });
        assert!(render(&all).len() < 400, "{}", render(&all).len());
    }

    /// Env and files: one test only (the process environment is shared).
    #[test]
    fn a_drag_is_one_write_and_only_listed_keys_are_written() {
        let dir = std::env::temp_dir().join(format!("kept-settings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state/ui-settings.conf");
        let config = |v: Value| vec![Change::Config(v)];

        // no file named: nothing happens
        observe(&config(json!({"audioVolume": 0.5})));
        assert!(wait_idle(Duration::from_secs(1)));
        assert_eq!(writes(), 0);

        unsafe {
            std::env::set_var(FILE_ENV, &path);
            std::env::set_var(DEBOUNCE_ENV, "150");
        }
        // changes that are not kept: no file
        observe(&config(json!({"darkMode": false, "wifiPassword": "x", "mcuCar": {"reverseRadar": 0}})));
        observe(&config(json!({"audioVolume": 1.5})));
        observe(&config(json!({"appearanceMode": "pink"})));
        observe(&[Change::Act(livi_core_proto::message::Action::Quit)]);
        assert!(wait_idle(Duration::from_secs(1)));
        assert!(!path.exists() && writes() == 0);

        // a volume turned from 0.95 down to 0.60, one step at a time: one write
        for step in (60..95).rev() {
            observe(&config(json!({"audioVolume": f64::from(step) / 100.0})));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(writes(), 0, "not before the turning has stopped");
        assert!(wait_idle(Duration::from_secs(5)));
        assert_eq!(writes(), 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().skip(2).collect::<Vec<_>>(), ["audioVolume=0.60"]);
        assert!(!path.with_extension("conf.tmp").exists());

        // the same value again: the file is not written
        observe(&config(json!({"audioVolume": 0.6})));
        assert!(wait_idle(Duration::from_secs(5)));
        assert_eq!(writes(), 1);

        // other keys join it; the order is KEYS'
        observe(&config(json!({"autoSwitchOnReverse": false})));
        observe(&config(json!({"autoConn": false, "appearanceMode": "night", "language": "de"})));
        assert!(wait_idle(Duration::from_secs(5)));
        assert_eq!(writes(), 2);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.lines().skip(2).collect::<Vec<_>>(),
            ["autoConn=false", "appearanceMode=night", "audioVolume=0.60", "autoSwitchOnReverse=false"]
        );
        assert!(text.len() <= MAX_BYTES);

        // another writer (the web interface) changes the file between two writes
        // of this process: its line stays, this process's own lines are laid over
        std::fs::write(&path, "# by hand\nhand=0\naudioVolume=0.10\n").unwrap();
        observe(&config(json!({"callVolume": 0.4})));
        assert!(wait_idle(Duration::from_secs(5)));
        assert_eq!(writes(), 3);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.lines().skip(2).collect::<Vec<_>>(),
            ["audioVolume=0.10", "callVolume=0.40", "hand=0"],
            "the file's own values, not the ones this process wrote before"
        );
        std::fs::write(&path, render(&parse("autoConn=false\nappearanceMode=night\naudioVolume=0.60\nautoSwitchOnReverse=false\n"))).unwrap();

        // the driving side; a value core does not take is not written
        observe(&config(json!({"hand": 2})));
        observe(&config(json!({"hand": 1})));
        // AirPlay's switch joins it, last (the boot script's order)
        observe(&config(json!({"airplayEnabled": true})));
        assert!(wait_idle(Duration::from_secs(5)));
        assert_eq!(writes(), 4);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.lines().skip(2).collect::<Vec<_>>(),
            ["autoConn=false", "appearanceMode=night", "audioVolume=0.60", "hand=1", "autoSwitchOnReverse=false", "airplayEnabled=true"]
        );
        unsafe {
            std::env::remove_var(FILE_ENV);
            std::env::remove_var(DEBOUNCE_ENV);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
