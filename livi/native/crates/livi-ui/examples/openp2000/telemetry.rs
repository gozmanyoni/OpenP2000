// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Settings > Car > Telemetry: gauges beside CarPlay, on the driver's side, and
//! at the right of Home, in its picture's place (test build).
//!
//! The panel is offered only once the MCU has said that it passes on the car's
//! messages, and this build knows what they mean (`cardata.rs`). Its values are the
//! decoder's [`Readings`].
//!
//! Three pages: Engine (coolant, oil, battery), Performance (load) and Trip (range,
//! fuel, outside); with the drive recorder on a fourth, Timers (`timers.rs`). A button of the steering wheel, chosen in Settings > Car > Wheel
//! buttons, goes to the next or the one before ([`Panel::turn`]); nothing changes them by itself. The engine's speed is on none: the car's own dial has it. It is
//! what power and boost are worked out from.
//!
//! With the ignition or the engine off the car goes on sending for a while: 0 rpm
//! and the last temperatures (seen on an E90 M3, 2026-12-27). So 0 rpm is "Engine
//! off", and all that belongs to the engine is `--` then. Power and torque are
//! never below 0: off the throttle the car reports the engine's drag.
//!
//! What a phone can use of it goes to core as well ([`Feed`]), which tells CarPlay
//! the range, the outside temperature and that the fuel is low.
//!
//! A value that has grown old, by its own measure, is `--`. An MCU that has not
//! said so is never sent anything. With `OPENP2000_TELEMETRY_DEMO=1` and no car
//! data the values are made up, and the panel says so.
//!
//! When the car's flat tyre monitor reports a flat tyre the heading of every page
//! says so, with a sign, for as long as it lasts. Which wheel it is the monitor does not say.
//! The pressures of cars with a sensor in each wheel go to the phone only.
//!
//! Boost is on none of the car's messages, so it is an estimate from engine speed,
//! pedal and torque ([`boost`]), for a car whose driver chose a kind of supercharger
//! (Settings > Car). Performance leads with it then, and with power for any other.
//!
//! Where the screen has no room for the panel beside the phone, the same values are a page of
//! the UI ([`sheet`], ui/gauges.slint) and none of what follows is used.
//!
//! The panel has a display layer of its own, OSD3 (`/dev/fb2`), so neither the
//! phone's video nor Slint's screen is drawn again for it. OSD3 lies above the
//! UI's layer, so it is up only while the UI itself draws nothing
//! (`page_is_blank`), or on Home with nothing over it, which keeps the panel's
//! room free (`home_is_clear`): the UI's thread hides it before anything else is drawn.
//!
//! A page is a finished picture (`p2000-art/telemetry.py`) of which only what is not
//! plain glass is kept ([`Still`]); the digits come from a sheet. Nothing is decoded,
//! scaled or blended after the start: a thread at the lowest priority copies the digits
//! and the bar's segments that changed into the buffer that is not shown, `HZ` times a
//! second at most, and the driver swaps the buffers at the next refresh. If nothing
//! changed there is no swap. The display lets the phone's picture through the glass.
//!
//! The first time the panel is wanted its pictures may not be read yet: the CPU is
//! busy with the phone's start then, and the lowest priority gets next to nothing of
//! it. So the UI's thread puts plain glass up at once ([`Panel::follow`]), and the
//! panel's thread runs at normal priority from there until its page is up. It
//! needs the first page's pictures for that; the other pages' are read afterwards.
//!
//! The two buffers are in the display memory the kernel keeps apart (10 MiB),
//! behind the three pages of the UI's layer.

use std::cell::OnceCell;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::cardata::{Readings, at};
use super::timers::{Board, Stage, tenths as shown_tenths};
use livi_ui_model::settings::drives::recording;
use livi_ui_model::settings::telemetry::{Blower, Side, blower as fitted_blower, demo as made_up, engine as chosen_engine};

pub const W: usize = 384;
pub const H: usize = 480;
const HZ: u32 = 10;
/// A line about its cost in the log, every so many updates.
const LOG_EVERY: u32 = 30 * HZ;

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
    /// The car says that a tyre is flat. Which one it does not say.
    flat: bool,
    board: Board,
}

impl Values {
    /// What there is to show of the car's.
    fn of(car: &Readings, now: Instant) -> Self {
        let off = at(car.rpm, now) == Some(0.0);
        let engine = |value| at(value, now).filter(|_| !off);
        let rpm = engine(car.rpm);
        let torque = engine(car.torque).map(|torque| torque.max(0.0));
        Self {
            rpm,
            oil: engine(car.oil),
            coolant: engine(car.coolant),
            power: rpm.zip(torque).map(|(rpm, torque)| power(rpm, torque)),
            torque,
            outside: at(car.outside, now),
            battery: at(car.battery, now),
            throttle: engine(car.throttle),
            fuel: at(car.fuel, now),
            range: at(car.range, now),
            boost: None,
            off,
            flat: at(car.flat, now) == Some(true),
            board: Board::default(),
        }
    }
}

/// What of the car data goes to core, whenever it changes: range in m, fuel in %,
/// outside temperature in whole degrees.
#[derive(Default)]
pub struct Feed {
    sent: serde_json::Map<String, serde_json::Value>,
}

impl Feed {
    /// `tank`: how much fuel it holds, in l.
    pub fn changed(&mut self, car: &Readings, tank: f32, now: Instant) -> Option<serde_json::Value> {
        use livi_core_proto::vss::paths as p;
        let now = [
            (p::Powertrain::Range, at(car.range, now).map(|km| (km.round() as i64 * 1000).into())),
            (p::Powertrain::FuelSystem::RelativeLevel, at(car.fuel, now).map(|l| ((l * 100.0 / tank).round().min(100.0) as i64).into())),
            (p::Exterior::AirTemperature, at(car.outside, now).map(|c| (c.round() as i64).into())),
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

/// The pages, in the order the button goes through them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum View {
    #[default]
    Engine,
    Performance,
    Trip,
    /// The drive recorder's, while it records.
    Timers,
}
const VIEWS: [View; 4] = [View::Engine, View::Performance, View::Trip, View::Timers];

impl View {
    /// One on, or back, of the pages there are.
    fn turned(self, on: bool, four: bool) -> Self {
        let count = if four { 4 } else { 3 };
        let at = VIEWS.iter().position(|v| *v == self).unwrap_or(0).min(count - 1);
        VIEWS[(at + if on { 1 } else { count - 1 }) % count]
    }
}

/// What the panel looks like: the page, the driver's choices and the edge it is at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    view: View,
    side: Side,
    /// The supercharger and its most, in psi: Performance leads with boost.
    blower: Option<(Blower, u8)>,
    /// The chosen engine's redline, rpm, if one is known.
    red: Option<u16>,
    /// The drive recorder records: a red dot, a fourth page and a mark for it.
    four: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { view: View::Engine, side: Side::Right, blower: None, red: None, four: false }
    }
}

