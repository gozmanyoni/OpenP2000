// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The car's warnings over the phone's picture (Settings > Car > Car warnings;
//! test build, simulator only so far): a small banner at the top when a check
//! control message comes up in the instrument cluster, for a few seconds each.
//!
//! It is drawn straight into the UI's layer while that shows nothing but the
//! phone (`page_is_blank`), as holes are: a frame of the renderer would take
//! 0.3-0.4 s on the unit and the gauges down. Over any other page there is
//! none; what comes up meanwhile waits for the phone's picture.
//!
//! The cluster stays what counts: the texts are not BMW's (`car_messages.tsv`),
//! and a number without one is shown as it is.

use std::time::{Duration, Instant};

use slint::platform::software_renderer::PremultipliedRgbaColor;

pub const H: usize = 60;
const TOP: usize = 12;
const ICON: usize = 40;
const CELL: (usize, usize) = (28, 36);
const SHEET: (u32, u32) = (32 * 28, 3 * 36);
const LEFT: usize = 16;
const GAP: usize = 12;
const RIGHT: usize = 22;
/// How long one is up: alone, with others waiting, and one that says stop.
const ALONE: Duration = Duration::from_secs(8);
const MANY: Duration = Duration::from_secs(5);
const STOP: Duration = Duration::from_secs(15);
/// A message gone for less than this is the same one (a list comes in parts).
const GONE: Duration = Duration::from_secs(10);
/// Up for less than this when another page came: shown again.
const READ: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Critical,
    Warning,
    Advisory,
}

fn text_of(code: u16) -> (Severity, String) {
    let line = include_str!("car_messages.tsv").lines().filter(|l| !l.starts_with('#')).find_map(|line| {
        let mut parts = line.splitn(3, '\t');
        (parts.next()?.parse() == Ok(code)).then_some((parts.next()?, parts.next()?))
    });
    match line {
        Some((severity, title)) => (
            match severity {
                "C" => Severity::Critical,
                "W" => Severity::Warning,
                _ => Severity::Advisory,
            },
            title.into(),
        ),
        None => (Severity::Warning, format!("Car message {code}")),
    }
}

/// A place on the screen: left, top, width, height.
pub type Place = (usize, usize, usize, usize);

/// What the screen needs.
pub enum Draw {
    /// These rows of pixels, `Place.2` wide; alpha 0 is a hole.
    Banner(Place, Vec<PremultipliedRgbaColor>),
    Holes(Place),
}

struct Up {
    code: u16,
    from: Instant,
    until: Instant,
    place: Place,
}

#[derive(Default)]
pub struct Notice {
    /// What the car shows, and when it last said so.
    known: Vec<(u16, Instant)>,
    /// Still to be shown, the gravest first.
    queue: Vec<u16>,
    up: Option<Up>,
    art: Option<Option<Art>>,
}

impl Notice {
    /// The messages the car shows now. Whether there is one to show by this.
    pub fn hear(&mut self, codes: &[u16], now: Instant) -> bool {
        self.known.retain(|(code, at)| codes.contains(code) || now.saturating_duration_since(*at) < GONE);
        self.queue.retain(|code| self.known.iter().any(|(k, _)| k == code));
        let mut new = false;
        for &code in codes {
            if let Some(known) = self.known.iter_mut().find(|(k, _)| *k == code) {
                known.1 = now;
            } else {
                self.known.push((code, now));
                self.queue.push(code);
                new = true;
            }
        }
        if new {
            self.queue.sort_by_key(|code| text_of(*code).0);
        }
        new
    }

    /// Switched off: nothing waits. What the car shows counts as seen.
    pub fn quiet(&mut self) {
        self.queue.clear();
    }

