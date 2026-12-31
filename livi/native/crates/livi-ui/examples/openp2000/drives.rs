// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The drive recorder: what the driver chose to record, its summary, and the timers' results
//! (`timers.rs`, `laps.rs`). Nothing is recorded unless it was started under
//! Home > Vehicle > Record. It only listens; what it needs of the car comes from the
//! decoder ([`Told`], `cardata.rs`).
//!
//! ```text
//! /run/openp2000-drives/<id>.log          RAM: this start's recordings in full, 2 MB
//!     144 bytes: the summary; then 144 bytes a second
//! /newroot/var/lib/openp2000/drives.dat   kept in the NAND state (NAND_STATE_COPY):
//!     "OPDRIVE1", the best and the last five results of each test, 100 summaries of 128 bytes
//! ```
//!
//! (The NAND state has some 240 KB free for all, the phones' pairings among it: no room for
//! whole recordings.)
//!
//! The web interface reads both (openp2000-webui, drives.c) and has the same layout;
//! it writes neither. To delete all it removes the files, which is noticed here
//! within a second: then nothing of them is written again.
//!
//! A recording ends when the driver stops it, or when the engine has been off for
//! [`ENDS`]. The summary is saved as the engine stops, not as the power goes: there is no time
//! for it then. The unit has no clock; the car's says when it was, or the phone's.
//!
//! A log has the car's position. It is in no other file and never in a line that is printed.
//! Never kept: the chassis number, the phone's name, the mileage.

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::cardata::{Message, Motion, Position, Readings, Told, at};
use super::laps::Laps;
use super::timers::{Board, Outcome, Sample, Stage, Steps, TESTS, TO_100, Timers, hundredths};

const LOGS: &str = "/run/openp2000-drives";
const LOGS_ENV: &str = "OPENP2000_DRIVES_DIR";
const FILE: &str = "/newroot/var/lib/openp2000/drives.dat";
const FILE_ENV: &str = "OPENP2000_DRIVES_FILE";

/// A summary in drives.dat.
pub const RECORD: usize = 128;
/// A second in a log, and the summary before them.
const SECOND: usize = 144;
/// Of all logs, bytes.
const MOST: u64 = 2 << 20;
/// What goes of a log that is alone too long: an hour.
const CUT: u32 = 3600;
const KEPT: usize = 100;
pub const LAST: usize = 5;
const ENDS: Duration = Duration::from_secs(10);
/// Without a word from the car for so long there is no data.
const SILENT: Duration = Duration::from_secs(3);
/// "Not counted" stays for so long.
const NOTED: Duration = Duration::from_secs(5);
const MAGIC: &[u8; 8] = b"OPDRIVE1";
const HEAD: usize = 8 + TESTS * (1 + LAST) * 8;
const UNKNOWN: u32 = u32::MAX;

// ------------------------------------------------------------------- the kept

/// A drive in short. In a file: little-endian, in this order, then zeros.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub id: u32,
    /// The car's local time as if it were UTC, s since 1970.
    pub start: Option<u32>,
    pub seconds: u32,
    pub metres: u32,
    /// ml
    pub fuel: Option<u32>,
    /// The first second its log still has.
    pub first: u32,
    pub oil: Option<i16>,
    /// Metric horsepower, estimated.
    pub power: Option<u16>,
    /// 0.01 g
    pub peak: u16,
    pub laps: u16,
    /// 0.1 s
    pub best_lap: Option<u16>,
}

impl Summary {
    fn bytes(&self) -> [u8; RECORD] {
        let mut out = [0; RECORD];
        let words = [self.id, self.start.unwrap_or(UNKNOWN), self.seconds, self.metres, self.fuel.unwrap_or(UNKNOWN), self.first];
        for (to, word) in out.chunks_exact_mut(4).zip(words) {
            to.copy_from_slice(&word.to_le_bytes());
        }
        out[24..26].copy_from_slice(&self.oil.unwrap_or(i16::MIN).to_le_bytes());
        out[26..28].copy_from_slice(&self.power.unwrap_or(u16::MAX).to_le_bytes());
        out[28..30].copy_from_slice(&self.peak.to_le_bytes());
        out[30..32].copy_from_slice(&self.laps.to_le_bytes());
        out[32..34].copy_from_slice(&self.best_lap.unwrap_or(0).to_le_bytes());
        out
    }

    fn read(b: &[u8]) -> Self {
        let word = |i: usize| u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
        let half = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Self {
            id: word(0),
            start: Some(word(1)).filter(|v| *v != UNKNOWN),
            seconds: word(2),
            metres: word(3),
            fuel: Some(word(4)).filter(|v| *v != UNKNOWN),
            first: word(5),
            oil: Some(half(24) as i16).filter(|v| *v != i16::MIN),
            power: Some(half(26)).filter(|v| *v != u16::MAX),
            peak: half(28),
            laps: half(30),
            best_lap: Some(half(32)).filter(|v| *v != 0),
        }
    }

    /// km/h, over the whole time.
    pub fn average(&self) -> Option<f32> {
        (self.seconds > 0).then(|| self.metres as f32 / self.seconds as f32 * 3.6)
    }
}

/// A timer's result: hundredths of a second, and when that was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timed {
    pub time: u16,
    pub when: Option<u32>,
}

impl Timed {
    fn bytes(this: Option<Self>) -> [u8; 8] {
        let mut out = [0; 8];
        if let Some(t) = this {
            out[..4].copy_from_slice(&t.when.unwrap_or(UNKNOWN).to_le_bytes());
            out[4..6].copy_from_slice(&t.time.to_le_bytes());
        }
        out
    }

    fn read(b: &[u8]) -> Option<Self> {
        let when = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let time = u16::from_le_bytes([b[4], b[5]]);
        (time > 0).then_some(Self { time, when: Some(when).filter(|v| *v != UNKNOWN) })
    }
}

/// One test: the best, and the last ones, the newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    pub best: Option<Timed>,
    pub last: Vec<Timed>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Kept {
    results: [Results; TESTS],
    /// The oldest first.
    drives: Vec<Summary>,
}

