// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The reverse view: what the car's reverse, steering and parking-sensor
//! signals make the framebuffer UI show.
//!
//! The MCU listener writes these lines to the FIFO the keys come from, in the
//! style of the headlight signal (`night.rs`):
//!
//! ```text
//! {"signal":"reverse","on":true}
//! {"signal":"steering","side":0,"step":12}   side 0|1, step 0..=20 (full lock)
//! {"signal":"radar","d":[0,0,0,0,6,6,0,0]}  the 8 raw bytes of MCU frame 16/10
//! {"signal":"camera","shown":2,"own":1,"round":1,"gear":1}   see `camera_switch.rs`
//! ```
//!
//! Nothing here draws. [`Reverse`] keeps what was heard and hands out only
//! what changed since the UI was last told ([`Reverse::changes`]): nothing at
//! all while reverse is off, so a steering or sensor line that arrives then
//! costs no frame. All geometry is computed here as SVG path commands in
//! tight boxes for Slint `Path`s ([`PathBox`]): the guidelines (red, yellow,
//! green), the sensor zones' bands round the car's top view ([`unlit`],
//! fixed, and [`zone_shapes`], the lit ones) and the rear obstacles on the ground of the camera area
//! ([`obstacles`]); the zones are levels 0..=[`LEVELS`].
//!
//! Unproven inputs are configuration ([`Config`]), each with one place that
//! states the assumption: the steering side ([`Config::left_side`]) and the
//! radar bytes ([`RadarMap`]).
//!
//! With a camera driver on the board ([`Camera`]) the camera area is
//! see-through only while the driver says a live picture is on the video
//! layer under the UI; else it stays opaque black.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::camera_switch::{FRONT, Told};

/// Full lock in the listener's steering step.
pub const STEER_STEPS: u8 = 20;
/// Sensor zone levels: 0 nothing, 1 far (green), 2 yellow, 3 orange, 4 near
/// (red); also the number of bands per zone.
pub const LEVELS: u8 = 4;
/// The guidelines' coordinate box (Slint `Path` viewbox) for the camera area.
pub const VIEW_W: f64 = 800.0;
pub const VIEW_H: f64 = 480.0;
/// The sensor panel's coordinate box (the car from above, front up, centred)
/// and its scale; `ui/reverse.slint` places the car drawing by these.
pub const PANEL_W: f64 = 432.0;
pub const PANEL_H: f64 = 480.0;
pub const PX_PER_M: f64 = 58.0;

/// One listener line about reversing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Reverse(bool),
    /// The MCU shows a camera other than the rear one: the front or the side one.
    Other(bool),
    /// Which camera shows, from an MCU that can be asked for one.
    Camera(Told),
    /// `side` as the MCU reports it (which one is left is [`Config::left_side`]).
    Steering { side: u8, step: u8 },
    Radar([u8; 8]),
}

/// The reversing signal in a listener line, if it is one.
pub fn signal(line: &Value) -> Option<Signal> {
    match line["signal"].as_str()? {
        "reverse" => line["on"].as_bool().map(Signal::Reverse),
        "othercam" => line["on"].as_bool().map(Signal::Other),
        "camera" => {
            let byte = |key: &str| line[key].as_u64().and_then(|n| u8::try_from(n).ok());
            Some(Signal::Camera(Told { shown: byte("shown")?, own: byte("own")?, round: byte("round")?, gear: byte("gear")? }))
        }
        "steering" => {
            let side = line["side"].as_u64().filter(|s| *s <= 1)? as u8;
            let step = line["step"].as_u64()?.min(u64::from(STEER_STEPS)) as u8;
            Some(Signal::Steering { side, step })
        }
        "radar" => {
            let d = line["d"].as_array().filter(|d| d.len() == 8)?;
            let mut raw = [0u8; 8];
            for (out, v) in raw.iter_mut().zip(d) {
                *out = u8::try_from(v.as_u64()?).ok()?;
            }
            Some(Signal::Radar(raw))
        }
        _ => None,
    }
}

/// How the 8 radar bytes (MCU frame 16/10) map to zones and distances.
///
/// Seen on the unit (2026-12-07, reversing towards a wall): bytes 4..7 carried
/// `03 02 03 02`, `04 03 04 03`, `00 06 00 06`, `00 05 00 05`, `00 02 03 02`,
/// `05 04 00 04`; bytes 0..3 only now and then (`05 00 00 00`, `04 00 00 00`,
/// `00 00 04 04`, `00 00 05 05`). So **bytes 0..3 are the front, 4..7 the
/// rear** (`front_first`, the default), 0 = nothing, values 2..6 seen, and
/// smaller very likely closer (the wall was near).
///
/// NOT PROVEN: the zone order within a group. In the rear patterns bytes 1
/// and 3 are equal and the smaller (closer), bytes 0 and 2 equal or 0: in
/// front of a flat wall the inner sensors are the closer and the corners may
/// see nothing, so bytes 1 and 3 are taken as the inner zones and 0 and 2 as
/// the outer ones, left before right: byte 0 outer-left, 1 inner-left,
/// 2 outer-right, 3 inner-right (`order`, one table for both groups). Which
/// side is left is a guess too; one test with an obstacle at one corner
/// settles both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RadarMap {
    /// The first four bytes are the front zones (default: true, seen).
    pub front_first: bool,
    /// The zone position of byte i of a group: 0 outer-left, 1 inner-left,
    /// 2 inner-right, 3 outer-right (default `[0, 1, 3, 2]`, unproven).
    pub order: [u8; 4],
    /// A smaller nonzero value is a closer obstacle (default: true).
    pub smaller_is_closer: bool,
    /// The far end of the scale: values from this on are the farthest step
    /// (default 6, so 1..2 red, 3 orange, 4..5 yellow, 6 and more green).
    pub max: u8,
    /// Centimetres per distance step, for drawing obstacles on the ground
    /// (default 25: 2 = 0.5 m, 6 = 1.5 m; a guess).
    pub step_cm: u8,
}

impl Default for RadarMap {
    fn default() -> Self {
        Self {
            front_first: true,
            order: [0, 1, 3, 2],
            smaller_is_closer: true,
            max: 6,
            step_cm: 25,
        }
    }
}

/// Parses `--radar-order`: four distinct positions 0..=3, e.g. `0,1,3,2`.
pub fn parse_order(text: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut seen = [false; 4];
    let mut parts = text.split(',');
    for o in &mut out {
        let v: u8 = parts.next()?.trim().parse().ok()?;
        if v > 3 || seen[usize::from(v)] {
            return None;
        }
        seen[usize::from(v)] = true;
        *o = v;
    }
    parts.next().is_none().then_some(out)
}

impl RadarMap {
    /// The distance step of a raw byte: 0 nothing, 1 (nearest) ..= `max`.
    pub fn step(&self, raw: u8) -> u8 {
        if raw == 0 {
            return 0;
        }
        let max = self.max.max(1);
        let v = raw.min(max);
        if self.smaller_is_closer { v } else { max + 1 - v }
    }

