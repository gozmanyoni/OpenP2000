// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_base as gst_base;
use livi_output_proto::VideoCodec;
use livi_video::nal::{CpCodec, CpNalKind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::Duration;

#[cfg(feature = "arkfb-sink")]
mod arkfb;
mod camera;
mod catch_up; // OpenP2000: skipping the backlog of a stream's start
mod hold_trace; // OpenP2000: which element holds a picture until the next one
#[cfg(feature = "arkfb-sink")]
mod hw_only;
#[cfg(in_process)]
mod in_process_view;
#[cfg(test)]
mod overload_tests; // OpenP2000: catch-up and pacing against a decoder that is too slow
mod pace; // OpenP2000: the phone sends fewer pictures while the decoder is behind
mod start_pics; // OpenP2000: each picture's times in a stream's first seconds
mod start_trace; // OpenP2000: start-up timing of the video pipeline
mod url_player;
#[cfg_attr(
    all(target_os = "macos", feature = "window-view"),
    path = "view/mac.rs"
)]
#[cfg_attr(in_process, path = "view/in_process.rs")]
#[cfg_attr(livi_os, path = "view/kms.rs")]
#[cfg_attr(
    not(any(all(target_os = "macos", feature = "window-view"), in_process, livi_os)),
    path = "view/none.rs"
)]
mod view;
pub use camera::{CameraPlayer, direction, watch_cameras};
#[cfg(in_process)]
pub use in_process_view::{Views, set_surface, set_views};
pub use url_player::UrlPlayer;
// OpenP2000: the media host waits for a starting video's first picture.
pub use catch_up::start_queued;
pub use start_trace::{first_picture_at, first_pictures};
use view::WindowView;

pub type Say = Arc<dyn Fn(&str) + Send + Sync>;

pub fn to_stderr() -> Say {
    Arc::new(|line| eprintln!("{}", stamped(line)))
}

pub fn stamped(line: &str) -> String {
    let at = gst::glib::DateTime::now_local()
        .and_then(|now| now.format("%H:%M:%S.%f"))
        .map(|t| t.chars().take(12).collect::<String>())
        .unwrap_or_default();
    format!("[{at}] {line}")
}

static INIT: Once = Once::new();

pub fn ensure_init() {
    INIT.call_once(|| {
        if gst::init().is_err() {
            return;
        }
        if let Ok(spec) = std::env::var("LIVI_GST_DEBUG") {
            let spec = if spec == "1" {
                "v4l2codecs-decoder:6,v4l2codecs-h265dec:6,waylandsink:5,wl_dmabuf:6"
            } else {
                spec.as_str()
            };
            gst::log::set_threshold_from_string(spec, false);
        }
    });
}

/// OpenP2000: what GStreamer knows after its start, for the media host's log: how many plugins
/// its registry holds and whether the hardware H.264 decoder is among the elements (a registry
/// written where the decoder's device was missing would leave it out).
pub fn registry_summary() -> String {
    if gst::init().is_err() {
        return "GStreamer did not initialise".into();
    }
    let plugins = gst::Registry::get().plugins().len();
    let hw = ["v4l2slh264dec", "v4l2h264dec"]
        .iter()
        .filter(|name| gst::ElementFactory::find(name).is_some())
        .copied()
        .collect::<Vec<_>>();
    if hw.is_empty() {
        format!("{plugins} plugins, NO hardware H.264 decoder")
    } else {
        format!("{plugins} plugins, hardware H.264: {}", hw.join(" "))
    }
}

/// OpenP2000: the elements a CarPlay session's first streams are built from (screen: H.264 parser,
/// the hardware decoder found first; media audio: AAC over RTP; Siri and calls: Opus), whose
/// plugins `prepare` loads ahead. Loading a plugin maps its libraries and runs its init (what
/// GStreamer's scan did at every boot before the image carried a registry); no element is made
/// and no device is opened for streaming.
const PREPARE: [&str; 4] = ["appsrc", "queue", "h264parse", "capsfilter"];

/// OpenP2000: the audio part of [`PREPARE`], loaded after the screen's elements, in this order:
/// first what Siri and calls need (Opus over RTP to the audio server), then the AAC parts of a
/// media output; the AAC decoder the media output will use ([`aac_decoder`]) comes last
/// ([`audio_part`]).
const PREPARE_AUDIO: [&str; 10] = [
    "rtpjitterbuffer",
    "rtpopusdepay",
    "opusdec",
    "audioconvert",
    "audioresample",
    "volume",
    "clocksync",
    "pulsesink",
    "rtpmp4gdepay",
    "aacparse",
];

/// OpenP2000: the AAC decoder a media output is built with, as livi-audio picks it:
/// `LIVI_AUDIO_AAC_DECODER` when it names an installed element (the car sets `avdec_aac`),
/// else `faad` on Linux and `avdec_aac` elsewhere. Preloading `faad` where the unit uses
/// `avdec_aac` left the libav plugin to the first AAC output's build.
fn aac_decoder(wanted: Option<&str>, installed: impl Fn(&str) -> bool) -> &str {
    let default = if cfg!(target_os = "linux") {
        "faad"
    } else {
        "avdec_aac"
    };
    match wanted.map(str::trim) {
        Some(name)
            if !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && installed(name) =>
        {
            name
        }
        _ => default,
    }
}

/// OpenP2000: the audio part in load order, with whether a load is the heavy one: [`PREPARE_AUDIO`],
/// then the AAC decoder. On the car (2026-12-19, run17) loading `avdec_aac` (the plugin and four
/// FFmpeg libraries) first, at a lower priority, took 4 s and ran through the whole screen start;
/// a load cannot be paused once begun ([`prepare_with`]), so the heavy one comes last and its
/// caller may hold it back (until the video is calm or a media output asks for it).
#[cfg(test)]
fn audio_part(aac: &str) -> Vec<(&str, bool)> {
    audio_part_for(aac, livi_output_proto::audio::SinkChoice::Platform)
}

/// [`audio_part`] for an audio sink choice (`LIVI_AUDIO_SINK`): `pipewiresink` takes the place
/// of `pulsesink` in the order; with `pipewiresink-music` the streams that keep `pulsesink`
/// (Siri, calls, prompts) get it last, after the AAC decoder, so its libraries are not read
/// before the first picture.
fn audio_part_for(aac: &str, choice: livi_output_proto::audio::SinkChoice) -> Vec<(&str, bool)> {
    use livi_output_proto::audio::SinkChoice;
    let mut part: Vec<(&str, bool)> = PREPARE_AUDIO
        .into_iter()
        .map(|n| {
            let n = match (n, choice) {
                ("pulsesink", SinkChoice::PipewireAll | SinkChoice::PipewireMusic) => {
                    livi_output_proto::audio::PIPEWIRE_SINK.0
                }
                _ => n,
            };
            (n, false)
        })
        .collect();
    part.push((aac, true));
    if choice == SinkChoice::PipewireMusic {
        part.push(("pulsesink", false));
    }
    part
}

/// OpenP2000: load, once, the first registered hardware or software H.264 decoder and the
/// plugins of [`PREPARE`], then those of [`PREPARE_AUDIO`] and the AAC decoder in use.
/// `LIVI_GST_PREPARE=0` turns it off. Returns the log line.
pub fn prepare() -> Option<String> {
    prepare_with(&|_, _| true)
}