impl Kept {
    fn bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for r in &self.results {
            out.extend(Timed::bytes(r.best));
            (0..LAST).for_each(|i| out.extend(Timed::bytes(r.last.get(i).copied())));
        }
        self.drives.iter().for_each(|d| out.extend(d.bytes()));
        out
    }

    /// Anything that is not whole is not ours: nothing.
    fn read(b: &[u8]) -> Option<Self> {
        let whole = b.len() >= HEAD && b.len() <= HEAD + KEPT * RECORD && (b.len() - HEAD).is_multiple_of(RECORD);
        if !whole || !b.starts_with(MAGIC) {
            return None;
        }
        let mut each = b[8..HEAD].chunks_exact(8).map(Timed::read);
        let results = std::array::from_fn(|_| Results {
            best: each.next().flatten(),
            last: each.by_ref().take(LAST).flatten().collect(),
        });
        Some(Self { results, drives: b[HEAD..].chunks_exact(RECORD).map(Summary::read).collect() })
    }

    fn put(&mut self, drive: Summary) {
        self.drives.retain(|d| d.id != drive.id);
        self.drives.push(drive);
        let over = self.drives.len().saturating_sub(KEPT);
        self.drives.drain(..over);
    }

    fn add(&mut self, test: usize, result: Timed) {
        let r = &mut self.results[test];
        if r.best.is_none_or(|b| result.time < b.time) {
            r.best = Some(result);
        }
        r.last.insert(0, result);
        r.last.truncate(LAST);
    }

    fn best(&self) -> [Option<u16>; TESTS] {
        std::array::from_fn(|i| self.results[i].best.map(|b| b.time))
    }
}

// -------------------------------------------------------------------- the log

/// Flags of a sample.
const VALID: u8 = 1;
const GAP: u8 = 2;
const BACKWARDS: u8 = 4;
/// Engine speed, torque and pedal are known.
const ENGINE: u8 = 8;
/// The car's position came with this one: the place of its half of the second is from then.
const PLACED: u8 = 16;
/// The start and finish line, or a press for a lap.
const LAP: u8 = 32;
/// No position.
const NOWHERE: i32 = i32::MIN;
/// Ten samples of 12 bytes: speed (0.1 km/h), along and across (0.025 m/s²), engine speed,
/// torque (0.5 Nm), pedal (%), flags. Then coolant and oil (°C + 48), outside (0.5 °C, + 40), tank
/// (l), battery (0.01 V), and the number of the first warning. All ones: not known. Then
/// latitude and longitude for each half of the second, 180/2^31 degrees.
const NOTHING: [u8; SECOND] = {
    let mut out = [0; SECOND];
    let mut i = 120;
    while i < 126 {
        out[i] = 0xff;
        i += 1;
    }
    // (NOWHERE)
    let mut i = 131;
    while i < SECOND {
        out[i] = 0x80;
        i += 4;
    }
    out
};

struct Drive {
    summary: Summary,
    /// When its first sample was, by the car's count.
    begun: f64,
    /// The second that is being filled, and its record.
    second: u32,
    record: [u8; SECOND],
    log: Option<File>,
    path: PathBuf,
    way: f64,
    /// µl
    burnt: Option<f64>,
    laps: Laps,
    /// The engine has run since it began.
    ran: bool,
}

impl Drive {
    fn sample(&mut self, when: f64, m: &Motion, gap: bool, car: &Readings, now: Instant) {
        let n = ((when - self.begun) * 10.0).round().max(0.0) as u32;
        while self.second < n / 10 {
            self.write();
        }
        let engine = at(car.rpm, now).zip(at(car.torque, now)).zip(at(car.throttle, now));
        let mut flags = VALID | if gap { GAP } else { 0 } | if m.backwards { BACKWARDS } else { 0 };
        let to = &mut self.record[12 * (n % 10) as usize..][..12];
        to[..2].copy_from_slice(&m.speed.to_le_bytes());
        to[2..4].copy_from_slice(&m.along.to_le_bytes());
        to[4..6].copy_from_slice(&m.across.to_le_bytes());
        if let Some(((rpm, torque), pedal)) = engine {
            flags |= ENGINE;
            to[6..8].copy_from_slice(&(rpm as u16).to_le_bytes());
            to[8..10].copy_from_slice(&((torque * 2.0) as i16).to_le_bytes());
            to[10] = pedal as u8;
            let power = (torque.max(0.0) * rpm / 7024.0).round() as u16;
            self.summary.power = self.summary.power.max(Some(power));
        }
        // (a position or a lap may have come before it)
        to[11] |= flags;
        let g = f64::from(m.along).hypot(f64::from(m.across)) * 0.025 / 9.806_65;
        self.summary.peak = self.summary.peak.max((g * 100.0).round() as u16);
        self.summary.oil = self.summary.oil.max(at(car.oil, now).map(|v| v.round() as i16));
    }

    /// What changes slowly goes with the second it is in.
    fn slow(&mut self, car: &Readings, warning: Option<u16>, now: Instant) {
        let byte = |v: Option<f32>, add: f32, by: f32| v.map_or(0xff, |v| ((v + add) * by).round().clamp(0.0, 254.0) as u8);
        let r = &mut self.record;
        r[120] = byte(at(car.coolant, now), 48.0, 1.0);
        r[121] = byte(at(car.oil, now), 48.0, 1.0);
        r[122] = byte(at(car.outside, now), 40.0, 2.0);
        r[123] = byte(at(car.fuel, now), 0.0, 1.0);
        let battery = at(car.battery, now).map_or(u16::MAX, |v| (v * 100.0).round() as u16);
        r[124..126].copy_from_slice(&battery.to_le_bytes());
        r[126..128].copy_from_slice(&warning.unwrap_or(0).to_le_bytes());
    }

    /// The second is over.
    fn write(&mut self) {
        let place = self.place_of(self.second);
        self.second += 1;
        self.summary.seconds = self.second;
        let record = std::mem::replace(&mut self.record, NOTHING);
        if let Some(log) = &self.log
            && let Err(e) = log.write_all_at(&record, place).and_then(|()| self.head(log))
        {
            println!("[ui] drive recorder: {} is not written any more: {e}", self.path.display());
            self.log = None;
        }
    }

    /// Where a second is in the log.
    fn place_of(&self, second: u32) -> u64 {
        u64::from(1 + second.saturating_sub(self.summary.first)) * SECOND as u64
    }

    fn head(&self, log: &File) -> std::io::Result<()> {
        log.write_all_at(&head(&self.summary), 0)
    }

    /// The sample of a moment since the beginning, as far as the log has come: what came
    /// between two samples may be just ahead of the second.
    fn tenth(&self, at: f64) -> u32 {
        ((at * 10.0).round().max(0.0) as u32).min(10 * self.second + 9)
    }

    /// The car's position, at `when` by its count.
    fn placed(&mut self, when: f64, (lat, lng): (i32, i32)) {
        let n = self.tenth(when - self.begun);
        if n / 10 == self.second {
            let tenth = (n % 10) as usize;
            let half = tenth / 5;
            for i in 5 * half..5 * half + 5 {
                self.record[12 * i + 11] &= !PLACED;
            }
            self.record[12 * tenth + 11] |= PLACED;
            let to = &mut self.record[128 + 8 * half..][..8];
            to[..4].copy_from_slice(&lat.to_le_bytes());
            to[4..].copy_from_slice(&lng.to_le_bytes());
        }
        let over = self.laps.place(when - self.begun, (degrees(lat), degrees(lng)));
        self.lapped(over);
    }