    /// The level (0..=[`LEVELS`], [`LEVELS`] nearest) a raw byte is shown at:
    /// steps 1..=max split evenly into the levels, nearest first.
    pub fn level(&self, raw: u8) -> u8 {
        let step = self.step(raw);
        if step == 0 {
            return 0;
        }
        let max = u32::from(self.max.max(1));
        LEVELS - (u32::from(step - 1) * u32::from(LEVELS) / max) as u8
    }

    /// Metres from the bumper for a distance step (drawing only).
    pub fn metres(&self, step: u8) -> f64 {
        f64::from(step) * f64::from(self.step_cm) / 100.0
    }

    /// Levels and rear steps by zone position (outer-left, inner-left,
    /// inner-right, outer-right).
    pub fn zones(&self, raw: &[u8; 8]) -> Zones {
        let place = |group: &[u8], f: &dyn Fn(u8) -> u8| {
            let mut out = [0u8; 4];
            for (byte, &value) in group.iter().enumerate() {
                out[usize::from(self.order[byte] & 3)] = f(value);
            }
            out
        };
        let (front, rear) = if self.front_first {
            (&raw[0..4], &raw[4..8])
        } else {
            (&raw[4..8], &raw[0..4])
        };
        Zones {
            front: place(front, &|v| self.level(v)),
            rear: place(rear, &|v| self.level(v)),
            rear_steps: place(rear, &|v| self.step(v)),
        }
    }
}

/// Sensor levels per zone position (outer-left, inner-left, inner-right,
/// outer-right), and the rear distance steps (for the camera area).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Zones {
    pub front: [u8; 4],
    pub rear: [u8; 4],
    pub rear_steps: [u8; 4],
}

impl Zones {
    /// The panel's slots: front 0..3, rear 4..7.
    pub fn levels(&self) -> [u8; 8] {
        let mut out = [0u8; 8];
        out[..4].copy_from_slice(&self.front);
        out[4..].copy_from_slice(&self.rear);
        out
    }
}

/// Choices that are not proven or are for later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// The MCU's steering `side` that means the wheel is turned left
    /// (default 0, seen on the unit).
    pub left_side: u8,
    /// The car's parking sensors are drawn. The PCM 3.0's MCU
    /// reads none and reports zeros or leftovers, which would look like a
    /// free path. Off, radar lines are ignored.
    pub sensors: bool,
    /// The radar bytes' meaning.
    pub radar: RadarMap,
    /// The camera area is left transparent, for an analogue camera shown on
    /// the video layer under the UI; otherwise it is opaque black (default,
    /// until that layer exists).
    pub see_through: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            left_side: 0,
            sensors: false,
            radar: RadarMap::default(),
            see_through: false,
        }
    }
}

/// `--reverse-camera FILE`: the camera driver's flag (OpenP2000's ark-revcam,
/// `/sys/devices/platform/p2000-revcam/showing`), "1" while a live camera
/// picture is on the video layer under the UI. While reversing the camera
/// area is see-through only then, so it is never a hole onto a layer without
/// a picture; a file that cannot be read counts as no picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Camera {
    path: Option<PathBuf>,
    live: bool,
    picture: Option<[i32; 4]>,
}

impl Camera {
    /// How often the core loop reads the file while reversing.
    pub const POLL_MS: u64 = 100;
    /// The same while the view waits for its first picture.
    pub const START_POLL_MS: u64 = 30;

    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path, ..Self::default() }
    }

    /// A driver's file was given.
    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }

    /// The last reading: a live picture is under the camera area.
    pub fn live(&self) -> bool {
        self.live
    }

    /// Reads the file while reversing (outside reverse: no picture, no
    /// read). True if the reading changed.
    pub fn update(&mut self, reversing: bool) -> bool {
        let live = reversing && self.path.as_deref().is_some_and(showing);
        let changed = std::mem::replace(&mut self.live, live) != live;
        if changed {
            self.picture = self.path.as_deref().filter(|_| live).and_then(picture);
        }
        changed
    }

    /// Where the driver has the whole picture on the panel (x, y, width,
    /// height; beyond the panel when it is cut), while it is live: the guide
    /// lines follow it. `None` from a driver that does not say.
    pub fn picture(&self) -> Option<[i32; 4]> {
        self.picture
    }
}

/// The driver's flag: its first byte is '1'.
fn showing(path: &Path) -> bool {
    let mut b = [0u8; 1];
    std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut b))
        .is_ok_and(|n| n == 1 && b[0] == b'1')
}

/// The driver's `picture` beside its flag, "x y width height".
fn picture(flag: &Path) -> Option<[i32; 4]> {
    let text = std::fs::read_to_string(flag.with_file_name("picture")).ok()?;
    let v: Vec<i32> = text.split_whitespace().map(|n| n.parse().ok()).collect::<Option<_>>()?;
    <[i32; 4]>::try_from(v).ok().filter(|[_, _, w, h]| *w > 0 && *h > 0)
}

/// A path in a tight box of a view: the box in view units and the commands
/// relative to its top-left corner (the software renderer rasterises a path
/// over its whole box). Empty commands: nothing to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub commands: String,
}

impl PathBox {
    /// Polylines (closed: polygons) in view units.
    fn of(subpaths: &[Vec<(f64, f64)>], closed: bool) -> Self {
        let points = || subpaths.iter().filter(|p| p.len() >= 2).flatten();
        let Some(&(x0, y0)) = points().next() else {
            return Self::default();
        };
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (x0, y0, x0, y0);
        for &(x, y) in points() {
            (min_x, min_y) = (min_x.min(x), min_y.min(y));
            (max_x, max_y) = (max_x.max(x), max_y.max(y));
        }
        let (min_x, min_y) = (min_x.floor(), min_y.floor());
        let (w, h) = ((max_x.ceil() - min_x).max(1.0), (max_y.ceil() - min_y).max(1.0));
        let mut commands = String::new();
        for sub in subpaths.iter().filter(|p| p.len() >= 2) {
            polyline(&mut commands, sub.iter().map(|&(x, y)| (x - min_x, y - min_y)));
            if closed {
                commands.push_str(" Z");
            }
        }
        Self {
            x: min_x as f32,
            y: min_y as f32,
            w: w as f32,
            h: h as f32,
            commands,
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// The three guideline paths in the [`VIEW_W`] x [`VIEW_H`] camera box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guides {
    pub red: PathBox,
    pub yellow: PathBox,
    pub green: PathBox,
}

/// A path coloured as a zone's level: the lit bands of a zone round the car,
/// or a rear obstacle drawn on the ground of the camera area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub path: PathBox,
    pub level: u8,
}

/// What the UI is to be told now; `None`: unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub shown: Option<bool>,
    /// The picture is the front camera's.
    pub front: Option<bool>,
    pub guides: Option<Guides>,
    /// The lit bands of each zone by panel slot (front 0..3, rear 4..7).
    pub zones: Option<[Shape; 8]>,
    /// The rear obstacles by zone position.
    pub obstacles: Option<[Shape; 4]>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.shown.is_none()
            && self.front.is_none()
            && self.guides.is_none()
            && self.zones.is_none()
            && self.obstacles.is_none()
    }
}

/// How long the page before stays up at most while the camera starts (0.25 to 0.65 s from the
/// reverse input to its first picture on the car, 2026-12-31); then the view comes without it.
pub const CAMERA_WAIT: Duration = Duration::from_millis(800);

