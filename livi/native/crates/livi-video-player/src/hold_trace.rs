// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: does the parser or the decoder keep a picture until the next one arrives?
//!
//! Counts buffers at four places: into the parser (appsrc's output), out of the parser, into
//! the decoder (after the queue) and out of the decoder. When a picture leaves an element, the
//! number of inputs that element has taken beyond the ones already handed out, less the one
//! leaving, is what it is holding: 0 for every picture means no hold, 1 means each picture
//! leaves only when the next one came in. For the decoder, the picture's PTS is also compared
//! with the PTS of its newest input: "newest" when they match (out at once), "older" when it
//! belongs to an earlier input.
//!
//! One line after the first 60 decoded pictures and then per 1800:
//! `[gst_video] hold: N pictures, parser held 0:a 1:b 2+:c, decoder held 0:d 1:e 2:f 3+:g,
//! decoder output pts newest:h older:i`
//!
//! A flush (stream restart) zeroes the counts. Cost per picture: four probe calls, each a
//! mutex lock and a few adds. Only with `LIVI_GST_HOLD_TRACE=1`
//! (default off: no probes).

use gstreamer as gst;
use gstreamer::prelude::*;
use std::sync::{Arc, Mutex};

use crate::Say;

pub(crate) fn enabled() -> bool {
    std::env::var("LIVI_GST_HOLD_TRACE").is_ok_and(|v| v.trim() == "1")
}

const FIRST_REPORT: u32 = 60;
const REPORT_EVERY: u32 = 1800;

#[derive(Default)]
struct Counts {
    parser_in: u64,
    parser_out: u64,
    dec_in: u64,
    dec_out: u64,
    last_in_pts: Option<u64>,
    parser_held: [u32; 3],
    dec_held: [u32; 4],
    newest: u32,
    older: u32,
    pictures: u32,
    reports: u32,
}

pub(crate) struct Holds {
    counts: Mutex<Counts>,
    say: Say,
}

