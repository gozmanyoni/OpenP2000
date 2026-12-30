// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The hardware equalizer page (Settings > Audio > Equalizer) of the P2000
// head unit. The ADAU1701 DSP is controlled by the vehicle MCU, not by
// Linux: this page only chooses 16 gain indexes (the frequencies and Q stay
// the factory ones) and `openp2000-dsp` sends them to the MCU as three group
// 0x11 frames (11/51 gains, 11/70 frequencies, 11/71 Q), through the MCU
// transmit gate. The MCU computes the filters and keeps them in its EEPROM.
// Design and frame format: research/dsp-eq/README.md in the P2000 research tree.
//
//   /var/lib/openp2000/dsp-eq.conf     the saved equalizer (kept in the NAND state)
//   /etc/openp2000/dsp-eq.enable       SENDING SWITCH: an empty file; the image
//                                    does not contain it. Without it the page
//                                    works in preview mode: it saves the
//                                    values and sends nothing, and says so.
//
// A change writes the whole state file (temporary file, then rename) and,
// only when sending is enabled, runs `openp2000-dsp --send` on a helper thread
// after a debounce, so a turning knob sends once, not per detent. The tool
// refuses to send without the enable file as well.
//
// The page exists only where the tool does (`available()`). Paths can be
// moved for tests: OPENP2000_DSP_FILE, OPENP2000_DSP_TOOL, OPENP2000_DSP_ENABLE,
// OPENP2000_DSP_DEBOUNCE_MS.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::settings::node::{Kind, Label, Node, number_choice, text_choice};
use crate::settings::view::Change;

pub const VAR_FILE: &str = "/var/lib/openp2000/dsp-eq.conf";
pub const ENABLE_FILE: &str = "/etc/openp2000/dsp-eq.enable";
pub const TOOL: &str = "/run/p2000-modules/bin/openp2000-dsp";
/// The config object the page's rows read and write (never sent to core).
pub const CONFIG_KEY: &str = "mcuDsp";
pub const ROUTE: &str = "dspEq";
const APPLY_TIMEOUT: Duration = Duration::from_secs(20);
const DEBOUNCE_MS: u64 = 300;

pub const BANDS: usize = 16;
/// Gain index 18 is flat; one index is 2/3 dB; 0..36 is -12..+12 dB.
pub const FLAT_GAIN: u8 = 18;
pub const MAX_GAIN: u8 = 36;
const FACTORY_Q: u16 = 81;
/// The vendor's factory band centres (Hz), what `main` sends as its flat EQ.
pub const FREQS: [u16; BANDS] = [
    31, 63, 80, 160, 375, 600, 800, 1000, 1250, 1600, 2200, 3150, 4400, 6300, 8000, 18000,
];
const BAND_LABELS: [&str; BANDS] = [
    "31 Hz", "63 Hz", "80 Hz", "160 Hz", "375 Hz", "600 Hz", "800 Hz", "1 kHz", "1.25 kHz",
    "1.6 kHz", "2.2 kHz", "3.15 kHz", "4.4 kHz", "6.3 kHz", "8 kHz", "18 kHz",
];
/// The short labels under the graph's bars.
pub const SHORT_LABELS: [&str; BANDS] = [
    "31", "63", "80", "160", "375", "600", "800", "1k", "1.25k", "1.6k", "2.2k", "3.15k", "4.4k",
    "6.3k", "8k", "18k",
];

