// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Settings > Car > Telemetry: gauges beside CarPlay, on the driver's side, and
//! at the right of Home, in its picture's place (test build).
//!
//! The panel is offered only once the listener has said that the MCU can report
//! car data ({"signal":"mcu","car":255}, frame 16/41; `fitted`). Its values are
//! the listener's lines of car data (frame 16/40):
//!
//! ```text
//! {"signal":"car","rpm":1500,"pedal":40,"torque":100.0,"coolant":80,"oil":90,"battery":14.10,"fuel":47,"range":307,"outside":18.5}
//! ```
//!
//! With the ignition or the engine off the car goes on sending for a while: 0 rpm
//! and the last temperatures (seen on an E90 M3, 2026-12-27). So 0 rpm is "ENGINE
//! OFF", and all that belongs to the engine is `--` then. Power and torque are
//! never below 0: off the throttle the car reports the engine's drag.
//!
//! What a phone can use of it goes to core as well ([`Feed`]), which tells CarPlay
//! the range, the outside temperature and that the fuel is low.
//!
//! A value that is not in the last line, and every value once the lines stop
//! ([`STALE`]), is `--`. Only a modified MCU application sends these frames, the
//! second one only while asked (`relay::Asker`); any other MCU is never sent anything. With `OPENP2000_TELEMETRY_DEMO=1` and no
//! car data the values are made up, and the panel says so.
//!
//! When the car's flat tyre monitor (`relay.rs`) reports a flat tyre the heading
//! says so for as long as it lasts. Which wheel it is the monitor does not say.
//! The pressures of cars with a sensor in each wheel go to the phone only.
//!
//! Boost is on none of the car's messages, so its tile is an estimate from
//! engine speed, pedal and torque ([`boost`]), for a car whose driver chose a
//! kind of supercharger (Settings > Car), and in the outside temperature's place.
//! The scale of the engine's speed, and its red part, are the chosen engine's.
//!
//! The panel has a display layer of its own, OSD3 (`/dev/fb2`), so neither the
//! phone's video nor Slint's screen is drawn again for it. OSD3 lies above the
//! UI's layer, so it is up only while the UI itself draws nothing
//! (`page_is_blank`), or on Home with nothing over it, which keeps the panel's
//! room free (`home_is_clear`): the UI's thread hides it before anything else is drawn.
//!
//! The background is a finished picture and the digits come from a sheet
//! (`p2000-art/telemetry.py`). A thread at the lowest priority copies what
//! changed into the page that is not shown, `HZ` times a second at most, and
//! the driver swaps the pages at the next refresh.
//!
//! The phone's picture goes on below the panel, and [`see_through`] makes the
//! panel's dark pixels let it through as they are written: the display blends them.
//!
//! The two pages are in the display memory the kernel keeps apart (10 MiB),
//! behind the three pages of the UI's layer.

use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use livi_ui_model::settings::engines::Fuel;
use livi_ui_model::settings::telemetry::{Blower, Side, blower as fitted_blower, demo as made_up, engine as chosen_engine};

pub const W: usize = 384;
pub const H: usize = 480;
const HZ: u32 = 10;
/// A line about its cost in the log, every so many updates.
const LOG_EVERY: u32 = 30 * HZ;
/// Car data older than this is not shown: the MCU reports every 0.2 s.
const STALE: Duration = Duration::from_secs(1);
/// The same for the tyres, which come about once a second.
const TYRES_STALE: Duration = Duration::from_secs(4);

// ---------------------------------------------------------------- the values

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Values {
    rpm: Option<f32>,
    oil: Option<f32>,
    coolant: Option<f32>,
    power: Option<f32>,
    torque: Option<f32>,
    outside: Option<f32>,
    battery: Option<f32>,
    throttle: Option<f32>,
    fuel: Option<f32>,
    range: Option<f32>,
    /// Estimated; only with a compressor.
    boost: Option<f32>,
    /// The car says that its engine stands still.
    off: bool,
}

/// The values the MCU can report (16/40's "seen" bits), if the line says so.
pub fn fitted(line: &serde_json::Value) -> Option<u64> {
    (line["signal"] == "mcu").then(|| line["car"].as_u64().unwrap_or(0))
}

/// The car data in a listener line, if it is one.
pub fn signal(line: &serde_json::Value) -> Option<Values> {
    if line["signal"] != "car" {
        return None;
    }
    let value = |name: &str| line[name].as_f64().map(|v| v as f32);
    let off = value("rpm") == Some(0.0);
    let engine = |name: &str| value(name).filter(|_| !off);
    // (FF, "not known", comes as 207: an engine without the sensor)
    let warmth = |name: &str| engine(name).filter(|v| *v < 207.0);
    let rpm = engine("rpm");
    let torque = engine("torque").map(|torque| torque.max(0.0));
    Some(Values {
        rpm,
        oil: warmth("oil"),
        coolant: warmth("coolant"),
        power: rpm.zip(torque).map(|(rpm, torque)| power(rpm, torque)),
        torque,
        outside: value("outside"),
        battery: value("battery"),
        // The pedal byte's full scale is taken as 254; not checked on a car.
        throttle: engine("pedal").map(|v| (v / 2.54).min(100.0)),
        fuel: value("fuel"),
        range: value("range"),
        boost: None,
        off,
    })
}

/// The tank of an E90 with a six cylinder engine; an M3 has 63 l. Only for "low",
/// which LIVI says below 10 %.
const TANK: f64 = 61.0;

/// What of the car data goes to core, whenever it changes: range in m, fuel in %,
/// outside temperature in whole degrees.
#[derive(Default)]
pub struct Feed {
    sent: serde_json::Map<String, serde_json::Value>,
}

impl Feed {
    pub fn changed(&mut self, line: &serde_json::Value) -> Option<serde_json::Value> {
        use livi_core_proto::vss::paths as p;
        let value = |name: &str| line[name].as_f64();
        let now = [
            (p::Powertrain::Range, value("range").map(|km| (km.round() as i64 * 1000).into())),
            (p::Powertrain::FuelSystem::RelativeLevel, value("fuel").map(|l| ((l * 100.0 / TANK).round().min(100.0) as i64).into())),
            (p::Exterior::AirTemperature, value("outside").map(|c| (c.round() as i64).into())),
        ];
        let mut patch = serde_json::Map::new();
        for (path, value) in now {
            if let Some(value) = value
                && self.sent.get(path) != Some(&value)
            {
                self.sent.insert(path.into(), value.clone());
                patch.insert(path.into(), value);
            }
        }
        (!patch.is_empty()).then(|| patch.into())
    }