/// OpenP2000: [`prepare`], asking `before_audio` before each load of the audio part, with the
/// element's name and whether it is the heavy one (the AAC decoder): it may wait there (the
/// media host pauses while a video stream starts or an audio output is being built), and
/// returns `false` to stop the preload for good. The log line lists the audio part's loads with
/// their milliseconds and, when it stopped, the element it stopped before.
pub fn prepare_with(before_audio: &dyn Fn(&str, bool) -> bool) -> Option<String> {
    static ONCE: Once = Once::new();
    let mut said = None;
    ONCE.call_once(|| {
        if std::env::var("LIVI_GST_PREPARE").is_ok_and(|v| v.trim() == "0") {
            return;
        }
        ensure_init();
        let started = std::time::Instant::now();
        let sw_only = std::env::var_os("LIVI_GST_SWDEC").is_some();
        let decoder = candidates(VideoCodec::H264, sw_only)
            .into_iter()
            .find(|name| gst::ElementFactory::find(name).is_some());
        let mut missing = Vec::new();
        let mut stopped = None;
        let mut load =
            |names: &mut dyn Iterator<Item = (&str, bool)>, before: &dyn Fn(&str, bool) -> bool| {
                let mut loaded = Vec::new();
                for (name, heavy) in names {
                    if !before(name, heavy) {
                        stopped = Some(name.to_owned());
                        break;
                    }
                    let t = std::time::Instant::now();
                    match gst::ElementFactory::find(name).map(|f| f.load()) {
                        Some(Ok(_)) => loaded.push((name.to_owned(), t.elapsed().as_millis())),
                        _ => missing.push(name.to_owned()),
                    }
                }
                loaded
            };
        let video = load(
            &mut decoder
                .as_deref()
                .into_iter()
                .chain(PREPARE)
                .map(|n| (n, false)),
            &|_, _| true,
        );
        let video_ms = started.elapsed().as_millis();
        let wanted = std::env::var("LIVI_AUDIO_AAC_DECODER").ok();
        let aac = aac_decoder(wanted.as_deref(), |n| gst::ElementFactory::find(n).is_some());
        let audio = load(
            &mut audio_part_for(aac, livi_output_proto::audio::selected_choice()).into_iter(),
            before_audio,
        );
        let audio: Vec<String> = audio.iter().map(|(n, ms)| format!("{n}:{ms}")).collect();
        let line = stamped(&format!(
            "[gst_video] prepared {} elements in {} ms (decoder {}); audio after {video_ms} ms, in {} ms (element:ms, waits included in the total): {}{}{}",
            video.len() + audio.len(),
            started.elapsed().as_millis(),
            decoder.as_deref().unwrap_or("none"),
            started.elapsed().as_millis() - video_ms,
            audio.join(" "),
            match &stopped {
                Some(name) => format!(", stopped before {name}"),
                None => String::new(),
            },
            if missing.is_empty() {
                String::new()
            } else {
                format!(", not available: {}", missing.join(" "))
            }
        ));
        eprintln!("{line}");
        said = Some(line);
    });
    said
}

#[cfg(test)]
mod prepare_tests {
    use super::*;

    #[test]
    fn the_preload_takes_the_aac_decoder_the_output_will_use() {
        let all = |_: &str| true;
        assert_eq!(aac_decoder(Some("avdec_aac"), all), "avdec_aac");
        assert_eq!(aac_decoder(Some(" avdec_aac "), all), "avdec_aac");
        let default = if cfg!(target_os = "linux") {
            "faad"
        } else {
            "avdec_aac"
        };
        assert_eq!(aac_decoder(None, all), default);
        assert_eq!(aac_decoder(Some("avdec_aac"), |_| false), default);
        assert_eq!(aac_decoder(Some("x ! y"), all), default);
    }

    #[test]
    fn the_preload_lists_no_audio_before_the_video_and_no_fixed_aac_decoder() {
        assert!(
            !PREPARE
                .iter()
                .chain(PREPARE_AUDIO.iter())
                .any(|n| *n == "faad")
        );
        assert!(PREPARE_AUDIO.contains(&"opusdec"));
        assert!(!PREPARE_AUDIO.contains(&"h264parse"));
    }

    #[test]
    fn a_pipewire_sink_takes_the_place_of_pulsesink_in_the_preload() {
        use livi_output_proto::audio::SinkChoice;
        let names = |c| -> Vec<&str> {
            audio_part_for("avdec_aac", c)
                .iter()
                .map(|(n, _)| *n)
                .collect()
        };
        let platform = names(SinkChoice::Platform);
        assert_eq!(
            platform,
            audio_part("avdec_aac")
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
        );
        assert!(platform.contains(&"pulsesink") && !platform.contains(&"pipewiresink"));
        let all = names(SinkChoice::PipewireAll);
        assert!(all.contains(&"pipewiresink") && !all.contains(&"pulsesink"));
        assert_eq!(all.len(), platform.len());
        let at = |l: &[&str], n: &str| l.iter().position(|x| *x == n).unwrap();
        assert_eq!(at(&all, "pipewiresink"), at(&platform, "pulsesink"));
        let music = names(SinkChoice::PipewireMusic);
        assert_eq!(music.last(), Some(&"pulsesink"));
        assert_eq!(music[music.len() - 2], "avdec_aac");
        assert!(music.contains(&"pipewiresink"));
    }

    #[test]
    fn the_aac_decoder_is_the_last_audio_load_and_the_only_heavy_one() {
        let order: Vec<(&str, bool)> = audio_part("avdec_aac");
        assert_eq!(order.last(), Some(&("avdec_aac", true)));
        assert_eq!(order.len(), PREPARE_AUDIO.len() + 1);
        assert_eq!(order.iter().filter(|(_, heavy)| *heavy).count(), 1);
        let names: Vec<&str> = order.iter().map(|(n, _)| *n).collect();
        assert_eq!(&names[..PREPARE_AUDIO.len()], &PREPARE_AUDIO[..]);
    }

    #[test]
    fn what_siri_needs_comes_before_the_aac_parts() {
        let at = |name: &str| PREPARE_AUDIO.iter().position(|n| *n == name).unwrap();
        for low_latency in ["rtpopusdepay", "opusdec", "pulsesink"] {
            assert!(at(low_latency) < at("rtpmp4gdepay"), "{low_latency}");
            assert!(at(low_latency) < at("aacparse"), "{low_latency}");
        }
    }
}

static NAMING: Mutex<bool> = Mutex::new(false);
static NAMED: Condvar = Condvar::new();
const NAMING_WAIT: Duration = Duration::from_secs(1);

struct Naming;

impl Naming {
    fn take() -> Self {
        let busy = locked(&NAMING);
        let (mut busy, _) = NAMED
            .wait_timeout_while(busy, NAMING_WAIT, |busy| *busy)
            .unwrap_or_else(|e| e.into_inner());
        *busy = true;
        Self
    }
}

impl Drop for Naming {
    fn drop(&mut self) {
        gst::glib::set_prgname(Some(livi_output_proto::VIDEO_APP_ID));
        *locked(&NAMING) = false;
        NAMED.notify_one();
    }
}

fn wayland_sink(asking: &gst::Element) -> Option<gst::Element> {
    let is_sink = |e: &gst::Element| e.factory().is_some_and(|f| f.name() == "waylandsink");
    if is_sink(asking) {
        return Some(asking.clone());
    }
    asking
        .downcast_ref::<gst::Bin>()?
        .iterate_recurse()
        .into_iter()
        .flatten()
        .find(is_sink)
}

pub(crate) fn name_window(msg: &gst::MessageRef, plane: u32) {
    if msg
        .structure()
        .is_none_or(|s| s.name() != "prepare-window-handle")
    {
        return;
    }
    let Some((tag, _)) = livi_output_proto::plane_place(plane) else {
        return;
    };
    let Some(feeder) = msg
        .src()
        .and_then(|s| s.downcast_ref::<gst::Element>())
        .and_then(wayland_sink)
        .and_then(|sink| sink.static_pad("sink"))
        .and_then(|pad| pad.peer())
    else {
        return;
    };
    let naming = Naming::take();
    gst::glib::set_prgname(Some(&livi_output_proto::video_app_id(&tag)));
    feeder.add_probe(gst::PadProbeType::IDLE, move |_, _| {
        let _ = &naming;
        gst::PadProbeReturn::Remove
    });
}

pub fn log_bus_messages(pipeline: &gst::Pipeline, plane: u32) {
    log_bus_messages_traced(pipeline, plane, None);
}