/// Preset id, label, gain index offset from flat per band (2/3 dB each).
/// Moderate by design: no band goes above +7 steps (+4.7 dB).
pub const PRESETS: [(&str, &str, [i8; BANDS]); 5] = [
    ("flat", "Flat", [0; BANDS]),
    ("bass", "Bass", [7, 7, 5, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("treble", "Treble", [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 5]),
    (
        "loudness",
        "Bass and treble",
        [6, 6, 4, 2, 0, -1, -2, -2, -1, 0, 1, 3, 4, 5, 6, 5],
    ),
    (
        "vocal",
        "Vocal",
        [-3, -3, -2, -1, 0, 1, 2, 3, 3, 3, 2, 1, 0, -1, -2, -3],
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    pub freq: u16,
    pub q: u16,
    pub gain: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eq {
    pub bands: [Band; BANDS],
    /// `[a-z0-9-]{1,24}`; "custom" once a band was edited.
    pub preset: Option<String>,
}

impl Eq {
    pub fn flat() -> Self {
        Self::from_gains(&[FLAT_GAIN; BANDS], Some("flat"))
    }

    pub fn from_gains(gains: &[u8; BANDS], preset: Option<&str>) -> Self {
        let mut bands = [Band {
            freq: 0,
            q: FACTORY_Q,
            gain: FLAT_GAIN,
        }; BANDS];
        for (i, b) in bands.iter_mut().enumerate() {
            b.freq = FREQS[i];
            b.gain = gains[i].min(MAX_GAIN);
        }
        Self {
            bands,
            preset: preset.map(str::to_string),
        }
    }

    pub fn gains(&self) -> [u8; BANDS] {
        self.bands.map(|b| b.gain)
    }

    /// Whether the tool must send the frequencies and Q too (they are not the factory ones).
    pub fn needs_all(&self) -> bool {
        self.bands
            .iter()
            .zip(FREQS)
            .any(|(b, f)| b.freq != f || b.q != FACTORY_Q)
    }
}

pub fn preset_gains(id: &str) -> Option<[u8; BANDS]> {
    let (_, _, offsets) = PRESETS.iter().find(|(p, _, _)| *p == id)?;
    let mut out = [FLAT_GAIN; BANDS];
    for (o, d) in out.iter_mut().zip(offsets) {
        *o = (i16::from(FLAT_GAIN) + i16::from(*d)).clamp(0, i16::from(MAX_GAIN)) as u8;
    }
    Some(out)
}

/// The preset whose gains these are, if any.
pub fn preset_of(gains: &[u8; BANDS]) -> Option<&'static str> {
    PRESETS
        .iter()
        .map(|(id, _, _)| *id)
        .find(|id| preset_gains(id).as_ref() == Some(gains))
}

pub fn gain_db(index: u8) -> f64 {
    (f64::from(index) - f64::from(FLAT_GAIN)) / 1.5
}

/// The nearest gain index of a dB value, clamped to the MCU's range.
pub fn gain_index(db: f64) -> u8 {
    ((db * 1.5).round() + f64::from(FLAT_GAIN)).clamp(0.0, f64::from(MAX_GAIN)) as u8
}

/// FA seq grp cmd len payload... XOR AF.
fn frame(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0xFA, 0x00, 0x11, cmd, payload.len() as u8];
    f.extend_from_slice(payload);
    let x = f.iter().fold(0u8, |a, b| a ^ b);
    f.push(x);
    f.push(0xAF);
    f
}

/// The three frames openp2000-dsp sends for an EQ: 11/51 (23 bytes), 11/70 and 11/71 (39 bytes).
pub fn frames(eq: &Eq) -> [Vec<u8>; 3] {
    let gains: Vec<u8> = eq.bands.iter().map(|b| b.gain).collect();
    let pair = |v: u16| [(v >> 8) as u8, v as u8];
    let freqs: Vec<u8> = eq.bands.iter().flat_map(|b| pair(b.freq)).collect();
    let qs: Vec<u8> = eq.bands.iter().flat_map(|b| pair(b.q)).collect();
    [frame(0x51, &gains), frame(0x70, &freqs), frame(0x71, &qs)]
}

pub fn hex(frame: &[u8]) -> String {
    frame
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The tool's strict format: `#` comments, blank lines, at most one
/// `preset=` line and exactly one `EQ f,q,g ...` line of 16 canonical triples.
pub fn parse(text: &str) -> Option<Eq> {
    let mut eq = None;
    let mut preset = None;
    if !text.is_empty() && !text.ends_with('\n') {
        return None;
    }
    for line in text.split_terminator('\n') {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(p) = line.strip_prefix("preset=") {
            let ok = (1..=24).contains(&p.len())
                && p.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
            if preset.is_some() || !ok {
                return None;
            }
            preset = Some(p.to_string());
        } else if let Some(body) = line.strip_prefix("EQ ") {
            if eq.is_some() {
                return None;
            }
            let triples: Vec<&str> = body.split(' ').collect();
            if triples.len() != BANDS {
                return None;
            }
            let mut bands = [Band {
                freq: 0,
                q: 0,
                gain: 0,
            }; BANDS];
            for (b, t) in bands.iter_mut().zip(triples) {
                let n: Vec<&str> = t.split(',').collect();
                if n.len() != 3 {
                    return None;
                }
                let f = canonical(n[0], 18000)?;
                let q = canonical(n[1], 295)?;
                let g = canonical(n[2], u32::from(MAX_GAIN))?;
                if f < 31 || q < 1 {
                    return None;
                }
                *b = Band {
                    freq: f as u16,
                    q: q as u16,
                    gain: g as u8,
                };
            }
            eq = Some(bands);
        } else {
            return None;
        }
    }
    Some(Eq {
        bands: eq?,
        preset,
    })
}

/// A decimal without sign or leading zeros, at most `max`.
fn canonical(s: &str, max: u32) -> Option<u32> {
    if s.is_empty() || s.len() > 5 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if s.len() > 1 && s.starts_with('0') {
        return None;
    }
    s.parse().ok().filter(|v| *v <= max)
}

pub fn render(eq: &Eq) -> String {
    let mut text = String::from(
        "# OpenP2000 equalizer, written by the Equalizer page (research/dsp-eq/README.md).\n\
         # Read by openp2000-dsp. Vendor indexes: Hz, Q index, gain index (18 = flat).\n",
    );
    if let Some(p) = &eq.preset {
        text += &format!("preset={p}\n");
    }
    let triples: Vec<String> = eq
        .bands
        .iter()
        .map(|b| format!("{},{},{}", b.freq, b.q, b.gain))
        .collect();
    text += &format!("EQ {}\n", triples.join(" "));
    text
}

fn env_path(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(default), PathBuf::from)
}

pub fn var_file() -> PathBuf {
    env_path("OPENP2000_DSP_FILE", VAR_FILE)
}

fn tool() -> PathBuf {
    env_path("OPENP2000_DSP_TOOL", TOOL)
}

fn enable_file() -> PathBuf {
    env_path("OPENP2000_DSP_ENABLE", ENABLE_FILE)
}

/// Whether the root image allows sending equalizer frames to the MCU.
pub fn enabled() -> bool {
    enable_file().exists()
}

/// Whether this system has the tool that talks to the MCU.
pub fn available() -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(tool()).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The saved equalizer; flat when there is no file or it is not valid.
pub fn load() -> Eq {
    std::fs::read_to_string(var_file())
        .ok()
        .and_then(|t| parse(&t))
        .unwrap_or_else(Eq::flat)
}

/// Temporary file in the same directory, flushed, then renamed over the file.
pub fn write_atomic(path: &Path, eq: &Eq) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("conf.tmp");
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(render(eq).as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The page, for the Audio section; `None` where the tool is not installed.
pub fn node() -> Option<Node> {
    available().then(page)
}

/// The page: drawn as a graph of the 16 bands (`Screen::Equalizer`, see
/// `graph` and `knob`), with its two child pages, Preset and Reset to flat.
pub fn page() -> Node {
    Node::route(
        ROUTE,
        Label::plain("Equalizer"),
        vec![
            Node::select(
                Label::plain("Preset"),
                "mcuDsp.preset",
                PRESETS
                    .iter()
                    .map(|(id, label, _)| text_choice(label, id))
                    .chain([text_choice("Custom", "custom")])
                    .collect(),
            )
            .display_value()
            .page(Label::plain("Preset")),
            Node::select(
                Label::plain("Reset to flat"),
                "mcuDsp.reset",
                vec![number_choice("Set all bands to 0 dB", 1.0)],
            )
            .page(Label::plain("Reset to flat")),
        ],
    )
    .icon("equalizer")
}

/// Whether the node is the page or one of its rows (what needs the values).
pub fn is_page(node: &Node) -> bool {
    match &node.kind {
        Kind::Route { route, .. } => *route == ROUTE,
        _ => node.path.starts_with("mcuDsp."),
    }
}

/// Whether the node is the page itself (drawn as the graph).
pub fn is_graph(node: &Node) -> bool {
    matches!(&node.kind, Kind::Route { route, .. } if *route == ROUTE)
}

// ---- The graph page ------------------------------------------------------
//
// Focus stops, in knob order: Back (the header), Preset, Reset to flat, then
// the 16 bands left to right. Turning moves between stops; a push on a band
// starts adjusting it (turning then changes its gain one 2/3 dB step per
// detent), a push or Back ends that. A push on Preset / Reset opens its page.

/// The page's child indexes (the pages the Preset and Reset stops open).
pub const PRESET_CHILD: usize = 0;
pub const RESET_CHILD: usize = 1;
/// Focus stops: Back, Preset, Reset and the bands.
pub const STOPS: usize = 3 + BANDS;
/// The vertical margin of the curve's box above +12 dB and below -12 dB, as
/// a fraction of its height (the dots and the line are not cut off).
pub const MARGIN: f64 = 0.06;
/// The curve's box (`curve`): 100 units per band, 400 units high.
pub const VIEW_W: f64 = 100.0 * BANDS as f64;
pub const VIEW_H: f64 = 400.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Back,
    Preset,
    Reset,
    Band(usize),
}

pub fn stop(index: usize) -> Stop {
    match index {
        0 => Stop::Back,
        1 => Stop::Preset,
        2 => Stop::Reset,
        i => Stop::Band((i - 3).min(BANDS - 1)),
    }
}

pub fn stop_index(stop: Stop) -> usize {
    match stop {
        Stop::Back => 0,
        Stop::Preset => 1,
        Stop::Reset => 2,
        Stop::Band(b) => 3 + b.min(BANDS - 1),
    }
}

/// Where the knob is on the page: the focus stop and whether a band is being adjusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Nav {
    pub index: usize,
    pub adjusting: bool,
}

/// The controller's inputs. On the P2000 turning is Left/Right
/// (MCU listener map `03:Left,04:Right`), tilting Up/Down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knob {
    /// Turn anticlockwise (Left).
    Prev,
    /// Turn clockwise (Right).
    Next,
    Up,
    Down,
    Press,
    Back,
}