    /// The same for values that are core's signals already; null: not known (any more).
    pub fn offer(&mut self, values: serde_json::Map<String, serde_json::Value>) -> Option<serde_json::Value> {
        let news: serde_json::Map<_, _> =
            values.into_iter().filter(|(path, value)| self.sent.get(path).unwrap_or(&serde_json::Value::Null) != value).collect();
        self.sent.extend(news.clone());
        (!news.is_empty()).then(|| news.into())
    }

    /// Core has started again and knows none of it.
    pub fn forget(&mut self) {
        self.sent.clear();
    }
}

/// What the car's flat tyre monitor says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tyres {
    pub monitor: Option<u64>,
}

impl Tyres {
    fn flat(self) -> bool {
        self.monitor == Some(1)
    }
}

/// What the panel looks like, by the driver's choices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// The supercharger and its most, in psi: with the tile for boost.
    blower: Option<(Blower, u8)>,
    /// The chosen engine's redline, rpm, if one is known.
    red: Option<u16>,
    diesel: bool,
}

impl Look {
    fn chosen() -> Self {
        let engine = chosen_engine();
        Self { blower: fitted_blower(), red: engine.and_then(|e| e.red), diesel: engine.is_some_and(|e| e.fuel == Fuel::Diesel) }
    }

    /// The end of the scale, at least 300 rpm above the redline, and where its red part starts.
    fn scale(self) -> (f32, f32) {
        let unknown = if self.diesel { DIESEL_FULL } else { RPM_FULL };
        self.red.map_or((unknown, unknown), |red| (f32::from((red + 300).div_ceil(500) * 500), f32::from(red)))
    }
}

/// What a supercharger may give now, in psi, to the half. One that moves the
/// same air a turn (Harrop's TVS1740, about 6 psi on an M3's V8 by its owners)
/// gives nearly the same at any engine speed, but a bypass valve lets it in up
/// to about 3500 rpm; a centrifugal one gives the most at the redline and about
/// the square of the speed below. Both are bypassed at part throttle. The
/// figures between are assumptions, not measurements. A torque of 0 or less:
/// off the throttle, or a gear change.
fn boost((blower, most): (Blower, u8), red: f32, rpm: f32, throttle: f32, torque: f32) -> f32 {
    let part = |v: f32, from: f32, to: f32| ((v - from) / (to - from)).clamp(0.0, 1.0);
    let speed = match blower {
        _ if torque <= 0.0 => 0.0,
        Blower::None => 0.0,
        Blower::Flat => part(rpm, 1500.0, 3500.0),
        Blower::Rising => part(rpm, 0.0, red).powi(2),
    };
    (f32::from(most) * speed * part(throttle, 40.0, 90.0) * 2.0).round() / 2.0
}
/// The redline a centrifugal one is worked out with when no engine is chosen.
const USUAL_RED: f32 = 7000.0;

impl Values {
    fn with_boost(mut self, look: Look) -> Self {
        let red = look.red.map_or(USUAL_RED, f32::from);
        self.boost = look
            .blower
            .zip(self.rpm)
            .zip(self.throttle.zip(self.torque))
            .map(|((blower, rpm), (throttle, torque))| boost(blower, red, rpm, throttle, torque));
        self
    }
}

/// Metric horsepower.
fn power(rpm: f32, torque: f32) -> f32 {
    torque * rpm / 7024.0
}

/// What the car said last.
type Heard = Arc<Mutex<Option<(Instant, Values)>>>;
type HeardTyres = Arc<Mutex<Option<(Instant, Tyres)>>>;

fn shown_tyres(heard: &HeardTyres, now: Instant, demo_time: Option<f32>) -> Tyres {
    match (*heard.lock().unwrap_or_else(|e| e.into_inner()), demo_time) {
        (None, Some(_)) => Tyres { monitor: Some(0) },
        (Some((at, tyres)), _) if now.saturating_duration_since(at) < TYRES_STALE => tyres,
        _ => Tyres::default(),
    }
}

/// What to show: whether it is the car's, and the values.
fn shown(heard: &Heard, now: Instant, demo_time: Option<f32>) -> (bool, Values) {
    match *heard.lock().unwrap_or_else(|e| e.into_inner()) {
        None => demo_time.map_or((true, Values::default()), |t| (false, demo(t))),
        Some((at, v)) if now.saturating_duration_since(at) < STALE => (true, v),
        Some(_) => (true, Values::default()),
    }
}

/// Three pulls through the gears, then cruising, over again: made up.
fn demo(t: f32) -> Values {
    let phase = t % 18.0;
    let (rpm, throttle, torque) = if phase < 9.0 {
        let pull = (phase % 3.0) / 3.0;
        let bell = 1.0 - (pull - 0.35) * (pull - 0.35) * 1.6;
        (3400.0 + 4850.0 * pull, 88.0 + 12.0 * pull, 400.0 * bell)
    } else {
        let sway = (t * 0.9).sin();
        (2300.0 + 160.0 * sway, 16.0 + 5.0 * sway, 92.0 + 24.0 * sway)
    };
    Values {
        rpm: Some(rpm),
        oil: Some(97.0 + 4.0 * (t / 21.0).sin()),
        coolant: Some(88.0 + 2.5 * (t / 13.0).sin()),
        power: Some(power(rpm, torque)),
        torque: Some(torque),
        outside: Some(21.0 + 3.0 * (t / 17.0).sin()),
        battery: Some(14.1 + 0.2 * (t / 5.0).sin()),
        throttle: Some(throttle),
        fuel: Some(38.0),
        range: Some(352.0),
        boost: None,
        off: false,
    }
}

// --------------------------------------------------------------- the drawing

/// A row of the glyph sheet: "0123456789.-" in cells `cell` wide.
struct Size {
    top: usize,
    cell: usize,
    height: usize,
    digit: usize,
    point: usize,
}
const SIZES: [Size; 3] = [
    Size { top: 0, cell: 30, height: 44, digit: 30, point: 14 },
    Size { top: 44, cell: 20, height: 30, digit: 19, point: 10 },
    Size { top: 74, cell: 16, height: 24, digit: 15, point: 7 },
];
const SHEET: (u32, u32) = (360, 98);

