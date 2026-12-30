// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The drive recorder's pages under Home > Vehicle (ui/drives.slint): Record, Drives, one
//! drive and Timers. The knob's stops: 0 is the way back; then the rows, or in one drive the
//! places along its time. What is drawn there is worked out when the choice changes, not for
//! each frame.
//!
//! Record is the live view. A push starts the recording; then a push asks what to do (a lap,
//! stop, go on), and a turn leads to the phone's page. The renderer knows three changed
//! rectangles at most and draws what lies around more of them, so each step
//! changes a part of the numbers only ([`Pages::live`]).

use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use livi_ui_model::settings::drives as rows;

use super::drives::{Live, Open, Point, Recorder, Results, Summary, date};
use super::timers::{TESTS, tenths};
use crate::{AppWindow, DrivesFigure, DrivesPage, DrivesRow, DrivesRun, DrivesState, LiveState};

/// Rows that are seen at once.
const SEEN: usize = 6;
const NAMES: [&str; TESTS] = ["0-100 km/h", "100-200 km/h", "80-120 km/h", "0-60 mph", "Quarter mile"];
/// Places along one drive, and points of the line from one to the next.
const PLACES: usize = 100;
const FINER: usize = 2;
/// Left, top, width and height of the large plot.
const PLOT: (f32, f32, f32, f32) = (46.0, 165.0, 1188.0, 140.0);
const SMALL: (f32, f32) = (560.0, 120.0);
/// The bar of the best time, px, and the least.
const BAR: (f32, f32) = (253.0, 12.0);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Page {
    #[default]
    Drives,
    One,
    Timers,
    Live,
}

/// What a push offers while it records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Offer {
    Lap,
    Stop,
    Go,
}
const OFFERS: [(Offer, &str); 3] = [(Offer::Lap, "Lap line here"), (Offer::Stop, "Stop"), (Offer::Go, "Keep recording")];
/// They go again after so long without a turn.
const OFFERED: Duration = Duration::from_secs(8);
/// The full scale of the engine speed's bar without a chosen engine, and above its redline.
const SCALE: (f32, f32) = (8000.0, 500.0);

type Trace = Vec<Option<Point>>;

#[derive(Default)]
pub struct Pages {
    page: Page,
    drives: Vec<Summary>,
    results: [Results; TESTS],
    today: Option<u32>,
    /// The first row that is seen.
    top: usize,
    /// The drive whose line is drawn: its place in the list, how fine, and the line.
    traced: Option<(usize, usize, Option<Trace>)>,
    /// The page of Vehicle this was opened as.
    key: &'static str,
    /// The drive that is open was just recorded.
    saved: bool,
    /// Since when the offers are up.
    offered: Option<Instant>,
    /// Which part of the live view is next.
    part: u8,
}

impl Pages {
    /// `key`: `RECORD`, `TIMERS` or `DRIVES` of the settings' tree.
    pub fn open(&mut self, key: &'static str, recorder: &mut Recorder, now: Instant) {
        let page = match key {
            rows::RECORD => Page::Live,
            rows::TIMERS => Page::Timers,
            _ => Page::Drives,
        };
        *self = Self { page, key, ..Self::default() };
        self.read(recorder, now);
    }

    fn read(&mut self, recorder: &mut Recorder, now: Instant) {
        (self.drives, self.results, self.today) = (recorder.drives(), recorder.results(), recorder.time(now));
    }

    pub fn is(&self, key: &str) -> bool {
        self.key == key
    }

    pub fn listens(&self) -> Open {
        match self.page {
            Page::Live => Open::Live,
            Page::Timers => Open::Timers,
            _ => Open::None,
        }
    }

    /// The knob was turned on the live view while it records: on to the phone.
    pub fn turns_away(&self, recorder: &Recorder) -> bool {
        self.page == Page::Live && recorder.recording() && self.offered.is_none()
    }