/// What a knob input does besides moving `Nav`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// The band's gain index changes by this many 2/3 dB steps.
    Gain(usize, i8),
    /// Open the Preset or the Reset page (a child index).
    Open(usize),
    /// Leave the page.
    Leave,
}

/// The knob on the graph page (pure; unit tested).
pub fn knob(nav: Nav, key: Knob) -> (Nav, Step) {
    let index = nav.index.min(STOPS - 1);
    if nav.adjusting
        && let Stop::Band(b) = stop(index)
    {
        let adjusting = |step| (Nav { index, adjusting: true }, step);
        return match key {
            Knob::Next | Knob::Up => adjusting(Step::Gain(b, 1)),
            Knob::Prev | Knob::Down => adjusting(Step::Gain(b, -1)),
            Knob::Press | Knob::Back => (Nav { index, adjusting: false }, Step::Nothing),
        };
    }
    let at = |index| Nav {
        index,
        adjusting: false,
    };
    match key {
        Knob::Prev | Knob::Up => (at(index.saturating_sub(1)), Step::Nothing),
        Knob::Next | Knob::Down => (at((index + 1).min(STOPS - 1)), Step::Nothing),
        Knob::Back => (at(index), Step::Leave),
        Knob::Press => match stop(index) {
            Stop::Back => (at(index), Step::Leave),
            Stop::Preset => (at(index), Step::Open(PRESET_CHILD)),
            Stop::Reset => (at(index), Step::Open(RESET_CHILD)),
            Stop::Band(_) => (
                Nav {
                    index,
                    adjusting: true,
                },
                Step::Nothing,
            ),
        },
    }
}

/// The change that sets a band to a gain index (clamped); `None` when it already has it.
pub fn set_gain(gains: &[u8; BANDS], band: usize, gain: i32) -> Option<Change> {
    let now = *gains.get(band)?;
    let new = gain.clamp(0, i32::from(MAX_GAIN)) as u8;
    (new != now)
        .then(|| Change::Config(json!({ CONFIG_KEY: { format!("band{band}"): gain_db(new) } })))
}

/// The change for `Step::Gain`: one band some steps up or down, clamped.
pub fn step_gain(gains: &[u8; BANDS], band: usize, steps: i8) -> Option<Change> {
    let now = i32::from(*gains.get(band)?);
    set_gain(gains, band, now + i32::from(steps))
}