/// (size, right edge, top) of each value, as in `p2000-art/telemetry.py`.
const TEXTS: [(usize, usize, usize); 10] = [
    (0, 318, 60),
    (1, 138, 184),
    (1, 322, 184),
    (1, 138, 248),
    (1, 322, 248),
    (1, 138, 312),
    (1, 322, 312),
    (1, 138, 376),
    (1, 322, 376),
    (2, 334, 418),
];
/// (left, top, width, height) of the bars: engine speed, throttle.
const BARS: [(usize, usize, usize, usize); 2] = [(26, 120, 332, 18), (26, 448, 332, 10)];
/// The heading: (left, top, width, height), and in its picture, from the top, demo, live, flat tyre,
/// engine off, no car data.
const NOTE: (usize, usize, usize, usize) = (140, 8, 232, 24);
const NOTES: usize = 5;
/// The tile that boost takes the place of: (left, top, width, height), and which text.
const SPARE: (usize, usize, usize, usize) = (12, 352, 176, 58);
const SPARE_TEXT: usize = 7;
const RPM_FULL: f32 = 9000.0;
const DIESEL_FULL: f32 = 5500.0;

const fn argb(r: u32, g: u32, b: u32) -> u32 {
    0xff00_0000 | r << 16 | g << 8 | b
}
const AMBER: u32 = argb(255, 154, 60);
const RED: u32 = argb(236, 58, 46);
const INK: [u32; 3] = [244, 240, 236];

/// Where the pixels go: a page of the layer, or memory in the tests.
trait Page {
    /// A run of pixels; `x + pixels.len()` is within the panel.
    fn put(&mut self, x: usize, y: usize, pixels: &[u32]);
}

/// A pixel of the pictures as the phone's picture shows through it. What is dark
/// in them is ground (up to 26) or a card (34); the rest is text, bars and signs,
/// which stay solid. The display blends these (not premultiplied): 70 % ground,
/// 79 % cards, and the grey of the labels lighter, for a light map behind it.
fn see_through(p: u32) -> u32 {
    let [r, g, b] = [16, 8, 0].map(|s| p >> s & 0xff);
    let most = r.max(g).max(b);
    let alpha = match most {
        ..=26 => 178,
        27..=34 => 178 + (most - 26) * 3,
        35..=109 => 202 + (most - 34) * 53 / 75,
        _ => 255,
    };
    let grey = most >= 90 && most - r.min(g).min(b) < 30;
    let [r, g, b] = [r, g, b].map(|c| if grey { (c * 7 / 5).min(244) } else { c });
    argb(r, g, b) & 0xff_ffff | alpha << 24
}

/// A page the phone's picture shows through.
struct Through<'a, P>(&'a mut P);
impl<P: Page> Page for Through<'_, P> {
    fn put(&mut self, x: usize, y: usize, pixels: &[u32]) {
        let mut row = [0u32; W];
        for (out, &p) in row.iter_mut().zip(pixels) {
            *out = see_through(p);
        }
        self.0.put(x, y, &row[..pixels.len()]);
    }
}

/// What a page shows now. The two pages differ by an update.
#[derive(Default)]
struct Drawn {
    whole: bool,
    look: Look,
    note: Option<usize>,
    texts: [String; TEXTS.len()],
    bars: [usize; BARS.len()],
}

struct Art {
    /// Without values: without the boost tile, and with it.
    backs: [Vec<u32>; 2],
    note: Vec<u32>,
    sheet: Vec<u8>,
}

impl Art {
    fn load() -> Option<Self> {
        let back = image::load_from_memory(include_bytes!("../p2000-art/telemetry-back.png")).ok()?.into_rgb8();
        let spare = image::load_from_memory(include_bytes!("../p2000-art/telemetry-boost.png")).ok()?.into_rgb8();
        let sheet = image::load_from_memory(include_bytes!("../p2000-art/telemetry-glyphs.png")).ok()?.into_luma8();
        let note = image::load_from_memory(include_bytes!("../p2000-art/telemetry-note.png")).ok()?.into_rgb8();
        let colours = |p: &image::RgbImage| p.pixels().map(|p| argb(p[0].into(), p[1].into(), p[2].into())).collect();
        let fits = back.dimensions() == (W as u32, H as u32)
            && spare.dimensions() == (SPARE.2 as u32, SPARE.3 as u32)
            && sheet.dimensions() == SHEET
            && note.dimensions() == (NOTE.2 as u32, (NOTES * NOTE.3) as u32);
        if !fits {
            return None;
        }
        let plain: Vec<u32> = colours(&back);
        let (mut boosted, tile): (_, Vec<u32>) = (plain.clone(), colours(&spare));
        for (y, row) in tile.chunks(SPARE.2).enumerate() {
            boosted[(SPARE.1 + y) * W + SPARE.0..][..SPARE.2].copy_from_slice(row);
        }
        Some(Self { backs: [plain, boosted], note: colours(&note), sheet: sheet.into_raw() })
    }

    /// Brings a page up to date; returns how many pixels were written. A change of
    /// `look` draws all of it.
    fn draw(&self, live: bool, look: Look, v: &Values, t: Tyres, was: &mut Drawn, page: &mut impl Page) -> usize {
        let mut count = 0;
        let boosted = look.blower.is_some();
        let (rpm_full, rpm_red) = look.scale();
        let back = &self.backs[usize::from(boosted)];
        if !was.whole || was.look != look {
            for y in 0..H {
                page.put(0, y, &back[y * W..(y + 1) * W]);
            }
            *was = Drawn { whole: true, look, ..Drawn::default() };
            count += W * H;
        }
        // One of the pictures below each other in `from`.
        let mut choose = |from: &[u32], (left, top, width, height): (usize, usize, usize, usize), new: usize, old: &mut Option<usize>| {
            if old.replace(new) != Some(new) {
                for y in 0..height {
                    page.put(left, top + y, &from[(new * height + y) * width..][..width]);
                }
                count += width * height;
            }
        };
        let note = match () {
            () if t.flat() => 2,
            () if !live => 0,
            () if v.off => 3,
            () if *v == Values::default() => 4,
            () => 1,
        };
        choose(&self.note, NOTE, note, &mut was.note);
        let text = |v: Option<f32>, f: fn(f32) -> String| v.map_or_else(|| "--".into(), f);
        let whole = |v: Option<f32>| text(v, |v| format!("{}", v.round() as i32));
        let tenths = |v: Option<f32>| text(v, |v| format!("{v:.1}"));
        let mut texts = [
            text(v.rpm, |v| format!("{}", (v / 10.0).round() as i32 * 10)),
            whole(v.oil),
            whole(v.coolant),
            whole(v.power),
            whole(v.torque),
            whole(v.fuel),
            whole(v.range),
            whole(v.outside),
            tenths(v.battery),
            whole(v.throttle),
        ];
        if boosted {
            texts[SPARE_TEXT] = tenths(v.boost);
        }
        for ((new, old), &(size, right, top)) in texts.into_iter().zip(&mut was.texts).zip(&TEXTS) {
            if new != *old {
                count += self.text(back, &SIZES[size], right, top, old, &new, page);
                *old = new;
            }
        }
        let parts = [v.rpm.unwrap_or(0.0) / rpm_full, v.throttle.unwrap_or(0.0) / 100.0];
        for (at, (part, old)) in parts.into_iter().zip(&mut was.bars).enumerate() {
            let (left, top, width, height) = BARS[at];
            let new = (part.clamp(0.0, 1.0) * width as f32) as usize;
            let (from, to) = (new.min(*old), new.max(*old));
            if from < to {
                let red = if at == 0 { (rpm_red / rpm_full * width as f32) as usize } else { width };
                let mut row = [0u32; W];
                for y in top..top + height {
                    for (x, out) in (from..to).zip(&mut row) {
                        *out = match x {
                            _ if x >= new => back[y * W + left + x],
                            _ if x >= red => RED,
                            _ => AMBER,
                        };
                    }
                    page.put(left + from, y, &row[..to - from]);
                }
                count += (to - from) * height;
            }
            *old = new;
        }
        count
    }

