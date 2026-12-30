// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE
//
// OpenP2000 (fork only): Settings > Audio > Overall volume, the level the
// vehicle MCU sets in the sound chip (frame 11/58, 0 to 32; 1 step is 1 dB,
// 30 is the MCU's factory value). The original firmware's volume is the same
// one.
//
//   /var/lib/openp2000/volume.conf   `volume=N`, what was last chosen here;
//                                    kept in the NAND state (NAND_STATE_COPY)
//
// The MCU keeps the level by itself and cannot be asked for it. So nothing is
// sent before the slider is moved, and until then the row shows the factory
// value, which may not be the one in force.
//
// Sent like the equalizer (`dsp_eq`): `openp2000-dsp --volume N --send` on a
// helper thread after a debounce, only where /etc/openp2000/dsp-eq.enable is.
//
// The file's path can be moved: OPENP2000_VOLUME_FILE.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::settings::dsp_eq;
use crate::settings::node::{Label, Node, Shown};
use crate::settings::view::Change;

pub const FILE: &str = "/newroot/var/lib/openp2000/volume.conf";
pub const FILE_ENV: &str = "OPENP2000_VOLUME_FILE";
/// The config object of the row (never sent to core).
pub const CONFIG_KEY: &str = "openp2000Volume";
const OVERALL: &str = "overall";
const PATH: &str = "openp2000Volume.overall";
pub const MAX: u8 = 32;
pub const FACTORY: u8 = 30;
/// A file longer than this is not ours.
const MAX_BYTES: usize = 1024;

pub fn file_path() -> PathBuf {
    std::env::var_os(FILE_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(FILE), PathBuf::from)
}

/// The last valid line counts; `None` without one.
pub fn parse(text: &str) -> Option<u8> {
    if text.len() > MAX_BYTES {
        return None;
    }
    text.lines()
        .filter_map(|line| line.strip_prefix("volume=")?.parse().ok())
        .rfind(|v| *v <= MAX)
}

pub fn render(volume: u8) -> String {
    format!(
        "# The sound chip's level, written by Settings > Audio > Overall volume.\n\
         # The MCU keeps it: this is only what the page shows.\n\
         volume={volume}\n"
    )
}

pub fn current() -> u8 {
    std::fs::read_to_string(file_path())
        .ok()
        .and_then(|t| parse(&t))
        .unwrap_or(FACTORY)
}

/// The row, for the Audio section; `None` where the tool is not installed.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: the tree they compare is LIVI's)
    (!cfg!(test) && dsp_eq::available()).then(row)
}

fn row() -> Node {
    Node::slider(Label::plain("Overall volume"), PATH)
        .icon("huVolume")
        .display_value()
        .shown(Shown::Of(MAX))
        .page(Label::plain("Overall volume"))
}

/// The row's own page.
pub fn is_row(node: &Node) -> bool {
    node.path == PATH
}

/// Whether the node is the row or a page showing it: what needs the value.
pub fn is_page(node: &Node) -> bool {
    is_row(node) || node.children().iter().any(is_row)
}

/// The slider's position, 0 to 1.
pub fn level(volume: u8) -> f64 {
    f64::from(volume.min(MAX)) / f64::from(MAX)
}

fn volume_at(level: f64) -> u8 {
    (level.clamp(0.0, 1.0) * f64::from(MAX)).round() as u8
}

/// One detent of the knob.
pub fn step() -> f32 {
    1.0 / f32::from(MAX)
}

