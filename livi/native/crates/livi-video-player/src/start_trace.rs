// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: where the time between a video pipeline's build and its first decoded picture goes.
//! One `[gst_video] start:` line per step, once per pipeline, to stderr with the kernel uptime
//! (`up=`, the clock of `[uptime N]` in livi-core.log) and the milliseconds since the build began
//! (`+N ms`):
//!
//! * `built`: `parse_launch`, the sink hooked up, the probes installed;
//! * `state`: the synchronous part of `set_state(Playing)` (NULL to READY opens the decoder's
//!   device and media node), and `playing` when the pipeline reports it reached PLAYING;
//! * `first data`: the first buffer into appsrc, `first keyframe` the first keyframe pushed;
//! * `parser output caps` / `parser output 1`: the parser's caps event and its first buffer
//!   out (between the keyframe and these: the parser; after them: the queue's thread);
//! * `decoder sink caps`: the parser's caps reached the decoder; its `set_format` starts here
//!   (with codec_data it parses the SPS and negotiates its output before any buffer);
//! * `decoder input 1`: the first buffer reaching the decoder (after h264parse);
//! * `decoder caps`: the decoder negotiated its output (it has parsed the SPS);
//! * `allocation query`: the decoder asks the sink about buffers; it allocates its capture
//!   buffers (contiguous memory) as soon as the sink answered;
//! * `decoder input 2`: the second buffer reached the decoder, so the first one's handling
//!   (negotiation, buffer allocation, first decode request) had returned (an upper bound: the
//!   phone may have sent the second frame later);
//! * `first decoded picture`: the first buffer out of the decoder, with how many inputs it had
//!   taken by then (a count near the DPB size means it held pictures back for reordering, a
//!   count of one or two means the time went into allocation or decoding).
//!
//! `cma_free=` is `CmaFree` from /proc/meminfo at the build, at the caps and at the first decoded
//! picture: the drop between them is what the decoder took from the contiguous memory pool.
//! The first picture on the display layer is the arkfb sink's `[vstats] first picture` line.
//!
//! Cost: three /proc reads at the build, the caps and the first picture, one uptime read per
//! line (about ten lines per start), and until the first decoded picture one atomic add per buffer
//! at the decoder's input. Every probe removes itself once its step was logged; after the first
//! keyframe the appsrc side is one relaxed atomic load per buffer.

use gstreamer as gst;
use gstreamer::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::Say;

static FIRST_PICTURES: AtomicU64 = AtomicU64::new(0);
static FIRST_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// OpenP2000: when the latest video pipeline gave its first decoded picture, `None` when none
/// did. The media host's start settle (livi-output `audio_gate`) counts from it.
pub fn first_picture_at() -> Option<Instant> {
    *FIRST_AT.lock().unwrap_or_else(|e| e.into_inner())
}

/// OpenP2000: how many video pipelines gave their first decoded picture, with or without the
/// trace. The media host (livi-output `audio_gate`) holds a media audio output's build back
/// until the starting video's count moves.
pub fn first_pictures() -> u64 {
    FIRST_PICTURES.load(Ordering::Acquire)
}

/// OpenP2000: counts the decoder's first output buffer in [`first_pictures`]: one probe that
/// removes itself at that buffer, installed whatever `LIVI_GST_START_TRACE` says.
pub(crate) fn count_first_picture(dec: &gst::Element) {
    if let Some(src) = dec.static_pad("src") {
        src.add_probe(
            gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
            |_, _| {
                *FIRST_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
                FIRST_PICTURES.fetch_add(1, Ordering::Release);
                gst::PadProbeReturn::Remove
            },
        );
    }
}

/// On with `LIVI_GST_START_TRACE=1` (default off; the first-picture count above runs either way).
pub(crate) fn enabled() -> bool {
    std::env::var("LIVI_GST_START_TRACE").is_ok_and(|v| v.trim() == "1")
}

/// What the first buffer into appsrc held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fed {
    Params,
    Keyframe,
    Delta,
}

impl Fed {
    fn name(self) -> &'static str {
        match self {
            Fed::Params => "parameter sets",
            Fed::Keyframe => "keyframe",
            Fed::Delta => "delta frame",
        }
    }
}