    /// The characters of `new` that differ from `old`, right-aligned.
    #[allow(clippy::too_many_arguments)]
    fn text(&self, back: &[u32], s: &Size, right: usize, top: usize, old: &str, new: &str, page: &mut impl Page) -> usize {
        // (from the right: a place is the same as long as the widths before it are)
        let places = |text: &str| {
            let mut x = right;
            text.bytes()
                .rev()
                .map(|c| {
                    x -= if c == b'.' { s.point } else { s.digit };
                    (x, c)
                })
                .collect::<Vec<_>>()
        };
        let (old, new) = (places(old), places(new));
        let mut count = 0;
        for at in 0..old.len().max(new.len()) {
            if old.get(at) == new.get(at) {
                continue;
            }
            // Cleared first where a character goes or its neighbours move.
            if let Some(&(x, c)) = old.get(at)
                && new.get(at).is_none_or(|n| n.0 != x)
            {
                count += self.cell(back, s, x, top, c, false, page);
            }
        }
        for at in 0..new.len() {
            if old.get(at) != new.get(at) {
                let (x, c) = new[at];
                count += self.cell(back, s, x, top, c, true, page);
            }
        }
        count
    }

    #[allow(clippy::too_many_arguments)]
    fn cell(&self, back: &[u32], s: &Size, x: usize, top: usize, c: u8, ink: bool, page: &mut impl Page) -> usize {
        let (index, width) = match c {
            b'.' => (10, s.point),
            b'-' => (11, s.digit),
            _ => (usize::from(c - b'0'), s.digit),
        };
        let mut row = [0u32; 32];
        for y in 0..s.height {
            let back = &back[(top + y) * W + x..][..width];
            let cover = &self.sheet[(s.top + y) * SHEET.0 as usize + index * s.cell..][..width];
            for ((out, &b), &a) in row.iter_mut().zip(back).zip(cover) {
                let a = if ink { u32::from(a) } else { 0 };
                let mix = |ink: u32, shift: u32| (ink * a + (b >> shift & 0xff) * (255 - a) + 127) / 255;
                *out = argb(mix(INK[0], 16), mix(INK[1], 8), mix(INK[2], 0));
            }
            page.put(x, top + y, &row[..width]);
        }
        width * s.height
    }
}

// ----------------------------------------------------------------- the layer

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    dir << 30 | (size as u32) << 16 | (b'O' as u32) << 8 | nr
}
const WAIT_VSYNC: u32 = ioc(0, 38, 0);
const SHOW: u32 = ioc(0, 43, 0);
const HIDE: u32 = ioc(0, 44, 0);
const INIT_DISPLAY: u32 = ioc(1, 39, 60);
const SET_BLEND: u32 = ioc(1, 41, 16);
const SET_ADDR: u32 = ioc(1, 44, 16);
const SET_REG: u32 = ioc(1, 47, 8);
const GET_REG: u32 = ioc(2, 48, 8);
const GET_LAYER_ID: u32 = ioc(2, 57, 4);
const OSD3: i32 = 2;
const LCDC: u32 = 0xe050_0000;
/// The part of its source OSD3 starts to read at; no ioctl sets it.
const OSD3_WIN_POINT: u32 = LCDC + 0x168;

struct Layer {
    file: std::fs::File,
    memory: *mut u32,
    /// Physical address of the first page.
    base: u32,
    /// `OPENP2000_TELEMETRY_RAW`: a file in place of the display, for a
    /// computer: the two pages, then the page to show, whether it is up and
    /// its left edge.
    raw: bool,
}
const RAW_BYTES: usize = 2 * W * H * 4 + 12;
// SAFETY: `memory` is a mapping this value owns; only the panel's thread writes to it.
unsafe impl Send for Layer {}
unsafe impl Sync for Layer {}

struct Mapped<'a>(&'a Layer, usize);
impl Page for Mapped<'_> {
    fn put(&mut self, x: usize, y: usize, pixels: &[u32]) {
        assert!(self.1 < 2 && y < H && x + pixels.len() <= W);
        // SAFETY: within the two pages mapped by `open`.
        unsafe {
            let to = self.0.memory.add((self.1 * H + y) * W + x);
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), to, pixels.len());
        }
    }
}

