// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use livi_audio::stream::{AudioSink, Codec as AudioCodec};
use livi_audio::uplink::UplinkCodec;
pub use livi_output_proto::UrlStatus;
use livi_output_proto::{
    CLUSTER_PLANE_MAX, CLUSTER_PLANE_MIN, CLUSTER_RECV_ID, Framer, TooLarge, cameras_body,
    feed as feedproto, feeder_of, parse_camera_body, parse_plane_body, parse_url_body,
    url_status_body,
};
pub use livi_output_proto::{CameraOrder, CameraSeen, VideoCodec};
use livi_screen_stream::ScreenSink;
use livi_video::fanout::Fanout;
use livi_video::nal::CpCodec;

mod app;
mod audio;
mod audio_gate; // OpenP2000: when a media audio output is built
pub mod feed;
pub mod gst;
mod late;
pub mod picture_mark; // OpenP2000: the first picture, for the UI
mod preload; // OpenP2000: when the plugin preload loads its audio part
pub mod process;
#[cfg(in_process)]
mod shown;
mod spectrum;
pub mod startlog;
pub mod ui_plane;
mod video;

pub use app::main;

use livi_output_proto::ops::*;
use spectrum::Spectrum;

const DELAY_STEP_MS: u32 = 10;
const DELAY_WEIGHT: f64 = 0.2;

pub trait Speaker: Send + Sync + 'static {
    fn push_rtp(&self, rtp: &[u8]);
    fn push_samples(&self, samples: &[u8]);
    fn set_volume(&self, level: f64, ms: u64);
    fn set_eq(&self, profile: Option<&livi_output_proto::eq::Profile>);
    fn set_visualizer_enabled(&self, on: bool);
    fn take_visualizer(&self) -> Option<(Vec<u8>, u32)>;
    fn output_delay_ms(&self) -> Option<u32>;
    fn ahead_ms(&self) -> Option<u32>;
    fn target_ms(&self) -> Option<u32>;
    fn decoded(&self) -> Option<(u32, u8)>;
    /// OpenP2000: waits up to `wait` for an output that starts on a thread of its own (`late`);
    /// false when it failed meanwhile. Other outputs are ready when created.
    fn settle(&self, _wait: std::time::Duration) -> bool {
        true
    }
}

pub struct AudioConfig {
    pub codec: AudioCodec,
    pub payload_type: u8,
    pub clock_rate: u32,
    pub channels: u8,
    pub latency_ms: u32,
    pub realtime: Option<bool>,
    pub paced: bool,
    pub device: Option<String>,
    pub key: [u8; 32],
    pub codec_data: Vec<u8>,
}

pub struct UplinkConfig {
    pub codec: UplinkCodec,
    pub payload_type: u8,
    pub sample_rate: u32,
    pub channels: u8,
    pub bitrate: u32,
    pub frame_ms: u32,
    pub port: u16,
    pub key: [u8; 32],
    pub phone: String,
    pub device: Option<String>,
}

pub struct TapConfig {
    pub sample_rate: u32,
    pub channels: u8,
    pub device: Option<String>,
    pub path: String,
}

pub trait Plane: 'static {
    fn start(&self);
    fn push(&self, nal: &[u8]);
    fn flush(&self);
    fn set_gamma(&self, gamma: f64, contrast: f64, r: f64, g: f64, b: f64);
    /// OpenP2000: whether the plane asked for a keyframe since the last call.
    fn take_keyframe_wanted(&self) -> bool {
        false
    }
    /// OpenP2000: whether the plane is behind and wants nothing more read for now.
    fn holds(&self) -> bool {
        false
    }
    /// OpenP2000: the next picture ran this far behind the phone when it was read.
    fn lag(&self, _lag: std::time::Duration) {}
    /// OpenP2000: whether the plane's decoder handed out a picture of this stream (a plane that
    /// cannot tell says yes: the screen is said started at the first keyframe, as before).
    fn picture_out(&self) -> bool {
        true
    }
}

pub trait UrlPlay: 'static {
    fn start(&self);
    fn set_rate(&self, rate: f64);
    fn seek(&self, seconds: f64);
    fn set_muted(&self, muted: bool);
    fn status(&self) -> UrlStatus;
    fn take_tags(&self) -> Option<livi_output_proto::audio::FileTags>;
}