    /// Until something is to be drawn, if anything is.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.up.as_ref().map(|up| up.until.saturating_duration_since(now))
    }

    /// Another page is drawn over all of the screen.
    pub fn covered(&mut self, now: Instant) {
        if let Some(up) = self.up.take()
            && now.saturating_duration_since(up.from) < READ
        {
            self.queue.insert(0, up.code);
        }
    }

    /// The screen shows the phone and nothing else; its picture is `width` wide
    /// from `left` on. At most a banner's worth of pixels a call.
    pub fn step(&mut self, (left, width): (usize, usize), now: Instant) -> Option<Draw> {
        if self.up.as_ref().is_some_and(|up| now < up.until) {
            // (one that says stop does not wait for one that does not)
            let grave = |code: u16| text_of(code).0 == Severity::Critical;
            let sooner = self.queue.first().is_some_and(|next| grave(*next))
                && self.up.as_ref().is_some_and(|up| !grave(up.code));
            if !sooner {
                return None;
            }
        }
        let old = self.up.take();
        if let Some(old) = &old
            && !self.queue.is_empty()
        {
            // The next one is another width: the old one goes first, and this
            // is asked again at once.
            let place = old.place;
            self.up = None;
            return Some(Draw::Holes(place));
        }
        if self.queue.is_empty() {
            return old.map(|old| Draw::Holes(old.place));
        }
        let Some(art) = self.art.get_or_insert_with(Art::load) else {
            println!("[notice] the pictures do not fit");
            self.queue.clear();
            return None;
        };
        let code = self.queue.remove(0);
        let (severity, text) = text_of(code);
        let more = self.queue.len();
        println!("[notice] car message {code}: {text}");
        let (w, pixels) = art.banner(severity, &text, more, width.saturating_sub(2 * TOP))?;
        let place = (left + (width - w) / 2, TOP, w, H);
        let time = match severity {
            Severity::Critical => STOP,
            _ if more > 0 => MANY,
            _ => ALONE,
        };
        self.up = Some(Up { code, from: now, until: now + time, place });
        Some(Draw::Banner(place, pixels))
    }

    /// More to draw right away: the next banner after the old one's holes.
    pub fn owes(&self) -> bool {
        self.up.is_none() && !self.queue.is_empty()
    }
}

struct Art {
    glyphs: Vec<u8>,
    icon: Vec<u8>,
}

type Rgb = [u32; 3];

impl Art {
    fn load() -> Option<Self> {
        let grey = |bytes: &[u8]| Some(image::load_from_memory(bytes).ok()?.into_luma8());
        let glyphs = grey(include_bytes!("../p2000-art/notice-glyphs.png"))?;
        let icon = grey(include_bytes!("../p2000-art/notice-icon.png"))?;
        (glyphs.dimensions() == SHEET && icon.dimensions() == (ICON as u32, ICON as u32))
            .then(|| Self { glyphs: glyphs.into_raw(), icon: icon.into_raw() })
    }

    /// Where a character's cell starts in the sheet; `?` for one it has not.
    fn cell(c: u8) -> usize {
        let at = usize::from(if (32..127).contains(&c) { c } else { b'?' } - 32);
        at / 32 * CELL.1 * SHEET.0 as usize + at % 32 * CELL.0
    }

    fn width(&self, text: &str) -> usize {
        text.bytes().map(|c| usize::from(self.glyphs[Self::cell(c)])).sum()
    }