/// OpenP2000: with a start trace, also the pipeline reaching PLAYING.
fn log_bus_messages_traced(
    pipeline: &gst::Pipeline,
    plane: u32,
    trace: Option<Arc<start_trace::StartTrace>>,
) {
    let Some(bus) = pipeline.bus() else { return };
    bus.set_sync_handler(move |_, msg| {
        name_window(msg, plane);
        let src = msg.src().map(|s| s.name().to_string()).unwrap_or_default();
        match msg.view() {
            gst::MessageView::StateChanged(s)
                if s.current() == gst::State::Playing
                    && msg.src().is_some_and(|e| e.is::<gst::Pipeline>()) =>
            {
                if let Some(t) = &trace {
                    t.playing();
                }
            }
            gst::MessageView::Error(e) => {
                eprintln!(
                    "[gst_video] ERROR from {src}: {} | {}",
                    e.error(),
                    e.debug().unwrap_or_default()
                );
            }
            gst::MessageView::Warning(w) => {
                eprintln!(
                    "[gst_video] WARN from {src}: {} | {}",
                    w.error(),
                    w.debug().unwrap_or_default()
                );
            }
            _ => {}
        }
        gst::BusSyncReply::Drop
    });
}

pub fn force_sinks_realtime(pipeline: &gst::Pipeline) {
    for element in pipeline.iterate_recurse().into_iter().flatten() {
        if element.is::<gst_base::BaseSink>() {
            element.set_property("sync", false);
            element.set_property("qos", false);
            element.set_property("max-lateness", 0i64);
        }
    }
}

const BAD_COLORIMETRY: &str = "1:4:5:1";
const GOOD_COLORIMETRY: &str = "1:4:7:1";

const NEEDS_COLORIMETRY_FIXUP: [&str; 2] = ["v4l2h264dec", "v4l2h265dec"];

const CAL_FRAGMENT: &str = "#version 100
precision highp float;
varying vec2 v_texcoord;
uniform sampler2D tex;
uniform float u_gamma;
uniform float u_contrast;
uniform float u_gain_r;
uniform float u_gain_g;
uniform float u_gain_b;
void main() {
  vec3 c = texture2D(tex, v_texcoord).rgb;
  c = pow(c, vec3(1.0 / u_gamma));
  c = (c - 0.5) * u_contrast + 0.5;
  c = c * vec3(u_gain_r, u_gain_g, u_gain_b);
  gl_FragColor = vec4(clamp(c, 0.0, 1.0), 1.0);
}
";

fn colorimetry(caps: &gst::CapsRef) -> Option<String> {
    let s = caps.structure(0)?;
    s.get::<String>("colorimetry").ok()
}

pub(crate) fn decoded_caps(caps: &gst::CapsRef) -> Option<String> {
    let s = caps.structure(0)?;
    let fmt = s.get::<String>("format").unwrap_or_else(|_| "?".to_owned());
    let drm = s
        .get::<String>("drm-format")
        .map(|d| format!(" drm={d}"))
        .unwrap_or_default();
    let w = s.get::<i32>("width").unwrap_or(0);
    let h = s.get::<i32>("height").unwrap_or(0);
    let mem = caps
        .features(0)
        .map(|f| f.to_string())
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "SystemMemory".to_owned());
    Some(format!("format={fmt}{drm} {w}x{h} mem={mem}"))
}

fn install_decoder_probes(dec: &gst::Element, decoder_name: &str, say: &Say) {
    if let Some(src) = dec.static_pad("src") {
        let last = std::sync::Mutex::new(String::new());
        let say = say.clone();
        src.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            if let Some(gst::PadProbeData::Event(ev)) = &info.data
                && let gst::EventView::Caps(c) = ev.view()
                && let Some(now) = decoded_caps(c.caps())
            {
                let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
                if *last != now {
                    say(&format!("[gst_video] decoded {now}"));
                    *last = now;
                }
            }
            gst::PadProbeReturn::Ok
        });
    }

    if !NEEDS_COLORIMETRY_FIXUP.contains(&decoder_name) {
        return;
    }
    let Some(sink) = dec.static_pad("sink") else {
        return;
    };

    sink.add_probe(gst::PadProbeType::QUERY_DOWNSTREAM, |pad, info| {
        let Some(gst::PadProbeData::Query(query)) = &mut info.data else {
            return gst::PadProbeReturn::Ok;
        };
        match query.view_mut() {
            gst::QueryViewMut::Caps(q) => {
                let Some(filter) = q.filter().map(|c| c.to_owned()) else {
                    return gst::PadProbeReturn::Ok;
                };
                if colorimetry(&filter).as_deref() != Some(BAD_COLORIMETRY) {
                    return gst::PadProbeReturn::Ok;
                }
                let Some(tmpl) = pad.pad_template_caps().into() else {
                    return gst::PadProbeReturn::Ok;
                };
                q.set_result(&filter.intersect(&tmpl));
                gst::PadProbeReturn::Handled
            }
            gst::QueryViewMut::AcceptCaps(q) => {
                let Some(caps) = q.caps_owned().into() else {
                    return gst::PadProbeReturn::Ok;
                };
                if colorimetry(&caps).as_deref() != Some(BAD_COLORIMETRY) {
                    return gst::PadProbeReturn::Ok;
                }
                q.set_result(true);
                gst::PadProbeReturn::Handled
            }
            _ => gst::PadProbeReturn::Ok,
        }
    });

    sink.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
        let Some(gst::PadProbeData::Event(ev)) = &info.data else {
            return gst::PadProbeReturn::Ok;
        };
        let gst::EventView::Caps(c) = ev.view() else {
            return gst::PadProbeReturn::Ok;
        };
        if colorimetry(c.caps()).as_deref() != Some(BAD_COLORIMETRY) {
            return gst::PadProbeReturn::Ok;
        }
        let mut fixed = c.caps().to_owned();
        fixed
            .get_mut()
            .unwrap()
            .set("colorimetry", GOOD_COLORIMETRY);
        eprintln!(
            "[gst_video] colorimetry {BAD_COLORIMETRY} -> {GOOD_COLORIMETRY} (pi4 v4l2 decoder)"
        );
        info.data = Some(gst::PadProbeData::Event(gst::event::Caps::new(&fixed)));
        gst::PadProbeReturn::Ok
    });
}

const RANK_FRAMES: i32 = 0;
const RANK_URL: i32 = 1;
const RANK_CAMERA: i32 = 2;

pub struct Player {
    id: usize,
    plane: u32,
    codec: VideoCodec,
    decoder: String,
    handle: usize,
    codec_data: Vec<u8>,
    /// OpenP2000: (NAL length size, frames) when the SPS in codec_data got a larger DPB: an
    /// SPS inside the frames gets the same.
    dpb_inband: Option<(usize, u32)>,
    decoding: Mutex<Option<Decoding>>,
    to_keyframe: AtomicBool,
    started: AtomicBool,
    stopped: AtomicBool,
    gamma: Mutex<Option<[f64; 5]>>,
    view: WindowView,
    spare: Spare,
    /// The sender gives the next keyframe only with the next format.
    held: Mutex<Vec<Vec<u8>>>,
    /// OpenP2000: skipping the start's backlog at a fresh keyframe (`catch_up`).
    /// Shared with the timer that gives an ask up (`catch_up::KEYFRAME_WAIT`).
    catch_up: Arc<Mutex<catch_up::CatchUp>>,
    /// A keyframe was asked for and the host has not passed the ask on yet.
    keyframe_wanted: AtomicBool,
    /// The parameter sets that came while a keyframe was awaited, fed again after the flush.
    params: Arc<Mutex<Option<Vec<u8>>>>,
    /// OpenP2000: whether to leave the screen's socket alone for now (`pace`).
    pace: Mutex<pace::Pace>,
    /// OpenP2000: the decoder's output count when this player took the pipeline (a parked one
    /// may have decoded another stream before): its own pictures are those past it.
    decoded_base: std::sync::atomic::AtomicU64,
    /// OpenP2000: each picture's times in the stream's first seconds (`start_pics`; None: off).
    start_pics: Option<Arc<start_pics::StartPics>>,
}