pub trait FilePlay: 'static {
    fn status(&self) -> UrlStatus;
    fn take_tags(&self) -> Option<livi_output_proto::audio::FileTags>;
}

pub trait Outside: 'static {
    /// OpenP2000: OP_PREPARE, load what a session's first streams need (once).
    fn prepare(&self) {}
    type Plane: Plane;
    type UrlPlayer: UrlPlay;
    type FilePlayer: FilePlay;
    type Ears;

    fn open_file(
        &self,
        uri: &str,
        from: f64,
        push: livi_audio::file::Push,
    ) -> Option<Self::FilePlayer>;

    type Speaker: Speaker;
    type AudioEars;

    fn create_plane(&self, id: u32, codec: VideoCodec, codec_data: &[u8]) -> Option<Self::Plane>;

    fn play_url(&self, id: u32, url: &str, audio_device: &str) -> Option<Self::UrlPlayer>;

    type Camera;

    fn open_camera(&self, id: u32, order: &CameraOrder) -> Option<Self::Camera>;

    fn watch_cameras(&self, report: Box<dyn Fn(Vec<CameraSeen>) + Send>);

    fn listen(&self, key: [u8; 32], sink: Box<dyn ScreenSink>) -> Option<(Self::Ears, u16)>;

    type Uplink;

    fn create_speaker(&self, cfg: &AudioConfig) -> Option<Self::Speaker>;

    fn open_uplink(&self, cfg: UplinkConfig) -> Option<Self::Uplink>;
    type Tap;
    fn open_tap(&self, cfg: TapConfig) -> Option<Self::Tap>;

    fn listen_audio(
        &self,
        key: [u8; 32],
        sink: Box<dyn AudioSink + Send>,
        resend_port: u16,
    ) -> Option<(Self::AudioEars, u16, u16)>;

    type FeedEars;

    fn open_feed(&self, path: &str, sink: Box<dyn MediaSink>) -> Option<Self::FeedEars>;
}

pub trait MediaSink {
    fn on_record(&mut self, record: feedproto::Record);
}

pub trait Wire: Send + Sync {
    fn reply(&self, op: u8, id: u32, rest: &[u8]);
}

type Planes<P> = Rc<RefCell<HashMap<u32, P>>>;

struct ReceiverState {
    plane_id: u32,
    is_cluster: bool,
    config: Vec<u8>,
    fan: Fanout,
    /// OpenP2000: the main screen is said started (REPLY_STARTED) once its first picture is out
    /// of the decoder, not at the first keyframe (`started_on_picture`): since when it waits.
    start_wait: Option<std::time::Instant>,
    /// OpenP2000: what came in since the last statistics line.
    seen: Seen,
}

/// OpenP2000: a screen receiver's input between two statistics lines.
#[derive(Default)]
struct Seen {
    bytes: usize,
    /// Pictures no other one refers to (they could be left out before the decoder).
    unreferenced: u32,
    /// The furthest a picture ran behind the phone when it was read; None: not known.
    lag: Option<std::time::Duration>,
    /// How often the socket was left alone (`Plane::holds`), and how long in all.
    holds: u32,
    held: std::time::Duration,
    holding: Option<std::time::Instant>,
}

impl Seen {
    fn holds(&mut self, holds: bool) {
        match (holds, self.holding) {
            (true, None) => {
                self.holds += 1;
                self.holding = Some(std::time::Instant::now());
            }
            (false, Some(since)) => {
                self.held += since.elapsed();
                self.holding = None;
            }
            _ => {}
        }
    }

    /// What was seen, starting over; a hold that goes on is counted in the line it ends in.
    fn take(&mut self) -> Self {
        let next = Self {
            holding: self.holding,
            ..Self::default()
        };
        std::mem::replace(self, next)
    }
}

impl std::fmt::Display for Seen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "kB={} unref={} lag_max=",
            self.bytes / 1000,
            self.unreferenced
        )?;
        match self.lag {
            Some(l) => write!(f, "{}ms", l.as_millis())?,
            None => f.write_str("?")?,
        }
        if self.holds > 0 || !self.held.is_zero() {
            write!(f, " holds={} held={}ms", self.holds, self.held.as_millis())?;
        }
        Ok(())
    }
}