/// Where a gain index is drawn: 0 at the top of the curve's box, 1 at its bottom.
pub fn gain_y(gain: u8) -> f64 {
    let g = f64::from(gain.min(MAX_GAIN));
    MARGIN + (1.0 - g / f64::from(MAX_GAIN)) * (1.0 - 2.0 * MARGIN)
}

/// The gain index drawn nearest to a height in the box (touch: 0 top, 1 bottom).
pub fn gain_at(y: f64) -> u8 {
    if !y.is_finite() {
        return FLAT_GAIN;
    }
    let g = (1.0 - (y - MARGIN) / (1.0 - 2.0 * MARGIN)) * f64::from(MAX_GAIN);
    g.round().clamp(0.0, f64::from(MAX_GAIN)) as u8
}

/// A gain as the page writes it: "+4.7 dB", "0 dB", "-2 dB".
pub fn db_text(gain: u8) -> String {
    let db = (gain_db(gain) * 10.0).round() / 10.0;
    if db == 0.0 {
        return "0 dB".into();
    }
    let text = format!("{db:+.1}");
    format!("{} dB", text.strip_suffix(".0").unwrap_or(&text))
}

/// The readout for a selected band: "+4.7 dB at 63 Hz".
pub fn band_text(gains: &[u8; BANDS], band: usize) -> String {
    let band = band.min(BANDS - 1);
    format!("{} at {}", db_text(gains[band]), BAND_LABELS[band])
}

/// The smooth line through the bands' points, as Slint/SVG path commands in
/// a `VIEW_W` x `VIEW_H` box (Catmull-Rom through the points, as cubic
/// Béziers; the control points are kept inside the box).
pub fn curve(gains: &[u8; BANDS]) -> String {
    let pts: Vec<(f64, f64)> = gains
        .iter()
        .enumerate()
        .map(|(i, g)| ((i as f64 + 0.5) * 100.0, gain_y(*g) * VIEW_H))
        .collect();
    let inside = |y: f64| y.clamp(0.0, VIEW_H);
    let mut out = format!("M {:.1} {:.1}", pts[0].0, pts[0].1);
    for i in 0..pts.len() - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let (p1, p2) = (pts[i], pts[i + 1]);
        let p3 = pts[(i + 2).min(pts.len() - 1)];
        let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, inside(p1.1 + (p2.1 - p0.1) / 6.0));
        let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, inside(p2.1 - (p3.1 - p1.1) / 6.0));
        out += &format!(
            " C {:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
            c1.0, c1.1, c2.0, c2.1, p2.0, p2.1
        );
    }
    out
}

/// What the graph page shows (`Screen::Equalizer`).
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub gains: [u8; BANDS],
    /// Per band: "+4.7 dB".
    pub texts: Vec<String>,
    /// Per band: "63 Hz".
    pub names: Vec<String>,
    /// Per band: "63", "1.25k" (under the bars).
    pub labels: Vec<String>,
    /// `curve(gains)`.
    pub curve: String,
    /// The preset's label; "Custom" for none.
    pub preset: String,
}

pub fn graph(eq: &Eq) -> Graph {
    let gains = eq.gains();
    let preset = eq
        .preset
        .as_deref()
        .and_then(|p| PRESETS.iter().find(|(id, _, _)| *id == p))
        .map_or("Custom", |(_, label, _)| *label);
    Graph {
        texts: gains.iter().map(|g| db_text(*g)).collect(),
        names: BAND_LABELS.iter().map(|s| s.to_string()).collect(),
        labels: SHORT_LABELS.iter().map(|s| s.to_string()).collect(),
        curve: curve(&gains),
        preset: preset.into(),
        gains,
    }
}

/// `state` with the current values under `config.mcuDsp`: dB per band and the preset.
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    let eq = load();
    let mut object = serde_json::Map::new();
    for (i, b) in eq.bands.iter().enumerate() {
        object.insert(format!("band{i}"), json!(gain_db(b.gain)));
    }
    object.insert(
        "preset".into(),
        json!(eq.preset.as_deref().unwrap_or("custom")),
    );
    if !out.is_object() {
        out = json!({});
    }
    if !out["config"].is_object() {
        out["config"] = json!({});
    }
    out["config"][CONFIG_KEY] = Value::Object(object);
    out
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    /// Saved; sending is off (no dsp-eq.enable).
    Preview,
    Applying,
    Applied,
    Failed(String),
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
static APPLY: Mutex<()> = Mutex::new(());
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn status() -> Status {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set_status(s: Status) {
    if let Ok(mut g) = STATUS.lock() {
        *g = s;
    }
}

/// What the page's title says after a change; nothing before one.
pub fn title_note() -> Option<String> {
    match status() {
        Status::Idle => None,
        Status::Preview => Some("preview, sending is off".into()),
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
        Some(5) => "the equalizer file is invalid".into(),
        Some(6) => "another sender was busy".into(),
        Some(8) => "sending is off".into(),
        Some(n) => format!("openp2000-dsp exit {n}"),
        None => "openp2000-dsp was stopped".into(),
    }
}

/// Runs the tool once and waits for it (bounded). Called on a helper thread.
fn run_tool(file: &Path, all: bool) -> Result<(), String> {
    run_with(&[
        "--send".into(),
        "--only".into(),
        if all { "all" } else { "gains" }.into(),
        "--file".into(),
        file.into(),
    ])
}

/// The same tool for another setting of the sound chip (`overall_volume`), one
/// at a time with the equalizer; `None` if `wanted` says no once it is its turn.
pub(super) fn run(args: [OsString; 3], wanted: impl Fn() -> bool) -> Option<Result<(), String>> {
    let _one_at_a_time = APPLY.lock();
    wanted().then(|| run_with(&args))
}

fn run_with(args: &[OsString]) -> Result<(), String> {
    let mut child = Command::new(tool())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start openp2000-dsp: {e}"))?;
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
                return Err("openp2000-dsp did not finish".into());
            }
            Err(e) => return Err(format!("openp2000-dsp: {e}")),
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
        println!("[ui] equalizer: openp2000-dsp: {}", err.replace('\n', " | "));
    }
    Err(exit_reason(status.code()))
}