struct Decoding {
    pipeline: gst::Pipeline,
    appsrc: Option<gst_app::AppSrc>,
    glshader: Option<gst::Element>,
    #[cfg(feature = "arkfb-sink")]
    arkfb: Option<arkfb::ArkFb>,
    /// OpenP2000: start-up timing lines (only with `LIVI_GST_START_TRACE=1`).
    trace: Option<Arc<start_trace::StartTrace>>,
    /// OpenP2000: the pictures fed and not decoded yet (`catch_up`).
    backlog: Arc<catch_up::Backlog>,
    /// OpenP2000: the trace of the player that has the pipeline now (`start_pics`).
    pics: Arc<Mutex<Option<Arc<start_pics::StartPics>>>>,
}

impl Decoding {
    fn flush(&self) {
        let Some(src) = &self.appsrc else { return };
        let _ = src.send_event(gst::event::FlushStart::new());
        let _ = src.send_event(gst::event::FlushStop::new(true));
    }

    fn close(self) {
        let _ = self.pipeline.set_state(gst::State::Null);
        PIPELINES.fetch_sub(1, Ordering::Relaxed);
    }
}

type Parked = (VideoCodec, String, Vec<u8>, Decoding);

static PARKED: Mutex<Vec<Parked>> = Mutex::new(Vec::new());
static PIPELINES: AtomicUsize = AtomicUsize::new(0);
const HELD_MAX: usize = 300;
static PLAYERS: AtomicUsize = AtomicUsize::new(0);

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn cp_codec(codec: VideoCodec) -> Option<CpCodec> {
    match codec {
        VideoCodec::H264 => Some(CpCodec::H264),
        VideoCodec::H265 => Some(CpCodec::H265),
        VideoCodec::Vp9 | VideoCodec::Av1 => None,
    }
}

/// Reused: musl hands freed memory back to the kernel, new frames would cost fresh zeroed pages.
type Spare = std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>;
/// About what the queues in front of the decoder hold.
const SPARE: usize = 6;

struct Pooled(Vec<u8>, Spare);

impl AsRef<[u8]> for Pooled {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Pooled {
    fn drop(&mut self) {
        let mut spare = self.1.lock().unwrap_or_else(|e| e.into_inner());
        if spare.len() < SPARE {
            spare.push(std::mem::take(&mut self.0));
        }
    }
}

impl Player {
    pub fn new(plane: u32, codec: VideoCodec, handle: usize, codec_data: &[u8]) -> Option<Self> {
        ensure_init();

        let sw_only = std::env::var_os("LIVI_GST_SWDEC").is_some();
        let decoder = candidates(codec, sw_only)
            .into_iter()
            .find(|name| usable(name));
        let Some(decoder) = decoder else {
            eprintln!(
                "[gst_video] no decoder registered for {codec}. Install the GStreamer plugin \
                 providing it, software decoding needs gstreamer1.0-libav ({}).",
                livi_video::codec::sw_decoder_for(codec)
                    .to_str()
                    .unwrap_or("")
            );
            return None;
        };

        let id = PLAYERS.fetch_add(1, Ordering::Relaxed);
        // OpenP2000: the stream's SPS facts (what lets the decoder output a picture at once)
        if codec == VideoCodec::H264 && !codec_data.is_empty() {
            let facts = livi_video::sps::from_avcc(codec_data)
                .map_or_else(|| "not readable".to_owned(), |f| f.to_string());
            eprintln!(
                "{}",
                stamped(&format!("[gst_video] player {id} sps {facts}"))
            );
        }
        // OpenP2000: one more DPB frame, so the decoder hands each picture out at once
        let (codec_data, dpb_inband) = if codec == VideoCodec::H264 && !codec_data.is_empty() {
            raise_dpb(id, codec_data)
        } else {
            (codec_data.to_vec(), None)
        };
        let player = Self {
            id,
            plane,
            codec,
            decoder,
            handle,
            codec_data,
            dpb_inband,
            decoding: Mutex::new(None),
            to_keyframe: AtomicBool::new(false),
            started: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            gamma: Mutex::new(None),
            view: WindowView::new(),
            spare: Spare::default(),
            held: Mutex::new(Vec::new()),
            catch_up: Arc::new(Mutex::new(catch_up::CatchUp::new(
                catch_up::Config::from_env(),
            ))),
            keyframe_wanted: AtomicBool::new(false),
            params: Arc::new(Mutex::new(None)),
            pace: Mutex::new(pace::Pace::new(pace::Config::from_env())),
            decoded_base: std::sync::atomic::AtomicU64::new(0),
            start_pics: start_pics::on().then(Arc::default),
        };
        if !player.acquire()? {
            eprintln!(
                "[gst_video] player {} waits for a {codec} decoder to be handed back",
                player.id
            );
        }
        Some(player)
    }

    /// Some(false): every decoder the cap allows is in use. None: no pipeline could be built.
    fn acquire(&self) -> Option<bool> {
        let mut decoding = locked(&self.decoding);
        if decoding.is_some() {
            return Some(true);
        }
        let parked = {
            let mut parked = locked(&PARKED);
            match parked.iter().position(|(c, d, data, _)| {
                *c == self.codec && *d == self.decoder && *data == self.codec_data
            }) {
                Some(i) => Some(parked.remove(i).3),
                None => {
                    // Its buffers have another format's size, the new ones need their room.
                    while let Some(i) = parked
                        .iter()
                        .position(|(c, d, _, _)| *c == self.codec && *d == self.decoder)
                    {
                        parked.remove(i).3.close();
                    }
                    let cap = livi_output_proto::video_decoders();
                    while cap > 0 && PIPELINES.load(Ordering::Relaxed) >= cap && !parked.is_empty()
                    {
                        parked.remove(0).3.close();
                    }
                    None
                }
            }
        };
        let reused = parked.is_some();
        let d = match parked {
            Some(d) => d,
            None => {
                let cap = livi_output_proto::video_decoders();
                if cap > 0 && PIPELINES.load(Ordering::Relaxed) >= cap {
                    return Some(false);
                }
                let d = self.build()?;
                PIPELINES.fetch_add(1, Ordering::Relaxed);
                d
            }
        };
        if let Some(src) = &d.appsrc
            && !self.codec_data.is_empty()
            && matches!(self.codec, VideoCodec::H264 | VideoCodec::H265)
        {
            src.set_caps(Some(&length_prefixed_caps(self.codec, &self.codec_data)));
        }
        #[cfg(target_os = "android")]
        if let Some(src) = &d.appsrc
            && let Some(caps) = src.caps()
        {
            src.set_caps(Some(&with_variable_rate(caps)));
        }
        // OpenP2000: the caps appsrc really feeds the parser with. The pipeline line shows the
        // description's (byte-stream, no alignment); a stream with codec_data (CarPlay's avcC)
        // gets avc, alignment=au above instead.
        if let Some(caps) = d.appsrc.as_ref().and_then(|s| s.caps()) {
            eprintln!(
                "{}",
                stamped(&format!(
                    "[gst_video] player {} appsrc caps {}",
                    self.id,
                    caps_summary(&caps)
                ))
            );
        }
        if let Some(g) = *locked(&self.gamma) {
            apply_gamma(&d, g);
        }
        if reused {
            eprintln!(
                "[gst_video] player {} takes over the parked {} pipeline",
                self.id, self.decoder
            );
        }
        self.view.attach(
            self.handle,
            RANK_FRAMES,
            d.pipeline.by_name("sink").as_ref(),
        );
        if self.started.load(Ordering::Relaxed) {
            play(&d);
        }
        self.to_keyframe.store(true, Ordering::Relaxed);
        // OpenP2000: this stream's pictures are those decoded from here on
        locked(&d.pics).clone_from(&self.start_pics);
        self.decoded_base.store(
            d.backlog.now(std::time::Instant::now()).2,
            Ordering::Relaxed,
        );
        *decoding = Some(d);
        Some(true)
    }