    /// Marks the time of a lap, which may be in a second that is already written.
    fn lapped(&mut self, at: Option<f64>) {
        let Some(at) = at else { return };
        self.summary.laps = self.laps.times().len() as u16;
        self.summary.best_lap = self.laps.best();
        let n = self.tenth(at);
        let flags = 12 * (n % 10) as usize + 11;
        if n / 10 >= self.second {
            self.record[flags] |= LAP;
        } else if let Some(log) = &self.log
            && n / 10 >= self.summary.first
        {
            let place = self.place_of(n / 10) + flags as u64;
            let mut flag = [0];
            let done = log.read_exact_at(&mut flag, place).and_then(|()| log.write_all_at(&[flag[0] | LAP], place));
            if let Err(e) = done {
                println!("[ui] drive recorder: a lap is not marked: {e}");
            }
        }
    }

    /// The first hour of a log that is too long goes.
    fn cut(&mut self) -> std::io::Result<()> {
        let all = std::fs::read(&self.path)?;
        let rest = all.get((1 + CUT as usize) * SECOND..).unwrap_or_default();
        self.summary.first += CUT;
        let mut new = head(&self.summary).to_vec();
        new.extend_from_slice(rest);
        // (in place: a reader of the web interface asks again, and sees `first`)
        if let Some(log) = &self.log {
            log.write_all_at(&new, 0)?;
            log.set_len(new.len() as u64)?;
        }
        Ok(())
    }
}

/// A summary as a log begins.
fn head(summary: &Summary) -> [u8; SECOND] {
    let mut out = [0; SECOND];
    out[..RECORD].copy_from_slice(&summary.bytes());
    out
}

fn degrees(raw: i32) -> f64 {
    f64::from(raw) * 180.0 / 2_147_483_648.0
}

/// A point of a drawn drive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub second: u32,
    /// 0.1 km/h
    pub speed: u16,
}

// --------------------------------------------------------------- the recorder

/// The page that is open: what it needs is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Open {
    #[default]
    None,
    /// The live view.
    Live,
    Timers,
    /// The gauges (telemetry.rs), which need nothing of the recorder.
    Gauges,
}

/// The laps of the live view, 0.1 s.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lap {
    pub now: u32,
    pub last: Option<u16>,
    pub best: Option<u16>,
}

/// What the live view shows. `None`: not known now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Live {
    /// s since the recording began.
    pub recording: Option<u32>,
    /// km/h
    pub speed: Option<f32>,
    /// g: getting faster, and to the right.
    pub force: Option<(f32, f32)>,
    pub rpm: Option<f32>,
    pub power: Option<f32>,
    pub oil: Option<f32>,
    pub coolant: Option<f32>,
    /// Positions a second; 0: fewer than one.
    pub places: Option<u8>,
    pub lap: Option<Lap>,
    /// 0-100 km/h, 0.01 s: the last and the best.
    pub last: Option<u16>,
    pub best: Option<u16>,
}

pub struct Recorder {
    logs: PathBuf,
    file: PathBuf,
    /// Read when it is first needed: the NAND state comes after the UI's start.
    kept: Option<Kept>,
    /// `drives.dat` was there.
    there: bool,
    steps: Steps,
    timers: Timers,
    /// The driver started it; the drive begins with the car's next word.
    wanted: bool,
    drive: Option<Drive>,
    /// There is a new result.
    timed: bool,
    /// One that ended since anybody asked.
    ended: Option<u32>,
    open: Open,
    /// The last word on the car's motion, and what else was known then.
    motion: Option<(Motion, Readings)>,
    /// When positions came, those of the last seconds.
    places: VecDeque<Instant>,
    /// Since when the engine is off.
    off: Option<Instant>,
    heard: Option<Instant>,
    last: Option<(f64, f64)>,
    fuel: Option<(Instant, u16)>,
    looked: Option<Instant>,
    /// The car's clock, and when it said so.
    clock: Option<(Instant, i64)>,
    /// The phone's offset from UTC, min.
    pub offset: Option<i32>,
    board: Board,
    noted: Option<Instant>,
}

impl Default for Recorder {
    fn default() -> Self {
        let path = |env: &str, else_: &str| std::env::var_os(env).filter(|v| !v.is_empty()).map_or_else(|| else_.into(), PathBuf::from);
        Self::at(path(LOGS_ENV, LOGS), path(FILE_ENV, FILE))
    }
}

impl Recorder {
    fn at(logs: PathBuf, file: PathBuf) -> Self {
        Self {
            logs,
            file,
            kept: None,
            there: false,
            steps: Steps::default(),
            timers: Timers::default(),
            wanted: false,
            drive: None,
            timed: false,
            ended: None,
            open: Open::None,
            motion: None,
            places: VecDeque::new(),
            off: None,
            heard: None,
            last: None,
            fuel: None,
            looked: None,
            clock: None,
            offset: None,
            board: Board::default(),
            noted: None,
        }
    }

    fn kept(&mut self) -> &mut Kept {
        let (file, there) = (&self.file, &mut self.there);
        self.kept.get_or_insert_with(|| {
            let bytes = std::fs::read(file).ok();
            *there = bytes.is_some();
            bytes.and_then(|b| Kept::read(&b)).unwrap_or_default()
        })
    }

    /// The driver's local time, s since 1970, from the car or else the phone.
    pub fn time(&self, now: Instant) -> Option<u32> {
        let car = self.clock.map(|(at, clock)| clock + now.saturating_duration_since(at).as_secs() as i64);
        let phone = || {
            let utc = super::clock::now_ms() / 1000;
            let offset = self.offset.filter(|m| m.abs() <= 18 * 60)?;
            (utc >= super::clock::PLAUSIBLE).then(|| utc + i64::from(offset) * 60)
        };
        car.or_else(phone).and_then(|t| u32::try_from(t).ok())
    }

    /// It was started and has not ended.
    pub fn recording(&self) -> bool {
        self.wanted
    }

    /// Somebody needs what the car says.
    pub fn listens(&self) -> bool {
        self.wanted || matches!(self.open, Open::Live | Open::Timers)
    }

    /// Which page is open now.
    pub fn attend(&mut self, open: Open) {
        if self.open != open {
            self.open = open;
            if !self.wanted {
                self.fresh();
            }
        }
    }

    /// The timers begin anew: nothing was heard for a while.
    fn fresh(&mut self) {
        (self.steps, self.timers) = Default::default();
        (self.last, self.fuel, self.off, self.heard, self.noted) = (None, None, None, None, None);
        (self.motion, self.board) = (None, Board::default());
        self.places.clear();
    }