pub(crate) struct StartTrace {
    t0: Instant,
    say: Say,
    up: fn() -> Option<f64>,
    cma: fn() -> Option<u64>,
    fed: AtomicU32,
    keyed: AtomicBool,
    playing: AtomicBool,
    dec_in: AtomicU32,
    /// Microseconds after `t0` of the first input at the decoder.
    dec_in1_us: AtomicU64,
    caps: AtomicBool,
    parser_caps: AtomicBool,
    parser_out: AtomicBool,
    dec_sink_caps: AtomicBool,
    alloc: AtomicBool,
    decoded: AtomicBool,
    cma_at_caps: Mutex<Option<u64>>,
}

impl StartTrace {
    /// Started when the pipeline's build begins.
    pub(crate) fn new(say: Say) -> Self {
        Self::with_sources(say, uptime, cma_free_kb)
    }

    pub(crate) fn with_sources(
        say: Say,
        up: fn() -> Option<f64>,
        cma: fn() -> Option<u64>,
    ) -> Self {
        Self {
            t0: Instant::now(),
            say,
            up,
            cma,
            fed: AtomicU32::new(0),
            keyed: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            dec_in: AtomicU32::new(0),
            dec_in1_us: AtomicU64::new(0),
            caps: AtomicBool::new(false),
            parser_caps: AtomicBool::new(false),
            parser_out: AtomicBool::new(false),
            dec_sink_caps: AtomicBool::new(false),
            alloc: AtomicBool::new(false),
            decoded: AtomicBool::new(false),
            cma_at_caps: Mutex::new(None),
        }
    }

    fn since_us(&self) -> u64 {
        self.t0.elapsed().as_micros().min(u64::MAX as u128) as u64
    }

    fn line(&self, what: &str) {
        let up = (self.up)().map_or_else(|| "?".to_owned(), |s| format!("{s:.3}"));
        (self.say)(&format!(
            "[gst_video] start: {what} up={up} +{} ms",
            self.since_us() / 1000
        ));
    }

    fn cma_text(kb: Option<u64>) -> String {
        kb.map_or_else(|| "?".to_owned(), |kb| format!("{kb}kB"))
    }

    pub(crate) fn built(&self) {
        self.line(&format!(
            "pipeline built, cma_free={}",
            Self::cma_text((self.cma)())
        ));
    }

    /// The synchronous part of `set_state(Playing)` took `ms`.
    pub(crate) fn state_asked(&self, ms: u128, result: &str) {
        self.line(&format!(
            "set_state(Playing) returned {result} in {ms} ms (opens the decoder)"
        ));
    }

    pub(crate) fn playing(&self) {
        if !self.playing.swap(true, Ordering::Relaxed) {
            self.line("pipeline playing");
        }
    }

    /// Done with the appsrc side (first keyframe seen): one load per buffer from then on.
    pub(crate) fn keyed(&self) -> bool {
        self.keyed.load(Ordering::Relaxed)
    }

    /// A buffer went into appsrc.
    pub(crate) fn fed(&self, kind: Fed) {
        if self.keyed() {
            return;
        }
        let n = self.fed.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 1 {
            self.line(&format!("first data into appsrc ({})", kind.name()));
        }
        if kind == Fed::Keyframe && !self.keyed.swap(true, Ordering::Relaxed) {
            self.line(&format!("first keyframe into appsrc, buffer {n}"));
        }
    }

    /// A buffer reached the decoder. Returns whether the probe is still wanted: until a
    /// picture came out and the second input was seen.
    pub(crate) fn decoder_input(&self) -> bool {
        let n = self.dec_in.fetch_add(1, Ordering::Relaxed) + 1;
        match n {
            1 => {
                self.dec_in1_us.store(self.since_us(), Ordering::Relaxed);
                self.line("decoder input 1");
            }
            2 => {
                let took = self
                    .since_us()
                    .saturating_sub(self.dec_in1_us.load(Ordering::Relaxed));
                self.line(&format!(
                    "decoder input 2, the first input was handled in {} ms",
                    took / 1000
                ));
            }
            _ => {}
        }
        n < 2 || !self.decoded.load(Ordering::Relaxed)
    }