    fn park(&self) {
        let Some(d) = locked(&self.decoding).take() else {
            return;
        };
        self.view.remove();
        // OpenP2000: the video layer goes dark and gives its pictures back. A parked
        // pipeline keeps the layer (one player at a time owns it), so the P2000 runs
        // with `LIVI_VIDEO_DECODERS` unset and every pipeline is closed here.
        #[cfg(feature = "arkfb-sink")]
        if let Some(a) = &d.arkfb {
            a.stop();
        }
        if livi_output_proto::video_decoders() == 0 {
            d.close();
            return;
        }
        d.flush();
        let mut parked = locked(&PARKED);
        if parked
            .iter()
            .any(|(c, n, _, _)| *c == self.codec && *n == self.decoder)
        {
            drop(parked);
            d.close();
        } else {
            parked.push((self.codec, self.decoder.clone(), self.codec_data.clone(), d));
        }
    }

    fn build(&self) -> Option<Decoding> {
        // OpenP2000: timed from here
        let trace =
            start_trace::enabled().then(|| Arc::new(start_trace::StartTrace::new(to_stderr())));
        let with_cal = !livi_video::codec::calibration().is_empty();
        let pipeline = Self::parse(self.codec, &self.decoder, with_cal, self.handle)?;
        let d = Decoding {
            trace,
            backlog: Arc::default(),
            pics: Arc::default(),
            appsrc: pipeline
                .by_name("src")
                .and_then(|e| e.downcast::<gst_app::AppSrc>().ok()),
            #[cfg(feature = "arkfb-sink")]
            arkfb: arkfb::attach(&pipeline, self.plane),
            glshader: pipeline.by_name("cal"),
            pipeline,
        };
        if let Some(shader) = &d.glshader {
            shader.set_property("fragment", CAL_FRAGMENT);
            apply_gamma(&d, [1.0; 5]);
        }
        force_sinks_realtime(&d.pipeline);
        if let Some(dec) = d.pipeline.by_name("dec") {
            if cfg!(target_vendor = "apple") && self.decoder == "avdec_h265" {
                dec.set_property_from_str("thread-type", "frame");
                dec.set_property("max-threads", 1i32);
                eprintln!(
                    "[gst_video] {} thread-type={} max-threads={}",
                    self.decoder,
                    dec.property_value("thread-type")
                        .serialize()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    dec.property::<i32>("max-threads")
                );
            }
            install_decoder_probes(&dec, &self.decoder, &to_stderr());
            start_trace::count_first_picture(&dec); // OpenP2000
            count_decoded(&dec, d.backlog.clone()); // OpenP2000
            start_pics_probe(&dec, "src", d.pics.clone(), start_pics::StartPics::out);
            if let Some(sink) = d.pipeline.by_name("sink") {
                start_pics_probe(&sink, "sink", d.pics.clone(), start_pics::StartPics::sink);
            }
            // OpenP2000: the parser (the element in front of the queue before the decoder)
            let parser = d
                .pipeline
                .iterate_elements()
                .into_iter()
                .flatten()
                .find(|e| {
                    e.factory().is_some_and(|f| {
                        livi_video::codec::parser_for(self.codec).to_str() == Ok(f.name().as_str())
                    })
                });
            if let Some(t) = &d.trace {
                start_trace::probe_decoder(&dec, t);
                if let Some(p) = &parser {
                    start_trace::probe_parser(p, t);
                }
            }
            if hold_trace::enabled()
                && let (Some(src), Some(p)) = (&d.appsrc, &parser)
            {
                hold_trace::attach(src.upcast_ref(), p, &dec, to_stderr());
            }
            if self.codec == VideoCodec::H264 {
                set_compliance(&dec, &self.decoder);
            }
        }
        log_bus_messages_traced(&d.pipeline, self.plane, d.trace.clone());
        if let Some(t) = &d.trace {
            t.built();
        }
        Some(d)
    }

    fn parse(
        codec: VideoCodec,
        decoder: &str,
        with_cal: bool,
        handle: usize,
    ) -> Option<gst::Pipeline> {
        let describe = |cal: bool| {
            livi_video::codec::pipeline_desc(
                codec,
                decoder,
                if cal {
                    livi_video::codec::calibration()
                } else {
                    ""
                },
                sink_override().as_deref(),
            )
        };

        let desc = describe(with_cal);
        // OpenP2000: stamped, to line up the pipeline's build with core's log
        eprintln!(
            "{}",
            stamped(&format!(
                "[gst_video] window={handle:#x} codec={codec} decoder={decoder} ({}) | {desc}",
                if livi_video::codec::is_hw_decoder(decoder) {
                    "hw"
                } else {
                    "sw"
                }
            ))
        );

        match gst::parse::launch(&desc) {
            Ok(p) => p.downcast::<gst::Pipeline>().ok(),
            Err(e) if with_cal => {
                eprintln!("[gst_video] calibration pass failed ({e}), retrying without it");
                let plain = describe(false);
                gst::parse::launch(&plain)
                    .inspect_err(|e| eprintln!("[gst_video] pipeline parse FAILED: {e}"))
                    .ok()?
                    .downcast::<gst::Pipeline>()
                    .ok()
            }
            Err(e) => {
                eprintln!("[gst_video] pipeline parse FAILED: {e}");
                None
            }
        }
    }