    /// The knob's stops besides the way back.
    pub fn stops(&self) -> usize {
        match self.page {
            Page::Drives => self.drives.len(),
            Page::One => if self.trace_of_one().is_some() { PLACES } else { 0 },
            Page::Timers => TESTS,
            Page::Live => if self.offered.is_some() { OFFERS.len() } else { 1 },
        }
    }

    fn trace_of_one(&self) -> Option<&Trace> {
        self.traced.as_ref()?.2.as_ref()
    }

    /// A push on a stop: the stop to go on from, if that did something.
    pub fn push(&mut self, stop: usize, recorder: &mut Recorder, now: Instant) -> Option<usize> {
        let at = stop.checked_sub(1)?;
        if self.page == Page::Live {
            return Some(self.push_live(at, recorder, now));
        }
        if self.page != Page::Drives || at >= self.drives.len() {
            return None;
        }
        self.one(at, recorder);
        Some(self.stops().min(1))
    }

    fn one(&mut self, at: usize, recorder: &Recorder) {
        self.page = Page::One;
        self.trace(at, (PLACES - 1) * FINER + 1, recorder);
    }

    fn push_live(&mut self, at: usize, recorder: &mut Recorder, now: Instant) -> usize {
        if !recorder.recording() {
            recorder.start();
            return 1;
        }
        if self.offered.is_none() {
            self.offered = Some(now);
            return 1;
        }
        self.offered = None;
        match OFFERS.get(at).map(|o| o.0) {
            Some(Offer::Lap) => recorder.lap(now),
            Some(Offer::Stop) => {
                let id = recorder.finish();
                return self.recorded(id, recorder, now);
            }
            _ => {}
        }
        1
    }

    /// A recording ended: it is shown. The stop to go on from.
    fn recorded(&mut self, id: Option<u32>, recorder: &mut Recorder, now: Instant) -> usize {
        self.offered = None;
        self.read(recorder, now);
        let Some(at) = id.and_then(|id| self.drives.iter().position(|d| d.id == id)) else { return 1 };
        self.saved = true;
        self.one(at, recorder);
        self.stops().min(1)
    }

    /// Back from one drive: the stop it was opened from. `None`: this page is to be left.
    pub fn back(&mut self) -> Option<usize> {
        if self.offered.take().is_some() {
            return Some(1);
        }
        (self.page == Page::One && !self.saved).then(|| {
            self.page = Page::Drives;
            self.traced.take().map_or(0, |(at, ..)| at + 1)
        })
    }

    /// The stop of a touched row.
    pub fn touched(&self, row: usize) -> usize {
        if self.page == Page::Live { row + 1 } else { self.top + row + 1 }
    }

    /// The stop at a place on the large plot.
    pub fn along(&self, x: f32) -> usize {
        let part = ((x - PLOT.0) / PLOT.2).clamp(0.0, 1.0);
        1 + (part * (PLACES - 1) as f32).round() as usize
    }

    fn trace(&mut self, at: usize, count: usize, recorder: &Recorder) {
        if self.traced.as_ref().is_none_or(|t| (t.0, t.1) != (at, count)) {
            let line = self.drives.get(at).and_then(|d| recorder.trace(d.id, count));
            self.traced = Some((at, count, line));
        }
    }

