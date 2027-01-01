// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Where the phone's song is, for the Media page's line and its two times.
//!
//! The phone says it now and then (Android Auto in whole seconds, CarPlay in
//! milliseconds); in between the song goes on by itself while it plays. LIVI's
//! own page has its `Playback` for that, but this UI does not run that page's
//! code, and it draws a frame only when something changes: so here a whole
//! second is the smallest step, and [`PhoneTime::wait`] says when the next one
//! is due. Nothing here reads a clock.

use std::time::{Duration, Instant};

use serde_json::Value;

/// After a second has begun: what the phone says itself usually comes first.
const LATE: Duration = Duration::from_millis(100);

/// What core's `nowPlaying` says about the song's time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Told {
    song: [String; 3],
    length_ms: f64,
    at_ms: Option<f64>,
    playing: bool,
}

impl Told {
    pub fn of(now_playing: &Value) -> Self {
        let text = |key: &str| now_playing[key].as_str().unwrap_or_default().to_string();
        Self {
            song: [text("title"), text("artist"), text("album")],
            length_ms: now_playing["durationMs"].as_f64().unwrap_or(0.0).max(0.0),
            at_ms: now_playing["elapsedMs"].as_f64().map(|ms| ms.max(0.0)),
            playing: now_playing["playing"] == true,
        }
    }
}

/// What the page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Line {
    pub elapsed_ms: f32,
    pub length_ms: f32,
    /// 0 to 1.
    pub progress: f32,
}

#[derive(Debug, Default)]
pub struct PhoneTime {
    told: Option<Told>,
    /// Where the song was, and when.
    base: Option<(f64, Instant)>,
}

impl PhoneTime {
    /// Takes what core says now; the same again changes nothing.
    pub fn hear(&mut self, told: Told, now: Instant) {
        if self.told.as_ref() == Some(&told) {
            return;
        }
        let at = match &self.told {
            // The title comes before the new song's own time: until then the old one's stands there.
            Some(old) if old.at_ms == told.at_ms && old.song != told.song => told.at_ms.map(|_| 0.0),
            // Paused, or on again: where it is by now.
            Some(old) if old.at_ms == told.at_ms => self.at(now),
            _ => told.at_ms,
        };
        self.base = at.map(|at| (at, now));
        self.told = Some(told);
    }

    /// Where the song is, ms; `None` when the phone does not say.
    fn at(&self, now: Instant) -> Option<f64> {
        let (told, (at, since)) = (self.told.as_ref()?, self.base?);
        let gone = if told.playing { now.saturating_duration_since(since).as_secs_f64() * 1000.0 } else { 0.0 };
        let end = if told.length_ms > 0.0 { told.length_ms } else { f64::INFINITY };
        Some((at + gone).min(end))
    }

    pub fn line(&self, now: Instant) -> Line {
        let length = self.told.as_ref().map_or(0.0, |told| told.length_ms);
        let elapsed = (self.at(now).unwrap_or(0.0) / 1000.0).floor() * 1000.0;
        Line {
            elapsed_ms: elapsed as f32,
            length_ms: length as f32,
            progress: if length > 0.0 { (elapsed / length) as f32 } else { 0.0 },
        }
    }

    /// Until the line changes by itself; `None` while it stands still.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let told = self.told.as_ref().filter(|told| told.playing)?;
        let at = self.at(now)?;
        if told.length_ms > 0.0 && at >= told.length_ms {
            return None;
        }
        Some(Duration::from_secs_f64((1000.0 - at % 1000.0) / 1000.0) + LATE)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn told(title: &str, at: u32, playing: bool) -> Told {
        Told::of(&json!({"title": title, "elapsedMs": at, "durationMs": 200_000, "playing": playing}))
    }

    fn after(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn it_goes_on_between_the_phones_words() {
        let (mut p, t) = (PhoneTime::default(), Instant::now());
        p.hear(told("A", 50_000, true), t);
        assert_eq!(p.line(t), Line { elapsed_ms: 50_000.0, length_ms: 200_000.0, progress: 0.25 });
        assert_eq!(p.wait(t), Some(Duration::from_millis(1100)));
        assert_eq!(p.line(after(t, 999)).elapsed_ms, 50_000.0, "whole seconds");
        assert_eq!(p.line(after(t, 1100)).elapsed_ms, 51_000.0);
        // The same again, as with another part of core's state: no step back.
        p.hear(told("A", 50_000, true), after(t, 2500));
        assert_eq!(p.line(after(t, 3100)).elapsed_ms, 53_000.0);
        // The phone knows better.
        p.hear(told("A", 90_000, true), after(t, 3200));
        assert_eq!(p.line(after(t, 3200)).elapsed_ms, 90_000.0);
    }

    #[test]
    fn a_pause_holds_it_where_it_is() {
        let (mut p, t) = (PhoneTime::default(), Instant::now());
        p.hear(told("A", 10_000, true), t);
        p.hear(told("A", 10_000, false), after(t, 5000));
        assert_eq!((p.line(after(t, 60_000)).elapsed_ms, p.wait(after(t, 60_000))), (15_000.0, None));
        p.hear(told("A", 10_000, true), after(t, 60_000));
        assert_eq!(p.line(after(t, 62_000)).elapsed_ms, 17_000.0);
    }

    #[test]
    fn a_new_song_starts_at_its_beginning() {
        let (mut p, t) = (PhoneTime::default(), Instant::now());
        p.hear(told("A", 180_000, true), t);
        p.hear(told("B", 180_000, true), after(t, 500));
        assert_eq!(p.line(after(t, 500)).elapsed_ms, 0.0, "the time is still the old song's");
        p.hear(told("B", 1000, true), after(t, 1500));
        assert_eq!(p.line(after(t, 1500)).elapsed_ms, 1000.0);
    }

    #[test]
    fn it_ends_with_the_song_and_is_empty_without_a_time() {
        let (mut p, t) = (PhoneTime::default(), Instant::now());
        assert_eq!((p.line(t), p.wait(t)), (Line::default(), None), "nothing heard");
        p.hear(told("A", 199_000, true), t);
        assert_eq!((p.line(after(t, 9000)).progress, p.wait(after(t, 9000))), (1.0, None));
        p.hear(Told::of(&json!({"title": "B", "durationMs": 200_000, "playing": true})), t);
        assert_eq!((p.line(after(t, 9000)).elapsed_ms, p.wait(t)), (0.0, None), "the phone does not say");
        // A radio in the phone has no end.
        p.hear(Told::of(&json!({"elapsedMs": 5000.0, "playing": true})), t);
        assert_eq!(p.line(after(t, 1000)), Line { elapsed_ms: 6000.0, length_ms: 0.0, progress: 0.0 });
    }
}