impl Holds {
    pub(crate) fn new(say: Say) -> Self {
        Self {
            counts: Mutex::new(Counts::default()),
            say,
        }
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.counts.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn parser_in(&self) {
        self.counts().parser_in += 1;
    }

    pub(crate) fn parser_out(&self) {
        let mut c = self.counts();
        c.parser_out += 1;
        let held = c.parser_in.saturating_sub(c.parser_out).min(2) as usize;
        c.parser_held[held] += 1;
    }

    pub(crate) fn decoder_in(&self, pts: Option<u64>) {
        let mut c = self.counts();
        c.dec_in += 1;
        c.last_in_pts = pts;
    }

    pub(crate) fn decoder_out(&self, pts: Option<u64>) {
        let line = {
            let mut c = self.counts();
            c.dec_out += 1;
            let held = c.dec_in.saturating_sub(c.dec_out).min(3) as usize;
            c.dec_held[held] += 1;
            match (pts, c.last_in_pts) {
                (Some(p), Some(q)) if p == q => c.newest += 1,
                (Some(_), Some(_)) => c.older += 1,
                _ => {}
            }
            c.pictures += 1;
            let due = if c.reports == 0 {
                FIRST_REPORT
            } else {
                REPORT_EVERY
            };
            (c.pictures >= due).then(|| {
                let line = format!(
                    "[gst_video] hold: {} pictures, parser held 0:{} 1:{} 2+:{}, decoder held \
                     0:{} 1:{} 2:{} 3+:{}, decoder output pts newest:{} older:{}",
                    c.pictures,
                    c.parser_held[0],
                    c.parser_held[1],
                    c.parser_held[2],
                    c.dec_held[0],
                    c.dec_held[1],
                    c.dec_held[2],
                    c.dec_held[3],
                    c.newest,
                    c.older,
                );
                c.reports += 1;
                c.parser_held = [0; 3];
                c.dec_held = [0; 4];
                (c.newest, c.older, c.pictures) = (0, 0, 0);
                line
            })
        };
        if let Some(line) = line {
            (self.say)(&line);
        }
    }

    /// A flush throws away what the elements held: count from zero again.
    pub(crate) fn flushed(&self) {
        let mut c = self.counts();
        (c.parser_in, c.parser_out, c.dec_in, c.dec_out) = (0, 0, 0, 0);
        c.last_in_pts = None;
    }
}

fn pts_of(info: &gst::PadProbeInfo) -> Option<u64> {
    match &info.data {
        Some(gst::PadProbeData::Buffer(b)) => b.pts().map(|t| t.nseconds()),
        _ => None,
    }
}

/// Probes on appsrc's output, the parser's output and the decoder's input and output.
pub(crate) fn attach(src: &gst::Element, parser: &gst::Element, dec: &gst::Element, say: Say) {
    let pads = (
        src.static_pad("src"),
        parser.static_pad("src"),
        dec.static_pad("sink"),
        dec.static_pad("src"),
    );
    let (Some(app_out), Some(parse_out), Some(dec_sink), Some(dec_src)) = pads else {
        return;
    };
    let h = Arc::new(Holds::new(say));
    let t = h.clone();
    app_out.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
        t.parser_in();
        gst::PadProbeReturn::Ok
    });
    let t = h.clone();
    app_out.add_probe(gst::PadProbeType::EVENT_FLUSH, move |_, info| {
        if let Some(gst::PadProbeData::Event(ev)) = &info.data
            && ev.type_() == gst::EventType::FlushStop
        {
            t.flushed();
        }
        gst::PadProbeReturn::Ok
    });
    let t = h.clone();
    parse_out.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
        t.parser_out();
        gst::PadProbeReturn::Ok
    });
    let t = h.clone();
    dec_sink.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        t.decoder_in(pts_of(info));
        gst::PadProbeReturn::Ok
    });
    dec_src.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        h.decoder_out(pts_of(info));
        gst::PadProbeReturn::Ok
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds() -> (Holds, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let say: Say = Arc::new(move |l| sink.lock().unwrap().push(l.to_owned()));
        (Holds::new(say), lines)
    }

    #[test]
    fn pictures_that_go_straight_through_are_held_zero() {
        let (h, lines) = holds();
        for i in 0..FIRST_REPORT as u64 {
            h.parser_in();
            h.parser_out();
            h.decoder_in(Some(i));
            h.decoder_out(Some(i));
        }
        assert_eq!(
            *lines.lock().unwrap(),
            [
                "[gst_video] hold: 60 pictures, parser held 0:60 1:0 2+:0, decoder held 0:60 1:0 \
              2:0 3+:0, decoder output pts newest:60 older:0"
            ]
        );
    }

    #[test]
    fn a_parser_that_waits_for_the_next_input_holds_one() {
        let (h, lines) = holds();
        h.parser_in();
        for i in 0..FIRST_REPORT as u64 {
            h.parser_in(); // the next frame's data comes in, then the previous leaves
            h.parser_out();
            h.decoder_in(Some(i));
            h.decoder_out(Some(i));
        }
        let lines = lines.lock().unwrap();
        assert!(lines[0].contains("parser held 0:0 1:60 2+:0"), "{lines:?}");
        assert!(lines[0].contains("decoder held 0:60 "), "{lines:?}");
    }

    #[test]
    fn a_decoder_that_waits_for_the_next_input_holds_one_and_outputs_older_pts() {
        let (h, lines) = holds();
        h.parser_in();
        h.parser_out();
        h.decoder_in(Some(0));
        for i in 1..=FIRST_REPORT as u64 {
            h.parser_in();
            h.parser_out();
            h.decoder_in(Some(i));
            h.decoder_out(Some(i - 1));
        }
        let lines = lines.lock().unwrap();
        assert!(
            lines[0]
                .contains("decoder held 0:0 1:60 2:0 3+:0, decoder output pts newest:0 older:60"),
            "{lines:?}"
        );
    }

    #[test]
    fn the_probes_count_a_real_pipeline() {
        if gst::init().is_err() {
            return;
        }
        let Ok(p) = gst::parse::launch(
            "fakesrc name=src num-buffers=60 sizetype=fixed sizemax=16 do-timestamp=true \
             format=time is-live=true ! identity name=parse ! queue ! identity name=dec \
             ! fakesink sync=false",
        ) else {
            eprintln!("no coreelements plugin; skipped");
            return;
        };
        let p = p.downcast::<gst::Pipeline>().unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let say: Say = Arc::new(move |l| sink.lock().unwrap().push(l.to_owned()));
        let by = |n: &str| p.by_name(n).unwrap();
        attach(&by("src"), &by("parse"), &by("dec"), say);
        p.set_state(gst::State::Playing).unwrap();
        let _ = p.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(5),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        p.set_state(gst::State::Null).unwrap();
        assert_eq!(
            *lines.lock().unwrap(),
            [
                "[gst_video] hold: 60 pictures, parser held 0:60 1:0 2+:0, decoder held 0:60 1:0 \
              2:0 3+:0, decoder output pts newest:60 older:0"
            ]
        );
    }

    #[test]
    fn a_flush_starts_the_counts_over_and_reports_follow_every_period() {
        let (h, lines) = holds();
        h.parser_in();
        h.parser_in();
        h.decoder_in(Some(7));
        h.flushed();
        for i in 0..(FIRST_REPORT + REPORT_EVERY) as u64 {
            h.parser_in();
            h.parser_out();
            h.decoder_in(Some(i));
            h.decoder_out(Some(i));
        }
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].starts_with("[gst_video] hold: 1800 pictures, parser held 0:1800 "));
    }
}