impl ReceiverState {
    fn for_each_target<P: Plane>(&self, planes: &HashMap<u32, P>, mut f: impl FnMut(&P)) {
        if self.is_cluster {
            for id in CLUSTER_PLANE_MIN..=CLUSTER_PLANE_MAX {
                if let Some(p) = planes.get(&id) {
                    f(p);
                }
            }
        } else if let Some(p) = planes.get(&self.plane_id) {
            f(p);
        }
    }

    fn has_target<P: Plane>(&self, planes: &HashMap<u32, P>) -> bool {
        let mut any = false;
        self.for_each_target(planes, |_| any = true);
        any
    }
}

struct Feed<O: Outside> {
    state: Rc<RefCell<ReceiverState>>,
    planes: Planes<O::Plane>,
    wire: Arc<dyn Wire>,
}

impl<O: Outside> ScreenSink for Feed<O> {
    fn on_config(&mut self, codec: CpCodec, atom: &[u8]) {
        let mut st = self.state.borrow_mut();
        st.fan.set_codec(codec);
        if atom.is_empty() {
            return;
        }
        st.config.clear();
        st.config.push(codec as u8);
        st.config.extend_from_slice(atom);
        if st.fan.is_active() {
            self.wire.reply(REPLY_CONFIG, st.plane_id, &st.config);
        }
    }

    fn on_lag(&mut self, lag: std::time::Duration) {
        let mut st = self.state.borrow_mut();
        st.seen.lag = st.seen.lag.max(Some(lag));
        if st.fan.is_active() {
            st.for_each_target(&self.planes.borrow(), |p| p.lag(lag));
        }
    }

    fn holds(&mut self) -> bool {
        let mut st = self.state.borrow_mut();
        let mut holds = false;
        if st.fan.is_active() {
            st.for_each_target(&self.planes.borrow(), |p| holds |= p.holds());
        }
        st.seen.holds(holds);
        holds
    }

    fn on_frame(&mut self, nal: &[u8]) {
        let planes = self.planes.borrow();
        let mut st = self.state.borrow_mut();
        st.seen.bytes += nal.len();
        if st.config.first() == Some(&(CpCodec::H264 as u8)) {
            st.seen.unreferenced += u32::from(livi_video::nal::unreferenced(nal, CpCodec::H264));
        }
        let has_target = st.has_target(&planes);
        if st.fan.take(nal, has_target) {
            let mut keyframe_wanted = false;
            st.for_each_target(&planes, |p| {
                p.push(nal);
                keyframe_wanted |= p.take_keyframe_wanted();
            });
            if st.fan.newly_shown() {
                // OpenP2000: the main screen waits for its first picture (`started_on_picture`)
                if !st.is_cluster && started_on_picture() {
                    st.start_wait = Some(std::time::Instant::now());
                    if glib::MainContext::default().is_owner() {
                        watch_start(&self.state, &self.planes, &self.wire);
                    }
                } else {
                    self.wire.reply(REPLY_STARTED, st.plane_id, &[]);
                }
            }
            // OpenP2000: core asks the phone for one
            if keyframe_wanted {
                pass_keyframe_ask(&*self.wire, st.plane_id);
            }
        }
        check_started(&mut st, &planes, &*self.wire, std::time::Instant::now());
    }
}

/// OpenP2000: `LIVI_VIDEO_STARTED_ON_PICTURE=0` says the main screen started at its first keyframe
/// as before; default on: at its first picture out of the decoder, or after [`START_FALLBACK`].
/// Core puts the projection in front at that answer: at the keyframe the layer was still empty
/// for about 0.6 s (car, 2026-12-19, run18: keyframe 20.83 s, picture on the layer 21.49 s),
/// the UI transparent over it and the connecting spinner gone.
fn started_on_picture() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LIVI_VIDEO_STARTED_ON_PICTURE").map_or(true, |v| v.trim() != "0")
    })
}

/// OpenP2000: no picture out this long after the first keyframe: the screen is said started
/// anyway, so a session never hangs on it.
const START_FALLBACK: std::time::Duration = std::time::Duration::from_millis(1500);