    /// The decoder's first output caps (it has the SPS).
    pub(crate) fn caps(&self, caps: &str) {
        if self.caps.swap(true, Ordering::Relaxed) {
            return;
        }
        let cma = (self.cma)();
        *self.cma_at_caps.lock().unwrap_or_else(|e| e.into_inner()) = cma;
        self.line(&format!(
            "decoder caps {caps} after {} inputs, cma_free={}",
            self.dec_in.load(Ordering::Relaxed),
            Self::cma_text(cma)
        ));
    }

    /// The decoder sent its allocation query downstream.
    /// Each step once: true when this call logged it.
    fn once(&self, flag: &AtomicBool, what: &str) -> bool {
        let first = !flag.swap(true, Ordering::Relaxed);
        if first {
            self.line(what);
        }
        first
    }

    pub(crate) fn parser_caps(&self, caps: &str) -> bool {
        self.once(&self.parser_caps, &format!("parser output caps {caps}"))
    }

    pub(crate) fn parser_output(&self) -> bool {
        self.once(&self.parser_out, "parser output 1")
    }

    pub(crate) fn decoder_sink_caps(&self) -> bool {
        self.once(
            &self.dec_sink_caps,
            &format!(
                "decoder sink caps, its set_format begins, after {} inputs",
                self.dec_in.load(Ordering::Relaxed)
            ),
        )
    }

    pub(crate) fn allocation(&self) {
        if !self.alloc.swap(true, Ordering::Relaxed) {
            self.line("allocation query, the decoder allocates its buffers when it is answered");
        }
    }

    /// The decoder's first output buffer.
    pub(crate) fn decoded(&self) {
        if self.decoded.swap(true, Ordering::Relaxed) {
            return;
        }
        let first_in = self.dec_in1_us.load(Ordering::Relaxed);
        let cma = (self.cma)();
        let at_caps = *self.cma_at_caps.lock().unwrap_or_else(|e| e.into_inner());
        let taken = match (at_caps, cma) {
            (Some(a), Some(b)) => format!(" ({} kB taken since the caps)", a as i64 - b as i64),
            _ => String::new(),
        };
        self.line(&format!(
            "first decoded picture after {} inputs, {} ms after decoder input 1, cma_free={}{taken}",
            self.dec_in.load(Ordering::Relaxed),
            self.since_us().saturating_sub(first_in) / 1000,
            Self::cma_text(cma),
        ));
    }
}

/// Probes on the decoder (named `dec`) for the decoder's steps; each removes itself when done.
/// The parser's caps (stream format and alignment) and its first buffer out.
pub(crate) fn probe_parser(parser: &gst::Element, trace: &Arc<StartTrace>) {
    let Some(src) = parser.static_pad("src") else {
        return;
    };
    let t = trace.clone();
    src.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
        if let Some(gst::PadProbeData::Event(ev)) = &info.data
            && let gst::EventView::Caps(c) = ev.view()
            && t.parser_caps(&crate::caps_summary(c.caps()))
        {
            return gst::PadProbeReturn::Remove;
        }
        gst::PadProbeReturn::Ok
    });
    let t = trace.clone();
    src.add_probe(
        gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
        move |_, _| {
            t.parser_output();
            gst::PadProbeReturn::Remove
        },
    );
}

pub(crate) fn probe_decoder(dec: &gst::Element, trace: &Arc<StartTrace>) {
    if let Some(sink) = dec.static_pad("sink") {
        let t = trace.clone();
        sink.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data
                && matches!(ev.view(), gst::EventView::Caps(_))
            {
                t.decoder_sink_caps();
                return gst::PadProbeReturn::Remove;
            }
            gst::PadProbeReturn::Ok
        });
        let t = trace.clone();
        sink.add_probe(
            gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
            move |_, _| {
                if t.decoder_input() {
                    gst::PadProbeReturn::Ok
                } else {
                    gst::PadProbeReturn::Remove
                }
            },
        );
    }
    let Some(src) = dec.static_pad("src") else {
        return;
    };
    let t = trace.clone();
    src.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
        if let Some(gst::PadProbeData::Event(ev)) = &info.data
            && let gst::EventView::Caps(c) = ev.view()
        {
            t.caps(&crate::decoded_caps(c.caps()).unwrap_or_default());
            return gst::PadProbeReturn::Remove;
        }
        gst::PadProbeReturn::Ok
    });
    let t = trace.clone();
    // When it is sent (PUSH): a sink that refuses it would never show the answer (PULL).
    src.add_probe(
        gst::PadProbeType::QUERY_DOWNSTREAM | gst::PadProbeType::PUSH,
        move |_, info| {
            if let Some(gst::PadProbeData::Query(q)) = &info.data
                && matches!(q.view(), gst::QueryView::Allocation(_))
            {
                t.allocation();
                return gst::PadProbeReturn::Remove;
            }
            gst::PadProbeReturn::Ok
        },
    );
    let t = trace.clone();
    src.add_probe(
        gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
        move |_, _| {
            t.decoded();
            gst::PadProbeReturn::Remove
        },
    );
}