    pub fn start(&self) {
        self.started.store(true, Ordering::Relaxed);
        if let Some(d) = &*locked(&self.decoding) {
            play(d);
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.park();
    }

    pub fn push(&self, data: &[u8]) -> bool {
        if data.is_empty() || self.stopped.load(Ordering::Relaxed) {
            return false;
        }
        // OpenP2000: when each picture came (`start_pics`)
        if let Some(p) = &self.start_pics
            && let Some(cp) = cp_codec(self.codec)
            && livi_video::nal::classify_nal(data, cp) != CpNalKind::Params
        {
            let now = std::time::Instant::now();
            p.arrived(now);
            for line in p.lines(self.id, now, false).into_iter().flatten() {
                eprintln!("{}", stamped(&line));
            }
        }
        if locked(&self.decoding).is_none() {
            if self.acquire() != Some(true) {
                self.hold(data);
                return true;
            }
            self.replay();
        }
        if self.to_keyframe.load(Ordering::Relaxed)
            && let Some(cp) = cp_codec(self.codec)
        {
            match livi_video::nal::classify_nal(data, cp) {
                CpNalKind::Keyframe => self.to_keyframe.store(false, Ordering::Relaxed),
                CpNalKind::Delta => return true,
                CpNalKind::Params => {}
            }
        }
        match &*locked(&self.decoding) {
            Some(d) => {
                // OpenP2000: a backlog after the start is skipped at a fresh keyframe
                let kind = cp_codec(self.codec).map(|cp| livi_video::nal::classify_nal(data, cp));
                self.at_keyframe(d, data, kind);
                let fed = self.feed(d, data);
                self.watch_backlog(d);
                fed
            }
            None => false,
        }
    }

    /// OpenP2000: before `data` is fed: when a keyframe was asked for and this is one, flush what
    /// is queued (it then goes on from this keyframe); parameter sets meanwhile are kept to be
    /// fed again after the flush.
    fn at_keyframe(&self, d: &Decoding, data: &[u8], kind: Option<CpNalKind>) {
        let mut catch_up = locked(&self.catch_up);
        match kind {
            Some(CpNalKind::Keyframe) => {}
            Some(CpNalKind::Params) if catch_up.keeps_params() => {
                // fed now as well; kept for after a flush (the latest ones stay valid)
                *locked(&self.params) = Some(data.to_vec());
                return;
            }
            _ => return,
        }
        let now = std::time::Instant::now();
        let (queued, late, _) = d.backlog.now(now);
        let at = catch_up.keyframe(now, queued);
        // OpenP2000: a keyframe that is not awaited (any more) is as good while the video is behind
        if matches!(
            at,
            catch_up::AtKeyframe::Feed | catch_up::AtKeyframe::TooLate { .. }
        ) && catch_up.skips_unasked(now, queued, late)
        {
            drop(catch_up);
            self.skip_queue(d);
            eprintln!(
                "{}",
                stamped(&format!(
                    "[gst_video] catch-up: player {} skipped {queued} pictures ({} ms behind) at a keyframe that was not awaited{}",
                    self.id,
                    late.as_millis(),
                    at_uptime()
                ))
            );
            return;
        }
        match at {
            catch_up::AtKeyframe::Feed => {}
            // OpenP2000: after the wait the ask is over: this keyframe is fed as usual
            catch_up::AtKeyframe::TooLate { queued, after } => {
                locked(&self.params).take();
                eprintln!(
                    "{}",
                    stamped(&format!(
                        "[gst_video] catch-up: player {} keyframe came {} ms after the ask, past the {} ms wait, {queued} queued: nothing skipped{}",
                        self.id,
                        after.as_millis(),
                        catch_up::KEYFRAME_WAIT.as_millis(),
                        at_uptime()
                    ))
                );
            }
            catch_up::AtKeyframe::Caught { queued, after } => {
                locked(&self.params).take();
                eprintln!(
                    "{}",
                    stamped(&format!(
                        "[gst_video] catch-up: player {} keyframe came {} ms after the ask, {queued} queued: nothing skipped{}",
                        self.id,
                        after.as_millis(),
                        at_uptime()
                    ))
                );
            }
            catch_up::AtKeyframe::Skip {
                queued,
                asked_queued,
                after,
            } => {
                drop(catch_up);
                self.skip_queue(d);
                eprintln!(
                    "{}",
                    stamped(&format!(
                        "[gst_video] catch-up: player {} skipped {queued} pictures ({asked_queued} queued at the ask), goes on from the keyframe that came {} ms after the ask{}",
                        self.id,
                        after.as_millis(),
                        at_uptime()
                    ))
                );
            }
        }
    }

    /// OpenP2000: drops what is queued; the parameter sets kept meanwhile are fed again. The next
    /// thing fed must be a keyframe.
    fn skip_queue(&self, d: &Decoding) {
        d.flush();
        d.backlog.flushed();
        locked(&self.pace).skipped();
        // kept: a later skip needs them too when the phone sends them only once
        let params = locked(&self.params).clone();
        if let Some(params) = params {
            self.feed(d, &params);
        }
    }

    /// OpenP2000: after a picture was fed: asks for a keyframe when the backlog persists.
    fn watch_backlog(&self, d: &Decoding) {
        let now = std::time::Instant::now();
        let (queued, late, decoded) = d.backlog.now(now);
        let decoded = decoded.saturating_sub(self.decoded_base.load(Ordering::Relaxed));
        let far = locked(&self.pace).too_far_behind(now);
        let mut last = locked(catch_up::last_ask());
        let verdict = {
            let mut catch_up = locked(&self.catch_up);
            match (catch_up.observe(now, decoded > 0, queued, late, *last), far) {
                // behind the phone where the queue does not show it (`pace`)
                (catch_up::Verdict::Nothing, Some(lag)) => {
                    catch_up.lagging(now, queued, lag, *last)
                }
                (v, _) => v,
            }
        };
        match verdict {
            catch_up::Verdict::Nothing => {}
            catch_up::Verdict::Ask { queued, late } => {
                *last = Some(now);
                self.keyframe_wanted.store(true, Ordering::Release);
                eprintln!(
                    "{}",
                    stamped(&format!(
                        "[gst_video] catch-up: player {} asked for keyframe, {queued} queued, {}{}",
                        self.id,
                        if far == Some(late) {
                            format!("{} ms behind the phone", late.as_millis())
                        } else {
                            format!("the oldest fed {} ms ago", late.as_millis())
                        },
                        at_uptime()
                    ))
                );
                self.give_up_later(now);
            }
            catch_up::Verdict::GaveUp { waited } => {
                locked(&self.params).take();
                eprintln!(
                    "{}",
                    stamped(&format!(
                        "[gst_video] catch-up: player {} no keyframe within {} ms, nothing skipped{}",
                        self.id,
                        waited.as_millis(),
                        at_uptime()
                    ))
                );
            }
        }
    }

    /// OpenP2000: gives the ask made at `asked` up on a timer when no keyframe came within
    /// `catch_up::KEYFRAME_WAIT`, also when no picture comes meanwhile (a still screen). The timer
    /// runs on the default main context (the host's main loop).
    fn give_up_later(&self, asked: std::time::Instant) {
        let id = self.id;
        let catch_up = Arc::downgrade(&self.catch_up);
        let params = Arc::downgrade(&self.params);
        gst::glib::timeout_add_once(catch_up::KEYFRAME_WAIT, move || {
            let (Some(catch_up), Some(params)) = (catch_up.upgrade(), params.upgrade()) else {
                return;
            };
            let Some(waited) = locked(&catch_up).expire(std::time::Instant::now(), asked) else {
                return;
            };
            locked(&params).take();
            eprintln!(
                "{}",
                stamped(&format!(
                    "[gst_video] catch-up: player {id} no keyframe within {} ms, nothing skipped (timer){}",
                    waited.as_millis(),
                    at_uptime()
                ))
            );
        });
    }

    /// OpenP2000: whether a keyframe was asked for since the last call (the host passes it to
    /// core, which asks the phone).
    pub fn take_keyframe_wanted(&self) -> bool {
        self.keyframe_wanted.swap(false, Ordering::AcqRel)
    }

    /// OpenP2000: whether the decoder is behind and the screen's socket is better not read for
    /// now (`pace`; asked before each read, so it must stay cheap).
    pub fn holds(&self) -> bool {
        if !locked(&self.pace).on() {
            return false;
        }
        let now = std::time::Instant::now();
        let Some((queued, late, decoded)) =
            locked(&self.decoding).as_ref().map(|d| d.backlog.now(now))
        else {
            return false;
        };
        let open = {
            let catch_up = locked(&self.catch_up);
            catch_up.settled(now) && !catch_up.asked()
        };
        locked(&self.pace).holds(now, open, queued, late, decoded)
    }

    /// OpenP2000: the next picture ran this far behind the phone when it was read.
    pub fn lag(&self, lag: Duration) {
        locked(&self.pace).lag(std::time::Instant::now(), lag);
    }

    /// OpenP2000: whether this player's decoder handed out a picture (the host says the main
    /// screen started then).
    pub fn picture_out(&self) -> bool {
        locked(&self.decoding).as_ref().is_some_and(|d| {
            d.backlog.now(std::time::Instant::now()).2 > self.decoded_base.load(Ordering::Relaxed)
        })
    }

    fn hold(&self, data: &[u8]) {
        let Some(cp) = cp_codec(self.codec) else {
            return;
        };
        let kind = |d: &[u8]| livi_video::nal::classify_nal(d, cp);
        let mut held = locked(&self.held);
        let keyed = held.iter().any(|h| kind(h) == CpNalKind::Keyframe);
        match kind(data) {
            CpNalKind::Params if keyed => held.clear(),
            CpNalKind::Params => {}
            CpNalKind::Keyframe => {
                let params = held.iter().rposition(|h| kind(h) != CpNalKind::Params);
                held.drain(..params.map_or(0, |i| i + 1));
            }
            CpNalKind::Delta if keyed && held.len() < HELD_MAX => {}
            CpNalKind::Delta => return,
        }
        held.push(data.to_vec());
    }

    fn replay(&self) {
        let held = std::mem::take(&mut *locked(&self.held));
        let Some(cp) = cp_codec(self.codec) else {
            return;
        };
        if !held
            .iter()
            .any(|h| livi_video::nal::classify_nal(h, cp) == CpNalKind::Keyframe)
        {
            return;
        }
        if let Some(d) = &*locked(&self.decoding) {
            self.to_keyframe.store(false, Ordering::Relaxed);
            held.iter().for_each(|h| {
                self.feed(d, h);
            });
        }
    }

    fn feed(&self, d: &Decoding, data: &[u8]) -> bool {
        let Some(src) = &d.appsrc else {
            return false;
        };
        // OpenP2000: the first data and the first keyframe into appsrc
        if let Some(t) = &d.trace
            && !t.keyed()
        {
            t.fed(fed_kind(self.codec, data));
        }
        // OpenP2000: a picture is in the pipeline until the decoder hands it out (`catch_up`)
        if let Some(cp) = cp_codec(self.codec)
            && livi_video::nal::classify_nal(data, cp) != CpNalKind::Params
        {
            let now = std::time::Instant::now();
            if let Some(p) = &self.start_pics {
                p.fed(now, d.backlog.now(now).0);
            }
            d.backlog.fed(now);
        }
        // OpenP2000: an SPS in the stream gets the DPB frame its codec_data copy got
        let rewritten = self
            .dpb_inband
            .and_then(|(size, extra)| livi_video::sps::raise_dpb_in_access_unit(data, size, extra));
        let data = rewritten.as_deref().unwrap_or(data);
        let mut bytes = self
            .spare
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop()
            .unwrap_or_default();
        bytes.clear();
        bytes.extend_from_slice(data);
        src.push_buffer(gst::Buffer::from_slice(Pooled(bytes, self.spare.clone())))
            .is_ok()
    }

    pub fn id(&self) -> usize {
        self.id
    }

    pub fn set_visible(&self, visible: bool) {
        self.view.set_visible(visible);
    }

    pub fn set_content_region(
        &self,
        crop_l: f64,
        crop_t: f64,
        vis_w: f64,
        vis_h: f64,
        tier_w: f64,
        tier_h: f64,
    ) {
        self.view
            .set_region(crop_l, crop_t, vis_w, vis_h, tier_w, tier_h);
    }

    pub fn flush(&self) {
        if let Some(d) = &*locked(&self.decoding) {
            d.flush();
            d.backlog.flushed();
            self.to_keyframe.store(true, Ordering::Relaxed);
        }
    }

    pub fn set_gamma(&self, gamma: f64, contrast: f64, gain_r: f64, gain_g: f64, gain_b: f64) {
        let g = [gamma, contrast, gain_r, gain_g, gain_b];
        *locked(&self.gamma) = Some(g);
        if let Some(d) = &*locked(&self.decoding) {
            apply_gamma(d, g);
        }
    }
}

/// OpenP2000: `LIVI_H264_DPB_EXTRA=N` (default 1, 0 = off): frames added to the VUI
/// `max_dec_frame_buffering` of an H.264 stream that declares no reordering. GStreamer's H.264
/// decoder base class sizes its DPB from that field; when it equals the reference frame count
/// and every picture is a reference, the DPB is full after each picture and the base class
/// keeps the newest picture until the next one comes in. One frame more leaves a slot free and
/// its low-latency rule outputs the picture at once. Decoding is not affected (the hardware is
/// not given the VUI). Returns the codec_data to use and what the frames need.
fn raise_dpb(id: usize, codec_data: &[u8]) -> (Vec<u8>, Option<(usize, u32)>) {
    let (extra, note) = match std::env::var("LIVI_H264_DPB_EXTRA") {
        Err(_) => (1, String::new()),
        Ok(v) => match v.trim().parse::<u32>() {
            Ok(n) => (n.min(16), format!(" (LIVI_H264_DPB_EXTRA={})", v.trim())),
            Err(_) => (
                0,
                format!(" (LIVI_H264_DPB_EXTRA={}: not a number)", v.trim()),
            ),
        },
    };
    let (data, inband, line) = match livi_video::sps::raise_dpb_avcc(codec_data, extra) {
        Ok((data, change)) => {
            let size = livi_video::sps::avcc_length_size(codec_data);
            (data, size.map(|s| (s, extra)), change.to_string())
        }
        Err(why) => (codec_data.to_vec(), None, format!("sps left as is: {why}")),
    };
    eprintln!(
        "{}",
        stamped(&format!("[gst_video] player {id} dpb {line}{note}"))
    );
    (data, inband)
}

/// OpenP2000: `LIVI_H264_COMPLIANCE=auto|strict|normal|flexible` sets the `compliance` property
/// of GStreamer's H.264 decoder base class (1.20 and later; `flexible` hands a picture out as
/// soon as its POC follows the last one's, without waiting for the next picture). Unset: the
/// decoder's default (`auto`) stays. Logged either way when the decoder has the property.
fn set_compliance(dec: &gst::Element, decoder: &str) {
    let Some(spec) = dec.find_property("compliance") else {
        return;
    };
    let wanted = std::env::var("LIVI_H264_COMPLIANCE")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    let mut refused = "";
    if let Some(v) = &wanted {
        match gst::glib::Value::deserialize(v, spec.value_type()) {
            Ok(value) => dec.set_property_from_value("compliance", &value),
            Err(_) => refused = ", not a value it knows: left alone",
        }
    }
    let now = dec
        .property_value("compliance")
        .serialize()
        .map(|s| s.to_string())
        .unwrap_or_default();
    eprintln!(
        "{}",
        stamped(&format!(
            "[gst_video] {decoder} compliance={now}{}",
            match &wanted {
                Some(v) => format!(" (LIVI_H264_COMPLIANCE={v}{refused})"),
                None => String::new(),
            }
        ))
    );
}

/// OpenP2000: `set_state(Playing)`, its synchronous part timed for the start trace.
/// OpenP2000: calls `at` for each buffer through `elem`'s `pad` (`start_pics`).
fn start_pics_probe(
    elem: &gst::Element,
    pad: &str,
    pics: Arc<Mutex<Option<Arc<start_pics::StartPics>>>>,
    at: fn(&start_pics::StartPics, std::time::Instant),
) {
    if let Some(pad) = elem.static_pad(pad) {
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            if let Some(p) = &*locked(&pics) {
                at(p, std::time::Instant::now());
            }
            gst::PadProbeReturn::Ok
        });
    }
}