/// What was heard, and what the UI was last told.
#[derive(Debug, Default)]
pub struct Reverse {
    pub cfg: Config,
    /// The gear is in reverse (the listener's last `reverse` line).
    gear: bool,
    /// The front or side camera is up (the listener's last `othercam` line).
    other: bool,
    /// What an MCU said that can be asked for a camera. It goes before the two above: while the
    /// front camera stays on after reverse, `reverse` ends only with it.
    camera: Option<Told>,
    /// The other camera was asked for while the view was up.
    swapped: bool,
    /// Since when the view is wanted, and whether it still waits for the camera's picture.
    since: Option<Instant>,
    waiting: bool,
    /// "Automatic on reverse gear" (core's `autoSwitchOnReverse`) is off:
    /// reverse gear does not bring the view up.
    auto_off: bool,
    /// "Reverse Guidelines" is off: no lines.
    no_guides: bool,
    /// "Reverse radar" is off: no sensor zones and no obstacles.
    no_radar: bool,
    /// Signed steering step, positive = wheel turned left.
    steer: i32,
    raw: [u8; 8],
    told_shown: bool,
    told_front: bool,
    /// The step the lines were drawn for; inside, `None`: no lines.
    told_steer: Option<Option<i32>>,
    told_levels: Option<[u8; 8]>,
    told_rear: Option<[u8; 4]>,
}

impl Reverse {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            ..Self::default()
        }
    }

    pub fn heard(&mut self, signal: Signal) {
        match signal {
            Signal::Reverse(on) => self.gear = on,
            Signal::Other(on) => self.other = on,
            Signal::Camera(told) => self.camera = Some(told),
            Signal::Steering { side, step } => {
                let step = i32::from(step.min(STEER_STEPS));
                self.steer = if side == self.cfg.left_side { step } else { -step };
            }
            Signal::Radar(raw) if self.cfg.sensors && !self.no_radar => self.raw = raw,
            Signal::Radar(_) => {}
        }
    }

    /// Whether reverse gear brings the view up ("Automatic on reverse gear",
    /// core's `autoSwitchOnReverse`, on by default). Turned off while the
    /// view is up, it goes down; turned on in reverse, it comes up.
    pub fn set_auto(&mut self, on: bool) {
        self.auto_off = !on;
    }

    /// What Settings > Car has on: "Reverse Guidelines" and "Reverse radar". The MCU gets
    /// both choices too, but what is drawn is decided here.
    pub fn set_drawn(&mut self, guides: bool, radar: bool) {
        (self.no_guides, self.no_radar) = (!guides, !radar);
        if !radar {
            // (an old obstacle is not to come back with the switch)
            self.raw = [0; 8];
        }
    }

    /// The MCU starts anew: what it said of its cameras is over.
    pub fn forget_camera(&mut self) {
        self.camera = None;
    }

    /// The other camera is asked for.
    pub fn swap(&mut self) {
        self.swapped = true;
    }

    /// The car is in reverse, whether the view is shown or not.
    pub fn gear(&self) -> bool {
        self.camera.map_or(self.gear, |c| c.reverse())
    }

    /// The view is asked for: reverse gear or another camera, and the automatic switch on, or
    /// a camera the driver opened.
    pub fn wanted(&self) -> bool {
        let opened = self.camera.is_some_and(|c| c.shown != 0 && c.own == 0);
        let up = self.camera.map_or(self.gear, |c| c.shown != 0);
        opened || (up || self.other) && !self.auto_off
    }

    /// The view is to be shown: it is asked for, and does not wait for the camera.
    pub fn on(&self) -> bool {
        self.wanted() && !self.waiting
    }

    /// Lets the view wait for the camera's first picture, [`CAMERA_WAIT`] at most, so that
    /// no black screen comes before it. `camera`: there is a driver; `live`: it has a picture.
    /// A view that is up stays up.
    pub fn wait(&mut self, camera: bool, live: bool, now: Instant) {
        if !self.wanted() {
            (self.since, self.waiting, self.swapped) = (None, false, false);
            return;
        }
        let since = *self.since.get_or_insert(now);
        self.waiting = camera && !live && !self.told_shown && now.saturating_duration_since(since) < CAMERA_WAIT;
    }

    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// It has waited long enough.
    pub fn waited(&self, now: Instant) -> bool {
        self.waiting && self.since.is_some_and(|since| now.saturating_duration_since(since) >= CAMERA_WAIT)
    }

    /// The view is up for the front or side camera: its picture alone. The lines, the
    /// obstacles and the sensor display are for what is behind the car.
    pub fn other(&self) -> bool {
        self.wanted() && self.camera.filter(|c| c.shown != 0).map_or(!self.gear(), |c| c.shown == FRONT)
    }

    /// The camera's driver is to show the picture also without the reverse input.
    pub fn force(&self) -> bool {
        self.wanted() && (self.other() || !self.gear() || self.swapped)
    }

    /// The sensor display is drawn: in reverse also beside the front camera's picture.
    pub fn radar(&self) -> bool {
        !self.no_radar && (!self.other() || self.gear())
    }

    /// Signed steering step, positive = left.
    #[cfg(test)]
    pub fn steer(&self) -> i32 {
        self.steer
    }

    /// What changed for the UI since the last call. While reverse is off
    /// only the hiding is passed on; the newest steering and sensors are
    /// passed on when it comes on.
    pub fn changes(&mut self) -> Changes {
        let mut out = Changes::default();
        let on = self.on();
        if on != self.told_shown {
            out.shown = Some(on);
            self.told_shown = on;
        }
        if !on {
            return out;
        }
        let front = self.other() && self.camera.is_some_and(|c| c.shown == FRONT);
        if front != self.told_front {
            out.front = Some(front);
            self.told_front = front;
        }
        let steer = (!self.no_guides && !self.other()).then_some(self.steer);
        if self.told_steer != Some(steer) {
            out.guides = Some(steer.map(guides).unwrap_or_default());
            self.told_steer = Some(steer);
        }
        if !self.cfg.sensors {
            return out;
        }
        let zones = self.cfg.radar.zones(if !self.radar() { &[0; 8] } else { &self.raw });
        if self.told_levels != Some(zones.levels()) {
            out.zones = Some(zone_shapes(&zones.levels()));
            self.told_levels = Some(zones.levels());
        }
        // (on the ground of the rear camera's picture)
        let zones = if self.other() { self.cfg.radar.zones(&[0; 8]) } else { zones };
        if self.told_rear != Some(zones.rear_steps) {
            out.obstacles = Some(obstacles(&self.cfg.radar, &zones));
            self.told_rear = Some(zones.rear_steps);
        }
        out
    }
}