    pub fn show(&mut self, ui: &AppWindow, stop: usize, recorder: &mut Recorder, now: Instant) {
        let s = ui.global::<DrivesState>();
        let chosen = stop.saturating_sub(1);
        s.set_page(match self.page {
            Page::Drives => DrivesPage::Drives,
            Page::One => DrivesPage::Drive,
            Page::Timers => DrivesPage::Timers,
            Page::Live => DrivesPage::Live,
        });
        if self.page == Page::Live {
            self.offered = self.offered.map(|_| now);
            s.set_at(if stop == 0 { -1 } else { chosen as i32 });
            return self.show_live(ui, recorder, now);
        }
        if self.page == Page::One {
            s.set_at(if stop == 0 { -1 } else { 0 });
            return self.show_one(&s, chosen);
        }
        if stop > 0 {
            self.top = self.top.clamp((chosen + 1).saturating_sub(SEEN), chosen);
        }
        s.set_at(if stop == 0 { -1 } else { (chosen - self.top) as i32 });
        let rows: Vec<DrivesRow> = if self.page == Page::Timers {
            let time = |r: &Results| r.best.map_or("--".into(), |b| format!("{} s", seconds(b.time)));
            NAMES.iter().zip(&self.results).map(|(name, r)| DrivesRow { label: (*name).into(), value: time(r).into() }).collect()
        } else {
            let row = |d: &Summary| DrivesRow { label: self.name(d).into(), value: distance(d).join(" ").into() };
            self.drives.iter().skip(self.top).take(SEEN).map(row).collect()
        };
        s.set_rows(model(rows));
        if self.page == Page::Timers {
            s.set_title("Timers".into());
            self.show_timer(&s, chosen);
        } else {
            s.set_title("Drives".into());
            s.set_empty(self.drives.is_empty());
            self.trace(chosen, SMALL.0 as usize / 4 + 1, recorder);
            if let Some(d) = self.drives.get(chosen) {
                s.set_name(self.name(d).into());
                s.set_figures(figures(d, false));
                self.draw(&s, SMALL);
            }
        }
    }

    /// Every so often while the page is open: ten times a second with each word on the car's
    /// motion, or without one for a second. The stop to go on from, if that changed.
    pub fn live(&mut self, ui: &AppWindow, recorder: &mut Recorder, now: Instant) -> Option<usize> {
        if self.page == Page::Timers && recorder.timed() {
            self.results = recorder.results();
            return Some(ui.global::<crate::Focus>().get_main_index().max(0) as usize);
        }
        if self.page != Page::Live {
            return None;
        }
        if let Some(id) = recorder.ended() {
            return Some(self.recorded(Some(id), recorder, now));
        }
        if self.offered.is_some_and(|at| now.saturating_duration_since(at) >= OFFERED) {
            self.offered = None;
            return Some(1);
        }
        let live = recorder.live(now);
        let l = ui.global::<LiveState>();
        self.part = (self.part + 1) % 10;
        match self.part {
            0 => {
                show_time(&l, &live);
                show_temperatures(&l, &live);
            }
            5 => {
                show_time(&l, &live);
                self.show_laps(&l, &live);
            }
            n if n % 2 == 1 || live.speed.is_none() => show_engine(&l, &live),
            _ => show_motion(&l, &live),
        }
        if live.speed.is_none() {
            show_motion(&l, &live);
        }
        None
    }

    fn show_live(&mut self, ui: &AppWindow, recorder: &mut Recorder, now: Instant) {
        let live = recorder.live(now);
        let l = ui.global::<LiveState>();
        show_time(&l, &live);
        show_temperatures(&l, &live);
        show_engine(&l, &live);
        show_motion(&l, &live);
        self.show_laps(&l, &live);
        let offers = OFFERS.iter().filter(|_| self.offered.is_some()).map(|o| SharedString::from(if o.0 == Offer::Lap && live.places.is_none() { "Lap" } else { o.1 })).collect();
        l.set_offers(model(offers));
    }

    fn show_laps(&self, l: &LiveState, live: &Live) {
        let tenth = |t: Option<u16>| t.map_or("--".into(), |t| lap_time(t.into()));
        let run = |t: Option<u16>| t.map_or("--".into(), |t| format!("{} s", seconds(t)));
        let (names, values) = match live.lap {
            // (its tenths would only flicker)
            Some(lap) => (["Lap", "Last lap", "Best lap"], [minutes(lap.now / 10), tenth(lap.last), tenth(lap.best)]),
            None => (["", "Last 0-100", "Best 0-100"], [String::new(), run(live.last), run(live.best)]),
        };
        let row = |(label, value): (&str, String)| DrivesRow { label: label.into(), value: value.into() };
        let new: Vec<DrivesRow> = names.into_iter().zip(values).map(row).collect();
        if !l.get_laps().iter().eq(new.iter().cloned()) {
            l.set_laps(model(new));
        }
    }