pub(super) fn debounce() -> Duration {
    let ms = std::env::var("OPENP2000_DSP_DEBOUNCE_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEBOUNCE_MS);
    Duration::from_millis(ms)
}

/// Sends the saved file to the MCU on a helper thread, after a debounce (a
/// newer change replaces an older one that has not started); `done` is
/// called from that thread afterwards. Without the enable file nothing is
/// started: the page is in preview mode.
pub fn apply(done: impl Fn() + Send + 'static) {
    if !enabled() {
        println!("[ui] equalizer: saved, not sent (no {})", enable_file().display());
        set_status(Status::Preview);
        return;
    }
    set_status(Status::Applying);
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let file = var_file();
    let wait = debounce();
    let spawned = std::thread::Builder::new()
        .name("dsp-eq".into())
        .spawn(move || {
            std::thread::sleep(wait);
            if GENERATION.load(Ordering::SeqCst) != generation {
                return; // a newer change will send and report
            }
            let _one_at_a_time = APPLY.lock();
            if GENERATION.load(Ordering::SeqCst) != generation {
                return;
            }
            let all = load().needs_all();
            match run_tool(&file, all) {
                Ok(()) => {
                    println!("[ui] equalizer: sent {} to the MCU", file.display());
                    set_status(Status::Applied);
                }
                Err(why) => {
                    println!("[ui] equalizer: not sent: {why}");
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
    let mut eq = load();
    let before = eq.clone();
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
            if let Some(i) = key
                .strip_prefix("band")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|i| *i < BANDS)
                && let Some(db) = v.as_f64().filter(|d| d.is_finite())
            {
                eq.bands[i].gain = gain_index(db);
                let gains = eq.gains();
                eq.preset = Some(preset_of(&gains).unwrap_or("custom").to_string());
            } else if key == "preset"
                && let Some(id) = v.as_str()
            {
                if let Some(gains) = preset_gains(id) {
                    eq = Eq::from_gains(&gains, Some(id));
                } else if id == "custom" {
                    eq.preset = Some("custom".into());
                } else {
                    println!("[ui] equalizer: ignored preset {id:?}");
                }
            } else if key == "reset" && v.as_f64().is_some() {
                eq = Eq::flat();
            } else {
                println!("[ui] equalizer: ignored {key}={v}");
            }
        }
    }
    if eq != before {
        let path = var_file();
        match write_atomic(&path, &eq) {
            Ok(()) => {
                println!(
                    "[ui] equalizer: wrote {} (gains {:?})",
                    path.display(),
                    eq.gains()
                );
                apply(done);
            }
            Err(e) => {
                println!("[ui] equalizer: cannot write {}: {e}", path.display());
                set_status(Status::Failed(format!("cannot save: {e}")));
            }
        }
    }
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(s: &str) -> Vec<u8> {
        s.split(' ')
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn flat_frames_are_the_readme_bytes() {
        let [g, f, q] = frames(&Eq::flat());
        assert_eq!(
            g,
            bytes("fa 00 11 51 10 12 12 12 12 12 12 12 12 12 12 12 12 12 12 12 12 aa af")
        );
        assert_eq!(g.len(), 23);
        assert_eq!(
            f,
            bytes(
                "fa 00 11 70 20 00 1f 00 3f 00 50 00 a0 01 77 02 58 03 20 03 e8 04 e2 06 40 \
                 08 98 0c 4e 11 30 18 9c 1f 40 46 50 11 af"
            )
        );
        assert_eq!(f.len(), 39);
        let mut want = bytes("fa 00 11 71 20");
        want.extend(std::iter::repeat_n([0x00, 0x51], 16).flatten());
        want.extend([0xba, 0xaf]);
        assert_eq!(q, want);
    }

    #[test]
    fn a_63_hz_boost_is_the_readme_example() {
        let mut eq = Eq::flat();
        eq.bands[1].gain = gain_index(6.0);
        assert_eq!(eq.bands[1].gain, 27);
        assert_eq!(
            frames(&eq)[0],
            bytes("fa 00 11 51 10 12 1b 12 12 12 12 12 12 12 12 12 12 12 12 12 12 a3 af")
        );
    }

    #[test]
    fn every_frame_has_length_xor_and_end_marker() {
        for (id, _, _) in PRESETS {
            let eq = Eq::from_gains(&preset_gains(id).unwrap(), Some(id));
            for (f, payload) in frames(&eq).iter().zip([16usize, 32, 32]) {
                assert_eq!(f.len(), payload + 7);
                assert_eq!((f[0], f[1], f[2]), (0xFA, 0, 0x11));
                assert_eq!(usize::from(f[4]), payload);
                assert_eq!(f[f.len() - 2], f[..f.len() - 2].iter().fold(0, |a, b| a ^ b));
                assert_eq!(f[f.len() - 1], 0xAF);
            }
        }
    }

    #[test]
    fn gains_clamp_and_round_to_the_mcu_range() {
        assert_eq!(gain_index(0.0), 18);
        assert_eq!(gain_index(12.0), 36);
        assert_eq!(gain_index(-12.0), 0);
        assert_eq!(gain_index(99.0), 36);
        assert_eq!(gain_index(-99.0), 0);
        assert_eq!(gain_index(0.6667), 19);
        assert_eq!(gain_index(0.3), 18);
        assert_eq!(gain_index(1.34), 20);
        for i in 0..=MAX_GAIN {
            assert_eq!(gain_index(gain_db(i)), i);
        }
        assert!(Eq::from_gains(&[200; BANDS], None).gains() == [MAX_GAIN; BANDS]);
    }

    #[test]
    fn presets_stay_in_range_and_are_found_again() {
        assert_eq!(PRESETS[0].0, "flat");
        for (id, _, _) in PRESETS {
            let g = preset_gains(id).unwrap();
            assert!(g.iter().all(|v| *v <= MAX_GAIN));
            assert!(g.iter().all(|v| *v <= FLAT_GAIN + 7), "{id} stays under +4.7 dB");
            assert_eq!(preset_of(&g), Some(id));
        }
        assert_eq!(preset_gains("flat"), Some([18; 16]));
        assert_eq!(preset_gains("nope"), None);
        assert_eq!(
            preset_gains("bass").unwrap()[..6],
            [25, 25, 23, 21, 19, 18]
        );
    }

    #[test]
    fn the_file_round_trips_and_is_what_the_tool_reads() {
        let eq = Eq::from_gains(&preset_gains("bass").unwrap(), Some("bass"));
        let text = render(&eq);
        assert_eq!(parse(&text), Some(eq));
        assert!(text.contains("preset=bass\nEQ 31,81,25 63,81,25 80,81,23 "));
        assert!(text.ends_with(" 18000,81,18\n"));
        assert_eq!(text.lines().filter(|l| l.starts_with("EQ ")).count(), 1);
        assert_eq!(parse(&render(&Eq::from_gains(&[18; 16], None))).unwrap().preset, None);
    }

    #[test]
    fn invalid_files_are_refused_like_the_tool_does() {
        let good = render(&Eq::flat());
        let eq_line = good.lines().last().unwrap().to_string();
        let swap = |from: &str, to: &str| good.replace(from, to);
        for bad in [
            swap("63,81,18", "63,81,37"),
            swap("63,81,18", "63,81,-1"),
            swap("63,81,18", "63,0,18"),
            swap("63,81,18", "63,296,18"),
            swap("31,81,18", "30,81,18"),
            swap("18000,81,18", "18001,81,18"),
            swap("63,81,18", "063,81,18"),
            swap("31,81,18 63", "31,81,18  63"),
            good.replace('\n', "\r\n"),
            good.replace(&eq_line, &eq_line.replace(" 18000,81,18", "")),
            format!("{good}{eq_line}\n"),
            format!("{good}volume=3\n"),
            format!("preset=Bass!\n{good}"),
            format!("preset=a\npreset=b\n{good}"),
            good.trim_end().to_string(),
            "# nothing\n".to_string(),
            String::new(),
        ] {
            assert_eq!(parse(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_page_is_the_graph_with_a_preset_and_a_reset_page() {
        let page = page();
        let labels: Vec<_> = page.children().iter().map(|c| c.label.text).collect();
        assert_eq!(labels, ["Preset", "Reset to flat"]);
        assert_eq!(page.children()[PRESET_CHILD].path, "mcuDsp.preset");
        assert_eq!(page.children()[RESET_CHILD].path, "mcuDsp.reset");
        assert!(is_page(&page) && is_graph(&page) && page.children().iter().all(is_page));
        assert!(page.children().iter().all(|c| !is_graph(c)));
    }

    #[test]
    fn the_knob_moves_between_stops_and_adjusts_a_band() {
        let n = |index, adjusting| Nav { index, adjusting };
        // stops: Back, Preset, Reset, 16 bands; turning stops at either end
        assert_eq!(STOPS, 19);
        assert_eq!(stop(0), Stop::Back);
        assert_eq!(stop(1), Stop::Preset);
        assert_eq!(stop(2), Stop::Reset);
        assert_eq!(stop(3), Stop::Band(0));
        assert_eq!(stop(18), Stop::Band(15));
        for i in 0..STOPS {
            assert_eq!(stop_index(stop(i)), i);
        }
        assert_eq!(knob(n(0, false), Knob::Prev), (n(0, false), Step::Nothing));
        assert_eq!(knob(n(0, false), Knob::Next), (n(1, false), Step::Nothing));
        assert_eq!(knob(n(2, false), Knob::Down), (n(3, false), Step::Nothing));
        assert_eq!(knob(n(3, false), Knob::Up), (n(2, false), Step::Nothing));
        assert_eq!(knob(n(18, false), Knob::Next), (n(18, false), Step::Nothing));
        assert_eq!(knob(n(99, false), Knob::Next), (n(18, false), Step::Nothing));
        // push: Back leaves, Preset/Reset open their pages, a band starts adjusting
        assert_eq!(knob(n(0, false), Knob::Press).1, Step::Leave);
        assert_eq!(knob(n(1, false), Knob::Press), (n(1, false), Step::Open(PRESET_CHILD)));
        assert_eq!(knob(n(2, false), Knob::Press), (n(2, false), Step::Open(RESET_CHILD)));
        assert_eq!(knob(n(4, false), Knob::Press), (n(4, true), Step::Nothing));
        // adjusting: clockwise / up raise, anticlockwise / down lower, the focus stays
        assert_eq!(knob(n(4, true), Knob::Next), (n(4, true), Step::Gain(1, 1)));
        assert_eq!(knob(n(4, true), Knob::Up), (n(4, true), Step::Gain(1, 1)));
        assert_eq!(knob(n(4, true), Knob::Prev), (n(4, true), Step::Gain(1, -1)));
        assert_eq!(knob(n(4, true), Knob::Down), (n(4, true), Step::Gain(1, -1)));
        // push or Back ends adjusting, without leaving the page
        assert_eq!(knob(n(4, true), Knob::Press), (n(4, false), Step::Nothing));
        assert_eq!(knob(n(4, true), Knob::Back), (n(4, false), Step::Nothing));
        // Back elsewhere leaves; "adjusting" off a band is ignored
        assert_eq!(knob(n(4, false), Knob::Back), (n(4, false), Step::Leave));
        assert_eq!(knob(n(1, true), Knob::Next), (n(2, false), Step::Nothing));
    }

    #[test]
    fn steps_are_two_thirds_of_a_db_clamped_and_taken_back_exactly() {
        let flat = [FLAT_GAIN; BANDS];
        let Some(Change::Config(up)) = step_gain(&flat, 4, 1) else {
            panic!("a change");
        };
        assert_eq!(up, json!({"mcuDsp": {"band4": gain_db(19)}}));
        assert_eq!(gain_index(up["mcuDsp"]["band4"].as_f64().unwrap()), 19);
        let Some(Change::Config(down)) = step_gain(&flat, 0, -1) else {
            panic!("a change");
        };
        assert_eq!(gain_index(down["mcuDsp"]["band0"].as_f64().unwrap()), 17);
        let mut top = flat;
        top[2] = MAX_GAIN;
        assert_eq!(step_gain(&top, 2, 1), None, "+12 dB is the top");
        top[2] = 0;
        assert_eq!(step_gain(&top, 2, -1), None, "-12 dB is the bottom");
        assert_eq!(step_gain(&flat, 16, 1), None, "no band 16");
        assert_eq!(set_gain(&flat, 3, FLAT_GAIN.into()), None, "unchanged");
        let Some(Change::Config(far)) = set_gain(&flat, 3, 99) else {
            panic!("a change");
        };
        assert_eq!(gain_index(far["mcuDsp"]["band3"].as_f64().unwrap()), MAX_GAIN);
    }

    #[test]
    fn values_map_to_heights_and_back() {
        assert!((gain_y(MAX_GAIN) - MARGIN).abs() < 1e-9, "+12 dB at the top");
        assert!((gain_y(0) - (1.0 - MARGIN)).abs() < 1e-9, "-12 dB at the bottom");
        assert!((gain_y(FLAT_GAIN) - 0.5).abs() < 1e-9, "0 dB in the middle");
        for g in 0..=MAX_GAIN {
            assert_eq!(gain_at(gain_y(g)), g);
        }
        assert_eq!(gain_at(-1.0), MAX_GAIN);
        assert_eq!(gain_at(2.0), 0);
        assert_eq!(gain_at(f64::NAN), FLAT_GAIN);
        assert_eq!(db_text(FLAT_GAIN), "0 dB");
        assert_eq!(db_text(25), "+4.7 dB");
        assert_eq!(db_text(21), "+2 dB");
        assert_eq!(db_text(17), "-0.7 dB");
        assert_eq!(db_text(0), "-12 dB");
        assert_eq!(db_text(MAX_GAIN), "+12 dB");
        let bass = preset_gains("bass").unwrap();
        assert_eq!(band_text(&bass, 1), "+4.7 dB at 63 Hz");
        assert_eq!(band_text(&bass, 7), "0 dB at 1 kHz");
    }

    #[test]
    fn the_curve_passes_through_every_band_and_stays_in_its_box() {
        let bass = preset_gains("bass").unwrap();
        let c = curve(&bass);
        assert!(c.starts_with("M 50.0 "));
        assert_eq!(c.matches(" C ").count(), BANDS - 1);
        let numbers = |c: &str| -> Vec<f64> { c.split(' ').filter_map(|t| t.parse().ok()).collect() };
        let in_box = |nums: &[f64]| {
            nums.iter().enumerate().all(|(i, v)| {
                let max = if i % 2 == 0 { VIEW_W } else { VIEW_H };
                (0.0..=max).contains(v)
            })
        };
        let nums = numbers(&c);
        assert_eq!(nums.len(), 2 + 6 * (BANDS - 1));
        // every segment ends on its band's point
        for b in 1..BANDS {
            let (x, y) = (nums[2 + 6 * (b - 1) + 4], nums[2 + 6 * (b - 1) + 5]);
            assert!((x - (b as f64 + 0.5) * 100.0).abs() < 0.06);
            assert!((y - gain_y(bass[b]) * VIEW_H).abs() < 0.06);
        }
        assert!(in_box(&nums));
        // the extremes keep the line inside too
        let mut zig = [0; BANDS];
        for (i, g) in zig.iter_mut().enumerate() {
            *g = if i % 2 == 0 { 0 } else { MAX_GAIN };
        }
        assert!(in_box(&numbers(&curve(&zig))));
        // flat: a straight line on 0 dB
        let flat = numbers(&curve(&[FLAT_GAIN; BANDS]));
        assert!(flat.iter().skip(1).step_by(2).all(|y| *y == VIEW_H / 2.0));
    }

    #[test]
    fn the_graph_carries_the_values_and_the_preset_name() {
        let g = graph(&Eq::from_gains(&preset_gains("loudness").unwrap(), Some("loudness")));
        assert_eq!(g.preset, "Bass and treble");
        assert_eq!(g.texts.len(), BANDS);
        assert_eq!(g.texts[0], "+4 dB");
        assert_eq!(g.names[15], "18 kHz");
        assert_eq!(g.labels[8], "1.25k");
        assert_eq!(g.curve, curve(&g.gains));
        assert_eq!(graph(&Eq::from_gains(&[20; BANDS], Some("custom"))).preset, "Custom");
        assert_eq!(graph(&Eq::from_gains(&[20; BANDS], None)).preset, "Custom");
        assert_eq!(graph(&Eq::flat()).preset, "Flat");
    }

    #[test]
    fn the_equalizer_page_stays_in_the_p2000_tree_as_the_last_page_under_audio() {
        use crate::settings::profile::{Profile, apply_as};
        let mut raw = crate::settings::raw_schema();
        if let Kind::Route { children, .. } = &mut raw.kind
            && let Some(audio) = children.iter_mut().find(|c| c.route_key() == Some("audio"))
            && let Kind::Route { children, .. } = &mut audio.kind
        {
            children.push(page());
        }
        let tree = apply_as(
            raw,
            Profile {
                p2000: true,
                developer: false,
            },
        );
        let audio = tree
            .children()
            .iter()
            .find(|c| c.route_key() == Some("audio"))
            .unwrap();
        // The Equalizer is the last page (the Call quality page of r5 is gone).
        assert_eq!(audio.children().last(), Some(&page()));
    }

    /// Env, files and a fake tool: one test only (the process environment is shared).
    #[test]
    fn a_change_is_saved_previewed_then_sent_once_when_enabled() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("dsp-eq-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("openp2000-dsp");
        std::fs::write(
            &tool,
            "#!/bin/sh\necho \"$@\" >> \"$0.calls\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --file ] && f=$2; shift; done\ncp \"$f\" \"$0.seen\"\n",
        )
        .unwrap();
        let var = dir.join("state/var/dsp-eq.conf");
        let enable = dir.join("dsp-eq.enable");
        unsafe {
            std::env::set_var("OPENP2000_DSP_TOOL", &tool);
            std::env::set_var("OPENP2000_DSP_FILE", &var);
            std::env::set_var("OPENP2000_DSP_ENABLE", &enable);
            std::env::set_var("OPENP2000_DSP_DEBOUNCE_MS", "150");
        }
        assert!(!available(), "not executable yet");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(available() && !enabled());
        assert_eq!(load(), Eq::flat(), "no file: flat");

        // the band rows show dB from the file
        let shown = with_values(&json!({"config": {}}));
        assert_eq!(shown["config"]["mcuDsp"]["band0"], json!(0.0));
        assert_eq!(shown["config"]["mcuDsp"]["preset"], json!("flat"));

        // preview mode: saved, nothing started, the page says so
        let calls = dir.join("openp2000-dsp.calls");
        let rest = take(
            vec![Change::Config(json!({"mcuDsp": {"band1": 6.0}}))],
            || {},
        );
        assert!(rest.is_empty());
        assert_eq!(status(), Status::Preview);
        assert_eq!(title_note().as_deref(), Some("preview, sending is off"));
        std::thread::sleep(Duration::from_millis(400));
        assert!(!calls.exists(), "the tool is not run without the enable file");
        let eq = load();
        assert_eq!(eq.gains()[1], 27);
        assert_eq!(eq.preset.as_deref(), Some("custom"));
        assert!(!var.with_extension("conf.tmp").exists());

        // enabled: three quick knob steps send once, with gains only
        std::fs::write(&enable, "").unwrap();
        let other = Change::Act(livi_core_proto::message::Action::Quit);
        for db in [6.67, 7.33, 8.0] {
            let rest = take(
                vec![
                    Change::Config(json!({"mcuDsp": {"band1": db}})),
                    other.clone(),
                ],
                || {},
            );
            assert_eq!(rest, vec![other.clone()], "only the page's change is taken");
        }
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(status(), Status::Applied);
        assert_eq!(load().gains()[1], 30);
        let text = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(
            text.trim(),
            format!("--send --only gains --file {}", var.display()),
            "debounced to one send"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("openp2000-dsp.seen")).unwrap(),
            std::fs::read_to_string(&var).unwrap()
        );

        // a preset, then the reset
        take(
            vec![Change::Config(json!({"mcuDsp": {"preset": "bass"}}))],
            || {},
        );
        assert_eq!(load(), Eq::from_gains(&preset_gains("bass").unwrap(), Some("bass")));
        take(vec![Change::Config(json!({"mcuDsp": {"reset": 1}}))], || {});
        assert_eq!(load(), Eq::flat());
        assert!(wait_idle(Duration::from_secs(10)));
        // a band set back to a preset's value names the preset
        take(
            vec![Change::Config(json!({"mcuDsp": {"band1": 6.0}}))],
            || {},
        );
        take(
            vec![Change::Config(json!({"mcuDsp": {"band1": 0.0}}))],
            || {},
        );
        assert_eq!(load().preset.as_deref(), Some("flat"));
        assert!(wait_idle(Duration::from_secs(10)));

        // out-of-range input is clamped, unknown input is ignored
        take(
            vec![Change::Config(json!({"mcuDsp": {"band0": 99.0, "band99": 1.0, "preset": "x"}}))],
            || {},
        );
        assert_eq!(load().gains()[0], 36);
        let before = std::fs::read(&var).unwrap();
        take(
            vec![Change::Config(json!({"mcuDsp": {"band99": 1.0, "preset": "x", "band2": "loud"}}))],
            || {},
        );
        assert_eq!(std::fs::read(&var).unwrap(), before);
        assert!(wait_idle(Duration::from_secs(10)));

        // a failing tool is reported, the choice stays saved
        std::fs::write(&tool, "#!/bin/sh\nexit 8\n").unwrap();
        take(
            vec![Change::Config(json!({"mcuDsp": {"band5": 2.0}}))],
            || {},
        );
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(status(), Status::Failed("sending is off".into()));
        assert_eq!(load().gains()[5], 21);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