impl Layer {
    fn open_raw(path: &std::path::Path) -> std::io::Result<Self> {
        let file =
            std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path)?;
        file.set_len(RAW_BYTES as u64)?;
        // SAFETY: a new shared mapping of the file, which has this length.
        let memory = unsafe {
            let access = libc::PROT_READ | libc::PROT_WRITE;
            libc::mmap(std::ptr::null_mut(), RAW_BYTES, access, libc::MAP_SHARED, file.as_raw_fd(), 0)
        };
        if memory == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { file, memory: memory.cast(), base: 0, raw: true })
    }

    /// One of the three words behind the pages of a raw file.
    fn raw_word(&self, at: usize, value: u32) -> bool {
        // SAFETY: `at` is below 3, and the file has room for them.
        unsafe { self.memory.add(2 * W * H + at).write_volatile(value) };
        true
    }

    /// Opens OSD3 and hides it: a UI that was killed may have left it up.
    fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let bad = |what: String| std::io::Error::other(what);
        let file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        let fd = file.as_raw_fd();
        let call = |request: u32, arg: *mut libc::c_void| {
            // SAFETY: each request below comes with the argument its driver copies.
            if unsafe { libc::ioctl(fd, request as _, arg) } < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        };
        let mut layer = -1i32;
        call(GET_LAYER_ID, (&raw mut layer).cast())?;
        if layer != OSD3 {
            return Err(bad(format!("layer {layer} is not OSD3")));
        }
        call(HIDE, std::ptr::null_mut())?;
        let mut var = super::FbVar::default();
        let mut fix = super::FbFix::default();
        call(0x4600, (&raw mut var).cast())?;
        call(0x4602, (&raw mut fix).cast())?;
        let first = fix.line_length as usize * var.yres as usize * 3;
        let bytes = 2 * W * H * 4;
        if (var.xres, var.yres, var.bits_per_pixel) != (1280, H as u32, 32)
            || first % 4096 != 0
            || first + bytes > fix.smem_len as usize
        {
            return Err(bad(format!(
                "no room: {}x{} {} bpp, {} bytes",
                var.xres, var.yres, var.bits_per_pixel, fix.smem_len
            )));
        }
        // SAFETY: a new shared mapping of a range the driver has (checked above).
        let memory = unsafe {
            libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, first as _)
        };
        if memory == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        let layer = Self { file, memory: memory.cast(), base: fix.smem_start as u32 + first as u32, raw: false };
        layer.place(Side::Right)?;
        let registers: Vec<String> = [0x04, 0x60, 0x64, 0x98, 0x9c, 0xa0, 0xe4, 0xf4, 0x168, 0x178]
            .into_iter()
            .map(|at| {
                let mut reg = [LCDC + at, 0];
                match layer.call(GET_REG, reg.as_mut_ptr().cast()) {
                    Ok(()) => format!("{at:03x}={:08x}", reg[1]),
                    Err(_) => format!("{at:03x}=?"),
                }
            })
            .collect();
        println!("[telemetry] layer ready: {}", registers.join(" "));
        Ok(layer)
    }

    /// `arg`: what the driver copies for this request.
    fn call(&self, request: u32, arg: *mut libc::c_void) -> std::io::Result<()> {
        // SAFETY: only for the requests in `place` and `open`, each with its argument.
        if unsafe { libc::ioctl(self.file.as_raw_fd(), request as _, arg) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// At this edge of the screen. Only while the layer is hidden.
    fn place(&self, side: Side) -> std::io::Result<()> {
        let left = if side == Side::Left { 0 } else { 1280 - W as u32 };
        if self.raw {
            self.raw_word(2, left);
            return Ok(());
        }
        // struct ark_fb_init_display: x, y, …, win_width, win_height, …
        let mut init = [0u32; 15];
        init[0] = left;
        (init[4], init[5]) = (W as u32, H as u32);
        (init[11], init[12]) = (W as u32, H as u32);
        self.call(INIT_DISPLAY, init.as_mut_ptr().cast())?;
        // As the UI's layer has it: the pixels' own alpha.
        let mut blend = [1u32, 1, 0, 0xff];
        self.call(SET_BLEND, blend.as_mut_ptr().cast())?;
        let mut point = [OSD3_WIN_POINT, 0];
        self.call(SET_REG, point.as_mut_ptr().cast())
    }

    fn plain(&self, request: u32) -> bool {
        if self.raw {
            return request == WAIT_VSYNC || self.raw_word(1, u32::from(request == SHOW));
        }
        // SAFETY: requests without an argument.
        unsafe { libc::ioctl(self.file.as_raw_fd(), request as _, 0) >= 0 }
    }

    /// The page to read from the next refresh on.
    fn turn_to(&self, page: usize) -> bool {
        if self.raw {
            return self.raw_word(0, page as u32);
        }
        let mut addr = [self.base + (page * W * H * 4) as u32, 0, 0, 0];
        // SAFETY: struct ark_disp_addr, four words.
        unsafe { libc::ioctl(self.file.as_raw_fd(), SET_ADDR as _, addr.as_mut_ptr()) >= 0 }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.plain(HIDE);
        // SAFETY: the mapping made in `open`.
        unsafe { libc::munmap(self.memory.cast(), if self.raw { RAW_BYTES } else { 2 * W * H * 4 }) };
    }
}

// ---------------------------------------------------------------- the thread

#[derive(Default)]
struct Want {
    /// The UI leaves the screen to the phone, which has left this edge free.
    wanted: Option<Side>,
    /// The layer is on.
    up: bool,
}

struct Shared {
    want: Mutex<Want>,
    changed: Condvar,
    layer: Layer,
    heard: Heard,
    tyres: HeardTyres,
}

impl Shared {
    fn want(&self) -> MutexGuard<'_, Want> {
        self.want.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The UI's side of the panel.
#[derive(Default)]
pub struct Panel {
    shared: Option<Arc<Shared>>,
    failed: bool,
    heard: Heard,
    tyres: HeardTyres,
}

impl Panel {
    /// Car data from the listener; the panel's thread shows it at its next step.
    pub fn hear(&mut self, values: Values) {
        *self.heard.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), values));
    }

    /// The tyres, likewise.
    pub fn hear_tyres(&mut self, tyres: Tyres) {
        *self.tyres.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), tyres));
    }

    /// Where the panel shall be up, if it shall. Off, or no longer there, takes
    /// effect before this returns.
    pub fn follow(&mut self, at: Option<Side>) {
        if at.is_some() && self.shared.is_none() && !self.failed {
            match start(self.heard.clone(), self.tyres.clone()) {
                Ok(shared) => self.shared = Some(shared),
                Err(e) => {
                    println!("[telemetry] no panel: {e}");
                    self.failed = true;
                }
            }
        }
        let Some(shared) = &self.shared else {
            return;
        };
        let mut want = shared.want();
        if want.wanted != at {
            want.wanted = at;
            if want.up {
                shared.layer.plain(HIDE);
                want.up = false;
            }
            if at.is_some() {
                shared.changed.notify_one();
            }
        }
    }

    /// The panel is up, or about to be.
    pub fn wanted(&self) -> bool {
        self.shared.as_ref().is_some_and(|shared| shared.want().wanted.is_some())
    }

    /// There is a layer for the panel, as far as is known.
    pub fn usable(&self) -> bool {
        !self.failed
    }

    /// At the UI's start: takes down what a killed UI left up.
    pub fn clear(&mut self) {
        self.follow(Some(Side::Right));
        self.follow(None);
    }
}

fn start(heard: Heard, tyres: HeardTyres) -> std::io::Result<Arc<Shared>> {
    let path = std::env::var_os("OPENP2000_TELEMETRY_LAYER").map_or_else(|| PathBuf::from("/dev/fb2"), PathBuf::from);
    let layer = match std::env::var_os("OPENP2000_TELEMETRY_RAW") {
        Some(raw) => Layer::open_raw(raw.as_ref())?,
        None => Layer::open(&path)?,
    };
    let shared = Arc::new(Shared { want: Mutex::default(), changed: Condvar::new(), layer, heard, tyres });
    let ours = shared.clone();
    std::thread::Builder::new().name("telemetry".into()).spawn(move || run(&ours))?;
    Ok(shared)
}