    fn show_one(&self, s: &DrivesState, place: usize) {
        let Some((at, ..)) = &self.traced else { return };
        let d = &self.drives[*at];
        s.set_title(self.name(d).into());
        let laps = (d.laps > 0).then(|| {
            let best = d.best_lap.map_or(String::new(), |t| format!(", best {}", lap_time(t.into())));
            format!("{} {}{best}", d.laps, if d.laps == 1 { "lap" } else { "laps" })
        });
        let note = if self.saved { "Saved. On a phone: the unit's Wi-Fi, then Drives" } else { "" };
        s.set_note(laps.into_iter().chain((!note.is_empty()).then(|| note.into())).collect::<Vec<_>>().join(".  ").into());
        s.set_figures(figures(d, true));
        self.draw(s, (PLOT.2, PLOT.3));
        let clock = |s: u32| d.start.map_or_else(|| format!("{}:{:02}", s / 3600, s / 60 % 60), |start| hour(start + s));
        s.set_from(clock(0).into());
        s.set_to(clock(d.seconds).into());
        let Some(trace) = self.trace_of_one() else { return };
        let most = fastest(trace);
        let (step, y) = (PLOT.2 / (PLACES - 1) as f32, |p: Option<Point>| PLOT.1 + PLOT.3 * (1.0 - part(p, most)));
        let point = trace.get(place * FINER).copied().flatten();
        let x = PLOT.0 + step * place as f32;
        s.set_cursor_on(true);
        s.set_cursor_x(x);
        s.set_cursor_y(y(point));
        s.set_reading(point.map_or("--".into(), |p| format!("{:.0} km/h", f32::from(p.speed) / 10.0)).into());
        // The reading stands at the right of the cursor, at its left near the end; higher up
        // where the line would cross it.
        const WIDE: f32 = 134.0;
        let left = x + 15.0 + WIDE > PLOT.0 + PLOT.2;
        let from = if left { x - 15.0 - WIDE } else { x + 15.0 };
        let crossed = trace.iter().enumerate().any(|(i, p)| {
            let at = PLOT.0 + step * i as f32 / FINER as f32;
            p.is_some() && (from - 6.0..from + WIDE + 6.0).contains(&at) && y(*p) < 200.0
        });
        s.set_reading_base(if crossed { 150.0 } else { 190.0 });
        // (up there are the axis' names)
        let from = if crossed { from.clamp(PLOT.0 + 64.0, PLOT.0 + PLOT.2 - 54.0 - WIDE) } else { from };
        s.set_reading_x(from);
        s.set_reading_left(left);
    }

    /// The line and what lies above it, `w` x `h`.
    fn draw(&self, s: &DrivesState, (w, h): (f32, f32)) {
        let trace = self.trace_of_one();
        s.set_plotted(trace.is_some());
        let Some(trace) = trace else { return };
        let most = fastest(trace);
        let step = w / (trace.len().max(2) - 1) as f32;
        let (mut line, mut above, mut on) = (String::new(), String::from("M 0 -2"), false);
        for (i, p) in trace.iter().enumerate() {
            let (x, y) = (step * i as f32, h * (1.0 - part(*p, most)));
            above += &format!(" L {x:.1} {y:.1}");
            if p.is_some() {
                line += &format!("{} {x:.1} {y:.1} ", if on { "L" } else { "M" });
            }
            on = p.is_some();
        }
        above += &format!(" L {w} -2 Z");
        s.set_line(line.into());
        s.set_above(above.into());
    }