/// `state` with the volume under `config.<CONFIG_KEY>`.
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    if !out.is_object() {
        out = json!({});
    }
    if !out["config"].is_object() {
        out["config"] = json!({});
    }
    out["config"][CONFIG_KEY] = json!({ OVERALL: level(current()) });
    out
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    Sending,
    Failed(String),
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn status() -> Status {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set_status(s: Status) {
    if let Ok(mut g) = STATUS.lock() {
        *g = s;
    }
}

/// What the title says when a change did not reach the MCU.
pub fn title_note() -> Option<String> {
    match status() {
        Status::Failed(why) => Some(format!("not sent: {why}")),
        _ => None,
    }
}

/// Takes the row's change out of `changes` (it is not core's), saves it and
/// sends it. `done` is called from the helper thread afterwards.
pub fn take(changes: Vec<Change>, done: impl Fn() + Send + 'static) -> Vec<Change> {
    let (rest, chosen) = split(changes);
    if let Some(volume) = chosen.filter(|v| *v != current()) {
        let path = file_path();
        match livi_base::fs::write_atomic(&path, render(volume), livi_base::fs::SHARED) {
            Ok(()) => {
                println!("[ui] overall volume: wrote {} ({volume})", path.display());
                send(volume, done);
            }
            Err(e) => {
                println!("[ui] overall volume: cannot write {}: {e}", path.display());
                set_status(Status::Failed("cannot save".into()));
            }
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
            chosen = ours.get(OVERALL).and_then(Value::as_f64).map(volume_at).or(chosen);
            false
        })
        .collect();
    (rest, chosen)
}

/// A newer change replaces an older one that has not started.
fn send(volume: u8, done: impl Fn() + Send + 'static) {
    if !dsp_eq::enabled() {
        println!("[ui] overall volume: saved, not sent (sending is off)");
        return set_status(Status::Failed("sending is off".into()));
    }
    set_status(Status::Sending);
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let spawned = std::thread::Builder::new().name("overall-volume".into()).spawn(move || {
        std::thread::sleep(dsp_eq::debounce());
        let newest = || GENERATION.load(Ordering::SeqCst) == generation;
        if !newest() {
            return; // a newer change will send and report
        }
        let sent = dsp_eq::run(["--volume".into(), volume.to_string().into(), "--send".into()], newest);
        match sent {
            None => return,
            Some(Ok(())) => {
                println!("[ui] overall volume: sent {volume} to the MCU");
                set_status(Status::Idle);
            }
            Some(Err(why)) => {
                println!("[ui] overall volume: not sent: {why}");
                set_status(Status::Failed(why));
            }
        }
        done();
    });
    if let Err(e) = spawned {
        set_status(Status::Failed(format!("no thread: {e}")));
    }
}

/// Waits (tests) until nothing is being sent.
pub fn wait_idle(limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if status() != Status::Sending {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_says_what_was_saved() {
        for volume in 0..=MAX {
            assert_eq!(parse(&render(volume)), Some(volume));
        }
        assert_eq!(parse("volume=12\r\nvolume=20\r\n"), Some(20));
        assert_eq!(parse("volume=12\nvolume=33\nvolume=x\n"), Some(12), "a bad line does not undo a good one");
        for bad in ["", "volume=", "volume=33", "volume=-1", "30", &format!("volume=3\n{}", "#".repeat(MAX_BYTES))] {
            assert_eq!(parse(bad), None, "{bad:.20}");
        }
    }

    #[test]
    fn every_volume_can_be_reached() {
        // `Settings::level` rounds to hundredths.
        for volume in 0..=MAX {
            assert_eq!(volume_at((level(volume) * 100.0).round() / 100.0), volume);
        }
        for volume in 0..MAX {
            let up = (level(volume) + f64::from(step())).min(1.0);
            assert_eq!(volume_at((up * 100.0).round() / 100.0), volume + 1);
        }
    }

    #[test]
    fn the_change_is_not_passed_on() {
        let other = Change::Config(json!({"hand": 0}));
        let ours = |v: Value| Change::Config(json!({ CONFIG_KEY: { OVERALL: v } }));
        assert_eq!(split(vec![other.clone(), ours(json!(0.63))]), (vec![other.clone()], Some(20)));
        assert_eq!(split(vec![ours(json!(7.0))]), (vec![], Some(MAX)));
        assert_eq!(split(vec![ours(json!("loud")), other.clone()]), (vec![other.clone()], None));
        assert_eq!(split(vec![other.clone()]), (vec![other], None));
    }

    #[test]
    fn the_row_is_a_slider_with_a_page() {
        let row = row();
        assert!(is_row(&row) && is_page(&row));
        let audio = Node::route("audio", Label::plain("Audio"), vec![row]);
        assert!(is_page(&audio) && !is_row(&audio));
        assert!(!is_page(&Node::route("audio", Label::plain("Audio"), Vec::new())));
    }
}