    /// The banner's width and pixels; a text too long for `most` is cut.
    fn banner(&self, severity: Severity, text: &str, more: usize, most: usize) -> Option<(usize, Vec<PremultipliedRgbaColor>)> {
        let count = if more > 0 { format!("+{more}") } else { String::new() };
        let tail = if more > 0 { GAP + self.width(&count) } else { 0 };
        let around = LEFT + ICON + GAP + tail + RIGHT;
        let mut text = text.to_string();
        while around + self.width(&text) > most {
            text.pop()?;
        }
        let w = around + self.width(&text);
        let (ground, edge, sign, faint): (Rgb, Rgb, Rgb, Rgb) = match severity {
            Severity::Critical => ([190, 32, 26], [226, 92, 84], [255, 255, 255], [255, 214, 210]),
            _ => ([34, 29, 26], [92, 78, 66], [255, 154, 60], [170, 160, 150]),
        };
        let mut canvas = vec![PremultipliedRgbaColor::default(); w * H];
        for y in 0..H {
            for x in 0..w {
                // How far inside the rounded edge; outside it is a hole.
                const R: f32 = 16.0;
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = (R - px).max(px - (w as f32 - R)).max(0.0);
                let dy = (R - py).max(py - (H as f32 - R)).max(0.0);
                let inside = if dx > 0.0 && dy > 0.0 {
                    R - dx.hypot(dy)
                } else {
                    px.min(py).min(w as f32 - px).min(H as f32 - py)
                };
                if inside > 0.0 {
                    canvas[y * w + x] = solid(if inside < 2.0 { edge } else { ground });
                }
            }
        }
        for y in 0..ICON {
            for x in 0..ICON {
                blend(&mut canvas[((H - ICON) / 2 - 1 + y) * w + LEFT + x], sign, self.icon[y * ICON + x]);
            }
        }
        let mut write = |text: &str, mut left: usize, ink: Rgb| {
            for c in text.bytes() {
                let cell = Self::cell(c);
                for y in 0..CELL.1 {
                    for x in 0..CELL.0.min(w - left) {
                        if (x, y) != (0, 0) {
                            let a = self.glyphs[cell + y * SHEET.0 as usize + x];
                            blend(&mut canvas[((H - CELL.1) / 2 + y) * w + left + x], ink, a);
                        }
                    }
                }
                left += usize::from(self.glyphs[cell]);
            }
        };
        write(&text, LEFT + ICON + GAP, [250, 247, 244]);
        write(&count, w - RIGHT - self.width(&count), faint);
        Some((w, canvas))
    }
}

fn solid([red, green, blue]: Rgb) -> PremultipliedRgbaColor {
    PremultipliedRgbaColor { red: red as u8, green: green as u8, blue: blue as u8, alpha: 255 }
}