    fn show_timer(&self, s: &DrivesState, test: usize) {
        let r = &self.results[test];
        s.set_name(NAMES[test].into());
        s.set_empty(r.best.is_none());
        let Some(best) = r.best else { return };
        s.set_best(seconds(best.time).into());
        s.set_best_when(best.when.map_or("Best".into(), |t| format!("Best, {}", day(t, false))).into());
        let runs = r.last.iter().map(|run| DrivesRun {
            when: run.when.map_or("No date".into(), |t| format!("{}, {}", self.today(t).unwrap_or_else(|| day(t, false)), hour(t))).into(),
            time: format!("{} s", seconds(run.time)).into(),
            bar: bar(run.time, best.time),
            best: tenths(run.time) == tenths(best.time),
        });
        s.set_runs(model(runs.collect()));
    }

    fn name(&self, d: &Summary) -> String {
        d.start.map_or_else(|| format!("Drive {}", d.id), |t| {
            let ago = |t: u32| Some(self.today? / 86_400).and_then(|today| today.checked_sub(t / 86_400));
            let day = if ago(t) == Some(1) { "Yesterday".into() } else { self.today(t).unwrap_or_else(|| day(t, true)) };
            format!("{day}, {}", hour(t))
        })
    }

    fn today(&self, t: u32) -> Option<String> {
        (self.today? / 86_400 == t / 86_400).then(|| "Today".into())
    }
}

fn show_time(l: &LiveState, live: &Live) {
    l.set_recording(live.recording.is_some());
    l.set_time(live.recording.map(minutes).unwrap_or_default().into());
    l.set_places(match live.places {
        None => "No GPS".into(),
        Some(0) => "GPS: slow".into(),
        Some(n) => format!("GPS: {n} per second").into(),
    });
    l.set_talks(live.speed.is_some());
}

fn show_temperatures(l: &LiveState, live: &Live) {
    let warmth = |v: Option<f32>| v.map_or("--".into(), |v| format!("{v:.0} °C"));
    l.set_oil(warmth(live.oil).into());
    l.set_coolant(warmth(live.coolant).into());
}

fn show_engine(l: &LiveState, live: &Live) {
    let red = super::telemetry::redline();
    let scale = red.map_or(SCALE.0, |red| red + SCALE.1);
    l.set_red(red.map_or(1.0, |red| red / scale));
    l.set_revs((live.rpm.unwrap_or(0.0) / scale).clamp(0.0, 1.0));
    // (single revolutions would only flicker)
    l.set_rpm(live.rpm.map_or("--".into(), |v| format!("{:.0}", (v / 10.0).round() * 10.0)).into());
    l.set_power(live.power.map_or("--".into(), |v| format!("{v:.0}")).into());
}

fn show_motion(l: &LiveState, live: &Live) {
    l.set_speed(live.speed.map_or("--".into(), |v| format!("{:.0}", v.floor())).into());
    let g = live.force.map(|(along, across)| along.hypot(across));
    l.set_force(g.map_or("--".into(), |g| format!("{g:.2}")).into());
    // The rim is 1 g; more stays there.
    let (along, across) = live.force.unwrap_or_default();
    let far = g.unwrap_or(0.0).max(1.0);
    l.set_across(across / far);
    l.set_along(along / far);
}

/// "2:05", "1:02:05".
fn minutes(s: u32) -> String {
    if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
}

/// Tenths of a second as "1:42.3".
fn lap_time(t: u32) -> String {
    format!("{}.{}", minutes(t / 10), t % 10)
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(rows)))
}

fn fastest(trace: &Trace) -> u16 {
    trace.iter().flatten().map(|p| p.speed).max().unwrap_or(0).max(1)
}

fn part(p: Option<Point>, most: u16) -> f32 {
    p.map_or(0.0, |p| f32::from(p.speed) / f32::from(most))
}

fn seconds(time: u16) -> String {
    format!("{}.{}", tenths(time) / 10, tenths(time) % 10)
}

/// Magnified, or five times that are much alike would look the same: a quarter slower
/// than the best is nothing.
fn bar(time: u16, best: u16) -> f32 {
    let (time, best) = (f32::from(tenths(time)), f32::from(tenths(best).max(1)));
    (BAR.0 * (1.0 - 4.0 * (time - best) / best)).round().max(BAR.1)
}