impl Look {
    fn chosen(view: View, side: Side) -> Self {
        let four = recording();
        // (switched off while its page was up)
        let view = if view == View::Timers && !four { View::Engine } else { view };
        Self { view, side, blower: fitted_blower(), red: chosen_engine().and_then(|e| e.red), four }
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

/// What the car said last, and the drive recorder of it.
type Heard = Arc<Mutex<Option<(Readings, Board)>>>;

/// What to show: whether it is the car's, and the values.
fn shown(heard: &Mutex<Option<(Readings, Board)>>, now: Instant, demo_time: Option<f32>) -> (bool, Values) {
    match (*heard.lock().unwrap_or_else(|e| e.into_inner()), demo_time) {
        (None, Some(t)) => (false, demo(t)),
        (car, _) => (true, car.map_or_else(Values::default, |(car, board)| Values { board, ..Values::of(&car, now) })),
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
        flat: false,
        board: Board { stage: Stage::Result, time: Some(470), rows: [Some(1180), Some(1290), Some(450)] },
    }
}

// --------------------------------------------------------------- the drawing

/// A row of the glyph sheet: "0123456789.-" in cells `digit` wide. The base of the
/// digits is 2 above its end.
struct Size {
    top: usize,
    height: usize,
    digit: usize,
    point: usize,
    minus: usize,
}
const SIZES: [Size; 4] = [
    Size { top: 0, height: 72, digit: 55, point: 28, minus: 38 },
    Size { top: 72, height: 55, digit: 41, point: 21, minus: 28 },
    Size { top: 127, height: 36, digit: 26, point: 13, minus: 18 },
    Size { top: 163, height: 33, digit: 23, point: 12, minus: 16 },
];
/// The big number, the same where it needs more room, and the numbers of the rows below.
const HUGE: usize = 0;
const LARGE: usize = 1;
const ROW: usize = 2;
const LOAD: usize = 3;
const SHEET: (u32, u32) = (660, 196);
/// The right edge of the big number, and the room to the left of it.
const HERO: (usize, usize) = (195, 171);
/// The right edge of the numbers in the rows.
const ROWS: usize = 304;

/// The bar: its left edge, in tenths; from one segment to the next, in tenths; a segment's width.
const BAR: (usize, usize, usize) = (240, 94, 7);
const SEGMENTS: usize = 36;
/// The heading: (left, top, width, height), and in its picture, from the top, a flat
/// tyre (in the title's place), demo, engine off, no car data (beside the title), and
/// the last again in fewer words, for the pages with four marks.
const NOTE: (usize, usize, usize, usize) = (24, 12, 264, 40);
const NOTES: usize = 5;
const FLAT_TYRE: usize = 0;
/// The others' part of it: the title ends before.
const BESIDE: usize = 160;
/// With four marks: it ends as much further left, and begins as much further on.
const CLOSER: usize = 14;
/// The four marks: where the first is, from one to the next, a mark's size, the longer one of
/// this page. Those of three are in the pictures, from 24 further right on.
const MARKS: (usize, usize, usize, usize) = (273, 30, 23, 5);
const MARK: (usize, usize) = (10, 18);
const MARKED: Area = (MARKS.0, MARKS.1, 88, MARKS.3);
/// The red dot above their right end: left, top and across.
const RED: (usize, usize, usize) = (247, 26, 14);

/// The Timers page's words, below each other in their picture: top, width and height.
type Word = (usize, usize, usize);
const WORDS: (u32, u32) = (238, 272);
const TIMING: Word = (0, 238, 60);
const NOTED: [Word; 4] = [(60, 156, 28), (88, 156, 28), (116, 156, 28), (144, 156, 28)];
const HERO_S: Word = (172, 16, 18);
const ROW_S: Word = (190, 14, 16);
const BEST_WAS: [Word; 2] = [(206, 135, 33), (239, 135, 33)];
/// The page's rows: from one to the next, the right edge of the numbers and the first's base.
const RUNS: (usize, usize, usize) = (78, 336, 297);
/// A word and where: left and top.
type Placed = (Word, usize, usize);

const fn argb(a: u32, r: u32, g: u32, b: u32) -> u32 {
    a << 24 | r << 16 | g << 8 | b
}
const AMBER: u32 = argb(255, 255, 154, 60);
const UNLIT: u32 = argb(255, 83, 84, 87);
const GREY_MARK: u32 = argb(255, 119, 122, 130);
const INK: [u32; 3] = [244, 240, 236];
/// The recorder's red where it covers `cover` of 255 of the glass.
fn red_over_glass(cover: u32) -> u32 {
    let mix = |ink: u32, at: u32| (ink * cover + (GLASS >> at & 0xff) * (255 - cover)) / 255;
    argb(mix(255, 24), mix(236, 16), mix(58, 8), mix(46, 0))
}
/// What the phone's picture shows through (93 % there).
const GLASS: u32 = argb(237, 8, 10, 14);

/// The line at the edge towards the picture: 24 % ink.
const EDGE: usize = 61;

/// The ink on the glass where it covers `cover` of 255, as the display blends it:
/// the colours not multiplied by the alpha.
fn over_glass(cover: u32) -> u32 {
    let below = (GLASS >> 24) * (255 - cover);
    let all = 255 * cover + below;
    let mix = |ink: u32, glass: u32| (ink * 255 * cover + (glass & 0xff) * below + all / 2) / all;
    argb((all + 127) / 255, mix(INK[0], GLASS >> 16), mix(INK[1], GLASS >> 8), mix(INK[2], GLASS))
}

/// Where the pixels go: a buffer of the layer, or memory in the tests.
trait Page {
    /// A run of pixels; `x + pixels.len()` is within the panel.
    fn put(&mut self, x: usize, y: usize, pixels: &[u32]);
}

/// Left, top, width and height.
type Area = (usize, usize, usize, usize);

/// A picture on glass: its runs of pixels that are not plain glass.
#[derive(Default)]
struct Still {
    /// Row, left, and where its pixels start; the next one's start is their end.
    runs: Vec<(u16, u16, u32)>,
    pixels: Vec<u32>,
}

impl Still {
    fn read(png: &[u8]) -> Option<Self> {
        let picture = image::load_from_memory(png).ok()?.into_rgba8();
        let (w, h) = picture.dimensions();
        if (w, h) != (W as u32, H as u32) {
            return None;
        }
        let (mut runs, mut pixels) = (Vec::new(), Vec::new());
        for (y, row) in (0u16..).zip(picture.rows()) {
            let mut within = false;
            for (x, p) in (0u16..).zip(row) {
                let p = argb(p[3].into(), p[0].into(), p[1].into(), p[2].into());
                if p != GLASS && !within {
                    runs.push((y, x, pixels.len() as u32));
                }
                within = p != GLASS;
                if within {
                    pixels.push(p);
                }
            }
        }
        runs.push((u16::MAX, 0, pixels.len() as u32));
        runs.shrink_to_fit();
        pixels.shrink_to_fit();
        Some(Self { runs, pixels })
    }

    /// The part of it in `area`, glass and all; returns how many pixels that is.
    fn draw(&self, (left, top, width, height): Area, page: &mut impl Page) -> usize {
        // (a `Still` without a picture has no runs: glass)
        let first = self.runs.partition_point(|r| usize::from(r.0) < top);
        let mut runs = self.runs[first..].windows(2).peekable();
        for y in top..top + height {
            let mut line = [GLASS; W];
            while let Some(run) = runs.next_if(|r| usize::from(r[0].0) == y) {
                let pixels = &self.pixels[run[0].2 as usize..run[1].2 as usize];
                line[usize::from(run[0].1)..][..pixels.len()].copy_from_slice(pixels);
            }
            page.put(left, y, &line[left..left + width]);
        }
        width * height
    }
}

/// A number on a page: its size, its right edge, its base, and what it says.
#[derive(Clone, Debug, Default, PartialEq)]
struct Number {
    size: usize,
    right: usize,
    base: usize,
    text: String,
}

/// What of a page changes.
struct Shown {
    numbers: [Option<Number>; 4],
    /// The bar's top and height, and how many of its segments are lit.
    bar: Option<(usize, usize, usize)>,
    /// State, "Timing", the units, and what the last row compares with.
    words: [Option<Placed>; 7],
}

/// The Timers page. What it says while the car moves is the same all the time.
fn timing(board: &Board) -> Shown {
    let text = |t: Option<u16>| t.map_or_else(|| "--".into(), |t| format!("{}.{}", shown_tenths(t) / 10, shown_tenths(t) % 10));
    let hero = text(board.time);
    let left = if board.time.is_some() && hero.len() < 4 { 55 } else { 24 };
    let right = left + SIZES[HUGE].width(&hero);
    let run = |i: usize| Some(Number { size: LOAD, right: RUNS.1, base: RUNS.2 + RUNS.0 * i, text: text(board.rows[i]) });
    let unit = |i: usize| board.rows[i].map(|_| (ROW_S, 345, RUNS.2 + RUNS.0 * i - 14));
    let noted = match board.stage {
        Stage::Ready => Some(0),
        Stage::Best => Some(1),
        Stage::NotCounted => Some(2),
        Stage::NoData => Some(3),
        Stage::Timing | Stage::Result => None,
    };
    let running = board.stage == Stage::Timing;
    Shown {
        numbers: [(!running).then_some(Number { size: HUGE, right, base: 193, text: hero }), run(0), run(1), run(2)],
        bar: Some((217, 10, board.lit(SEGMENTS))),
        words: [
            noted.map(|i| (NOTED[i], 204, 72)),
            running.then_some((TIMING, 24, 193 - 46)),
            board.time.map(|_| (HERO_S, right + 9, 192 - 16)),
            unit(0),
            unit(1),
            unit(2),
            Some((BEST_WAS[usize::from(board.stage == Stage::Best)], 81, 425)),
        ],
    }
}

fn whole(v: Option<f32>) -> String {
    v.map_or_else(|| "--".into(), |v| format!("{}", v.round() as i32))
}

fn tenths(v: Option<f32>) -> String {
    v.map_or_else(|| "--".into(), |v| format!("{v:.1}"))
}

/// `part` of the segments; none if it is not known.
fn lit(part: Option<f32>) -> usize {
    (part.unwrap_or(0.0).clamp(0.0, 1.0) * SEGMENTS as f32).round() as usize
}

/// The numbers and the bar of the page `look` is of.
fn shown_on(look: &Look, v: &Values) -> Shown {
    let hero = |text: String, base, size| Some(Number { size, right: HERO.0, base, text });
    // (as big as there is room for)
    let fitting = |text: String, base| {
        let size = if SIZES[HUGE].width(&text) <= HERO.1 { HUGE } else { LARGE };
        hero(text, base, size)
    };
    let row = |text, base, size| Some(Number { size, right: ROWS, base, text });
    match (look.view, look.blower) {
        (View::Engine, _) => Shown {
            numbers: [fitting(whole(v.coolant), 229), row(whole(v.oil), 348, ROW), row(tenths(v.battery), 446, ROW), None],
            bar: None,
            words: [None; 7],
        },
        (View::Trip, _) => Shown {
            numbers: [fitting(whole(v.range), 229), row(whole(v.fuel), 348, ROW), row(tenths(v.outside), 446, ROW), None],
            bar: None,
            words: [None; 7],
        },
        (View::Performance, Some((_, most))) => Shown {
            numbers: [
                // (one size for all it may come to)
                hero(tenths(v.boost), 193, if most < 10 { HUGE } else { LARGE }),
                row(whole(v.power), 300, LOAD),
                row(whole(v.torque), 378, LOAD),
                row(whole(v.throttle), 456, LOAD),
            ],
            bar: Some((217, 10, lit(v.boost.map(|psi| psi / f32::from(most))))),
            words: [None; 7],
        },
        (View::Performance, None) => Shown {
            numbers: [fitting(whole(v.power), 229), row(whole(v.torque), 348, LOAD), row(whole(v.throttle), 446, LOAD), None],
            bar: Some((464, 6, lit(v.throttle.map(|percent| percent / 100.0)))),
            words: [None; 7],
        },
        (View::Timers, _) => timing(&v.board),
    }
}

impl Size {
    /// The character's column in the sheet, and its width.
    fn cell(&self, c: u8) -> (usize, usize) {
        match c {
            b'.' => (10, self.point),
            b'-' => (11, self.minus),
            _ => (usize::from(c - b'0'), self.digit),
        }
    }

    fn width(&self, text: &str) -> usize {
        text.bytes().map(|c| self.cell(c).1).sum()
    }
}

/// What a buffer shows now. The two differ by an update.
#[derive(Clone, Default, PartialEq)]
struct Drawn {
    /// None: nothing yet.
    look: Option<Look>,
    note: Option<usize>,
    numbers: [Option<Number>; 4],
    words: [Option<Placed>; 7],
    lit: usize,
}

/// The pages' pictures, as [`Art::at`] numbers them: Engine, Performance with even
/// boost, with rising boost and without, Trip, Timers.
const STILLS: [&[u8]; 6] = [
    include_bytes!("../p2000-art/telemetry-engine.png"),
    include_bytes!("../p2000-art/telemetry-flat.png"),
    include_bytes!("../p2000-art/telemetry-rising.png"),
    include_bytes!("../p2000-art/telemetry-power.png"),
    include_bytes!("../p2000-art/telemetry-trip.png"),
    include_bytes!("../p2000-art/telemetry-timers.png"),
];

struct Art {
    /// Each read when it is first drawn, or before by [`Art::read_next`].
    stills: [OnceCell<Still>; 6],
    words: Vec<u32>,
    note: Vec<u32>,
    sheet: Vec<u8>,
    /// The ink on the glass, by how much of a pixel it covers.
    ink: [u32; 256],
}

impl Art {
    fn load() -> Option<Self> {
        let sheet = image::load_from_memory(include_bytes!("../p2000-art/telemetry-glyphs.png")).ok()?.into_luma8();
        let note = image::load_from_memory(include_bytes!("../p2000-art/telemetry-note.png")).ok()?.into_rgba8();
        let words = image::load_from_memory(include_bytes!("../p2000-art/telemetry-words.png")).ok()?.into_rgba8();
        if words.dimensions() != WORDS {
            return None;
        }
        let pixels = |p: &image::Rgba<u8>| argb(p[3].into(), p[0].into(), p[1].into(), p[2].into());
        if sheet.dimensions() != SHEET || note.dimensions() != (NOTE.2 as u32, (NOTES * NOTE.3) as u32) {
            return None;
        }
        Some(Self {
            stills: Default::default(),
            words: words.pixels().map(pixels).collect(),
            note: note.pixels().map(pixels).collect(),
            sheet: sheet.into_raw(),
            ink: std::array::from_fn(|cover| over_glass(cover as u32)),
        })
    }

    /// The memory it takes, in bytes.
    fn bytes(&self) -> usize {
        let still = |s: &Still| size_of_val(&s.runs[..]) + size_of_val(&s.pixels[..]);
        self.stills.iter().filter_map(OnceCell::get).map(still).sum::<usize>() + size_of_val(&self.note[..]) + size_of_val(&self.words[..]) + self.sheet.len() + size_of_val(&self.ink)
    }

    /// The page's picture; read now if it was not before. One that does not fit
    /// the panel is plain glass (a test reads them all).
    fn at(&self, index: usize) -> &Still {
        self.stills[index].get_or_init(|| Still::read(STILLS[index]).unwrap_or_default())
    }

    /// Reads one picture that was not needed so far; false: there is none left.
    fn read_next(&self) -> bool {
        let next = self.stills.iter().position(|still| still.get().is_none());
        next.map(|index| self.at(index)).is_some()
    }

    fn still(&self, look: &Look) -> &Still {
        self.at(match (look.view, look.blower) {
            (View::Engine, _) => 0,
            (View::Performance, None) => 3,
            (View::Performance, Some((Blower::Rising, _))) => 2,
            (View::Performance, Some(_)) => 1,
            (View::Trip, _) => 4,
            (View::Timers, _) => 5,
        })
    }

    /// Brings a buffer up to date; returns how many pixels were written. A change of
    /// `look` draws all of it.
    fn draw(&self, live: bool, look: Look, v: &Values, was: &mut Drawn, page: &mut impl Page) -> usize {
        let mut count = 0;
        let still = self.still(&look);
        if was.look != Some(look) {
            count += still.draw((0, 0, W, H), page);
            let edge = edge(look.side);
            for y in 0..H {
                page.put(edge, y, &[over_glass(EDGE as u32)]);
            }
            self.marks(&look, page);
            *was = Drawn { look: Some(look), ..Drawn::default() };
        }
        let timers = look.view == View::Timers;
        let note = match () {
            () if v.flat => Some(FLAT_TYRE),
            () if !live => Some(1),
            // (Timers says so in a place of its own)
            () if timers => None,
            () if v.off => Some(2),
            () if (Values { board: Board::default(), ..*v }) == Values::default() => Some(if look.four { 4 } else { 3 }),
            () => None,
        };
        if was.note != note {
            // The title first, where the last one was over it.
            count += still.draw(NOTE, page);
            if let Some(at) = note {
                let closer = if look.four && at != FLAT_TYRE { CLOSER } else { 0 };
                let skip = if at == FLAT_TYRE { 0 } else { BESIDE + closer };
                for y in 0..NOTE.3 {
                    page.put(NOTE.0 + skip - closer, NOTE.1 + y, &self.note[(at * NOTE.3 + y) * NOTE.2..][skip..NOTE.2]);
                }
                count += (NOTE.2 - skip) * NOTE.3;
            }
            self.marks(&look, page);
            was.note = note;
        }
        let shown = shown_on(&look, v);
        // The words that go first, then the numbers, then the words that come: they share places.
        for (new, old) in shown.words.iter().zip(&was.words) {
            if let Some(((_, w, h), x, y)) = old.filter(|_| new != old) {
                count += still.draw((x, y, w, h), page);
            }
        }
        for (new, old) in shown.numbers.into_iter().zip(&mut was.numbers) {
            if new != *old {
                count += self.number(old.as_ref(), new.as_ref(), page);
                *old = new;
            }
        }
        for (new, old) in shown.words.into_iter().zip(&mut was.words) {
            if let Some(((top, w, h), x, y)) = new.filter(|_| new != *old) {
                for line in 0..h {
                    page.put(x, y + line, &self.words[(top + line) * WORDS.0 as usize..][..w]);
                }
                count += w * h;
            }
            *old = new;
        }
        if let Some((top, height, lit)) = shown.bar {
            for i in was.lit.min(lit)..was.lit.max(lit) {
                let colour = if i < lit { AMBER } else { UNLIT };
                for y in top..top + height {
                    page.put((BAR.0 + BAR.1 * i + 5) / 10, y, &[colour; BAR.2]);
                }
                count += BAR.2 * height;
            }
            was.lit = lit;
        }
        count
    }

    /// The four marks of the pages; the pictures have their own three.
    fn marks(&self, look: &Look, page: &mut impl Page) {
        if !look.four {
            return;
        }
        let mut line = [GLASS; MARKED.2];
        for (i, view) in VIEWS.into_iter().enumerate() {
            let (wide, ink) = if view == look.view { (MARK.1, AMBER) } else { (MARK.0, GREY_MARK) };
            line[MARKS.2 * i..][..wide].fill(ink);
        }
        for y in MARKED.1..MARKED.1 + MARKED.3 {
            page.put(MARKED.0, y, &line);
        }
        let middle = RED.2 as f32 / 2.0;
        for y in 0..RED.2 {
            let mut line = [GLASS; RED.2];
            for (x, to) in line.iter_mut().enumerate() {
                let far = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle);
                let cover = (middle - far + 0.5).clamp(0.0, 1.0);
                if cover > 0.0 {
                    *to = red_over_glass((cover * 255.0) as u32);
                }
            }
            page.put(RED.0, RED.1 + y, &line);
        }
    }

    /// The characters of `new` that differ from `old`, right-aligned.
    fn number(&self, old: Option<&Number>, new: Option<&Number>, page: &mut impl Page) -> usize {
        // (from the right: a place is the same as long as the widths before it are)
        let places = |n: Option<&Number>| {
            let Some(n) = n else { return Vec::new() };
            let mut x = n.right;
            let place = |c| {
                x -= SIZES[n.size].cell(c).1;
                (n.size, x, n.base, c)
            };
            n.text.bytes().rev().map(place).collect::<Vec<_>>()
        };
        let (old, new) = (places(old), places(new));
        let mut count = 0;
        // Cleared first where a character goes, or it or its neighbours move.
        for (at, &gone) in old.iter().enumerate() {
            if new.get(at).is_none_or(|n| (n.0, n.1) != (gone.0, gone.1)) {
                count += self.cell(gone, false, page);
            }
        }
        for (at, &come) in new.iter().enumerate() {
            if old.get(at) != Some(&come) {
                count += self.cell(come, true, page);
            }
        }
        count
    }

    /// There is nothing but glass below a number.
    fn cell(&self, (size, x, base, c): (usize, usize, usize, u8), ink: bool, page: &mut impl Page) -> usize {
        let s = &SIZES[size];
        let (index, width) = s.cell(c);
        let mut line = [GLASS; SIZES[HUGE].digit];
        for y in 0..s.height {
            if ink {
                let cover = &self.sheet[(s.top + y) * SHEET.0 as usize + index * s.digit..][..width];
                for (out, &a) in line.iter_mut().zip(cover) {
                    *out = self.ink[usize::from(a)];
                }
            }
            page.put(x, base + 2 - s.height + y, &line[..width]);
        }
        width * s.height
    }
}

/// The column of the line where the panel meets the phone's picture.
fn edge(side: Side) -> usize {
    if side == Side::Right { 0 } else { W - 1 }
}

/// The panel with nothing on it: every page is this below its picture.
fn plain_glass(side: Side, page: &mut impl Page) {
    let mut line = [GLASS; W];
    line[edge(side)] = over_glass(EDGE as u32);
    for y in 0..H {
        page.put(0, y, &line);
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
    view: View,
    /// The panel's thread draws from now on: the buffers are its own.
    drawing: bool,
    /// Somebody looks at glass, or at nothing: it runs at normal priority.
    hurry: bool,
    /// Its id, for that; 0 before it has said so.
    thread: u32,
}

impl Want {
    /// Somebody waits for the panel's thread: at normal priority until it has shown a page.
    fn hasten(&mut self) {
        if !self.hurry && self.thread != 0 {
            self.hurry = priority(self.thread, 0);
        }
    }
}

struct Shared {
    want: Mutex<Want>,
    changed: Condvar,
    layer: Layer,
    heard: Heard,
}

impl Shared {
    fn want(&self) -> MutexGuard<'_, Want> {
        self.want.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Shared {
    /// Plain glass, up when this returns. Only while the panel's thread does not
    /// draw yet and the layer is hidden. Whether it is up.
    fn glass(&self, side: Side) -> bool {
        plain_glass(side, &mut Mapped(&self.layer, 0));
        let up = self.layer.place(side).is_ok() && self.layer.turn_to(0) && self.layer.plain(SHOW);
        println!("[telemetry] glass first, at {:.3} s: {up}", uptime());
        up
    }
}

/// The UI's side of the panel.
#[derive(Default)]
pub struct Panel {
    shared: Option<Arc<Shared>>,
    failed: bool,
    heard: Heard,
}

/// What the car said last, for the pages that Slint draws.
static LAST: Mutex<Option<(Readings, Board)>> = Mutex::new(None);

/// The gauges as a page of the UI, where the panel has no place beside the phone
/// (ui/gauges.slint): a label, a number and a unit each.
pub struct Sheet {
    pub main: (&'static str, String, &'static str),
    /// How far its bar reaches, if it has one.
    pub share: Option<f32>,
    pub values: Vec<(&'static str, String, &'static str)>,
    pub note: &'static str,
}

/// The checks': what the car says.
pub fn pretend(car: &Readings) {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((*car, Board::default()));
}

/// How many pages of them there are; `wide`: the first has Engine and Performance in one.
pub fn sheets(wide: bool) -> usize {
    if wide { 2 } else { 3 }
}

pub fn sheet(at: usize, wide: bool, now: Instant) -> Sheet {
    static BEGUN: OnceLock<Instant> = OnceLock::new();
    let time = made_up().then(|| now.saturating_duration_since(*BEGUN.get_or_init(|| now)).as_secs_f32());
    let (live, values) = shown(&LAST, now, time);
    let look = Look::chosen(View::Performance, Side::Right);
    sheet_of(at, wide, look, live, &values.with_boost(look))
}

fn sheet_of(at: usize, wide: bool, look: Look, live: bool, v: &Values) -> Sheet {
    const DEGREES: &str = "\u{b0}C";
    let (coolant, oil) = (("Coolant", whole(v.coolant), DEGREES), ("Oil", whole(v.oil), DEGREES));
    let (battery, outside) = (("Battery", tenths(v.battery), "V"), ("Outside", tenths(v.outside), DEGREES));
    let (power, torque) = (("Power est.", whole(v.power), "hp"), ("Torque", whole(v.torque), "Nm"));
    let pedal = ("Pedal", whole(v.throttle), "%");
    let part = |v: Option<f32>, all: f32| Some((v.unwrap_or(0.0) / all).clamp(0.0, 1.0));
    // As the panel: boost leads where there is a compressor, else power, with the pedal's bar.
    let (lead, share) = match look.blower {
        Some((_, most)) => (("Boost est.", tenths(v.boost), "psi"), part(v.boost, f32::from(most))),
        None => (power.clone(), part(v.throttle, 100.0)),
    };
    let boosted = look.blower.is_some();
    let (main, share, values) = match (at, wide) {
        (0, true) => (lead, share, vec![torque, oil, if boosted { power } else { pedal }, coolant, battery, outside]),
        (0, false) => (coolant, part(v.coolant.map(|c| c - 40.0), 90.0), vec![oil, battery, outside]),
        (1, false) => (lead, share, vec![if boosted { power } else { torque.clone() }, if boosted { torque } else { pedal }, oil]),
        _ => (("Range", whole(v.range), "km"), None, vec![("Fuel", whole(v.fuel), "L"), outside, battery]),
    };
    let nothing = Values { board: Board::default(), ..*v } == Values::default();
    let note = match () {
        () if v.flat => "Flat tyre",
        () if !live => "Demo",
        () if v.off => "Engine off",
        () if nothing => "No car data",
        () => "",
    };
    Sheet { main, share, values, note }
}

/// The chosen engine's redline, 1/min, if one is known.
pub fn redline() -> Option<f32> {
    chosen_engine().and_then(|e| e.red).map(f32::from)
}

impl Panel {
    /// Car data; the panel's thread shows it at its next step.
    pub fn hear(&mut self, car: Readings, board: Board) {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((car, board));
        *self.heard.lock().unwrap_or_else(|e| e.into_inner()) = Some((car, board));
    }

    /// Where the panel shall be up, if it shall. Off, or no longer there, takes
    /// effect before this returns.
    ///
    /// Up means at least its glass: at once if the panel's thread has not come to
    /// draw yet.
    pub fn follow(&mut self, at: Option<Side>) {
        if at.is_some() {
            self.open();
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
            if let Some(side) = at {
                want.hasten();
                if !want.drawing {
                    want.up = shared.glass(side);
                }
                shared.changed.notify_one();
            }
        }
    }

    /// The next page, or the one before, at once. Nothing happens while the panel is not up, so that
    /// it never comes back with another page than it went with.
    pub fn turn(&self, on: bool) {
        if let Some(shared) = &self.shared {
            let mut want = shared.want();
            if want.wanted.is_some() {
                want.view = want.view.turned(on, recording());
                want.hasten();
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

    /// At the UI's start: takes down what a killed UI left up, and begins to read
    /// the pictures. Nothing is shown.
    pub fn clear(&mut self) {
        self.open();
    }

    fn open(&mut self) {
        if self.shared.is_none() && !self.failed {
            match start(self.heard.clone()) {
                Ok(shared) => self.shared = Some(shared),
                Err(e) => {
                    println!("[telemetry] no panel: {e}");
                    self.failed = true;
                }
            }
        }
    }
}

fn start(heard: Heard) -> std::io::Result<Arc<Shared>> {
    let path = std::env::var_os("OPENP2000_TELEMETRY_LAYER").map_or_else(|| PathBuf::from("/dev/fb2"), PathBuf::from);
    let layer = match std::env::var_os("OPENP2000_TELEMETRY_RAW") {
        Some(raw) => Layer::open_raw(raw.as_ref())?,
        None => Layer::open(&path)?,
    };
    let shared = Arc::new(Shared { want: Mutex::default(), changed: Condvar::new(), layer, heard });
    let ours = shared.clone();
    std::thread::Builder::new().name("telemetry".into()).spawn(move || run(&ours))?;
    Ok(shared)
}

/// Seconds since the unit started, for the log.
fn uptime() -> f64 {
    super::picture_mark::uptime_ms().unwrap_or_default() as f64 / 1000.0
}

/// (all, idle) of the processor's time so far.
fn processor() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let times: Vec<u64> = text.lines().next()?.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
    Some((times.iter().take(8).sum(), *times.get(3)?))
}

#[cfg(target_os = "linux")]
fn this_thread() -> u32 {
    // SAFETY: a system call without arguments.
    unsafe { libc::syscall(libc::SYS_gettid) as u32 }
}
#[cfg(not(target_os = "linux"))]
fn this_thread() -> u32 {
    0
}

/// Whether the thread has it now.
#[cfg(target_os = "linux")]
fn priority(thread: u32, nice: i32) -> bool {
    // SAFETY: a plain system call; Linux takes a thread's id here.
    unsafe { libc::setpriority(libc::PRIO_PROCESS as _, thread as _, nice) == 0 }
}
#[cfg(not(target_os = "linux"))]
fn priority(_thread: u32, _nice: i32) -> bool {
    false
}

pub fn lowest_priority() {
    priority(this_thread(), 19);
}

fn run(shared: &Shared) {
    {
        // (wanted already: this thread starts with the UI's priority)
        let mut want = shared.want();
        want.thread = this_thread();
        want.hurry = want.wanted.is_some();
        if !want.hurry {
            lowest_priority();
        }
    }
    let Some(art) = Art::load() else {
        println!("[telemetry] the pictures do not fit the panel");
        return;
    };
    let mut more = true;
    let mut drawn = [Drawn::default(), Drawn::default()];
    let mut page = 0;
    let begun = Instant::now();
    let step = Duration::from_secs(1) / HZ;
    let mut due = Instant::now();
    let (mut updates, mut late, mut swaps, mut pixels) = (0u32, 0u32, 0u32, 0usize);
    let (mut sum, mut worst) = (Duration::ZERO, Duration::ZERO);
    let mut time = processor();
    loop {
        let look = {
            let mut want = shared.want();
            loop {
                if let Some(side) = want.wanted {
                    want.drawing = true;
                    break Look::chosen(want.view, side);
                }
                want = shared.changed.wait(want).unwrap_or_else(|e| e.into_inner());
                due = Instant::now();
                time = processor();
                (updates, late, swaps, pixels, sum, worst) = (0, 0, 0, 0, Duration::ZERO, Duration::ZERO);
            }
        };
        let from = Instant::now();
        late += u32::from(from > due + step / 2);
        let next = page ^ 1;
        let demo_time = made_up().then(|| begun.elapsed().as_secs_f32());
        let (live, values) = shown(&shared.heard, from, demo_time);
        let values = values.with_boost(look);
        let wrote = art.draw(live, look, &values, &mut drawn[next], &mut Mapped(&shared.layer, next));
        let took = from.elapsed();
        if wrote >= W * H {
            println!("[telemetry] {:?}: a whole page, {wrote} pixels, in {} us", look.view, took.as_micros());
        } else {
            pixels += wrote;
            sum += took;
            worst = worst.max(took);
            updates += 1;
        }
        // The one that is shown says the same: it stays.
        if drawn[next] != drawn[page] {
            page = next;
            swaps += 1;
            if !shared.layer.turn_to(page) {
                println!("[telemetry] the driver refused a page: {}", std::io::Error::last_os_error());
                return;
            }
        }
        let up = shared.want().up;
        if !up {
            // The layer's first page is in place before it goes up.
            shared.layer.plain(WAIT_VSYNC);
            let mut want = shared.want();
            // (at the other edge by now: drawn again first)
            if let Some(side) = want.wanted.filter(|side| *side == look.side) {
                match shared.layer.place(side).map(|()| shared.layer.turn_to(page)) {
                    Ok(true) => want.up = shared.layer.plain(SHOW),
                    _ => println!("[telemetry] cannot place the panel: {}", std::io::Error::last_os_error()),
                }
            }
        }
        let hurried = {
            let mut want = shared.want();
            want.up && std::mem::take(&mut want.hurry)
        };
        if hurried {
            lowest_priority();
            println!("[telemetry] {:?} is up, at {:.3} s", look.view, uptime());
        } else if more {
            // One a step, now that nobody waits.
            more = art.read_next();
            if !more {
                println!("[telemetry] the pictures: {} KiB", art.bytes() / 1024);
            }
        }
        if updates >= LOG_EVERY {
            let now = processor();
            let idle = match (time, now) {
                (Some(a), Some(b)) if b.0 > a.0 => format!("{}%", 100 * b.1.saturating_sub(a.1) / (b.0 - a.0)),
                _ => "?".into(),
            };
            println!(
                "[telemetry] {updates} updates: {} us each, {} us the longest, {} pixels each, {swaps} shown, {late} late; processor idle {idle}",
                sum.as_micros() / u128::from(updates),
                worst.as_micros(),
                pixels / updates as usize,
            );
            time = now;
            (updates, late, swaps, pixels, sum, worst) = (0, 0, 0, 0, Duration::ZERO, Duration::ZERO);
        }
        // At least 50 ms after a swap, so the refresh has turned the page before the
        // other one is drawn on again. Behind: the next one is a whole step away,
        // nothing is caught up.
        let turned = Instant::now() + step / 2;
        due = (due + step).max(turned);
        std::thread::sleep(step / 2);
        // The rest of the step, or until there is another page or place to show.
        let mut want = shared.want();
        while want.view == look.view && want.wanted == Some(look.side) {
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            want = shared.changed.wait_timeout(want, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        due = due.min(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cardata::Timed;

    struct Memory(Vec<u32>);
    impl Page for Memory {
        fn put(&mut self, x: usize, y: usize, pixels: &[u32]) {
            assert!(y < H && x + pixels.len() <= W);
            self.0[y * W + x..][..pixels.len()].copy_from_slice(pixels);
        }
    }

    const FLAT: Option<(Blower, u8)> = Some((Blower::Flat, 6));
    const RISING: Option<(Blower, u8)> = Some((Blower::Rising, 12));

    /// Every page as it can be.
    fn looks() -> [Look; 7] {
        let look = |view, side, blower| Look { view, side, blower, red: Some(8300), four: false };
        [
            look(View::Engine, Side::Right, FLAT),
            look(View::Performance, Side::Left, FLAT),
            look(View::Performance, Side::Right, RISING),
            look(View::Performance, Side::Right, None),
            look(View::Trip, Side::Left, None),
            Look { four: true, ..look(View::Performance, Side::Left, FLAT) },
            Look { four: true, ..look(View::Timers, Side::Right, None) },
        ]
    }

    /// The Timers page as it can be: the artwork's six, two digits, and rows without a best.
    fn boards() -> [Board; 9] {
        let b = |stage, time, rows| Board { stage, time, rows };
        [
            b(Stage::Ready, None, [Some(1180), Some(1290), Some(460)]),
            b(Stage::Timing, None, [None, None, Some(460)]),
            b(Stage::Best, Some(450), [Some(1180), Some(1270), Some(460)]),
            b(Stage::Result, Some(470), [Some(1180), Some(1290), Some(450)]),
            b(Stage::NotCounted, None, [None, None, Some(460)]),
            Board::default(),
            b(Stage::Result, Some(1184), [None, Some(2065), Some(996)]),
            b(Stage::Best, Some(999), [None; 3]),
            b(Stage::Ready, None, [None; 3]),
        ]
    }

    fn fresh(art: &Art, live: bool, look: Look, v: &Values) -> Memory {
        let mut page = Memory(vec![0; W * H]);
        assert!(art.draw(live, look, v, &mut Drawn::default(), &mut page) >= W * H);
        page
    }

    /// Updating a buffer gives the same pixels as drawing it from nothing, at a
    /// small part of the cost, on every page and from any page to any other. The
    /// phone's picture shows through, but not through text, and no pixel is the
    /// layer's key.
    #[test]
    fn an_update_is_the_whole_picture() {
        let art = Art::load().expect("the pictures");
        while art.read_next() {}
        println!("the pictures: {} bytes", art.bytes());
        assert!(art.bytes() < 1 << 20, "{}", art.bytes());
        let (mut page, mut drawn) = (Memory(vec![0; W * H]), Drawn::default());
        for (from, look) in looks().into_iter().flat_map(|a| looks().map(|b| (a, b))) {
            let start = demo(2.0).with_boost(from);
            art.draw(true, from, &start, &mut drawn, &mut page);
            let (mut total, mut most) = (0, 0);
            for step in 0..60 {
                let v = if step % 20 == 19 { Values::default() } else { demo(step as f32 * 0.7) };
                let v = Values { flat: step % 7 == 2, off: step % 11 == 5, board: boards()[step % 9], ..v.with_boost(look) };
                let count = art.draw(step % 9 != 4, look, &v, &mut drawn, &mut page);
                if step > 0 {
                    total += count;
                    most = most.max(count);
                }
                assert!(page.0 == fresh(&art, step % 9 != 4, look, &v).0, "{look:?} {step}");
                assert_eq!(page.0[(NOTE.1 + 20) * W + NOTE.0 + 53] == argb(255, 236, 58, 46), v.flat);
                assert!(page.0.iter().all(|p| p >> 24 >= GLASS >> 24 && p & 0xff_ffff >= 0x04_0404));
            }
            art.draw(true, look, &demo(9.0), &mut drawn, &mut page);
            assert_eq!(art.draw(true, look, &demo(9.0), &mut drawn, &mut page), 0, "nothing new, nothing written");
            // (Timers: only as the car sets off or halts, words and all)
            let limit = if look.view == View::Timers { W * H / 2 } else { W * H / 4 };
            assert!(most < limit, "{look:?}: {most}, with everything new at once");
            if from == look {
                println!("{:?} {:?}: {} pixels on average, {most} at most", look.view, look.blower, total / 59);
            }
        }
        let glass = page.0.iter().filter(|p| **p == GLASS).count() * 100 / page.0.len();
        assert!(glass > 70 && page.0.iter().any(|p| p >> 24 == 255), "{glass} %");
    }

    /// In a drive, with the heading as it is: what an update costs, a page.
    #[test]
    fn an_update_is_small() {
        let art = Art::load().expect("the pictures");
        for look in looks() {
            let (mut page, mut drawn, mut total, mut most) = (Memory(vec![0; W * H]), Drawn::default(), 0, 0);
            let begun = Instant::now();
            for step in 0..600 {
                let count = art.draw(true, look, &demo(step as f32 * 0.1).with_boost(look), &mut drawn, &mut page);
                if step > 0 {
                    total += count;
                    most = most.max(count);
                }
            }
            println!("{:?} {:?}: {} pixels on average, {most} at most, {} ns", look.view, look.blower, total / 599, begun.elapsed().as_nanos() / 600);
            assert!(most < W * H / 8, "{look:?}: {most}");
        }
    }

    /// Nothing is drawn where a number goes, in none of its sizes: the numbers are
    /// drawn on plain glass. The bar's segments are where the code has them.
    #[test]
    fn the_pictures_and_the_places_agree() {
        let art = Art::load().expect("the pictures");
        for look in looks() {
            let mut back = Memory(vec![0; W * H]);
            art.still(&look).draw((0, 0, W, H), &mut back);
            let most = Values {
                oil: Some(-188.0),
                coolant: Some(-188.0),
                power: Some(1999.0),
                torque: Some(1999.0),
                outside: Some(-40.5),
                battery: Some(-88.8),
                throttle: Some(100.0),
                fuel: Some(188.0),
                range: Some(1999.0),
                boost: look.blower.map(|b| f32::from(b.1)),
                ..Values::default()
            };
            let timers = boards().map(|board| Values { board, ..most });
            for v in [most, Values::default(), Values { range: Some(888.0), power: Some(888.0), ..most }].into_iter().chain(timers) {
                let shown = shown_on(&look, &v);
                for n in shown.numbers.iter().flatten() {
                    let s = &SIZES[n.size];
                    let left = n.right - s.width(&n.text);
                    assert!(left >= if [ROWS, RUNS.1].contains(&n.right) { 165 } else { 24 }, "{look:?} {n:?}");
                    let clear = |y: usize| back.0[y * W + left..y * W + n.right].iter().all(|p| *p == GLASS);
                    assert!((n.base + 2 - s.height..n.base + 2).all(clear), "{look:?} {n:?}");
                }
                if let Some((top, height, _)) = shown.bar {
                    let grey = back.0[top * W..(top + height) * W].iter().filter(|p| **p == UNLIT).count();
                    let (mut drawn, mut page) = (Drawn::default(), Memory(back.0.clone()));
                    let full = Values { boost: Some(99.0), throttle: Some(100.0), board: boards()[2], ..v };
                    art.draw(true, look, &full, &mut drawn, &mut page);
                    assert_eq!((drawn.lit, grey), (SEGMENTS, SEGMENTS * BAR.2 * height));
                    assert!(page.0[top * W..(top + height) * W].iter().all(|p| *p != UNLIT));
                }
            }
        }
    }

    /// What each page says, and that nothing unknown is a number.
    #[test]
    fn what_the_pages_say() {
        let v = Values {
            oil: Some(97.4),
            coolant: Some(88.0),
            power: Some(355.3),
            torque: Some(390.0),
            outside: Some(-8.5),
            battery: Some(14.12),
            throttle: Some(78.0),
            fuel: Some(47.0),
            range: Some(1250.0),
            boost: Some(4.5),
            ..Values::default()
        };
        let says = |look: &Look, v: &Values| {
            let shown = shown_on(look, v);
            let texts: Vec<String> = shown.numbers.iter().flatten().map(|n| format!("{}/{}", n.text, n.size)).collect();
            (texts.join(" "), shown.bar.map(|b| b.2))
        };
        let [engine, flat, rising, plain, trip, ..] = looks();
        assert_eq!(says(&engine, &v), ("88/0 97/2 14.1/2".into(), None));
        assert_eq!(says(&flat, &v), ("4.5/0 355/3 390/3 78/3".into(), Some(27)));
        assert_eq!(says(&rising, &v), ("4.5/1 355/3 390/3 78/3".into(), Some(14)), "room for 12.0 from the start");
        assert_eq!(says(&plain, &v), ("355/0 390/3 78/3".into(), Some(28)));
        assert_eq!(says(&trip, &v), ("1250/1 47/2 -8.5/2".into(), None), "four digits: the smaller ones");
        for look in looks() {
            let (texts, bar) = says(&look, &Values::default());
            assert!(texts.split(' ').all(|t| t.starts_with("--/")) && bar.unwrap_or(0) == 0, "{texts}");
        }
    }

    /// The Timers page's states as pictures, to lay beside the artwork: OPENP2000_TIMERS_OUT=DIR.
    #[test]
    fn the_timers_page_as_pictures() {
        let Some(dir) = std::env::var_os("OPENP2000_TIMERS_OUT") else { return };
        let art = Art::load().expect("the pictures");
        for (i, board) in boards().into_iter().enumerate() {
            let look = Look { four: true, view: View::Timers, ..Look::default() };
            let page = fresh(&art, true, look, &Values { board, fuel: Some(1.0), ..Values::default() });
            let bytes = page.0.iter().flat_map(|p| [p >> 16, p >> 8, *p, p >> 24].map(|b| b as u8)).collect();
            image::RgbaImage::from_raw(W as u32, H as u32, bytes).unwrap().save(std::path::Path::new(&dir).join(format!("timers-{i}.png"))).unwrap();
        }
    }

    /// The ink on the glass is what the display would make of the two.
    #[test]
    fn the_ink_is_blended_as_the_display_does() {
        assert_eq!((over_glass(0), over_glass(255)), (GLASS, argb(255, 244, 240, 236)));
        let on = |p: u32, below: u32| (f64::from(p >> 16 & 0xff) * f64::from(p >> 24) + f64::from(below) * f64::from(255 - (p >> 24))) / 255.0;
        for cover in 0..=255 {
            for below in [0, 255] {
                let part = f64::from(cover) / 255.0;
                let want = 244.0 * part + on(GLASS, below) * (1.0 - part);
                assert!((on(over_glass(cover), below) - want).abs() < 1.5, "{cover} {below}");
            }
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

    /// Any change of width, digits, point and size.
    #[test]
    fn numbers_of_any_length_follow_each_other() {
        let art = Art::load().expect("the pictures");
        for look in looks() {
            let (mut page, mut drawn) = (Memory(vec![0; W * H]), Drawn::default());
            for big in [Some(0.0), Some(999.0), None, Some(40.0), Some(1850.0), Some(-13.0), Some(990.0), Some(1200.0)] {
                for small in [Some(9.9), Some(14.1), None, Some(0.0), Some(-11.1)] {
                    let v = Values { coolant: big, range: big, power: big, boost: small.map(f32::abs), battery: small, outside: small, torque: big, ..Values::default() };
                    art.draw(true, look, &v, &mut drawn, &mut page);
                    assert!(page.0 == fresh(&art, true, look, &v).0, "{look:?} {big:?} {small:?}");
                }
            }
        }
    }

    /// A value that is good for `life` seconds from `t` on.
    fn known(value: f32, life: u64, t: Instant) -> Option<Timed<f32>> {
        crate::cardata::tests::message(0, 0, 0, "", t).good(value, life)
    }

    #[test]
    fn what_is_shown_of_the_car() {
        let t = Instant::now();
        let none = Readings::default();
        let v = |car: &Readings| Values::of(car, t);
        let drag = v(&Readings { rpm: known(1500.0, 3, t), torque: known(-60.5, 3, t), coolant: known(-13.0, 3, t), ..none });
        assert_eq!((drag.rpm, drag.torque, drag.power, drag.coolant), (Some(1500.0), Some(0.0), Some(0.0), Some(-13.0)), "drag is not shown");
        assert_eq!((drag.oil, drag.throttle, drag.off, drag.flat), (None, None, false, false));
        assert_eq!(v(&Readings { rpm: known(7024.0, 3, t), torque: known(400.0, 3, t), ..none }).power, Some(400.0));
        assert_eq!(v(&Readings { rpm: known(900.0, 3, t), ..none }).power, None, "no torque, no power");
        assert_eq!(v(&none), Values::default());
        // the last report of the drive of 2026-12-27, engine off
        let off = Readings {
            rpm: known(0.0, 3, t),
            throttle: known(0.0, 3, t),
            torque: known(-85.0, 3, t),
            coolant: known(81.0, 3, t),
            oil: known(89.0, 3, t),
            battery: known(12.65, 12, t),
            fuel: known(47.0, 25, t),
            range: known(307.0, 25, t),
            outside: known(26.0, 12, t),
            flat: None,
        };
        let rest = Values { battery: Some(12.65), fuel: Some(47.0), range: Some(307.0), outside: Some(26.0), off: true, ..Values::default() };
        assert_eq!(v(&off), rest, "only what is not the engine's");
        let later = Values::of(&off, t + Duration::from_secs(12));
        assert_eq!(later, Values { fuel: Some(47.0), range: Some(307.0), ..Values::default() }, "each has its own time");
        assert!(!v(&Readings { torque: known(-60.0, 3, t), ..none }).off, "speed not known");
        for (flat, says) in [(true, true), (false, false)] {
            let flat = crate::cardata::tests::message(0, 0, 0, "", t).good(flat, 15);
            assert_eq!(v(&Readings { flat, ..none }).flat, says);
        }
    }

    #[test]
    fn the_phone_hears_of_changes_only() {
        let (t, mut feed) = (Instant::now(), Feed::default());
        let car = |fuel: f32, range: f32, outside: f32| Readings {
            fuel: known(fuel, 25, t),
            range: known(range, 25, t),
            outside: known(outside, 12, t),
            ..Readings::default()
        };
        let mut tell = |car: Readings, now: Instant| feed.changed(&car, 61.0, now);
        assert_eq!(tell(Readings { rpm: known(900.0, 3, t), ..Readings::default() }, t), None);
        assert_eq!(
            tell(car(47.0, 307.0, -2.5), t),
            Some(serde_json::json!({"Vehicle.Powertrain.Range": 307000, "Vehicle.Powertrain.FuelSystem.RelativeLevel": 77, "Vehicle.Exterior.AirTemperature": -3}))
        );
        assert_eq!(tell(car(47.0, 307.0, -2.6), t), None);
        assert_eq!(tell(Readings::default(), t), None, "missing for a while");
        assert_eq!(tell(car(6.0, 400.0, 9.0), t + Duration::from_secs(25)), None, "too old");
        assert_eq!(tell(car(6.0, 307.0, -3.0), t), Some(serde_json::json!({"Vehicle.Powertrain.FuelSystem.RelativeLevel": 10})));
        for (path, value) in serde_json::json!({"Vehicle.Powertrain.Range": 307000, "Vehicle.Powertrain.FuelSystem.RelativeLevel": 77, "Vehicle.Exterior.AirTemperature": -3}).as_object().unwrap() {
            assert!(livi_core_proto::vss::check(path, value).is_ok(), "{path}");
        }
        feed.forget();
        assert!(feed.changed(&car(6.0, 307.0, -3.0), 61.0, t).is_some());
        let mut offer = |v: serde_json::Value| feed.offer(v.as_object().unwrap().clone());
        assert_eq!(offer(serde_json::json!({"a": null, "b": true})), Some(serde_json::json!({"b": true})), "what was never known is not news");
        assert_eq!(offer(serde_json::json!({"a": null, "b": true})), None);
        assert_eq!(offer(serde_json::json!({"b": null})), Some(serde_json::json!({"b": null})));
    }

    /// The heading says what is wrong, on every page; the title alone: all is well.
    #[test]
    fn the_heading_says_what_is_known() {
        let art = Art::load().expect("the pictures");
        for look in looks() {
            let heading = |live, v: Values| {
                let mut drawn = Drawn::default();
                art.draw(live, look, &v, &mut drawn, &mut Memory(vec![0; W * H]));
                drawn.note
            };
            let off = Values { off: true, fuel: Some(47.0), ..Values::default() };
            if look.view == View::Timers {
                assert_eq!((heading(true, off), heading(true, Values::default())), (None, None), "it says so below");
                assert_eq!((heading(false, off), heading(true, Values { flat: true, ..off })), (Some(1), Some(FLAT_TYRE)));
                continue;
            }
            assert_eq!((heading(true, demo(1.0)), heading(false, demo(1.0))), (None, Some(1)));
            assert_eq!((heading(true, off), heading(true, Values { flat: true, ..off })), (Some(2), Some(FLAT_TYRE)));
            assert_eq!(heading(true, Values::default()), Some(if look.four { 4 } else { 3 }));
        }
    }

    /// Made-up values only until the car's first; never again after it.
    #[test]
    fn never_made_up_once_the_car_spoke() {
        let mut panel = Panel::default();
        let now = Instant::now();
        assert_eq!(shown(&panel.heard, now, Some(3.0)), (false, demo(3.0)));
        assert_eq!(shown(&panel.heard, now, None), (true, Values::default()), "nor before, on a car");
        let now = Instant::now();
        panel.hear(Readings { rpm: known(900.0, 3, now), ..Readings::default() }, Board::default());
        let v = Values { rpm: Some(900.0), ..Values::default() };
        assert_eq!(shown(&panel.heard, now, Some(3.0)), (true, v));
        assert_eq!(shown(&panel.heard, now + Duration::from_secs(3), Some(3.0)), (true, Values::default()));
    }

    #[test]
    fn the_drivers_numbers() {
        // ark_lcdc_common.h: _IOW('O', 39, 60 bytes), _IOW('O', 41, 16), _IOW('O', 44, 16)
        assert_eq!((INIT_DISPLAY, SET_BLEND, SET_ADDR), (0x403c_4f27, 0x4010_4f29, 0x4010_4f2c));
        assert_eq!((SHOW, HIDE, WAIT_VSYNC, GET_LAYER_ID), (0x4f2b, 0x4f2c, 0x4f26, 0x8004_4f39));
    }

    /// The panel comes up at the edge it is given, goes down before it moves, goes
    /// through its pages, and a file stands in for the display.
    #[test]
    fn the_panel_changes_sides() {
        let path = std::env::temp_dir().join(format!("telemetry-raw-{}", std::process::id()));
        let shared = Arc::new(Shared {
            want: Mutex::default(),
            changed: Condvar::new(),
            layer: Layer::open_raw(&path).unwrap(),
            heard: Heard::default(),
        });
        let mut panel = Panel { shared: Some(shared.clone()), ..Panel::default() };
        let words = || {
            let b = std::fs::read(&path).unwrap();
            [1, 2].map(|i| u32::from_ne_bytes(b[2 * W * H * 4 + i * 4..][..4].try_into().unwrap()))
        };
        // The three marks of the buffer that is shown: which one is amber.
        let mark = || {
            let b = std::fs::read(&path).unwrap();
            let word = |i: usize| u32::from_ne_bytes(b[i * 4..][..4].try_into().unwrap());
            let shown = word(2 * W * H) as usize;
            (0..3).find(|i| word((shown * H + 32) * W + 300 + 23 * i) == AMBER)
        };
        // Wanted before there is a thread to draw it: glass, at once, at either edge.
        for (side, left) in [(Side::Left, 0), (Side::Right, 896)] {
            panel.follow(Some(side));
            assert_eq!(words(), [1, left], "{side:?}");
            let b = std::fs::read(&path).unwrap();
            let word = |i: usize| u32::from_ne_bytes(b[i * 4..][..4].try_into().unwrap());
            let line = over_glass(EDGE as u32);
            assert_eq!(word(2 * W * H), 0);
            assert!((0..W * H).all(|i| word(i) == if i % W == edge(side) { line } else { GLASS }), "{side:?}");
        }
        panel.follow(None);
        assert_eq!(words()[0], 0);
        assert!(!shared.want().drawing);
        let ours = shared.clone();
        std::thread::spawn(move || run(&ours));
        for (side, left) in [(Side::Right, 896), (Side::Left, 0), (Side::Right, 896)] {
            panel.follow(Some(side));
            let until = Instant::now() + Duration::from_secs(5);
            while words() != [1, left] {
                assert!(Instant::now() < until, "{side:?}: {:?}", words());
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        for (page, on) in [(1, true), (2, true), (0, true), (2, false), (1, false)] {
            let begun = Instant::now();
            panel.turn(on);
            while mark() != Some(page) {
                assert!(begun.elapsed() < Duration::from_secs(5), "page {page}: {:?}", mark());
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        panel.follow(None);
        assert_eq!(words()[0], 0, "down before this returns");
        panel.turn(true);
        assert_eq!(shared.want().view, View::Performance, "not while nobody sees it");
        let _ = std::fs::remove_file(&path);
    }

    /// The page that comes first needs its own picture only; the others' follow one by one.
    #[test]
    fn the_first_page_does_not_wait_for_the_others() {
        let art = Art::load().expect("the pictures");
        assert_eq!(art.stills.iter().filter(|s| s.get().is_some()).count(), 0);
        fresh(&art, true, looks()[0], &demo(2.0));
        assert_eq!(art.stills.iter().filter(|s| s.get().is_some()).count(), 1);
        assert_eq!((0..7).filter(|_| art.read_next()).count(), 5);
        for (at, png) in STILLS.into_iter().enumerate() {
            assert!(Still::read(png).is_some_and(|s| s.pixels.len() > 1000), "{at}");
        }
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