    pub fn start(&mut self) {
        if !self.wanted {
            (self.wanted, self.ended) = (true, None);
            self.fresh();
        }
    }

    /// The driver, or the engine, ends it. The number of the drive, if there is one.
    pub fn finish(&mut self) -> Option<u32> {
        if !std::mem::take(&mut self.wanted) {
            return None;
        }
        if self.drive.as_ref().is_some_and(|d| d.summary.seconds > 0) {
            self.save();
        }
        // (deleted while it was saved: none)
        let id = self.drive.take().filter(|d| d.summary.seconds > 0).map(|d| d.summary.id);
        println!("[ui] drive recorder: stopped");
        self.fresh();
        id
    }

    /// One that ended by itself, once.
    pub fn ended(&mut self) -> Option<u32> {
        self.ended.take()
    }

    /// There is a new result of the timers, once.
    pub fn timed(&mut self) -> bool {
        std::mem::take(&mut self.timed)
    }

    /// Now and then: the car may have gone silent, engine and all.
    pub fn look(&mut self, now: Instant) {
        let silent = self.heard.is_some_and(|at| now.saturating_duration_since(at) >= ENDS);
        if self.drive.is_some() && silent {
            self.ended = self.finish();
        }
    }

    /// The driver marks the start and finish line, or a lap.
    pub fn lap(&mut self, now: Instant) {
        let Some(at) = self.when(now) else { return };
        let placed = self.placed(now).is_some();
        if let Some(drive) = &mut self.drive {
            let over = drive.laps.press(at - drive.begun, placed);
            drive.lapped(over);
        }
    }

    /// A moment by the car's count.
    fn when(&self, at: Instant) -> Option<f64> {
        let (last, heard) = (self.last?.0, self.heard?);
        Some(last + at.saturating_duration_since(heard).as_secs_f64())
    }

    /// Positions a second.
    fn placed(&self, now: Instant) -> Option<u8> {
        let fresh = self.places.iter().filter(|at| now.saturating_duration_since(**at) < SILENT).count();
        (fresh > 0).then(|| (fresh as f32 / SILENT.as_secs_f32()).round() as u8)
    }