fn hour(t: u32) -> String {
    format!("{:02}:{:02}", t % 86_400 / 3600, t / 60 % 60)
}

/// "Sun 27 Dec", or without the weekday.
fn day(t: u32, week: bool) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = i64::from(t / 86_400);
    let (_, month, date) = date(days);
    let week = if week { format!("{} ", DAYS[days as usize % 7]) } else { String::new() };
    format!("{week}{date} {}", MONTHS[month as usize - 1])
}

fn distance(d: &Summary) -> [String; 2] {
    let km = d.metres as f32 / 1000.0;
    [if km < 99.95 { format!("{km:.1}") } else { format!("{km:.0}") }, "km".into()]
}

fn figures(d: &Summary, one: bool) -> ModelRc<DrivesFigure> {
    let known = |v: Option<String>, unit: &str| v.map_or(["--".into(), String::new()], |v| [v, unit.into()]);
    let time = match d.seconds {
        s if s < 60 => [s.to_string(), "s".into()],
        s if s < 3600 => [(s / 60).to_string(), "min".into()],
        s => [format!("{}:{:02}", s / 3600, s / 60 % 60), "h".into()],
    };
    let last = if one {
        ("Peak G", [format!("{:.2}", f32::from(d.peak) / 100.0), "g".into()])
    } else {
        ("Average", known(d.average().map(|v| format!("{v:.0}")), "km/h"))
    };
    let all = [
        ("Time", time),
        ("Distance", distance(d)),
        ("Fuel", known(d.fuel.map(|ml| format!("{:.1}", ml as f32 / 1000.0)), "L")),
        ("Highest oil", known(d.oil.map(|c| c.to_string()), "°C")),
        ("Peak power est.", known(d.power.map(|hp| hp.to_string()), "hp")),
        last,
    ];
    let text = |s: String| SharedString::from(s);
    model(all.into_iter().map(|(label, [number, unit])| DrivesFigure { label: label.into(), number: text(number), unit: text(unit) }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drives::days;

    #[test]
    fn bars_are_as_drawn() {
        for (time, drawn) in [(470, 207.0), (450, 253.0), (460, 230.0), (480, 184.0), (510, 115.0)] {
            assert!((bar(time, 450) - drawn).abs() <= 3.0, "{time}: {}", bar(time, 450));
        }
        assert_eq!((bar(570, 450), bar(9000, 450)), (BAR.1, BAR.1));
    }

    #[test]
    fn times_of_laps() {
        assert_eq!([0, 5, 612, 36_005].map(lap_time), ["0:00.0", "0:00.5", "1:01.2", "1:00:00.5"]);
    }

    #[test]
    fn dates_and_figures() {
        let at = |month, day_, minute: i64| (days(2026, month, day_) * 86_400 + minute * 60) as u32;
        let pages = Pages { today: Some(at(12, 28, 1122)), ..Pages::default() };
        let name = |start| pages.name(&Summary { id: 12, start, ..Summary::default() });
        assert_eq!(name(Some(at(12, 28, 1078))), "Today, 17:58");
        assert_eq!(name(Some(at(12, 27, 1290))), "Yesterday, 21:30");
        assert_eq!(name(Some(at(12, 26, 605))), "Sat 26 Dec, 10:05");
        assert_eq!(name(Some(at(12, 29, 5))), "Tue 29 Dec, 00:05", "the clock was set back");
        assert_eq!((name(None), Pages::default().name(&Summary { start: Some(at(12, 28, 0)), ..Summary::default() })), ("Drive 12".into(), "Mon 28 Dec, 00:00".into()));
        let km = |metres| distance(&Summary { metres, ..Summary::default() }).join(" ");
        assert_eq!([31_420, 99_949, 99_950, 142_300].map(km), ["31.4 km", "99.9 km", "100 km", "142 km"]);
    }
}