/// The car and camera the guidelines are drawn for. A mid-size sedan
/// with a camera in the rear bumper; the camera numbers are
/// plausible guesses (tune against the stock images, `reversingtrack`
/// partition, or a picture of the real camera).
mod car {
    pub const LENGTH: f64 = 4.53;
    /// Rear axle to camera (the camera is behind the axle), metres.
    pub const OVERHANG: f64 = 1.0;
    pub const WHEELBASE: f64 = 2.76;
    /// Half the width the lines mark (car width 1.82 m).
    pub const HALF_TRACK: f64 = 0.9;
    /// Front wheel angle at full lock, radians (about an 11 m turning circle).
    pub const MAX_WHEEL: f64 = 0.51;
    pub const CAMERA_HEIGHT: f64 = 1.0;
    /// Camera pitch below the horizon, radians.
    pub const PITCH: f64 = 30.0 * std::f64::consts::PI / 180.0;
    /// Horizontal field of view of the drawn area, radians.
    pub const FOV: f64 = 120.0 * std::f64::consts::PI / 180.0;
    /// Where the lines start and their red/yellow/green ends, metres behind
    /// the camera.
    pub const START: f64 = 0.25;
    pub const MARKS: [f64; 3] = [1.0, 2.0, 3.5];
    /// Length of the inward tick at each mark, metres.
    pub const TICK: f64 = 0.25;
}

/// The sensor zones' shape: annular sectors round a centre this far inside
/// the bumper (metres), so the bands are flat arcs that wrap round the
/// corners. Used both round the car's top view and on the ground behind it.
mod pdc {
    pub const CENTRE_IN: f64 = 1.6;
    /// Zone edges, degrees from straight ahead/behind, left negative: the
    /// inner zones meet the outer ones where the arc at the bumper is
    /// 0.45 m off the centre line, the outer ones wrap to 40 degrees.
    pub const EDGES: [f64; 5] = [-40.0, -15.7, 0.0, 15.7, 40.0];
    /// Half the gap left between zones, degrees.
    pub const HALF_GAP: f64 = 0.8;
    /// Band b (1 far ..= 4 near) covers this distance from the bumper's arc
    /// (metres): the near band is next to the car.
    pub fn band(b: u8) -> (f64, f64) {
        let from = 0.12 + f64::from(super::LEVELS - b.clamp(1, super::LEVELS)) * 0.32;
        (from, from + 0.26)
    }
    /// Half the depth of an obstacle's bar on the ground, metres.
    pub const BAR: f64 = 0.06;
    /// Ground drawn in the camera area only from here behind it, metres.
    pub const Z_MIN: f64 = 0.15;
}

/// Path curvature (1/m, positive = towards the left) for a signed step.
pub fn curvature(steer: i32) -> f64 {
    let wheel = f64::from(steer.clamp(-20, 20)) / f64::from(STEER_STEPS) * car::MAX_WHEEL;
    wheel.tan() / car::WHEELBASE
}

/// Ground point (lateral x, positive right; z, metres behind the camera)
/// that the point `offset` metres right of the centre of the rear bumper
/// reaches after the car has reversed `s` metres with curvature `k`.
///
/// The car turns about a centre on the rear axle line (`OVERHANG` ahead of
/// the camera), so a bumper corner swings out as well as back.
fn ground(k: f64, offset: f64, s: f64) -> (f64, f64) {
    if k.abs() < 1e-6 {
        return (offset, s);
    }
    // From the turn centre (-1/k, -OVERHANG) to the point.
    let (rx, rz) = (1.0 / k + offset, car::OVERHANG);
    let phi = s * k;
    let (sin, cos) = phi.sin_cos();
    (-1.0 / k + rx * cos - rz * sin, -car::OVERHANG + rx * sin + rz * cos)
}

/// The view-box position of a ground point (mirror view: the car's left on
/// the left, as the stock camera picture).
fn project((x, z): (f64, f64)) -> (f64, f64) {
    let f = (VIEW_W / 2.0) / (car::FOV / 2.0).tan();
    let (sin, cos) = car::PITCH.sin_cos();
    let depth = (car::CAMERA_HEIGHT * sin + z * cos).max(0.05);
    let up = -car::CAMERA_HEIGHT * cos + z * sin;
    (VIEW_W / 2.0 + f * x / depth, VIEW_H / 2.0 - f * up / depth)
}

fn polyline(out: &mut String, points: impl IntoIterator<Item = (f64, f64)>) {
    for (i, (x, y)) in points.into_iter().enumerate() {
        let cmd = if i == 0 { 'M' } else { 'L' };
        if !out.is_empty() {
            out.push(' ');
        }
        let _ = write!(out, "{cmd} {x:.1} {y:.1}");
    }
}

/// The guidelines for a signed steering step: each side's line from the
/// bumper to the last mark, cut at the marks into red, yellow and green, with
/// an inward tick at the end of each piece.
pub fn guides(steer: i32) -> Guides {
    let k = curvature(steer);
    let mut pieces: [Vec<Vec<(f64, f64)>>; 3] = Default::default();
    let mut from = car::START;
    for (piece, &to) in pieces.iter_mut().zip(&car::MARKS) {
        let steps = ((to - from) / 0.15).ceil().max(1.0) as usize;
        for side in [-1.0, 1.0] {
            let offset = side * car::HALF_TRACK;
            piece.push(
                (0..=steps)
                    .map(|i| {
                        let s = from + (to - from) * i as f64 / steps as f64;
                        project(ground(k, offset, s))
                    })
                    .collect(),
            );
            let inward = offset - side * car::TICK;
            piece.push(vec![
                project(ground(k, offset, to)),
                project(ground(k, inward, to)),
            ]);
        }
        from = to;
    }
    let [red, yellow, green] = pieces.map(|p| PathBox::of(&p, false));
    Guides { red, yellow, green }
}

/// Points of the arc of radius `r` from angle `a0` to `a1` (degrees) round
/// `centre`, through `point(centre, r, angle)`.
fn arc(a0: f64, a1: f64, mut point: impl FnMut(f64) -> (f64, f64)) -> Vec<(f64, f64)> {
    let n = ((a1 - a0).abs() / 3.0).ceil().max(2.0) as usize;
    (0..=n)
        .map(|i| point((a0 + (a1 - a0) * i as f64 / n as f64).to_radians()))
        .collect()
}

/// An annular sector from radius `r0` to `r1`, angles `a0..a1`, as a polygon.
fn sector(a0: f64, a1: f64, r0: f64, r1: f64, at: impl Fn(f64, f64) -> (f64, f64)) -> Vec<(f64, f64)> {
    let mut ring = arc(a0, a1, |t| at(r1, t));
    ring.extend(arc(a1, a0, |t| at(r0, t)));
    ring
}

/// The sector of band `band` (1 far ..= [`LEVELS`] near) of zone `slot`
/// (front 0..3, rear 4..7, each outer-left, inner-left, inner-right,
/// outer-right) round the car's top view, in the [`PANEL_W`] x [`PANEL_H`]
/// box.
fn band_ring(slot: u8, band: u8) -> Vec<(f64, f64)> {
    // Car frame: x right, y forward from the car's centre; front zones
    // round a centre inside the front bumper, rear ones the rear.
    let sign = if slot < 4 { 1.0 } else { -1.0 };
    let centre_y = sign * (car::LENGTH / 2.0 - pdc::CENTRE_IN);
    let at = |r: f64, t: f64| {
        let (x, y) = (r * t.sin(), centre_y + sign * r * t.cos());
        (PANEL_W / 2.0 + x * PX_PER_M, PANEL_H / 2.0 - y * PX_PER_M)
    };
    let zone = usize::from(slot % 4);
    let (a0, a1) = (pdc::EDGES[zone] + pdc::HALF_GAP, pdc::EDGES[zone + 1] - pdc::HALF_GAP);
    let (d0, d1) = pdc::band(band);
    sector(a0, a1, pdc::CENTRE_IN + d0, pdc::CENTRE_IN + d1, at)
}