/// OpenP2000: `, uptime N` for the catch-up's lines, to line them up with core's.
fn at_uptime() -> String {
    start_trace::uptime().map_or_else(String::new, |up| format!(" (uptime {up:.2})"))
}

/// OpenP2000: each picture the decoder hands out leaves the backlog (`catch_up`).
fn count_decoded(dec: &gst::Element, backlog: Arc<catch_up::Backlog>) {
    if let Some(src) = dec.static_pad("src") {
        src.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            backlog.decoded();
            gst::PadProbeReturn::Ok
        });
    }
}

fn play(d: &Decoding) {
    let asked = std::time::Instant::now();
    let result = d.pipeline.set_state(gst::State::Playing);
    if let Some(t) = &d.trace {
        let result = match result {
            Ok(s) => format!("{s:?}"),
            Err(_) => "Failure".to_owned(),
        };
        t.state_asked(asked.elapsed().as_millis(), &result);
    }
}

/// OpenP2000: what a buffer into appsrc holds, for the start trace.
fn fed_kind(codec: VideoCodec, data: &[u8]) -> start_trace::Fed {
    match cp_codec(codec).map(|cp| livi_video::nal::classify_nal(data, cp)) {
        Some(CpNalKind::Keyframe) => start_trace::Fed::Keyframe,
        Some(CpNalKind::Params) => start_trace::Fed::Params,
        _ => start_trace::Fed::Delta,
    }
}