fn blend(to: &mut PremultipliedRgbaColor, ink: Rgb, a: u8) {
    if a > 0 && to.alpha == 255 {
        let mix = |ink: u32, was: u8| (ink * u32::from(a) + u32::from(was) * u32::from(255 - a) + 127) / 255;
        *to = solid([mix(ink[0], to.red), mix(ink[1], to.green), mix(ink[2], to.blue)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: (usize, usize) = (0, 896);

    fn up(draw: Option<Draw>) -> Option<Place> {
        match draw {
            Some(Draw::Banner(place, pixels)) => {
                assert_eq!(pixels.len(), place.2 * place.3);
                Some(place)
            }
            _ => None,
        }
    }

    #[test]
    fn every_text_fits_and_is_not_black() {
        let art = Art::load().expect("the pictures");
        let (mut texts, mut widest) = (0, 0);
        for line in include_str!("car_messages.tsv").lines().filter(|l| !l.starts_with('#')) {
            let code = line.split('\t').next().unwrap().parse().unwrap();
            let (severity, text) = text_of(code);
            assert!(!text.starts_with("Car message") && text.bytes().all(|c| (32..127).contains(&c)), "{line}");
            let (w, pixels) = art.banner(severity, &text, 9, 896 - 2 * TOP).unwrap();
            assert_eq!(w, LEFT + ICON + 2 * GAP + RIGHT + art.width(&text) + art.width("+9"), "whole: {text}");
            assert!(pixels.iter().all(|p| p.alpha == 0 || p.alpha == 255 && (p.red | p.green | p.blue) >= super::super::KEY_FLOOR));
            (texts, widest) = (texts + 1, widest.max(w));
        }
        assert_eq!(texts, 396);
        println!("the widest banner: {widest}");
        assert_eq!(text_of(9999), (Severity::Warning, "Car message 9999".into()));
        assert!(art.banner(Severity::Warning, &"W".repeat(200), 0, 400).unwrap().0 <= 400);
        if let Some(path) = std::env::var_os("NOTICE_PICTURE") {
            let mut out = image::RgbImage::from_pixel(896, 4 * 72, image::Rgb([90, 110, 130]));
            for (n, (code, more)) in [(63, 0), (164, 0), (24, 3), (9999, 0)].into_iter().enumerate() {
                let (severity, text) = text_of(code);
                let (w, pixels) = art.banner(severity, &text, more, 872).unwrap();
                for (i, p) in pixels.iter().enumerate().filter(|(_, p)| p.alpha > 0) {
                    out.put_pixel(((896 - w) / 2 + i % w) as u32, (n * 72 + 6 + i / w) as u32, image::Rgb([p.red, p.green, p.blue]));
                }
            }
            out.save(path).unwrap();
        }
    }

    #[test]
    fn each_is_shown_once_the_gravest_first() {
        let (mut n, t) = (Notice::default(), Instant::now());
        let s = |s: u64| t + Duration::from_secs(s);
        assert!(!n.hear(&[], t) && n.step(ALL, t).is_none() && n.wait(t).is_none());
        assert!(n.hear(&[164, 24, 63], t));
        let first = up(n.step(ALL, t)).unwrap();
        assert_eq!((n.up.as_ref().unwrap().code, n.wait(t)), (63, Some(STOP)));
        assert_eq!((first.0 + first.2.div_ceil(2)), 448, "in the middle of the phone's picture");
        assert!(!n.hear(&[164, 24, 63], s(1)) && n.step(ALL, s(14)).is_none());
        n.hear(&[164, 24, 63], s(14));
        // holes where it was, then the next at once
        assert!(matches!(n.step(ALL, s(15)), Some(Draw::Holes(place)) if place == first));
        assert!(n.owes() && up(n.step(ALL, s(15))).is_some());
        assert_eq!((n.up.as_ref().unwrap().code, n.wait(s(15))), (24, Some(MANY)));
        n.hear(&[164, 24, 63], s(20));
        assert!(matches!(n.step(ALL, s(20)), Some(Draw::Holes(_))) && up(n.step(ALL, s(20))).is_some());
        assert_eq!((n.up.as_ref().unwrap().code, n.wait(s(20))), (164, Some(ALONE)));
        assert!(matches!(n.step(ALL, s(28)), Some(Draw::Holes(_))) && !n.owes() && n.step(ALL, s(28)).is_none());
        // gone for a moment is not new; gone for longer is
        n.hear(&[24, 63], s(29));
        assert!(!n.hear(&[164, 24, 63], s(29)));
        n.hear(&[24], s(40));
        assert!(n.hear(&[24, 63], s(41)));
    }

    #[test]
    fn a_grave_one_does_not_wait_and_another_page_holds_all() {
        let (mut n, t) = (Notice::default(), Instant::now());
        let s = |s: u64| t + Duration::from_secs(s);
        n.hear(&[164], t);
        assert!(up(n.step(ALL, t)).is_some());
        assert!(n.hear(&[164, 63], s(1)));
        assert!(matches!(n.step(ALL, s(1)), Some(Draw::Holes(_))) && up(n.step(ALL, s(1))).is_some());
        assert_eq!(n.up.as_ref().unwrap().code, 63);
        n.covered(s(2));
        assert!(n.wait(s(2)).is_none() && n.owes(), "hardly seen: again later");
        assert!(up(n.step((384, 896), s(9))).unwrap().0 > 384);
        n.covered(s(20));
        assert!(!n.owes(), "read");
        n.hear(&[164, 63, 24], s(21));
        n.quiet();
        assert!(!n.owes() && !n.hear(&[164, 63, 24], s(22)));
        // gone before it could be shown
        n.hear(&[164, 63, 24, 35], s(23));
        n.hear(&[164, 63, 24], s(40));
        assert!(!n.owes());
    }
}