    /// For the live view.
    pub fn live(&mut self, now: Instant) -> Live {
        let heard = self.heard.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1));
        let results = &self.kept().results[TO_100];
        let (last, best) = (results.last.first().map(|t| t.time), results.best.map(|t| t.time));
        let begun = self.drive.as_ref().map(|d| d.begun);
        let passed = begun.and_then(|begun| Some(self.when(now)? - begun)).unwrap_or(0.0);
        let lap = self.drive.as_ref().and_then(|d| {
            let now = ((passed - d.laps.began()?) * 10.0).max(0.0) as u32;
            Some(Lap { now, last: d.laps.times().last().copied(), best: d.laps.best() })
        });
        let g = |v: i16| f32::from(v) * 0.025 / 9.806_65;
        let motion = self.motion.filter(|_| heard);
        let car = motion.map(|(_, car)| car).unwrap_or_default();
        let rpm = at(car.rpm, now);
        Live {
            recording: self.wanted.then_some(passed as u32),
            speed: motion.map(|(m, _)| f32::from(m.speed) / 10.0),
            force: motion.map(|(m, _)| (g(m.along), g(m.across))),
            rpm,
            power: rpm.zip(at(car.torque, now)).map(|(rpm, torque)| torque.max(0.0) * rpm / 7024.0),
            oil: at(car.oil, now),
            coolant: at(car.coolant, now),
            places: self.placed(now),
            lap,
            last,
            best,
        }
    }

    /// `warning`: the number of the first the car shows.
    pub fn hear(&mut self, told: Told, m: &Message, car: &Readings, warning: Option<u16>, now: Instant) {
        if m.sent < m.heard && !matches!(told, Told::Clock(_)) {
            return; // (the MCU says the last one again)
        }
        match told {
            Told::Clock(time) => self.clock = Some((m.sent, time)),
            Told::Fuel(count) => {
                let before = self.fuel.replace((m.heard, count));
                // (it goes round after 65 ml, which takes longer than this)
                if let Some((then, last)) = before
                    && m.heard.saturating_duration_since(then) < Duration::from_millis(2500)
                    && let Some(drive) = &mut self.drive
                    && self.off.is_none()
                {
                    let all = drive.burnt.unwrap_or(0.0) + f64::from(count.wrapping_sub(last));
                    drive.burnt = Some(all);
                    drive.summary.fuel = Some((all / 1000.0).round() as u32);
                }
            }
            Told::Motion(motion) => self.motion(motion, m.heard, car, warning, now),
            Told::Place(Position(lat, lng)) => {
                self.places.push_back(m.heard);
                while self.places.front().is_some_and(|at| now.saturating_duration_since(*at) >= SILENT) {
                    self.places.pop_front();
                }
                let when = self.when(m.heard);
                if let Some((drive, when)) = self.drive.as_mut().zip(when) {
                    drive.placed(when, (lat, lng));
                }
            }
        }
    }

    fn motion(&mut self, motion: Motion, heard: Instant, car: &Readings, warning: Option<u16>, now: Instant) {
        let Some(when) = self.steps.at(heard, motion.count) else { return };
        self.heard = Some(heard);
        self.motion = Some((motion, *car));
        if self.looked.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1)) {
            self.looked = Some(now);
            self.look_after();
        }
        let engine = at(car.rpm, now).is_some_and(|rpm| rpm > 0.0);
        let speed = f64::from(motion.speed) / 10.0;
        let way = self.last.filter(|_| !when.gap).map_or(0.0, |(at, v)| (v + speed) / 7.2 * (when.at - at));
        self.last = Some((when.at, speed));

        if (self.wanted || self.open == Open::Timers)
            && let Some(outcome) = self.timers.hear(Sample { when, speed, backwards: motion.backwards, engine })
        {
            self.halted(outcome, now);
        }

        if self.wanted && self.drive.is_none() {
            self.begin(when.at);
        }
        if let Some(drive) = &mut self.drive {
            drive.ran |= engine;
            if engine {
                self.off = None;
            } else if drive.ran {
                let since = *self.off.get_or_insert(now);
                if since == now {
                    self.save(); // (it has just stopped)
                } else if now.saturating_duration_since(since) >= ENDS {
                    self.ended = self.finish();
                    return;
                }
            }
        }
        let time = self.time(now);
        if let Some(drive) = &mut self.drive {
            drive.way += way;
            drive.summary.metres = drive.way.round() as u32;
            drive.sample(when.at, &motion, when.gap, car, now);
            drive.slow(car, warning, now);
            if drive.summary.start.is_none() {
                drive.summary.start = time.map(|t| t.saturating_sub(drive.second));
            }
        }
    }

    fn begin(&mut self, when: f64) {
        let last = self.kept().drives.iter().map(|d| d.id).max();
        let id = last.max(self.logs_there().keys().max().copied()).map_or(1, |id| id.saturating_add(1));
        let path = self.logs.join(format!("{id}.log"));
        let log = std::fs::create_dir_all(&self.logs).and_then(|()| File::options().read(true).write(true).create(true).truncate(true).open(&path));
        if let Err(e) = &log {
            println!("[ui] drive recorder: cannot write {}: {e}", path.display());
        }
        let summary = Summary { id, ..Summary::default() };
        let drive = Drive { summary, begun: when, second: 0, record: NOTHING, log: log.ok(), path, way: 0.0, burnt: None, laps: Laps::default(), ran: false };
        if let Some(log) = &drive.log {
            let _ = drive.head(log);
        }
        println!("[ui] drive recorder: drive {id}");
        self.drive = Some(drive);
    }

    fn halted(&mut self, outcome: Outcome, now: Instant) {
        let before = self.kept().best();
        let times = outcome.times.map(|t| t.map(hundredths));
        let when = self.time(now);
        for (test, time) in times.into_iter().enumerate() {
            if let Some(time) = time {
                self.kept().add(test, Timed { time, when });
            }
        }
        self.board = Board::after(times, before);
        if self.board.stage == Stage::NotCounted && !outcome.started {
            self.board = Board::default();
        }
        self.noted = Some(now);
        if times.iter().any(Option::is_some) {
            self.timed = true;
            self.save();
        }
    }

    /// What the panel's page shows.
    pub fn board(&mut self, now: Instant) -> Board {
        if self.heard.is_none_or(|at| now.saturating_duration_since(at) >= SILENT) {
            return Board::default();
        }
        let best = self.kept().best();
        if self.timers.moving() {
            return Board::waiting(Stage::Timing, best);
        }
        let noted = self.noted.is_some_and(|at| now.saturating_duration_since(at) < NOTED);
        match self.board.stage {
            Stage::Best | Stage::Result => self.board,
            Stage::NotCounted if noted => self.board,
            _ => Board::waiting(Stage::Ready, best),
        }
    }

    fn save(&mut self) {
        self.look_after(); // (deleted a moment ago: that stays deleted)
        let summary = self.drive.as_ref().map(|d| d.summary).filter(|s| s.seconds > 0);
        let kept = self.kept();
        if let Some(summary) = summary {
            kept.put(summary);
        }
        let bytes = kept.bytes();
        match livi_ui_model::settings::drives::save(&self.file, &bytes) {
            Ok(()) => self.there = true,
            Err(e) => println!("[ui] drive recorder: cannot write {}: {e}", self.file.display()),
        }
    }

    fn logs_there(&self) -> BTreeMap<u32, u64> {
        let Ok(dir) = std::fs::read_dir(&self.logs) else { return BTreeMap::new() };
        dir.flatten()
            .filter_map(|e| Some((e.file_name().to_str()?.strip_suffix(".log")?.parse().ok()?, e.metadata().ok()?.len())))
            .collect()
    }

    /// Once a second: all was deleted, or there is too much.
    fn look_after(&mut self) {
        let gone = |path: &Path| !path.exists();
        if self.there && gone(&self.file) || self.drive.as_ref().is_some_and(|d| d.log.is_some() && gone(&d.path)) {
            println!("[ui] drive recorder: all was deleted");
            return self.forget();
        }
        let mut logs = self.logs_there();
        let ours = self.drive.as_ref().map(|d| d.summary.id);
        while logs.values().sum::<u64>() > MOST {
            let Some((id, _)) = logs.pop_first() else { break };
            if Some(id) != ours {
                let _ = std::fs::remove_file(self.logs.join(format!("{id}.log")));
            } else if let Some(drive) = &mut self.drive
                && let Err(e) = drive.cut()
            {
                println!("[ui] drive recorder: {}: {e}", drive.path.display());
                drive.log = None;
            }
        }
    }

    /// Deletes all of it: the logs, the summaries, the results. One that is being recorded ends.
    pub fn forget(&mut self) {
        for id in self.logs_there().keys() {
            let _ = std::fs::remove_file(self.logs.join(format!("{id}.log")));
        }
        if let Err(e) = std::fs::remove_file(&self.file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            println!("[ui] drive recorder: cannot delete {}: {e}", self.file.display());
        }
        (self.kept, self.there) = (Some(Kept::default()), false);
        (self.wanted, self.drive, self.board, self.noted) = (false, None, Board::default(), None);
    }

    // ------------------------------------------------------------ for the pages

    /// The newest first, the one that is being driven as it is now.
    pub fn drives(&mut self) -> Vec<Summary> {
        self.look_after();
        let mut all: BTreeMap<u32, Summary> = self.kept().drives.iter().map(|d| (d.id, *d)).collect();
        for id in self.logs_there().into_keys() {
            let mut head = [0; RECORD];
            if let Ok(log) = File::open(self.logs.join(format!("{id}.log")))
                && log.read_exact_at(&mut head, 0).is_ok()
            {
                all.insert(id, Summary::read(&head));
            }
        }
        all.into_values().rev().filter(|d| d.seconds > 0).collect()
    }

    pub fn results(&mut self) -> [Results; TESTS] {
        self.look_after();
        self.kept().results.clone()
    }

    /// `count` readings of a drive's speed, evenly over its time; `None` for one that the log
    /// does not have. `None` at all: only the summary is left.
    pub fn trace(&self, id: u32, count: usize) -> Option<Vec<Option<Point>>> {
        let log = File::open(self.logs.join(format!("{id}.log"))).ok()?;
        let mut head = [0; RECORD];
        log.read_exact_at(&mut head, 0).ok()?;
        let drive = Summary::read(&head);
        let samples = u64::from(drive.seconds.max(1)) * 10 - 1;
        let point = |i: usize| {
            let n = i as u64 * samples / (count as u64 - 1).max(1);
            let second = (n / 10) as u32;
            let mut sample = [0; 12];
            let place = u64::from(1 + second.checked_sub(drive.first)?) * SECOND as u64 + n % 10 * 12;
            log.read_exact_at(&mut sample, place).ok()?;
            (sample[11] & VALID != 0).then(|| Point { second, speed: u16::from_le_bytes([sample[0], sample[1]]) })
        };
        Some((0..count).map(point).collect())
    }
}