/// OpenP2000: how often the main loop looks for the first picture while no frame comes.
const START_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// OpenP2000: sends REPLY_STARTED for a main screen that waits (`start_wait`) once a target plane
/// handed out a picture or [`START_FALLBACK`] passed; true when it no longer waits.
fn check_started<P: Plane>(
    st: &mut ReceiverState,
    planes: &HashMap<u32, P>,
    wire: &dyn Wire,
    now: std::time::Instant,
) -> bool {
    let Some(since) = st.start_wait else {
        return true;
    };
    if !st.fan.is_active() {
        st.start_wait = None;
        return true;
    }
    let mut out = false;
    st.for_each_target(planes, |p| out |= p.picture_out());
    let waited = now.saturating_duration_since(since);
    if !out && waited < START_FALLBACK {
        return false;
    }
    st.start_wait = None;
    wire.reply(REPLY_STARTED, st.plane_id, &[]);
    // OpenP2000: the UI uncovers the video at this mark, whatever core is doing
    if out && st.plane_id == livi_output_proto::PLANE_MAIN {
        picture_mark::shown(boot_ms());
    }
    eprintln!(
        "[output] screen 0x{:x} started: {} {} ms after its first keyframe (uptime {})",
        st.plane_id,
        if out {
            "first picture out"
        } else {
            "no picture out yet, said started anyway"
        },
        waited.as_millis(),
        startlog::uptime_precise()
    );
    true
}