/// Every band of the front and of the rear zones, unlit: one path for each
/// end of the car, fixed. (Few paths: each one costs a rasterisation of its
/// whole box when it is redrawn.)
pub fn unlit() -> [PathBox; 2] {
    [0u8, 4].map(|group| {
        let rings: Vec<_> = (group..group + 4)
            .flat_map(|slot| (1..=LEVELS).map(move |band| band_ring(slot, band)))
            .collect();
        PathBox::of(&rings, true)
    })
}

/// The lit bands of each zone (by slot) for its level: a zone fills inwards
/// from its outer band to the band of the obstacle's distance, all in that
/// distance's colour. Nothing for a zone at level 0.
pub fn zone_shapes(levels: &[u8; 8]) -> [Shape; 8] {
    std::array::from_fn(|slot| {
        let level = levels[slot].min(LEVELS);
        let rings: Vec<_> = (1..=level).map(|band| band_ring(slot as u8, band)).collect();
        Shape {
            path: PathBox::of(&rings, true),
            level,
        }
    })
}

/// The rear obstacles on the ground of the camera area, by zone position:
/// for each rear zone with an obstacle, a bar along the zone's arc at the
/// step's distance (`RadarMap::metres`), projected as the guidelines are, so
/// it shows where the obstacle is against the lines. Nothing for a zone that
/// sees nothing, or whose bar lies where the camera does not see.
pub fn obstacles(map: &RadarMap, zones: &Zones) -> [Shape; 4] {
    std::array::from_fn(|zone| {
        let step = zones.rear_steps[zone];
        if step == 0 {
            return Shape::default();
        }
        let r = pdc::CENTRE_IN + map.metres(step);
        let (r0, r1) = (r - pdc::BAR, r + pdc::BAR);
        // Camera frame: x right, z behind the camera at the bumper; the arc
        // is cut where it comes nearer than Z_MIN.
        let near = (pdc::CENTRE_IN + pdc::Z_MIN) / r0;
        if near >= 1.0 {
            return Shape::default();
        }
        let limit = near.acos().to_degrees();
        let a0 = (pdc::EDGES[zone] + pdc::HALF_GAP).max(-limit);
        let a1 = (pdc::EDGES[zone + 1] - pdc::HALF_GAP).min(limit);
        if a1 - a0 < 1.0 {
            return Shape::default();
        }
        let ring = sector(a0, a1, r0, r1, |r, t| {
            project((r * t.sin(), -pdc::CENTRE_IN + r * t.cos()))
        });
        Shape {
            path: PathBox::of(&[ring], true),
            level: zones.rear[zone],
        }
    })
}