fn apply_gamma(d: &Decoding, [gamma, contrast, gain_r, gain_g, gain_b]: [f64; 5]) {
    let Some(shader) = &d.glshader else { return };
    let uniforms = gst::Structure::builder("uniforms")
        .field("u_gamma", if gamma > 0.0 { gamma as f32 } else { 1.0 })
        .field("u_contrast", contrast as f32)
        .field("u_gain_r", gain_r as f32)
        .field("u_gain_g", gain_g as f32)
        .field("u_gain_b", gain_b as f32)
        .build();
    shader.set_property("uniforms", uniforms);
}

impl Drop for Player {
    fn drop(&mut self) {
        // OpenP2000: a stream shorter than the trace's window still gets its lines
        if let Some(p) = &self.start_pics {
            for line in p
                .lines(self.id, std::time::Instant::now(), true)
                .into_iter()
                .flatten()
            {
                eprintln!("{}", stamped(&line));
            }
        }
        self.stop();
    }
}

/// `LIVI_GST_SINK`, with `arkfb` turned into the appsink the P2000's video layer reads.
fn sink_override() -> Option<String> {
    let sink = livi_video::codec::sink_override();
    #[cfg(feature = "arkfb-sink")]
    let sink = arkfb::sink_override(sink);
    sink
}

#[cfg(target_os = "android")]
fn with_variable_rate(mut caps: gst::Caps) -> gst::Caps {
    caps.make_mut().set("framerate", gst::Fraction::new(0, 1));
    caps
}

fn length_prefixed_caps(codec: VideoCodec, codec_data: &[u8]) -> gst::Caps {
    let (media, stream_format) = if codec == VideoCodec::H265 {
        ("video/x-h265", "hvc1")
    } else {
        ("video/x-h264", "avc")
    };
    gst::Caps::builder(media)
        .field("stream-format", stream_format)
        .field("alignment", "au")
        .field("codec_data", gst::Buffer::from_slice(codec_data.to_vec()))
        .build()
}

/// OpenP2000: media type, stream format, alignment and codec_data size, for the log.
fn caps_summary(caps: &gst::CapsRef) -> String {
    let Some(s) = caps.structure(0) else {
        return "(empty)".into();
    };
    let field = |name: &str| s.get::<String>(name).unwrap_or_else(|_| "none".into());
    let codec_data = s
        .get::<gst::Buffer>("codec_data")
        .map_or_else(|_| "none".into(), |b| format!("{}B", b.size()));
    format!(
        "{} stream-format={} alignment={} codec_data={codec_data}",
        s.name(),
        field("stream-format"),
        field("alignment"),
    )
}

pub fn version() -> String {
    ensure_init();
    gst::version_string().to_string()
}

fn render_gpu() -> Option<livi_video::codec::RenderGpu> {
    let node = std::env::var("LIVI_RENDER_NODE").ok()?;
    let name = std::path::Path::new(&node)
        .file_name()?
        .to_str()?
        .to_owned();
    let driver = std::fs::read_link(format!("/sys/class/drm/{name}/device/driver")).ok();
    let nvidia = driver
        .as_deref()
        .and_then(|d| d.file_name())
        .is_some_and(|d| d == "nvidia");
    Some(if nvidia {
        livi_video::codec::RenderGpu::Nvidia
    } else {
        livi_video::codec::RenderGpu::Node(name)
    })
}

#[cfg(target_os = "android")]
fn media_codecs(codec: VideoCodec) -> Vec<String> {
    let Some(caps) = livi_video::codec::caps_for(codec)
        .to_str()
        .ok()
        .and_then(|caps| caps.parse::<gst::Caps>().ok())
    else {
        return Vec::new();
    };
    let mut decoders = gst::ElementFactory::factories_with_type(
        gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO,
        gst::Rank::MARGINAL,
    )
    .into_iter()
    .filter(|f| f.name().starts_with("amcviddec") && f.can_sink_any_caps(&caps))
    .collect::<Vec<_>>();
    decoders.sort_by_key(|f| std::cmp::Reverse(f.rank()));
    decoders.into_iter().map(|f| f.name().to_string()).collect()
}

fn candidates(codec: VideoCodec, sw_only: bool) -> Vec<String> {
    #[cfg(target_os = "android")]
    if !sw_only {
        let mut names = media_codecs(codec);
        names.push(
            livi_video::codec::sw_decoder_for(codec)
                .to_str()
                .unwrap_or("")
                .to_owned(),
        );
        return names;
    }
    match render_gpu() {
        Some(gpu) => livi_video::codec::decoder_candidates_on(codec, sw_only, &gpu),
        None => livi_video::codec::decoder_candidates(codec, sw_only)
            .iter()
            .filter_map(|name| name.to_str().ok())
            .map(str::to_owned)
            .collect(),
    }
}

fn usable(name: &str) -> bool {
    if gst::ElementFactory::find(name).is_none() {
        return false;
    }
    let Ok(node) = std::env::var("LIVI_RENDER_NODE") else {
        return true;
    };
    if !name.starts_with("va") || name.starts_with("varender") {
        return true;
    }
    let Ok(dec) = gst::ElementFactory::make(name).build() else {
        return false;
    };
    dec.find_property("device-path").is_none()
        || dec.property::<Option<String>>("device-path").as_deref() == Some(node.as_str())
}

pub fn reserve_scanout(handle: usize) {
    #[cfg(all(livi_os, not(in_process)))]
    view::reserve(handle);
    #[cfg(not(all(livi_os, not(in_process))))]
    let _ = handle;
}

pub fn correct(handle: usize, correction: livi_output_proto::display::Correction) {
    #[cfg(all(livi_os, not(in_process)))]
    view::correct(handle, correction);
    #[cfg(not(all(livi_os, not(in_process))))]
    let _ = (handle, correction);
}

pub fn plays_urls() -> bool {
    ensure_init();
    gst::ElementFactory::find("playbin3").is_some()
}

pub fn probe(codec: VideoCodec) -> (bool, bool) {
    ensure_init();
    let exists = |name: &str| gst::ElementFactory::find(name).is_some();

    let best = candidates(codec, false)
        .into_iter()
        .find(|name| usable(name));

    let hw = best
        .as_deref()
        .is_some_and(livi_video::codec::is_hw_decoder);
    let sw = exists(
        livi_video::codec::sw_decoder_for(codec)
            .to_str()
            .unwrap_or(""),
    );
    (hw, sw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_wayland_sink_inside_a_bin() {
        ensure_init();
        let Ok(sink) = gst::ElementFactory::make("waylandsink").build() else {
            return;
        };
        assert_eq!(wayland_sink(&sink).as_ref(), Some(&sink));
        let inner = gst::Bin::new();
        inner.add(&sink).unwrap();
        let outer = gst::Bin::new();
        assert!(wayland_sink(outer.upcast_ref()).is_none());
        outer.add(&inner).unwrap();
        assert_eq!(wayland_sink(outer.upcast_ref()), Some(sink));
    }
}

#[cfg(test)]
mod caps_tests {
    // OpenP2000: which caps the parser is told about decides whether it holds a picture until
    // the next one arrives (byte-stream without alignment) or pushes it at once (alignment=au).
    use super::*;

    #[test]
    fn a_stream_with_codec_data_is_declared_whole_access_units() {
        gst::init().expect("GStreamer must initialise for these tests");
        let caps = length_prefixed_caps(VideoCodec::H264, &[1, 2, 3]);
        assert_eq!(
            caps_summary(&caps),
            "video/x-h264 stream-format=avc alignment=au codec_data=3B"
        );
        let caps = length_prefixed_caps(VideoCodec::H265, &[1]);
        assert_eq!(
            caps_summary(&caps),
            "video/x-h265 stream-format=hvc1 alignment=au codec_data=1B"
        );
    }

    #[test]
    fn the_description_caps_name_no_alignment() {
        gst::init().expect("GStreamer must initialise for these tests");
        let caps: gst::Caps = livi_video::codec::caps_for(VideoCodec::H264)
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            caps_summary(&caps),
            "video/x-h264 stream-format=byte-stream alignment=none codec_data=none"
        );
    }
}