/// For the simulator's checks: a recorder of 28 December 2026, 18:42, with eight drives (two
/// of them with their logs) and results, all in `dir`.
pub fn sample(dir: &Path) -> std::io::Result<Recorder> {
    let day = |d: i64, h: i64, m: i64| Some((days(2026, 12, d) * 86_400 + h * 3600 + m * 60) as u32);
    let drive = |id, start, minutes: u32, km: f32, fuel, oil, power, peak| {
        Summary { id, start, seconds: minutes * 60, metres: (km * 1000.0) as u32, fuel: Some(fuel), first: 0, oil: Some(oil), power: Some(power), peak, laps: 0, best_lap: None }
    };
    let drives = vec![
        Summary { id: 9, seconds: 45, metres: 400, ..Summary::default() },
        drive(10, day(24, 15, 5), 21, 12.4, 1700, 96, 180, 41),
        drive(11, day(25, 11, 40), 95, 142.3, 13_200, 104, 402, 88),
        drive(12, day(26, 9, 12), 12, 6.0, 900, 88, 120, 30),
        drive(13, day(27, 10, 5), 72, 88.2, 9400, 108, 396, 92),
        drive(14, day(27, 21, 30), 9, 5.1, 800, 84, 140, 33),
        drive(15, day(28, 8, 12), 26, 18.7, 2600, 98, 230, 52),
        drive(16, day(28, 17, 58), 44, 31.4, 4100, 101, 212, 71),
    ];
    let runs = |best: Option<(u16, Option<u32>)>, last: &[(u16, Option<u32>)]| {
        let timed = |(time, when)| Timed { time, when };
        Results { best: best.map(timed), last: last.iter().copied().map(timed).collect() }
    };
    let quarter = day(24, 15, 20);
    let results = [
        runs(Some((450, day(28, 18, 9))), &[(470, day(28, 18, 31)), (450, day(28, 18, 9)), (460, day(27, 10, 31)), (480, day(27, 10, 22)), (510, day(24, 15, 11))]),
        runs(Some((1180, day(25, 12, 2))), &[(1180, day(25, 12, 2))]),
        runs(None, &[]),
        runs(Some((430, None)), &[(430, None)]),
        runs(Some((1270, quarter)), &[(1270, quarter)]),
    ];
    let logs = dir.join("drives");
    std::fs::create_dir_all(&logs)?;
    for d in &drives[6..] {
        let mut log = head(d).to_vec();
        for second in 0..d.seconds {
            let mut record = NOTHING;
            for (i, sample) in record[..120].chunks_exact_mut(12).enumerate() {
                let t = (f64::from(second) + i as f64 / 10.0) / f64::from(d.seconds);
                let speed = if (0.05..0.98).contains(&t) { 38.0 + 92.0 * (t * 3.14).sin().powi(4) + 20.0 * (t * 47.0).sin() } else { 0.0 };
                sample[..2].copy_from_slice(&((speed.max(0.0) * 10.0) as u16).to_le_bytes());
                // (a hole of a minute, as after a fuel stop)
                sample[11] = if (1500..1560).contains(&second) { 0 } else { VALID };
            }
            log.extend(record);
        }
        std::fs::write(logs.join(format!("{}.log", d.id)), log)?;
    }
    let file = dir.join("drives.dat");
    std::fs::write(&file, Kept { results, drives }.bytes())?;
    let mut recorder = Recorder::at(logs, file);
    recorder.clock = day(28, 18, 42).map(|t| (Instant::now(), i64::from(t)));
    Ok(recorder)
}

/// A car on the motorway, for the checks.
pub fn pretended(now: Instant) -> Readings {
    let m = Message { bus: 0, id: 0x1d0, d: [0; 8], len: 8, sent: now, heard: now };
    Readings {
        rpm: m.good(5200.0, 60),
        torque: m.good(386.0, 60),
        throttle: m.good(78.0, 60),
        oil: m.good(104.0, 60),
        coolant: m.good(92.0, 60),
        battery: m.good(14.2, 60),
        outside: m.good(18.5, 60),
        fuel: m.good(41.0, 60),
        range: m.good(387.0, 60),
        ..Readings::default()
    }
}

/// For the simulator's checks: the car says for `seconds`, until `now`, that it stands and then
/// goes round a circle of 2 km, 50 s a lap.
pub fn rehearse(r: &mut Recorder, seconds: u32, now: Instant) {
    let from = now.checked_sub(Duration::from_secs(seconds.into())).unwrap_or(now);
    let mut way = 0.0;
    for i in 1..=10 * seconds {
        let at = from + Duration::from_millis(100 * u64::from(i));
        let t = f64::from(i) / 10.0;
        let speed = ((t - 2.0) * 5.0).clamp(0.0, 40.0);
        way += speed / 10.0;
        let m = Message { bus: 0, id: 0x1a0, d: [0; 8], len: 8, sent: at, heard: at };
        let along = if speed > 0.0 && speed < 40.0 { 200 } else { 0 };
        let car = Readings {
            rpm: m.good(3200.0 + 90.0 * speed as f32, 3),
            torque: m.good(310.0, 3),
            throttle: m.good(80.0, 3),
            oil: m.good(104.0, 60),
            coolant: m.good(96.0, 60),
            ..Readings::default()
        };
        let motion = Motion { speed: (speed * 36.0) as u16, along, across: -(speed * 5.0) as i16, backwards: false, count: (i % 3 * 5) as u8 };
        r.hear(Told::Motion(motion), &m, &car, None, at);
        if i % 5 == 0 {
            let angle = way / 2000.0 * std::f64::consts::TAU;
            let raw = |degrees: f64| (degrees / 180.0 * 2_147_483_648.0) as i32;
            let place = Position(raw(0.002_862 * -angle.cos()), raw(0.002_862 * angle.sin()));
            r.hear(Told::Place(place), &m, &car, None, at);
        }
        if i == 100 {
            r.lap(at);
        }
    }
}

// ----------------------------------------------------------------- the clock