/// OpenP2000: looks for the main screen's first picture on the main loop while it waits, also
/// when no frame comes meanwhile.
fn watch_start<P: Plane>(
    state: &Rc<RefCell<ReceiverState>>,
    planes: &Planes<P>,
    wire: &Arc<dyn Wire>,
) {
    let state = Rc::downgrade(state);
    let planes = Rc::downgrade(planes);
    let wire = wire.clone();
    glib::timeout_add_local(START_POLL, move || {
        let (Some(state), Some(planes)) = (state.upgrade(), planes.upgrade()) else {
            return glib::ControlFlow::Break;
        };
        let (Ok(mut st), Ok(planes)) = (state.try_borrow_mut(), planes.try_borrow()) else {
            return glib::ControlFlow::Continue;
        };
        if check_started(&mut st, &planes, &*wire, std::time::Instant::now()) {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// OpenP2000: a player's keyframe ask goes to core at once, with the boot clock in ms, so core's
/// log can say how long it took to get there (`[output] catch-up: ...` and core's line).
fn pass_keyframe_ask(wire: &dyn Wire, plane: u32) {
    let asked = boot_ms();
    wire.reply(
        REPLY_KEYFRAME_WANTED,
        plane,
        &livi_output_proto::keyframe_wanted_body(asked.unwrap_or(0)),
    );
    eprintln!(
        "[output] catch-up: the keyframe ask of 0x{plane:x} went to core (uptime {})",
        startlog::uptime_precise()
    );
}

/// OpenP2000: the boot clock (`[uptime N]` in core's log) in ms.
fn boot_ms() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let clock = libc::CLOCK_BOOTTIME;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let clock = libc::CLOCK_MONOTONIC;
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec it is given.
    if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
        return None;
    }
    Some(u64::try_from(ts.tv_sec).ok()? * 1000 + u64::try_from(ts.tv_nsec).ok()? / 1_000_000)
}

struct Receiver<E> {
    state: Rc<RefCell<ReceiverState>>,
    _ears: E,
}

struct Output<S> {
    now: std::sync::Mutex<Arc<S>>,
}

impl<S> Output<S> {
    fn new(speaker: S) -> Arc<Self> {
        Arc::new(Self {
            now: std::sync::Mutex::new(Arc::new(speaker)),
        })
    }

    fn get(&self) -> Arc<S> {
        self.now.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn replace(&self, speaker: S) {
        let old = std::mem::replace(
            &mut *self.now.lock().unwrap_or_else(|e| e.into_inner()),
            Arc::new(speaker),
        );
        drop(old);
    }
}

struct AudioFeed<O: Outside> {
    speaker: Arc<Output<O::Speaker>>,
    wire: Arc<dyn Wire>,
    id: u32,
    active: Arc<AtomicBool>,
}

impl<O: Outside> AudioSink for AudioFeed<O> {
    fn on_started(&mut self, first_sample: u32) {
        self.wire
            .reply(REPLY_AUDIO_STARTED, self.id, &first_sample.to_le_bytes());
    }

    fn on_rtp(&mut self, rtp: &[u8], _sample: u32) {
        if self.active.load(Ordering::Relaxed) {
            self.speaker.get().push_rtp(rtp);
        }
    }
}

struct AudioStream<S, E> {
    speaker: Arc<Output<S>>,
    cfg: AudioConfig,
    level: Option<f64>,
    active: Arc<AtomicBool>,
    told_delay_ms: Option<u32>,
    smoothed_delay_ms: Option<f64>,
    activated: u64,
    smoothed_ahead_ms: Option<f64>,
    _ears: Option<E>,
}

type Streams<S, E> = Rc<RefCell<HashMap<u32, AudioStream<S, E>>>>;
type FeedFans = Rc<RefCell<HashMap<u32, Option<Fanout>>>>;
type FeedWanted = Rc<RefCell<HashMap<u32, bool>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Plane(u32),
    Audio(u32),
}

type FeedRoutes = Rc<RefCell<HashMap<u32, Route>>>;

struct MediaFeed<O: Outside> {
    wire: Arc<dyn Wire>,
    planes: Planes<O::Plane>,
    audio: Streams<O::Speaker, O::AudioEars>,
    fans: FeedFans,
    wanted: FeedWanted,
    routes: FeedRoutes,
}

impl<O: Outside> MediaFeed<O> {
    fn for_each_target(planes: &HashMap<u32, O::Plane>, id: u32, mut f: impl FnMut(&O::Plane)) {
        if id == CLUSTER_RECV_ID {
            for cid in CLUSTER_PLANE_MIN..=CLUSTER_PLANE_MAX {
                if let Some(p) = planes.get(&cid) {
                    f(p);
                }
            }
        } else if let Some(p) = planes.get(&id) {
            f(p);
        }
    }
}

impl<O: Outside> MediaSink for MediaFeed<O> {
    fn on_record(&mut self, r: feedproto::Record) {
        match r.kind {
            feedproto::KIND_VIDEO_START => {
                crate::audio_gate::video_starting(); // OpenP2000
                let fan = match r.payload.first() {
                    Some(0) => Some(CpCodec::H264),
                    Some(1) => Some(CpCodec::H265),
                    _ => None,
                }
                .map(|codec| {
                    let mut fan = Fanout::new();
                    fan.set_codec(codec);
                    fan.set_active(self.wanted.borrow().get(&r.id).copied().unwrap_or(true));
                    fan
                });
                self.fans.borrow_mut().insert(r.id, fan);
            }
            feedproto::KIND_VIDEO => {
                let target = match self.routes.borrow().get(&r.id) {
                    Some(Route::Plane(plane)) => *plane,
                    _ => r.id,
                };
                let planes = self.planes.borrow();
                let mut has_target = false;
                Self::for_each_target(&planes, target, |_| has_target = true);
                let (pass, shown) = match self.fans.borrow_mut().get_mut(&r.id) {
                    Some(Some(fan)) => {
                        let pass = fan.take(&r.payload, has_target);
                        (pass, pass && fan.newly_shown())
                    }
                    _ => (has_target, false),
                };
                let mut keyframe_wanted = false;
                if pass {
                    Self::for_each_target(&planes, target, |p| {
                        p.push(&r.payload);
                        keyframe_wanted |= p.take_keyframe_wanted();
                    });
                }
                if shown {
                    self.wire.reply(REPLY_STARTED, target, &[]);
                }
                // OpenP2000: core asks the phone for one
                if keyframe_wanted {
                    pass_keyframe_ask(&*self.wire, target);
                }
            }
            feedproto::KIND_AUDIO => {
                let (stream, wanted) = match self.routes.borrow().get(&r.id) {
                    Some(Route::Audio(stream)) => (
                        *stream,
                        self.wanted.borrow().get(&r.id).copied().unwrap_or(false),
                    ),
                    _ => (r.id, true),
                };
                if wanted
                    && let Some(a) = self.audio.borrow().get(&stream)
                    && a.active.load(Ordering::Relaxed)
                {
                    a.speaker.get().push_samples(&r.payload);
                }
            }
            _ => {}
        }
    }
}

pub struct Host<O: Outside> {
    outside: O,
    framer: Framer,
    planes: Planes<O::Plane>,
    receivers: HashMap<u32, Receiver<O::Ears>>,
    audio: Streams<O::Speaker, O::AudioEars>,
    uplinks: HashMap<u32, O::Uplink>,
    taps: HashMap<u32, O::Tap>,
    url_players: HashMap<u32, O::UrlPlayer>,
    files: HashMap<u32, O::FilePlayer>,
    /// Players core muted itself, they stay muted when the master mute lifts.
    url_muted: HashSet<u32>,
    muted: bool,
    eq: Option<livi_output_proto::eq::Profile>,
    cameras: HashMap<u32, O::Camera>,
    cameras_watched: bool,
    feed_fans: FeedFans,
    feed_wanted: FeedWanted,
    feed_routes: FeedRoutes,
    helper_feed: Option<O::FeedEars>,
    activations: u64,
    told_info: RefCell<Option<(u32, livi_output_proto::audio::AudioInfo)>>,
    visualizer_enabled: bool,
    spectrum: Spectrum,
    wire: Arc<dyn Wire>,
}

impl<O: Outside> Host<O> {
    pub fn new(outside: O, wire: Arc<dyn Wire>) -> Self {
        Self {
            outside,
            framer: Framer::new(),
            planes: Rc::new(RefCell::new(HashMap::new())),
            receivers: HashMap::new(),
            audio: Rc::new(RefCell::new(HashMap::new())),
            uplinks: HashMap::new(),
            taps: HashMap::new(),
            url_players: HashMap::new(),
            files: HashMap::new(),
            url_muted: HashSet::new(),
            muted: false,
            eq: None,
            cameras: HashMap::new(),
            cameras_watched: false,
            feed_fans: Rc::new(RefCell::new(HashMap::new())),
            feed_wanted: Rc::new(RefCell::new(HashMap::new())),
            feed_routes: Rc::new(RefCell::new(HashMap::new())),
            helper_feed: None,
            visualizer_enabled: false,
            activations: 0,
            told_info: RefCell::new(None),
            spectrum: Spectrum::new(),
            wire,
        }
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Result<(), TooLarge> {
        let mut framer = std::mem::take(&mut self.framer);
        framer.push(chunk);
        let fed = loop {
            match framer.next_ref() {
                None => break Ok(()),
                Some(Err(e)) => break Err(e),
                Some(Ok(m)) => self.dispatch(m.op, m.id, m.rest),
            }
        };
        self.framer = framer;
        fed
    }

    fn dispatch(&mut self, op: u8, id: u32, rest: &[u8]) {
        match op {
            OP_CREATE => self.create_plane(id, rest),
            OP_DATA => {
                if let Some(p) = self.planes.borrow().get(&id) {
                    p.push(rest);
                }
            }
            OP_STOP => {
                self.planes.borrow_mut().remove(&id);
                self.cameras.remove(&id);
                if self.url_players.remove(&id).is_some() {
                    eprintln!(
                        "{}",
                        livi_video_player::stamped("[gst_video] player dropped with all it held")
                    );
                }
            }
            OP_PLAY_URL => self.play_url(id, rest),
            OP_FILE_OPEN => self.open_file(id, rest),
            OP_PREPARE => self.outside.prepare(),
            OP_CAMERA_OPEN => self.open_camera(id, rest),
            OP_CAMERAS_WATCH => self.watch_cameras(),
            OP_PLAY_RATE => {
                if let (Some(p), Some(rate)) = (self.url_players.get(&id), f64_le(rest)) {
                    p.set_rate(rate);
                }
            }
            OP_PLAY_SEEK => {
                if let (Some(p), Some(seconds)) = (self.url_players.get(&id), f64_le(rest)) {
                    p.seek(seconds);
                }
            }
            OP_PLAY_MUTE => {
                if let Some(b) = rest.first() {
                    if b & 1 != 0 {
                        self.url_muted.insert(id);
                    } else {
                        self.url_muted.remove(&id);
                    }
                    if let Some(p) = self.url_players.get(&id) {
                        p.set_muted(self.muted || b & 1 != 0);
                    }
                }
            }
            OP_GAMMA => self.set_gamma(id, rest),
            OP_LISTEN => self.open_receiver(id, rest),
            OP_TEARDOWN => {
                self.receivers.remove(&id);
            }
            OP_SET_ACTIVE => self.set_active_feeder(id, rest),
            OP_AUDIO_OPEN => self.open_audio(id, rest),
            OP_AUDIO_VOLUME => {
                if rest.len() >= size_of::<f64>()
                    && let Some(a) = self.audio.borrow_mut().get_mut(&id)
                {
                    let level = f64::from_le_bytes(rest[..8].try_into().unwrap());
                    let ms = if rest.len() >= 12 {
                        u32::from_le_bytes(rest[8..12].try_into().unwrap()).into()
                    } else {
                        0
                    };
                    a.level = Some(level);
                    a.speaker
                        .get()
                        .set_volume(if self.muted { 0.0 } else { level }, ms);
                }
            }
            OP_AUDIO_OUTPUT => self.set_audio_output(rest),
            OP_AUDIO_MUTE => self.set_muted(rest.first().is_some_and(|b| b & 1 != 0)),
            OP_AUDIO_EQ => self.set_eq(rest),
            OP_AUDIO_STOP => {
                self.files.remove(&id);
                self.audio.borrow_mut().remove(&id);
            }
            OP_MIC_OPEN => self.open_uplink(id, rest),
            OP_MIC_STOP => {
                self.uplinks.remove(&id);
            }
            OP_TAP_OPEN => self.open_tap(id, rest),
            OP_TAP_STOP => {
                self.taps.remove(&id);
            }
            OP_AUDIO_DATA => {
                if let Some(a) = self.audio.borrow().get(&id)
                    && a.active.load(Ordering::Relaxed)
                {
                    a.speaker.get().push_samples(rest);
                }
            }
            OP_AUDIO_ACTIVE => {
                let on = rest.first().is_some_and(|b| b & 1 != 0);
                if let Some(a) = self.audio.borrow_mut().get_mut(&id) {
                    if on && !a.active.swap(true, Ordering::Relaxed) {
                        self.activations += 1;
                        a.activated = self.activations;
                    }
                    a.active.store(on, Ordering::Relaxed);
                }
            }
            OP_VISUALIZER => self.set_visualizer_enabled(rest.first().is_some_and(|b| b & 1 != 0)),
            OP_FEED_OPEN => self.open_feed(id, rest),
            OP_FEED_ROUTE => self.route_feed(id, rest),
            OP_FEED_CLOSE => {
                self.feed_routes.borrow_mut().remove(&id);
                self.feed_fans.borrow_mut().remove(&id);
                self.feed_wanted.borrow_mut().remove(&id);
            }
            _ => {}
        }
    }

    pub fn take_stats(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for r in self.receivers.values() {
            let mut st = r.state.borrow_mut();
            let awaiting = u8::from(st.fan.awaiting_keyframe());
            let active = u8::from(st.fan.is_active());
            let s = st.fan.take_stats();
            let seen = st.seen.take();
            if s.incoming == 0 && s.dropped == 0 && s.pushed == 0 {
                continue;
            }
            lines.push(format!(
                "[cp_screen] recv 0x{:x}: in={} dropped={} pushed={} awaiting_kf={awaiting} active={active} {seen}",
                st.plane_id, s.incoming, s.dropped, s.pushed
            ));
        }
        let routes = self.feed_routes.borrow();
        for (id, fan) in self.feed_fans.borrow_mut().iter_mut() {
            let Some(fan) = fan else { continue };
            let awaiting = u8::from(fan.awaiting_keyframe());
            let active = u8::from(fan.is_active());
            let s = fan.take_stats();
            if s.incoming == 0 && s.dropped == 0 && s.pushed == 0 {
                continue;
            }
            let to = match routes.get(id) {
                Some(Route::Plane(plane)) => format!(" -> 0x{plane:x}"),
                _ => String::new(),
            };
            lines.push(format!(
                "[feed] recv 0x{id:x}{to}: in={} dropped={} pushed={} awaiting_kf={awaiting} active={active}",
                s.incoming, s.dropped, s.pushed
            ));
        }
        lines
    }
}

fn f64_le(rest: &[u8]) -> Option<f64> {
    Some(f64::from_le_bytes(rest.get(..8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests;