/// Seconds since boot from /proc/uptime.
pub(crate) fn uptime() -> Option<f64> {
    std::fs::read_to_string("/proc/uptime")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// `CmaFree` from /proc/meminfo, kB (None without CMA or /proc).
pub(crate) fn cma_free_kb() -> Option<u64> {
    parse_cma_free(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

fn parse_cma_free(meminfo: &str) -> Option<u64> {
    meminfo
        .lines()
        .find_map(|l| l.strip_prefix("CmaFree:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_decoded_picture_is_counted_once_without_the_trace() {
        if gst::init().is_err() {
            return;
        }
        let pipeline =
            gst::parse::launch("fakesrc num-buffers=3 ! identity name=dec ! fakesink").unwrap();
        let pipeline = pipeline.downcast::<gst::Pipeline>().unwrap();
        let dec = pipeline.by_name("dec").unwrap();
        let before = first_pictures();
        count_first_picture(&dec);
        pipeline.set_state(gst::State::Playing).unwrap();
        let bus = pipeline.bus().unwrap();
        let _ = bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(5),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        pipeline.set_state(gst::State::Null).unwrap();
        // other tests may build pipelines meanwhile: at least ours, and not one per buffer
        let got = first_pictures() - before;
        assert!((1..3).contains(&got), "{got}");
    }

    fn traced() -> (StartTrace, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let say: Say = Arc::new(move |l| sink.lock().unwrap().push(l.to_owned()));
        (
            StartTrace::with_sources(say, || Some(22.5), || Some(40_000)),
            lines,
        )
    }

    fn lines_of(lines: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        lines.lock().unwrap().clone()
    }

    #[test]
    fn cma_free_is_read_from_meminfo() {
        let m = "MemTotal:   170000 kB\nCmaTotal:   65536 kB\nCmaFree:    41234 kB\n";
        assert_eq!(parse_cma_free(m), Some(41_234));
        assert_eq!(parse_cma_free("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn each_step_is_logged_once_in_order() {
        let (t, lines) = traced();
        t.built();
        t.state_asked(12, "Async");
        t.playing();
        t.playing();
        t.fed(Fed::Params);
        t.fed(Fed::Keyframe);
        t.fed(Fed::Delta);
        assert!(t.keyed());
        assert!(t.decoder_input());
        t.caps("format=NV12 1280x480");
        t.caps("format=NV12 1280x480");
        t.allocation();
        t.allocation();
        assert!(t.decoder_input());
        assert!(t.decoder_input());
        t.decoded();
        t.decoded();
        assert!(
            !t.decoder_input(),
            "the input probe goes once a picture came out"
        );
        let (t, t_lines) = traced();
        assert!(t.decoder_input());
        t.decoded();
        assert!(
            !t.decoder_input(),
            "the second input is logged, then the probe goes"
        );
        assert!(
            lines_of(&t_lines)
                .last()
                .unwrap()
                .contains("decoder input 2")
        );
        let lines = lines.lock().unwrap();
        let steps: Vec<&str> = lines
            .iter()
            .map(|l| {
                let rest = l.strip_prefix("[gst_video] start: ").unwrap();
                assert!(rest.contains(" up=22.500 +"), "{l}");
                assert!(rest.ends_with(" ms"), "{l}");
                rest
            })
            .collect();
        assert_eq!(steps.len(), 10, "{steps:#?}");
        assert!(steps[0].starts_with("pipeline built, cma_free=40000kB"));
        assert!(steps[1].starts_with("set_state(Playing) returned Async in 12 ms"));
        assert!(steps[2].starts_with("pipeline playing"));
        assert!(steps[3].starts_with("first data into appsrc (parameter sets)"));
        assert!(steps[4].starts_with("first keyframe into appsrc, buffer 2"));
        assert!(steps[5].starts_with("decoder input 1 "));
        assert!(steps[6].starts_with("decoder caps format=NV12 1280x480 after 1 inputs"));
        assert!(steps[7].starts_with("allocation query, "));
        assert!(steps[8].starts_with("decoder input 2, the first input was handled in "));
        assert!(
            steps[9].starts_with("first decoded picture after 3 inputs, ")
                && steps[9].contains("cma_free=40000kB (0 kB taken since the caps)"),
            "{}",
            steps[9]
        );
    }

    #[test]
    fn unknown_uptime_and_cma_are_question_marks() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let say: Say = Arc::new(move |l| sink.lock().unwrap().push(l.to_owned()));
        let t = StartTrace::with_sources(say, || None, || None);
        t.built();
        t.decoded();
        let lines = lines.lock().unwrap();
        assert!(lines[0].contains("cma_free=? up=? +"), "{}", lines[0]);
        assert!(!lines[1].contains("taken"), "{}", lines[1]);
    }

    #[test]
    fn the_probes_see_a_pipeline_through_its_element_named_dec() {
        if gst::init().is_err() {
            return;
        }
        let Ok(p) = gst::parse::launch(
            "fakesrc num-buffers=3 sizetype=fixed sizemax=16 \
             ! capsfilter caps=video/x-raw,format=NV12,width=64,height=48 \
             ! identity name=dec ! fakesink sync=false",
        ) else {
            eprintln!("no coreelements plugin; skipped");
            return;
        };
        let p = p.downcast::<gst::Pipeline>().unwrap();
        let (t, lines) = traced();
        let t = Arc::new(t);
        probe_decoder(&p.by_name("dec").unwrap(), &t);
        p.set_state(gst::State::Playing).unwrap();
        let _ = p.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(5),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        // A decoder asks this when it negotiated; the identity does not, so ask for it.
        let caps: gst::Caps = "video/x-raw,format=NV12,width=64,height=48"
            .parse()
            .unwrap();
        let src = p.by_name("dec").unwrap().static_pad("src").unwrap();
        for _ in 0..2 {
            src.peer_query(&mut gst::query::Allocation::new(Some(&caps), false));
        }
        p.set_state(gst::State::Null).unwrap();
        let lines = lines.lock().unwrap();
        for step in [
            "decoder input 1 ",
            "decoder input 2, ",
            "decoder caps format=NV12 64x48 mem=memory:SystemMemory after 0 inputs",
            "allocation query, ",
            "first decoded picture after ",
            "decoder sink caps, its set_format begins, after 0 inputs",
        ] {
            assert_eq!(
                lines.iter().filter(|l| l.contains(step)).count(),
                1,
                "{step}: {lines:#?}"
            );
        }
        assert_eq!(lines.len(), 6, "{lines:#?}");
    }

    #[test]
    fn the_parser_and_decoder_sink_steps_are_logged_once() {
        let (t, lines) = traced();
        assert!(t.parser_caps("video/x-h264 stream-format=avc alignment=au codec_data=40B"));
        assert!(!t.parser_caps("again"));
        assert!(t.parser_output());
        assert!(!t.parser_output());
        assert!(t.decoder_sink_caps());
        assert!(!t.decoder_sink_caps());
        let lines = lines_of(&lines);
        assert_eq!(lines.len(), 3, "{lines:#?}");
        assert!(lines[0].contains(
            "parser output caps video/x-h264 stream-format=avc alignment=au codec_data=40B up="
        ));
        assert!(lines[1].contains("parser output 1 up="));
        assert!(lines[2].contains("decoder sink caps, its set_format begins, after 0 inputs"));
    }

    #[test]
    fn a_keyframe_first_is_both_lines() {
        let (t, lines) = traced();
        t.fed(Fed::Keyframe);
        t.fed(Fed::Keyframe);
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("first data into appsrc (keyframe)"));
        assert!(lines[1].contains("first keyframe into appsrc, buffer 1"));
    }
}