/// Days since 1970 (Howard Hinnant's days_from_civil, for years after 0).
pub fn days(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let (era, of_era) = (y.div_euclid(400), y.rem_euclid(400));
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// (year, month, day) of a day since 1970.
pub fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let years = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * years + years / 4 - years / 100);
    let shifted = (5 * of_year + 2) / 153;
    let (day, month) = (of_year - (153 * shifted + 2) / 5 + 1, (shifted + 2) % 12 + 1);
    (years + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::cardata::{Decoder, tests::message};

    pub struct Car {
        pub recorder: Recorder,
        bmw: crate::bmw::Bmw,
        pub now: Instant,
        count: u8,
        fuel: u16,
        dir: PathBuf,
    }

    impl Drop for Car {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Car {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("drives-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let recorder = Recorder::at(dir.join("run"), dir.join("lib/drives.dat"));
            let mut recorder = recorder;
            recorder.start();
            Self { recorder, bmw: Default::default(), now: Instant::now() + Duration::from_secs(5000), count: 0, fuel: 60_000, dir }
        }

        fn hear(&mut self, id: u32, hex: &str) {
            let m = message(0, id, 0, hex, self.now);
            self.bmw.hear(&m, self.now);
            if let Some(told) = self.bmw.drive(&m) {
                self.recorder.hear(told, &m, &self.bmw.readings(), None, self.now);
            }
        }

        pub fn clock(&mut self, hex: &str) {
            self.hear(0x2f8, hex);
        }

        /// A tenth of a second at `speed`, the engine at `rpm`.
        pub fn tenth(&mut self, speed: f64, rpm: u16) {
            self.now += Duration::from_millis(100);
            self.count = (self.count + 5) % 15;
            let [a, b] = (rpm * 4).to_le_bytes();
            self.hear(0x0aa, &format!("0000007f{a:02x}{b:02x}0000"));
            self.hear(0x0a8, "00401f");
            if self.count == 0 {
                self.fuel = self.fuel.wrapping_add(500);
                let [a, b] = self.fuel.to_le_bytes();
                self.hear(0x1d0, &format!("8898 0000{a:02x}{b:02x}0000"));
            }
            let word = (speed * 10.0).round() as u64 | u64::from(speed > 0.0) << 12 | 157 << 16 | u64::from(self.count) << 52;
            let hex: String = word.to_le_bytes().iter().map(|b| format!("{b:02x}")).collect();
            self.hear(0x1a0, &hex);
        }

        pub fn go(&mut self, seconds: u32, speed: impl Fn(f64) -> f64) {
            for i in 0..seconds * 10 {
                self.tenth(speed(f64::from(i) / 10.0), 3000);
            }
        }

        pub fn off(&mut self, seconds: u32) {
            (0..seconds * 10).for_each(|_| self.tenth(0.0, 0));
        }
    }

    const CLOCK: &str = "113b051ccfea07fd";

    #[test]
    fn nothing_without_a_start() {
        let mut car = Car::new("unasked");
        assert_eq!(car.recorder.finish(), None, "nothing came yet");
        assert!(!car.recorder.listens());
        // (as if the car were heard all the same, and with the live view open)
        for open in [Open::None, Open::Live, Open::None] {
            car.recorder.attend(open);
            car.go(3, |_| 0.0);
            car.go(30, |t| t * 12.0);
            car.go(5, |_| 0.0);
        }
        assert!(car.recorder.drives().is_empty() && !car.recorder.logs.exists() && !car.recorder.file.exists());
        assert!(car.recorder.results()[0].best.is_none(), "nor is anything timed");
        assert_eq!(car.recorder.live(car.now).recording, None);
        // the Timers page: times, and no drive
        car.recorder.attend(Open::Timers);
        car.go(3, |_| 0.0);
        car.go(30, |t| t * 12.0);
        car.go(5, |_| 0.0);
        assert!(car.recorder.timed() && !car.recorder.timed());
        assert!(car.recorder.results()[0].best.is_some() && car.recorder.drives().is_empty());
    }

    #[test]
    fn a_drive_is_kept() {
        let mut car = Car::new("kept");
        car.clock(CLOCK);
        car.go(600, |_| 90.0);
        let live = car.recorder.drives()[0];
        assert_eq!((live.id, live.seconds, live.metres), (1, 599, 14_975), "while it is driven, without the second that is open");
        assert!(!car.recorder.file.exists(), "one write a drive");
        car.off(2);
        let kept = Kept::read(&std::fs::read(&car.recorder.file).unwrap()).unwrap();
        let drive = kept.drives[0];
        assert_eq!((drive.oil, drive.power, drive.peak), (Some(104), Some(107), 40), "{drive:?}");
        assert!((drive.fuel.unwrap() as i32 - 1000).abs() < 2, "{drive:?}");
        assert_eq!(drive.start, Some((days(2026, 12, 28) * 86_400 + 17 * 3600 + 59 * 60 + 5) as u32));
        // a stall: it goes on
        car.off(5);
        car.go(60, |_| 50.0);
        assert!(car.recorder.recording() && car.recorder.ended().is_none());
        let trace = car.recorder.trace(1, 97).unwrap();
        assert_eq!((trace[0].unwrap().speed, trace[95].unwrap().speed), (900, 500));
        // the engine is off for good
        car.off(12);
        assert!(!car.recorder.recording());
        assert_eq!((car.recorder.ended(), car.recorder.ended()), (Some(1), None));
        car.go(60, |_| 50.0);
        assert_eq!(car.recorder.drives().len(), 1, "not by itself");
        // another one, which the driver ends; and one that is over at once
        car.recorder.start();
        car.go(60, |_| 50.0);
        assert_eq!(car.recorder.finish(), Some(2));
        car.recorder.start();
        assert_eq!(car.recorder.finish(), None);
        assert_eq!(car.recorder.drives().iter().map(|d| d.id).collect::<Vec<_>>(), [2, 1]);
        // the car goes silent
        car.recorder.start();
        car.go(5, |_| 50.0);
        car.recorder.look(car.now + Duration::from_secs(9));
        assert!(car.recorder.recording());
        car.recorder.look(car.now + ENDS);
        assert_eq!((car.recorder.recording(), car.recorder.ended()), (false, Some(3)));
        // the power goes: the next start has the summaries, and numbers on
        car.off(1);
        let mut next = Recorder::at(car.dir.join("run2"), car.recorder.file.clone());
        assert_eq!(next.drives().len(), 3);
        assert!(next.trace(1, 9).is_none(), "only the summary");
        next.begin(0.0);
        assert_eq!(next.drive.as_ref().unwrap().summary.id, 4);
    }

    #[test]
    fn deleted_is_deleted() {
        let mut car = Car::new("deleted");
        car.go(3, |_| 0.0);
        car.go(30, |t| t * 12.0);
        car.go(5, |_| 0.0);
        assert_eq!(car.recorder.results()[0].last.len(), 1);
        assert_eq!(car.recorder.board(car.now).stage, Stage::Best);
        // from the web interface, in the middle of a drive
        car.go(5, |_| 40.0);
        std::fs::remove_file(&car.recorder.file).unwrap();
        std::fs::remove_dir_all(&car.recorder.logs).unwrap();
        car.go(20, |_| 40.0);
        assert!(car.recorder.results().iter().all(|r| *r == Results::default()));
        assert!(!car.recorder.recording() && car.recorder.drives().is_empty(), "it ends");
        car.recorder.start();
        car.go(20, |_| 40.0);
        // from the car
        car.recorder.forget();
        assert!(!car.recorder.file.exists() && car.recorder.drives().is_empty());
        car.off(3);
        assert!(!car.recorder.file.exists(), "nothing comes back");
    }

    #[test]
    fn places_and_laps_are_in_the_log() {
        let mut car = Car::new("laps");
        rehearse(&mut car.recorder, 135, car.now);
        let live = car.recorder.live(car.now);
        assert_eq!((live.recording, live.places, live.speed), (Some(134), Some(2), Some(144.0)));
        let lap = live.lap.unwrap();
        assert!(lap.last.is_some_and(|t| t.abs_diff(500) <= 1) && lap.now.abs_diff(250) <= 2, "{lap:?}");
        let id = car.recorder.finish().unwrap();
        let drive = car.recorder.drives()[0];
        assert_eq!((drive.id, drive.laps, drive.best_lap.is_some()), (id, 2, true));
        let log = std::fs::read(car.recorder.logs.join("1.log")).unwrap();
        assert_eq!((log.len() % SECOND, Summary::read(&log)), (0, drive));
        let records: Vec<&[u8]> = log[SECOND..].chunks(SECOND).collect();
        let flags: Vec<u8> = records.iter().flat_map(|r| (0..10).map(|i| r[12 * i + 11])).collect();
        let marks: Vec<usize> = (0..flags.len()).filter(|n| flags[*n] & LAP != 0).collect();
        assert_eq!(marks.len(), 3, "the press and twice over the line");
        assert!(marks.windows(2).all(|m| (m[1] - m[0]).abs_diff(500) <= 1), "{marks:?}");
        assert!(marks.windows(2).any(|m| (m[1] - m[0]) as u16 == drive.best_lap.unwrap()), "the phone finds the same times");
        assert!((260..270).contains(&flags.iter().filter(|f| **f & PLACED != 0).count()));
        let word = |r: &[u8], i: usize| i32::from_le_bytes(r[i..i + 4].try_into().unwrap());
        assert!(records[60][128..].chunks(8).all(|p| degrees(word(p, 0)).hypot(degrees(word(p, 4))) < 0.0029 && word(p, 0) != NOWHERE));
        assert!(!std::fs::read(&car.recorder.file).unwrap().windows(8).any(|w| *w == records[60][128..136]), "in the log only");
        // without any position: a press a lap
        car.recorder.start();
        car.go(10, |_| 50.0);
        car.recorder.lap(car.now);
        car.go(30, |_| 50.0);
        car.recorder.lap(car.now);
        car.go(2, |_| 50.0);
        let live = car.recorder.live(car.now);
        assert_eq!((live.places, live.lap.unwrap().last), (None, Some(300)));
        car.recorder.finish();
        let r = std::fs::read(car.recorder.logs.join("2.log")).unwrap();
        assert_eq!((word(&r[SECOND..], 128), word(&r[SECOND..], 140)), (NOWHERE, NOWHERE));
    }

    #[test]
    fn the_logs_have_a_limit() {
        let mut car = Car::new("limit");
        std::fs::create_dir_all(&car.recorder.logs).unwrap();
        for id in [3, 4] {
            std::fs::write(car.recorder.logs.join(format!("{id}.log")), vec![0; 900_000]).unwrap();
        }
        car.go(20, |_| 60.0);
        assert_eq!(car.recorder.drive.as_ref().unwrap().summary.id, 5);
        // (as after 4 hours)
        let drive = car.recorder.drive.as_mut().unwrap();
        (0..14_600).for_each(|_| drive.write());
        drive.begun -= 14_600.0;
        car.go(3, |_| 60.0);
        let logs = car.recorder.logs_there();
        assert_eq!(logs.keys().copied().collect::<Vec<_>>(), [5], "the oldest go first");
        assert!(logs[&5] < MOST);
        let live = car.recorder.drives()[0];
        assert_eq!((live.first, u64::from(live.seconds - live.first + 1) * SECOND as u64), (CUT, logs[&5]));
        let trace = car.recorder.trace(5, 100).unwrap();
        assert_eq!((trace[0], trace[99].unwrap().speed), (None, 600));
    }

    #[test]
    fn what_the_page_goes_through() {
        let mut car = Car::new("page");
        assert_eq!(car.recorder.board(car.now), Board::default());
        car.go(3, |_| 0.0);
        assert_eq!(car.recorder.board(car.now).stage, Stage::Ready);
        car.go(12, |t| t * 20.0);
        assert_eq!(car.recorder.board(car.now).stage, Stage::Timing);
        car.go(1, |_| 0.0);
        let first = car.recorder.board(car.now);
        assert_eq!((first.stage, first.rows[2]), (Stage::Best, None));
        assert!(first.time.is_some_and(|t| (495..=505).contains(&t)), "{first:?}");
        car.go(20, |_| 0.0);
        assert_eq!(car.recorder.board(car.now), first, "until it moves again");
        car.go(12, |t| t * 10.0);
        car.go(1, |_| 0.0);
        let second = car.recorder.board(car.now);
        assert_eq!((second.stage, second.rows[2], second.lit(36)), (Stage::Result, first.time, 18));
        car.go(2, |_| 0.0);
        car.go(4, |t| 30.0 + t);
        car.go(1, |_| 0.0);
        let third = car.recorder.board(car.now);
        assert_eq!((third.stage, third.time, third.rows), (Stage::NotCounted, None, [None, None, first.time]));
        car.go(6, |_| 0.0);
        assert_eq!(car.recorder.board(car.now).stage, Stage::Ready);
        assert_eq!(car.recorder.board(car.now + SILENT), Board::default(), "no word from the car");
        assert_eq!(car.recorder.results()[0].last.iter().map(|t| t.time / 100).collect::<Vec<_>>(), [10, 5]);
    }

    #[test]
    fn files_are_read_as_written() {
        let mut kept = Kept::default();
        for id in 1..=103 {
            kept.put(Summary { id, start: (id % 2 == 0).then_some(id * 1000), seconds: 9, metres: 7, fuel: None, first: 1, oil: Some(-3), power: None, peak: 44, laps: id as u16 % 3, best_lap: (id % 3 == 0).then_some(912) });
        }
        (1..=7).for_each(|i| kept.add(4, Timed { time: 1300 - i, when: Some(u32::from(i)) }));
        kept.add(4, Timed { time: 1400, when: None });
        assert_eq!((kept.drives.len(), kept.drives[0].id), (KEPT, 4));
        assert_eq!((kept.best()[4], kept.results[4].last.len(), kept.results[4].last[0].time), (Some(1293), LAST, 1400));
        let bytes = kept.bytes();
        assert!(bytes.len() <= 32 << 10, "{}", bytes.len());
        assert_eq!(Kept::read(&bytes), Some(kept));
        for bad in [&bytes[..bytes.len() - 1], &bytes[1..], b"", &[0; HEAD][..]] {
            assert_eq!(Kept::read(bad), None);
        }
        assert_eq!((date(days(2028, 2, 29)), days(1970, 1, 1)), ((2028, 2, 29), 0));
    }
}