/// The end point of the outer line pair at the last mark, for tests: (left x,
/// right x, y).
#[cfg(test)]
fn far_ends(steer: i32) -> (f64, f64, f64) {
    let k = curvature(steer);
    let last = car::MARKS[2];
    let (lx, y) = project(ground(k, -car::HALF_TRACK, last));
    let (rx, _) = project(ground(k, car::HALF_TRACK, last));
    (lx, rx, y)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The numbers of a box's commands, as absolute view coordinates.
    fn points(b: &PathBox) -> Vec<(f64, f64)> {
        let n: Vec<f64> = b.commands.split(' ').filter_map(|t| t.parse().ok()).collect();
        n.chunks(2)
            .map(|xy| (xy[0] + f64::from(b.x), xy[1] + f64::from(b.y)))
            .collect()
    }

    #[test]
    fn the_camera_area_opens_only_while_the_driver_shows_a_picture() {
        let dir = std::env::temp_dir().join(format!("openp2000-revcam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("showing");
        let mut cam = Camera::new(Some(file.clone()));
        assert!(cam.enabled());
        // No file (no driver): no picture.
        assert!(!cam.update(true));
        assert!(!cam.live());
        std::fs::write(&file, "0\n").unwrap();
        assert!(!cam.update(true));
        std::fs::write(&file, "1\n").unwrap();
        assert!(cam.update(true), "a picture opens the area");
        assert!(cam.live());
        assert_eq!(cam.picture(), None, "a driver that does not say where");
        assert!(!cam.update(true), "unchanged");
        // Leaving reverse closes it, whatever the file says.
        assert!(cam.update(false));
        assert!(!cam.live());
        assert!(!cam.update(false));
        // Lost mid-reverse.
        std::fs::write(dir.join("picture"), "0 -240 1280 960\n").unwrap();
        assert!(cam.update(true));
        assert_eq!(cam.picture(), Some([0, -240, 1280, 960]));
        std::fs::write(&file, "0\n").unwrap();
        assert!(cam.update(true));
        assert!(!cam.live());
        assert_eq!(cam.picture(), None);
        std::fs::write(&file, "").unwrap();
        assert!(!cam.update(true), "an empty file is no picture");
        std::fs::remove_dir_all(&dir).unwrap();
        // Without the switch: never.
        let mut none = Camera::new(None);
        assert!(!none.enabled());
        assert!(!none.update(true));
        assert!(!none.live());
    }

    #[test]
    fn signals_are_told_apart_from_keys_and_other_signals() {
        assert_eq!(
            signal(&json!({"signal":"reverse","on":true})),
            Some(Signal::Reverse(true))
        );
        assert_eq!(
            signal(&json!({"signal":"steering","side":1,"step":7})),
            Some(Signal::Steering { side: 1, step: 7 })
        );
        // Beyond full lock counts as full lock; an unknown side is ignored.
        assert_eq!(
            signal(&json!({"signal":"steering","side":0,"step":99})),
            Some(Signal::Steering { side: 0, step: 20 })
        );
        assert_eq!(signal(&json!({"signal":"steering","side":2,"step":3})), None);
        assert_eq!(
            signal(&json!({"signal":"radar","d":[0,0,0,0,6,6,0,0]})),
            Some(Signal::Radar([0, 0, 0, 0, 6, 6, 0, 0]))
        );
        assert_eq!(signal(&json!({"signal":"radar","d":[0,0,0]})), None);
        assert_eq!(signal(&json!({"signal":"radar","d":[0,0,0,0,0,0,0,300]})), None);
        assert_eq!(signal(&json!({"signal":"headlight","on":true})), None);
        assert_eq!(signal(&json!({"key":"Left","pressed":true})), None);
    }

    #[test]
    fn radar_levels_follow_the_documented_scale() {
        let m = RadarMap::default();
        assert_eq!(m.level(0), 0);
        // 2 (the nearest seen) is red, 6 and beyond green.
        assert_eq!([1, 2, 3, 4, 5, 6, 7, 200].map(|v| m.level(v)), [4, 4, 3, 2, 2, 1, 1, 1]);
        assert_eq!(m.step(200), 6, "beyond max counts as max");
        assert!((m.metres(2) - 0.5).abs() < 1e-9);
        let larger = RadarMap { smaller_is_closer: false, ..m };
        assert_eq!(larger.level(1), 1);
        assert_eq!(larger.level(6), LEVELS);
        for max in 1..=20 {
            let m = RadarMap { max, ..m };
            let l = RadarMap { max, ..larger };
            for raw in 1..=255 {
                assert!((1..=LEVELS).contains(&m.level(raw)), "{max} {raw}");
                assert!((1..=LEVELS).contains(&l.level(raw)), "{max} {raw}");
            }
        }
    }

    #[test]
    fn the_first_four_bytes_are_the_front_by_default() {
        let m = RadarMap::default();
        assert!(m.front_first);
        // A wall behind the car (seen): only the rear zones; the inner ones
        // (bytes 1 and 3) the closer.
        let z = m.zones(&[0, 0, 0, 0, 3, 2, 3, 2]);
        assert_eq!(z.front, [0, 0, 0, 0]);
        assert_eq!(z.rear, [3, 4, 4, 3]);
        assert_eq!(z.rear_steps, [3, 2, 2, 3]);
        // Seen as well: one front corner and the interleaved rear pattern.
        let z = m.zones(&[5, 0, 0, 0, 0, 6, 0, 6]);
        assert_eq!(z.front, [2, 0, 0, 0]);
        assert_eq!(z.rear, [0, 1, 1, 0]);
        assert_eq!(z.levels(), [2, 0, 0, 0, 0, 1, 1, 0]);
        // Each assumption flips in one place.
        let swapped = RadarMap { front_first: false, ..m };
        let z = swapped.zones(&[0, 0, 0, 0, 3, 2, 3, 2]);
        assert_eq!((z.front, z.rear), ([3, 4, 4, 3], [0, 0, 0, 0]));
        let straight = RadarMap { order: [0, 1, 2, 3], ..m };
        assert_eq!(straight.zones(&[0, 0, 0, 0, 3, 2, 3, 2]).rear, [3, 4, 3, 4]);
    }

    #[test]
    fn the_zone_order_flag_takes_a_permutation() {
        assert_eq!(parse_order("0,1,3,2"), Some([0, 1, 3, 2]));
        assert_eq!(parse_order("3, 2, 1, 0"), Some([3, 2, 1, 0]));
        assert_eq!(parse_order("0,1,1,2"), None);
        assert_eq!(parse_order("0,1,2"), None);
        assert_eq!(parse_order("0,1,2,3,0"), None);
        assert_eq!(parse_order("0,1,2,4"), None);
    }

    #[test]
    fn the_steering_side_is_a_flag() {
        let mut r = Reverse::default();
        r.heard(Signal::Steering { side: 0, step: 5 });
        assert_eq!(r.steer(), 5);
        r.heard(Signal::Steering { side: 1, step: 5 });
        assert_eq!(r.steer(), -5);
        let mut flipped = Reverse::new(Config {
            left_side: 1,
            ..Config::default()
        });
        flipped.heard(Signal::Steering { side: 1, step: 5 });
        assert_eq!(flipped.steer(), 5);
    }

    #[test]
    fn straight_lines_are_symmetric_and_narrow_with_distance() {
        let (l, r, y) = far_ends(0);
        assert!((l + r - VIEW_W).abs() < 0.01, "{l} {r}");
        let near = project(ground(0.0, -car::HALF_TRACK, car::START));
        assert!(near.0 < l && near.1 > y, "lines converge upwards");
        // The start is on screen near the bottom.
        assert!(near.1 > VIEW_H * 0.8 && near.1 <= VIEW_H + 1.0, "{near:?}");
        assert!(near.0 > 0.0);
    }

    #[test]
    fn steering_bends_the_lines_towards_its_side() {
        let (l0, r0, _) = far_ends(0);
        let (ll, rl, _) = far_ends(20);
        let (lr, rr, _) = far_ends(-20);
        assert!(ll < l0 - 20.0 && rl < r0 - 20.0, "left lock bends left");
        assert!(lr > l0 + 20.0 && rr > r0 + 20.0, "right lock bends right");
        assert!(far_ends(10).0 > ll && far_ends(10).0 < l0, "half lock lies between");
        assert_ne!(guides(0), guides(1));
        assert_eq!(guides(7), guides(7));
        // Mirror images.
        let (a, b, _) = far_ends(13);
        let (c, d, _) = far_ends(-13);
        assert!((a + d - VIEW_W).abs() < 0.01 && (b + c - VIEW_W).abs() < 0.01);
    }

    #[test]
    fn guides_stay_in_the_camera_area_and_in_their_boxes() {
        for steer in -20..=20 {
            let g = guides(steer);
            for b in [&g.red, &g.yellow, &g.green] {
                // Two lines and two ticks per piece.
                assert_eq!(b.commands.matches('M').count(), 4, "{b:?}");
                for (x, y) in points(b) {
                    assert!((-1.0..=VIEW_W + 1.0).contains(&x), "{steer}: {b:?}");
                    // The outer corner's start may lie just below the
                    // screen at full lock (clipped there).
                    assert!((-1.0..=VIEW_H * 1.1).contains(&y), "{steer}: {b:?}");
                    assert!(x >= f64::from(b.x) && x <= f64::from(b.x + b.w) + 0.06);
                    assert!(y >= f64::from(b.y) && y <= f64::from(b.y + b.h) + 0.06);
                }
                // A tight box: well under the whole camera area.
                assert!(f64::from(b.w * b.h) < VIEW_W * VIEW_H * 0.7, "{steer}: {b:?}");
            }
        }
    }

    /// Every band as its own box: (box, slot, band).
    fn segments() -> Vec<(PathBox, u8, u8)> {
        (0..8u8)
            .flat_map(|slot| (1..=LEVELS).map(move |band| (PathBox::of(&[band_ring(slot, band)], true), slot, band)))
            .collect()
    }

    #[test]
    fn zone_bands_are_arcs_round_the_bumpers() {
        let segs = segments();
        assert_eq!(segs.len(), 8 * usize::from(LEVELS));
        let car_front = PANEL_H / 2.0 - car::LENGTH / 2.0 * PX_PER_M;
        let car_rear = PANEL_H / 2.0 + car::LENGTH / 2.0 * PX_PER_M;
        let centre_y = |b: &PathBox| f64::from(b.y + b.h / 2.0);
        let centre_x = |b: &PathBox| f64::from(b.x + b.w / 2.0);
        for (b, slot, band) in &segs {
            assert!(!b.is_empty() && (1..=LEVELS).contains(band) && *slot < 8);
            for (x, y) in points(b) {
                assert!((0.0..=PANEL_W).contains(&x) && (0.0..=PANEL_H).contains(&y), "{b:?}");
            }
            // Front bands start ahead of the car's middle, rear ones behind.
            if *slot < 4 {
                assert!(f64::from(b.y) < car_front, "{slot} {band}: {b:?}");
            } else {
                assert!(f64::from(b.y + b.h) > car_rear, "{slot} {band}: {b:?}");
            }
        }
        let find = |slot: u8, band: u8| &segs.iter().find(|s| s.1 == slot && s.2 == band).unwrap().0;
        // The near band is next to the bumper, the far one outside it.
        assert!(centre_y(find(1, 4)) > centre_y(find(1, 1)), "front: far band higher up");
        assert!(centre_y(find(5, 4)) < centre_y(find(5, 1)), "rear: far band lower down");
        // Left zones on the left, in order; front and rear mirror images.
        for group in [0, 4] {
            let xs: Vec<f64> = (0..4).map(|z| centre_x(find(group + z, 2))).collect();
            assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}");
            assert!((xs[0] + xs[3] - PANEL_W).abs() < 1.5 && (xs[1] + xs[2] - PANEL_W).abs() < 1.5);
        }
        assert!((centre_y(find(1, 3)) + centre_y(find(5, 3)) - PANEL_H).abs() < 1.5);
        // The outer zones wrap round the corners: lower than the inner ones.
        assert!(centre_y(find(0, 4)) > centre_y(find(1, 4)));
        // The unlit paths hold every band of their end of the car.
        let [front, rear] = unlit();
        assert_eq!(front.commands.matches('M').count(), 16);
        assert_eq!(rear.commands.matches('M').count(), 16);
        assert!(f64::from(front.y + front.h) < PANEL_H / 2.0 && f64::from(rear.y) > PANEL_H / 2.0);
    }

    #[test]
    fn a_zone_lights_its_outer_bands_down_to_the_distance() {
        let lit = zone_shapes(&[0, 1, 2, 4, 0, 0, 3, 0]);
        let bands = |s: &Shape| s.path.commands.matches('M').count();
        assert_eq!(lit.iter().map(bands).collect::<Vec<_>>(), [0, 1, 2, 4, 0, 0, 3, 0]);
        assert_eq!(lit.iter().map(|s| s.level).collect::<Vec<_>>(), [0, 1, 2, 4, 0, 0, 3, 0]);
        // Level 1 is the outermost band alone; nearer levels add bands
        // towards the bumper (front: downwards).
        let one = &zone_shapes(&[0, 1, 0, 0, 0, 0, 0, 0])[1].path;
        let four = &zone_shapes(&[0, 4, 0, 0, 0, 0, 0, 0])[1].path;
        assert!((one.y - four.y).abs() < 0.01, "same outer edge");
        assert!(four.y + four.h > one.y + one.h + 30.0, "reaches the bumper");
        assert!(zone_shapes(&[0; 8]).iter().all(|s| s.path.is_empty()));
    }

    #[test]
    fn obstacles_are_drawn_only_for_rear_zones_that_see_one() {
        let m = RadarMap::default();
        let none = obstacles(&m, &m.zones(&[0; 8]));
        assert!(none.iter().all(|o| o.path.is_empty()));
        // Front values draw nothing in the camera area.
        let front = obstacles(&m, &m.zones(&[2, 3, 4, 5, 0, 0, 0, 0]));
        assert!(front.iter().all(|o| o.path.is_empty()));
        // Close in the middle: the two inner zones, red, low in the picture.
        let close = obstacles(&m, &m.zones(&[0, 0, 0, 0, 0, 2, 0, 2]));
        assert!(close[0].path.is_empty() && close[3].path.is_empty());
        assert_eq!((close[1].level, close[2].level), (LEVELS, LEVELS));
        for o in &close[1..3] {
            assert!(!o.path.is_empty());
            for (x, y) in points(&o.path) {
                assert!((0.0..=VIEW_W).contains(&x) && (0.0..=VIEW_H * 1.1).contains(&y), "{o:?}");
            }
        }
        assert!(f64::from(close[1].path.x + close[1].path.w) <= VIEW_W / 2.0 + 1.0, "inner-left left");
        assert!(f64::from(close[2].path.x) >= VIEW_W / 2.0 - 1.0, "inner-right right");
        // Farther: higher up the picture (nearer the horizon), green.
        let far = obstacles(&m, &m.zones(&[0, 0, 0, 0, 0, 6, 0, 6]));
        assert_eq!(far[1].level, 1);
        assert!(far[1].path.y + far[1].path.h < close[1].path.y);
        // Between the guidelines' lines when straight: the inner zones lie
        // inside the car's width.
        let (l, r, _) = far_ends(0);
        assert!(f64::from(far[1].path.x) > l - 60.0 && f64::from(far[2].path.x + far[2].path.w) < r + 60.0);
        // The seen wall pattern: all four, the outer ones where the camera
        // sees them.
        let wall = obstacles(&m, &m.zones(&[0, 0, 0, 0, 3, 2, 3, 2]));
        assert!(wall[1..3].iter().all(|o| !o.path.is_empty()));
    }

    #[test]
    fn without_sensors_radar_lines_change_nothing() {
        let mut r = Reverse::default();
        r.heard(Signal::Radar([0, 0, 0, 0, 0, 1, 0, 0]));
        r.heard(Signal::Reverse(true));
        let on = r.changes();
        assert_eq!((on.shown, on.guides), (Some(true), Some(guides(0))));
        assert!(on.zones.is_none() && on.obstacles.is_none());
        r.heard(Signal::Radar([2, 2, 2, 2, 2, 2, 2, 2]));
        assert!(r.changes().is_empty());
        r.heard(Signal::Steering { side: 0, step: 3 });
        assert_eq!(r.changes(), Changes { guides: Some(guides(3)), ..Changes::default() });
    }

    #[test]
    fn only_changes_are_passed_on_and_nothing_while_off() {
        let mut r = Reverse::new(Config { sensors: true, ..Config::default() });
        assert!(r.changes().is_empty());
        // Off: steering and sensors are kept, the UI is not touched.
        r.heard(Signal::Steering { side: 0, step: 4 });
        r.heard(Signal::Radar([0, 0, 0, 0, 0, 1, 0, 0]));
        assert!(r.changes().is_empty());
        r.heard(Signal::Reverse(true));
        let on = r.changes();
        assert_eq!(on.shown, Some(true));
        assert_eq!(on.guides, Some(guides(4)));
        assert_eq!(on.zones.as_ref().unwrap().each_ref().map(|s| s.level), [0, 0, 0, 0, 0, LEVELS, 0, 0]);
        assert!(!on.obstacles.unwrap()[1].path.is_empty());
        // The same again: nothing.
        r.heard(Signal::Reverse(true));
        r.heard(Signal::Steering { side: 0, step: 4 });
        r.heard(Signal::Radar([0, 0, 0, 0, 0, 1, 0, 0]));
        assert!(r.changes().is_empty());
        r.heard(Signal::Steering { side: 0, step: 5 });
        let c = r.changes();
        assert!(c.guides.is_some() && c.zones.is_none() && c.obstacles.is_none() && c.shown.is_none());
        // A front change: the zones, but the rear obstacles stay.
        r.heard(Signal::Radar([3, 0, 0, 0, 0, 1, 0, 0]));
        let c = r.changes();
        assert!(c.zones.is_some() && c.obstacles.is_none());
        r.heard(Signal::Reverse(false));
        assert_eq!(
            r.changes(),
            Changes {
                shown: Some(false),
                ..Changes::default()
            }
        );
        r.heard(Signal::Steering { side: 0, step: 9 });
        assert!(r.changes().is_empty());
        // On again: only what differs from what the UI still holds.
        r.heard(Signal::Reverse(true));
        let again = r.changes();
        assert_eq!(again.shown, Some(true));
        assert_eq!(again.guides, Some(guides(9)));
        assert_eq!(again.zones, None);
        assert_eq!(again.obstacles, None);
    }

    #[test]
    fn what_is_switched_off_is_not_drawn() {
        let wall = Signal::Radar([0, 0, 0, 0, 0, 1, 0, 0]);
        let mut r = Reverse::new(Config { sensors: true, ..Config::default() });
        r.set_drawn(false, true);
        r.heard(Signal::Reverse(true));
        r.heard(wall);
        let on = r.changes();
        assert_eq!((on.shown, on.guides), (Some(true), Some(Guides::default())), "no lines");
        assert!(on.zones.unwrap().iter().any(|z| z.level > 0), "the sensors stay");
        r.heard(Signal::Steering { side: 0, step: 7 });
        assert!(r.changes().is_empty(), "the wheel draws none either");
        r.set_drawn(true, false);
        let c = r.changes();
        assert_eq!(c.guides, Some(guides(7)));
        assert!(c.zones.unwrap().iter().all(|z| z.path.is_empty()));
        assert!(c.obstacles.unwrap().iter().all(|o| o.path.is_empty()));
        r.heard(wall);
        assert!(r.changes().is_empty());
        r.set_drawn(true, true);
        assert!(r.changes().is_empty(), "nothing old comes back");
        r.heard(wall);
        assert!(r.changes().zones.is_some());
    }

    #[test]
    fn the_view_waits_for_the_first_picture() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let mut r = Reverse::new(Config::default());
        r.heard(Signal::Reverse(true));
        r.wait(true, false, t);
        assert!(r.wanted() && !r.on() && r.changes().is_empty(), "the page before stays");
        r.wait(true, false, t + ms(300));
        assert!(!r.on() && !r.waited(t + ms(300)));
        r.wait(true, true, t + ms(330));
        assert_eq!(r.changes().shown, Some(true));
        r.wait(true, false, t + ms(5000));
        assert!(r.on(), "a picture lost later: the view stays");
        // Let go and again, and no picture at all.
        r.heard(Signal::Reverse(false));
        r.wait(true, false, t + ms(6000));
        assert_eq!(r.changes().shown, Some(false));
        r.heard(Signal::Reverse(true));
        r.wait(true, false, t + ms(7000));
        assert!(!r.on() && r.waited(t + ms(7800)));
        r.wait(true, false, t + ms(7800));
        assert_eq!(r.changes().shown, Some(true));
        // Without a camera driver nothing waits.
        let mut r = Reverse::new(Config::default());
        r.heard(Signal::Reverse(true));
        r.wait(false, false, t);
        assert!(r.on());
    }

    #[test]
    fn another_camera_is_shown_without_what_is_for_the_rear_one() {
        let mut r = Reverse::new(Config { sensors: true, ..Config::default() });
        r.heard(Signal::Radar([0, 0, 0, 0, 2, 2, 2, 2]));
        r.heard(Signal::Reverse(true));
        let rear = r.changes();
        assert!(!rear.guides.unwrap().red.is_empty() && r.radar() && !r.other());
        r.heard(Signal::Reverse(false));
        assert_eq!(r.changes().shown, Some(false));
        r.heard(signal(&json!({"signal":"othercam","on":true})).unwrap());
        let front = r.changes();
        assert!(front.shown == Some(true) && r.other() && !r.radar() && !r.gear(), "the music stays as loud");
        assert!(front.guides.unwrap().red.is_empty());
        assert!(front.zones.unwrap().iter().all(|z| z.level == 0) && front.obstacles.unwrap().iter().all(|o| o.level == 0));
        // Reverse again while it is up: the rear view, whole.
        r.heard(Signal::Reverse(true));
        let back = r.changes();
        assert!(back.shown.is_none() && !back.guides.unwrap().red.is_empty() && back.zones.is_some() && !r.other());
        r.heard(Signal::Other(false));
        r.heard(Signal::Reverse(false));
        assert_eq!(r.changes().shown, Some(false));
        r.heard(Signal::Other(true));
        r.set_auto(false);
        assert!(!r.on() && !r.other());
    }

    /// An MCU that can be asked for a camera: its word goes before the two other lines.
    #[test]
    fn the_camera_asked_for() {
        let mut r = Reverse::default();
        let camera = |shown: u8, own: u8| signal(&json!({"signal":"camera","shown":shown,"own":own,"round":1,"gear":0})).unwrap();
        r.heard(Signal::Reverse(true));
        r.heard(camera(1, 1));
        let rear = r.changes();
        assert!(rear.shown == Some(true) && rear.front.is_none() && !r.force() && r.gear());
        r.swap();
        assert!(r.force(), "before the reverse input goes");
        r.heard(camera(2, 1));
        let front = r.changes();
        assert!(front.front == Some(true) && front.guides.unwrap().red.is_empty() && r.radar() && r.gear() && r.other());
        r.heard(camera(1, 1));
        assert!(r.changes().front == Some(false) && r.force(), "no gap while the input comes back");
        r.heard(camera(2, 0));
        assert!(!r.gear() && !r.radar() && r.wanted(), "reverse is over, though its line has not come");
        r.heard(camera(0, 0));
        assert_eq!((r.changes().shown, r.force()), (Some(false), false));
        // Opened by the driver: also with the automatic switch off, which is for reverse.
        r.set_auto(false);
        r.heard(camera(1, 1));
        assert!(!r.wanted() && !r.force());
        for shown in [1, 2] {
            r.heard(camera(shown, 0));
            assert!(r.wanted() && r.force() && r.other() == (shown == 2));
        }
        r.heard(camera(0, 0));
        r.set_auto(true);
        r.heard(Signal::Other(true));
        assert!(r.other(), "the side camera");
        r.heard(Signal::Other(false));
        r.forget_camera();
        assert!(r.wanted(), "the older lines count again");
        assert_eq!(signal(&json!({"signal":"camera","shown":300,"own":0,"round":1,"gear":0})), None);
    }

    #[test]
    fn with_the_automatic_switch_off_reverse_gear_shows_nothing() {
        let mut r = Reverse::default();
        assert!(!r.on());
        r.set_auto(false);
        r.heard(Signal::Reverse(true));
        r.heard(Signal::Steering { side: 0, step: 4 });
        r.heard(Signal::Radar([0, 0, 0, 0, 0, 1, 0, 0]));
        assert!(!r.on());
        assert!(r.changes().is_empty(), "the view does not come up");
        // Switched on while in reverse: up, with what was heard meanwhile.
        r.set_auto(true);
        assert!(r.on());
        let c = r.changes();
        assert_eq!(c.shown, Some(true));
        assert_eq!(c.guides, Some(guides(4)));
        // Switched off while it is up: down.
        r.set_auto(false);
        assert_eq!(r.changes().shown, Some(false));
        r.heard(Signal::Reverse(false));
        r.set_auto(true);
        assert!(r.changes().is_empty(), "out of reverse: nothing");
    }
}