/// (all, idle) of the processor's time so far.
fn processor() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let times: Vec<u64> = text.lines().next()?.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
    Some((times.iter().take(8).sum(), *times.get(3)?))
}

#[cfg(target_os = "linux")]
pub fn lowest_priority() {
    // SAFETY: plain system calls; Linux takes a thread's id here.
    unsafe {
        let thread = libc::syscall(libc::SYS_gettid);
        libc::setpriority(libc::PRIO_PROCESS as _, thread as _, 19);
    }
}
#[cfg(not(target_os = "linux"))]
pub fn lowest_priority() {}

fn run(shared: &Shared) {
    lowest_priority();
    let Some(art) = Art::load() else {
        println!("[telemetry] the pictures do not fit the panel");
        return;
    };
    let mut drawn = [Drawn::default(), Drawn::default()];
    let mut page = 0;
    let begun = Instant::now();
    let step = Duration::from_secs(1) / HZ;
    let mut due = Instant::now();
    let (mut updates, mut late, mut pixels) = (0u32, 0u32, 0usize);
    let (mut sum, mut worst) = (Duration::ZERO, Duration::ZERO);
    let mut time = processor();
    loop {
        {
            let mut want = shared.want();
            while want.wanted.is_none() {
                want = shared.changed.wait(want).unwrap_or_else(|e| e.into_inner());
                due = Instant::now();
                time = processor();
                (updates, late, pixels, sum, worst) = (0, 0, 0, Duration::ZERO, Duration::ZERO);
            }
        }
        let from = Instant::now();
        late += u32::from(from > due + step / 2);
        page ^= 1;
        let demo_time = made_up().then(|| begun.elapsed().as_secs_f32());
        let (live, values) = shown(&shared.heard, from, demo_time);
        let tyres = shown_tyres(&shared.tyres, from, demo_time);
        let look = Look::chosen();
        let values = values.with_boost(look);
        pixels += art.draw(live, look, &values, tyres, &mut drawn[page], &mut Through(&mut Mapped(&shared.layer, page)));
        let took = from.elapsed();
        if !shared.layer.turn_to(page) {
            println!("[telemetry] the driver refused a page: {}", std::io::Error::last_os_error());
            return;
        }
        let up = shared.want().up;
        if !up {
            // The layer's first page is in place before it goes up.
            shared.layer.plain(WAIT_VSYNC);
            let mut want = shared.want();
            if let Some(side) = want.wanted {
                match shared.layer.place(side).map(|()| shared.layer.turn_to(page)) {
                    Ok(true) => want.up = shared.layer.plain(SHOW),
                    _ => println!("[telemetry] cannot place the panel: {}", std::io::Error::last_os_error()),
                }
            }
        }
        updates += 1;
        sum += took;
        worst = worst.max(took);
        if updates == LOG_EVERY {
            let now = processor();
            let idle = match (time, now) {
                (Some(a), Some(b)) if b.0 > a.0 => format!("{}%", 100 * b.1.saturating_sub(a.1) / (b.0 - a.0)),
                _ => "?".into(),
            };
            println!(
                "[telemetry] {updates} updates: {} us each, {} us the longest, {} pixels each, {late} late; processor idle {idle}",
                sum.as_micros() / u128::from(updates),
                worst.as_micros(),
                pixels / updates as usize,
            );
            time = now;
            (updates, late, pixels, sum, worst) = (0, 0, 0, Duration::ZERO, Duration::ZERO);
        }
        // Behind: the next one is a whole step away, nothing is caught up.
        // At least 50 ms, so the refresh has turned the page before it is
        // drawn on again.
        due = (due + step).max(Instant::now() + step / 2);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory(Vec<u32>);
    impl Page for Memory {
        fn put(&mut self, x: usize, y: usize, pixels: &[u32]) {
            assert!(y < H && x + pixels.len() <= W);
            self.0[y * W + x..][..pixels.len()].copy_from_slice(pixels);
        }
    }

    /// Updating a page gives the same pixels as drawing it from nothing, at a
    /// tenth of the cost; nothing is black (the layer's key) or see-through.
    #[test]
    fn an_update_is_the_whole_picture() {
        let art = Art::load().expect("the pictures");
        let (mut page, mut drawn) = (Memory(vec![0; W * H]), Drawn::default());
        let (mut total, mut most) = (0, 0);
        for step in 0..600 {
            let v = demo(step as f32 * 0.2);
            let count = art.draw(step >= 300, Look::default(), &v, Tyres::default(), &mut drawn, &mut page);
            if step == 0 {
                assert!(count >= W * H);
            } else {
                total += count;
                most = most.max(count);
            }
            let mut fresh = Memory(vec![0; W * H]);
            art.draw(step >= 300, Look::default(), &v, Tyres::default(), &mut Drawn::default(), &mut fresh);
            assert!(page.0 == fresh.0, "step {step}");
            assert!(page.0.iter().all(|p| p >> 24 == 0xff && p & 0xff_ffff >= 0x04_0404));
            if step == 12
                && let Some(path) = std::env::var_os("TELEMETRY_PICTURE")
            {
                let rgb = page.0.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
                image::RgbImage::from_raw(W as u32, H as u32, rgb).unwrap().save(path).unwrap();
            }
        }
        println!("pixels an update: {} on average, {most} at most", total / 599);
        assert!(most < W * H / 6, "{most}");
    }

    /// The phone's picture shows through, but not through text; an update is the
    /// whole picture there as well, with and without the boost tile, and no
    /// pixel is the layer's key. The heading says a flat tyre.
    #[test]
    fn the_phones_picture_shows_through() {
        let art = Art::load().expect("the pictures");
        let (mut page, mut drawn) = (Memory(vec![0; W * H]), Drawn::default());
        for (most, red) in [(None, None), (Some((Blower::Flat, 6)), Some(8300)), (None, Some(5000)), (Some((Blower::Rising, 9)), Some(6800))] {
            let look = Look { blower: most, red, ..Look::default() };
            for step in 0..60 {
                let v = if step % 20 == 19 { Values::default() } else { demo(step as f32 * 0.7) }.with_boost(look);
                let t = Tyres { monitor: [None, Some(0), Some(1), Some(3), Some(9)][step % 5] };
                art.draw(true, look, &v, t, &mut drawn, &mut Through(&mut page));
                let mut fresh = Memory(vec![0; W * H]);
                art.draw(true, look, &v, t, &mut Drawn::default(), &mut Through(&mut fresh));
                assert!(page.0 == fresh.0, "{most:?} {step}");
                assert_eq!(page.0[(NOTE.1 + 3) * W + NOTE.0 + 200] == argb(200, 38, 30), t.flat());
                assert!(page.0.iter().all(|p| p >> 24 > 0 && p & 0xff_ffff >= 0x04_0404));
                if step == 43
                    && let Some(dir) = std::env::var_os("TELEMETRY_THROUGH")
                {
                    let rgba = page.0.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
                    let name = std::path::Path::new(&dir).join(format!("glass-{}.png", most.map_or(0, |m| m.1)));
                    image::RgbaImage::from_raw(W as u32, H as u32, rgba).unwrap().save(name).unwrap();
                }
            }
            let blended = page.0.iter().filter(|p| **p >> 24 < 255).count() * 100 / page.0.len();
            assert!(blended > 50 && page.0.iter().any(|p| p >> 24 == 255), "{blended} %");
        }
    }

    #[test]
    fn boost_is_estimated() {
        let flat = |rpm, throttle, torque| boost((Blower::Flat, 6), 8300.0, rpm, throttle, torque);
        assert_eq!((flat(6000.0, 100.0, 400.0), flat(8300.0, 95.0, 380.0)), (6.0, 6.0), "the same at any speed");
        assert_eq!((flat(2500.0, 100.0, 300.0), flat(1000.0, 100.0, 200.0)), (3.0, 0.0), "the bypass valve");
        assert_eq!((flat(6000.0, 65.0, 300.0), flat(3000.0, 20.0, 90.0)), (3.0, 0.0), "part throttle");
        assert_eq!(flat(6000.0, 100.0, 0.0), 0.0, "a gear change");
        let rising = |rpm| boost((Blower::Rising, 8), 8300.0, rpm, 100.0, 400.0);
        assert_eq!([3000.0, 4000.0, 6000.0, 8300.0, 8500.0].map(rising), [1.0, 2.0, 4.0, 8.0, 8.0], "with the square of the speed");
        let v = Values { rpm: Some(6000.0), throttle: Some(100.0), torque: Some(400.0), ..Values::default() };
        let look = Look { blower: Some((Blower::Flat, 6)), red: Some(8300), ..Look::default() };
        assert_eq!((v.with_boost(look).boost, v.with_boost(Look::default()).boost), (Some(6.0), None));
        assert_eq!(Values { torque: None, ..v }.with_boost(look).boost, None, "not known");
    }

    #[test]
    fn the_scale_is_the_engines() {
        let scale = |red| Look { red, ..Look::default() }.scale();
        assert_eq!([None, Some(8300), Some(5000), Some(5200), Some(8250)].map(scale), [(9000.0, 9000.0), (9000.0, 8300.0), (5500.0, 5000.0), (5500.0, 5200.0), (9000.0, 8250.0)]);
        assert_eq!(Look { diesel: true, ..Look::default() }.scale(), (5500.0, 5500.0));
        // red from the redline on, and none without an engine
        let art = Art::load().expect("the pictures");
        for (red, rpm, some) in [(None, 9000.0, false), (Some(5000), 4900.0, false), (Some(5000), 5400.0, true), (Some(8300), 8600.0, true)] {
            let mut page = Memory(vec![0; W * H]);
            let v = Values { rpm: Some(rpm), ..Values::default() };
            art.draw(true, Look { red, ..Look::default() }, &v, Tyres::default(), &mut Drawn::default(), &mut page);
            assert_eq!(page.0.contains(&RED), some, "{red:?} {rpm}");
        }
    }

    #[test]
    fn the_tyres_grow_old() {
        let t = Tyres { monitor: Some(1) };
        assert!(t.flat() && !Tyres::default().flat());
        let mut panel = Panel::default();
        panel.hear_tyres(t);
        let now = Instant::now();
        assert_eq!((shown_tyres(&panel.tyres, now, Some(1.0)), shown_tyres(&panel.tyres, now + TYRES_STALE, Some(1.0))), (t, Tyres::default()));
    }

    /// Any change of width, digits and point.
    #[test]
    fn numbers_of_any_length_follow_each_other() {
        let art = Art::load().expect("the pictures");
        let (mut page, mut drawn) = (Memory(vec![0; W * H]), Drawn::default());
        for rpm in [Some(0.0), Some(9990.0), None, Some(40.0), Some(850.0), Some(1000.0), Some(990.0), Some(12000.0)] {
            for battery in [Some(9.9), Some(14.1), None, Some(0.0), Some(111.1)] {
                let torque = rpm.zip(battery).map(|(r, b)| b * 10.0 - r / 10.0);
                let v = Values { rpm, battery, torque, throttle: rpm.map(|r| r / 90.0), ..Values::default() };
                art.draw(true, Look::default(), &v, Tyres::default(), &mut drawn, &mut page);
                let mut fresh = Memory(vec![0; W * H]);
                art.draw(true, Look::default(), &v, Tyres::default(), &mut Drawn::default(), &mut fresh);
                assert!(page.0 == fresh.0, "{rpm:?} {battery:?}");
            }
        }
    }

    #[test]
    fn the_listeners_line() {
        let line = |text: &str| signal(&serde_json::from_str(text).unwrap());
        let v = line(r#"{"signal":"car","rpm":1500,"pedal":127,"torque":-60.5,"coolant":-13,"battery":14.10}"#).unwrap();
        assert_eq!((v.rpm, v.torque, v.coolant, v.battery), (Some(1500.0), Some(0.0), Some(-13.0), Some(14.1)), "drag is not shown");
        assert_eq!((v.throttle, v.oil, v.outside), (Some(50.0), None, None));
        assert_eq!((v.power, v.off), (Some(0.0), false));
        let pull = line(r#"{"signal":"car","rpm":7024,"torque":400,"fuel":47,"range":307}"#).unwrap();
        assert_eq!((pull.power, pull.torque, pull.fuel, pull.range), (Some(400.0), Some(400.0), Some(47.0), Some(307.0)));
        assert_eq!(line(r#"{"signal":"car"}"#), Some(Values::default()));
        assert_eq!(line(r#"{"signal":"car","rpm":900}"#).unwrap().power, None, "no torque, no power");
        // the last report of the drive of 2026-12-27, engine off
        let off = line(r#"{"signal":"car","rpm":0,"pedal":0,"torque":-85.0,"coolant":81,"oil":89,"battery":12.65,"fuel":47,"range":307,"outside":26.0}"#).unwrap();
        let rest = Values { battery: Some(12.65), fuel: Some(47.0), range: Some(307.0), outside: Some(26.0), off: true, ..Values::default() };
        assert_eq!(off, rest, "only what is not the engine's");
        assert_eq!(line(r#"{"signal":"car","rpm":900,"coolant":81,"oil":207}"#).map(|v| (v.oil, v.coolant)), Some((None, Some(81.0))), "no such sensor");
        let slow = line(r#"{"signal":"car","rpm":238,"torque":-80}"#).unwrap();
        assert_eq!((slow.torque, slow.off), (Some(0.0), false), "running down");
        assert!(!line(r#"{"signal":"car","torque":-60}"#).unwrap().off, "speed not known");
        assert_eq!(line(r#"{"signal":"reverse","on":true}"#), None);
        assert_eq!(line(r#"{"signal":"mcu","car":255}"#), None);
        let able = |text: &str| fitted(&serde_json::from_str(text).unwrap());
        assert_eq!((able(r#"{"signal":"mcu","car":255}"#), able(r#"{"signal":"mcu"}"#), able(r#"{"signal":"car"}"#)), (Some(255), Some(0), None));
        assert_eq!(line(r#"{"key":"Right"}"#), None);
    }

    #[test]
    fn the_phone_hears_of_changes_only() {
        let mut feed = Feed::default();
        let mut line = |text: &str| feed.changed(&serde_json::from_str(text).unwrap());
        assert_eq!(line(r#"{"signal":"car","rpm":900}"#), None);
        assert_eq!(
            line(r#"{"signal":"car","fuel":47,"range":307,"outside":-2.5}"#),
            Some(serde_json::json!({"Vehicle.Powertrain.Range": 307000, "Vehicle.Powertrain.FuelSystem.RelativeLevel": 77, "Vehicle.Exterior.AirTemperature": -3}))
        );
        assert_eq!(line(r#"{"signal":"car","fuel":47,"range":307,"outside":-2.6}"#), None);
        assert_eq!(line(r#"{"signal":"car","rpm":900}"#), None, "missing for a while");
        assert_eq!(line(r#"{"signal":"car","fuel":6,"range":307}"#), Some(serde_json::json!({"Vehicle.Powertrain.FuelSystem.RelativeLevel": 10})));
        for (path, value) in serde_json::json!({"Vehicle.Powertrain.Range": 307000, "Vehicle.Powertrain.FuelSystem.RelativeLevel": 77, "Vehicle.Exterior.AirTemperature": -3}).as_object().unwrap() {
            assert!(livi_core_proto::vss::check(path, value).is_ok(), "{path}");
        }
        feed.forget();
        assert!(feed.changed(&serde_json::json!({"fuel": 6})).is_some());
        let mut offer = |v: serde_json::Value| feed.offer(v.as_object().unwrap().clone());
        assert_eq!(offer(serde_json::json!({"a": null, "b": true})), Some(serde_json::json!({"b": true})), "what was never known is not news");
        assert_eq!(offer(serde_json::json!({"a": null, "b": true})), None);
        assert_eq!(offer(serde_json::json!({"b": null})), Some(serde_json::json!({"b": null})));
    }

    /// The five headings differ, and only on the page they belong to.
    #[test]
    fn the_heading_says_what_is_known() {
        let art = Art::load().expect("the pictures");
        let heading = |live, v: Values, t: Tyres| {
            let mut drawn = Drawn::default();
            art.draw(live, Look::default(), &v, t, &mut drawn, &mut Memory(vec![0; W * H]));
            drawn.note
        };
        let (none, flat) = (Tyres::default(), Tyres { monitor: Some(1) });
        let off = Values { off: true, fuel: Some(47.0), ..Values::default() };
        assert_eq!(heading(false, demo(1.0), none), Some(0));
        assert_eq!(heading(true, demo(1.0), none), Some(1));
        assert_eq!((heading(true, off, none), heading(true, off, flat)), (Some(3), Some(2)));
        assert_eq!(heading(true, Values::default(), none), Some(4));
    }

    /// Made-up values only until the car's first; never again after it.
    #[test]
    fn never_made_up_once_the_car_spoke() {
        let mut panel = Panel::default();
        let now = Instant::now();
        assert_eq!(shown(&panel.heard, now, Some(3.0)), (false, demo(3.0)));
        assert_eq!(shown(&panel.heard, now, None), (true, Values::default()), "nor before, on a car");
        let v = Values { rpm: Some(900.0), ..Values::default() };
        panel.hear(v);
        let now = Instant::now();
        assert_eq!(shown(&panel.heard, now, Some(3.0)), (true, v));
        assert_eq!(shown(&panel.heard, now + STALE, Some(3.0)), (true, Values::default()));
    }

    #[test]
    fn the_drivers_numbers() {
        // ark_lcdc_common.h: _IOW('O', 39, 60 bytes), _IOW('O', 41, 16), _IOW('O', 44, 16)
        assert_eq!((INIT_DISPLAY, SET_BLEND, SET_ADDR), (0x403c_4f27, 0x4010_4f29, 0x4010_4f2c));
        assert_eq!((SHOW, HIDE, WAIT_VSYNC, GET_LAYER_ID), (0x4f2b, 0x4f2c, 0x4f26, 0x8004_4f39));
    }

    /// The panel comes up at the edge it is given, goes down before it moves,
    /// and a file stands in for the display.
    #[test]
    fn the_panel_changes_sides() {
        let path = std::env::temp_dir().join(format!("telemetry-raw-{}", std::process::id()));
        let shared = Arc::new(Shared {
            want: Mutex::default(),
            changed: Condvar::new(),
            layer: Layer::open_raw(&path).unwrap(),
            heard: Heard::default(),
            tyres: HeardTyres::default(),
        });
        let words = || {
            let b = std::fs::read(&path).unwrap();
            [1, 2].map(|i| u32::from_ne_bytes(b[2 * W * H * 4 + i * 4..][..4].try_into().unwrap()))
        };
        let ours = shared.clone();
        std::thread::spawn(move || run(&ours));
        let mut panel = Panel { shared: Some(shared.clone()), ..Panel::default() };
        for (side, left) in [(Side::Right, 896), (Side::Left, 0), (Side::Right, 896)] {
            panel.follow(Some(side));
            let until = Instant::now() + Duration::from_secs(5);
            while words() != [1, left] {
                assert!(Instant::now() < until, "{side:?}: {:?}", words());
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        panel.follow(None);
        assert_eq!(words()[0], 0, "down before this returns");
        let _ = std::fs::remove_file(&path);
    }

    /// Without the layer there is no panel, and it is not tried again.
    #[test]
    fn no_layer_no_panel() {
        assert!(Layer::open(std::path::Path::new("/dev/null")).is_err());
        let mut panel = Panel { failed: true, ..Panel::default() };
        panel.follow(Some(Side::Left));
        assert!(panel.shared.is_none());
    }
}
