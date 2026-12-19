// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use livi_output_proto::ops::*;
use livi_output_proto::{Framer, encode_reply as frame};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

const ANSWER_TIMEOUT: Duration = Duration::from_secs(4);

/// OpenP2000: an audio stream's answer that took this long gets a line on what core and the
/// system did in the wait (`waitstat`).
const SLOW_ANSWER: Duration = Duration::from_millis(300);

type AudioAnswer = ((u16, u16), crate::waitstat::Arrival);

pub use livi_output_proto::VideoCodec;
pub use livi_output_proto::audio::{AudioCodec, AudioOpts, MicOpts, aac_raw_key};

#[derive(Debug, Clone, PartialEq)]
pub enum OutputEvent {
    Config {
        plane: u32,
        codec: VideoCodec,
        atom: Vec<u8>,
    },
    Started {
        plane: u32,
        /// OpenP2000: the host's boot clock in ms when it said started (none from an older
        /// host), and when core read it from the host's socket.
        sent_ms: Option<u64>,
        read: Instant,
    },
    AudioStarted {
        stream: u32,
        first_sample: u32,
    },
    AudioDelay {
        stream: u32,
        ms: u32,
    },
    AudioHeard(Option<livi_output_proto::audio::AudioInfo>),
    Spectrum {
        bands: Vec<f32>,
    },
    UrlStatus {
        plane: u32,
        status: livi_output_proto::UrlStatus,
    },
    Cameras {
        list: Vec<livi_output_proto::CameraSeen>,
    },
    FileTags {
        stream: u32,
        tags: livi_output_proto::audio::FileTags,
    },
    /// OpenP2000: the plane's player wants a fresh keyframe (to skip a backlog). `asked_ms`: the
    /// host's boot clock in ms when it passed the ask on (none from an older host); `read`: when
    /// core read it from the host's socket.
    KeyframeWanted {
        plane: u32,
        asked_ms: Option<u64>,
        read: Instant,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedTarget {
    Plane(u32),
    Audio(u32),
}

pub trait InProcessOutput: Send + Sync {
    fn serve(&self, sock: &Path);
    fn probe(&self) -> livi_output_proto::Probe;
}

#[derive(Clone)]
pub enum OutputBackend {
    Process(PathBuf),
    InProcess(Arc<dyn InProcessOutput>),
}

#[derive(Debug, Clone)]
pub struct Process {
    pub bin: PathBuf,
    pub env: Vec<(String, String)>,
    pub log: PathBuf,
    pub crash: PathBuf,
}

#[derive(Clone)]
pub enum Launch {
    Process(Process),
    InProcess(Arc<dyn InProcessOutput>),
}

#[derive(Default)]
struct State {
    out: Option<(u64, mpsc::UnboundedSender<Vec<u8>>)>,
    queue: Vec<Vec<u8>>,
    running: bool,
    unavailable: bool,
    held: bool,
    wanted: bool,
    port_waiters: HashMap<u32, oneshot::Sender<u16>>,
    audio_waiters: HashMap<u32, oneshot::Sender<AudioAnswer>>,
    feed_waiter: Option<oneshot::Sender<String>>,
    feed_path: Option<String>,
    accept_task: Option<tokio::task::JoinHandle<()>>,
    tap: bool,
    cameras: bool,
    muted: bool,
    eq: Vec<u8>,
    // OpenP2000: when the media host was last started and whether it has connected since, for
    // the log lines of the answers core waits for (the phone's screen SETUP waits with them).
    host_started: Option<Instant>,
    host_connected: bool,
    prepared: bool,
}

/// OpenP2000: when an audio stream's answer was read from the host's socket, handed to its
/// waiter and taken up by the waiting handler, in ms after the ask (whose uptime is given): the
/// host's line says when it wrote the answer.
fn answer_trace(
    stream: u32,
    asked_up: &str,
    asked: Instant,
    arrival: Option<crate::waitstat::Arrival>,
    resumed: Instant,
) -> String {
    let ms = |at: Instant| at.saturating_duration_since(asked).as_millis();
    match arrival {
        Some(a) => format!(
            "[core] audio stream 0x{stream:x} answer: asked at uptime {asked_up}; read +{} ms, matched +{} ms, handler resumed +{} ms",
            ms(a.read),
            ms(a.matched),
            ms(resumed)
        ),
        None => format!(
            "[core] audio stream 0x{stream:x} answer: asked at uptime {asked_up}; none, handler resumed +{} ms",
            ms(resumed)
        ),
    }
}

/// How far the media host's start had come, for the log.
fn host_text(started: Option<Instant>, connected: bool, now: Instant) -> String {
    match (started, connected) {
        (_, true) => "connected".into(),
        (Some(at), false) => format!(
            "still starting, {:.1} s after its start",
            now.duration_since(at).as_secs_f64()
        ),
        (None, false) => "not started".into(),
    }
}

struct Inner {
    sock_path: PathBuf,
    feed_path: PathBuf,
    launch: Mutex<Option<Launch>>,
    state: Mutex<State>,
    events: broadcast::Sender<OutputEvent>,
    sounding: watch::Sender<HashSet<u32>>,
    next_id: AtomicU32,
    next_conn: AtomicU64,
    feed_lock: tokio::sync::Mutex<()>,
    // OpenP2000: the runtime the output was made on (core's own): the media host is started
    // and waited for there, so it still ends with that runtime when a call came from a lane.
    home: Option<tokio::runtime::Handle>,
}

#[derive(Clone)]
pub struct Output {
    inner: Arc<Inner>,
}

impl Output {
    pub fn new(sock_path: PathBuf) -> Self {
        let feed_path = PathBuf::from(format!("{}.feed", sock_path.display()));
        let (events, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(Inner {
                sock_path,
                feed_path,
                launch: Mutex::new(None),
                state: Mutex::new(State::default()),
                events,
                sounding: watch::Sender::new(HashSet::new()),
                next_id: AtomicU32::new(0x7b00_0000),
                next_conn: AtomicU64::new(0),
                feed_lock: tokio::sync::Mutex::new(()),
                home: tokio::runtime::Handle::try_current().ok(),
            }),
        }
    }

    pub fn sounding(&self) -> watch::Receiver<HashSet<u32>> {
        self.inner.sounding.subscribe()
    }

    pub fn set_sounding(&self, id: u32, on: bool) {
        self.inner
            .sounding
            .send_if_modified(|s| if on { s.insert(id) } else { s.remove(&id) });
    }

    pub fn set_launch(&self, launch: Launch) {
        *self.inner.launch.lock().unwrap_or_else(|e| e.into_inner()) = Some(launch);
        let wanted = {
            let mut st = self.state();
            st.held = false;
            std::mem::take(&mut st.wanted)
        };
        if wanted {
            self.start();
        }
    }

    pub fn hold_launch(&self) {
        self.state().held = true;
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OutputEvent> {
        self.inner.events.subscribe()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next_id(&self) -> u32 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn start(&self) {
        {
            let mut st = self.state();
            if st.held {
                st.wanted = true;
                return;
            }
            if st.running || st.unavailable {
                return;
            }
            st.running = true;
            st.host_started = Some(Instant::now());
            st.host_connected = false;
        }
        let launch = self
            .inner
            .launch
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let _ = std::fs::remove_file(&self.inner.sock_path);
        // OpenP2000: bound as a plain socket and registered on the media lane
        // (`livi_base::lane`), where the host's messages are read even while core's workers
        // are busy (speedtest13: the first-picture message was read 7.3 s late).
        let listener = std::os::unix::net::UnixListener::bind(&self.inner.sock_path)
            .and_then(|l| l.set_nonblocking(true).map(|()| l));
        let listener = match listener {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[core] output socket: {e}");
                self.state().running = false;
                return;
            }
        };
        let host = self.clone();
        let accept = livi_base::lane::spawn(livi_base::lane::MEDIA, async move {
            match UnixListener::from_std(listener) {
                Ok(listener) => host.accept(listener).await,
                Err(e) => eprintln!("[core] output socket: {e}"),
            }
        });
        self.state().accept_task = Some(accept);
        match launch {
            Some(Launch::Process(process)) => self.start_host(process),
            Some(Launch::InProcess(output)) => self.serve_in_process(output),
            None => {}
        }
    }

    fn serve_in_process(&self, output: Arc<dyn InProcessOutput>) {
        let host = self.clone();
        let sock = self.inner.sock_path.clone();
        let serving = std::thread::Builder::new()
            .name("output".into())
            .spawn(move || {
                output.serve(&sock);
                eprintln!("[core] output ended");
                let mut st = host.state();
                host.reset(&mut st);
            });
        if let Err(e) = serving {
            eprintln!("[core] cannot start output, media has nowhere to go: {e}");
            let mut st = self.state();
            st.unavailable = true;
            self.reset(&mut st);
        }
    }

    /// OpenP2000: the host's start (file work, fork and exec, which waits for the child's exec
    /// on a starved CPU) runs on the blocking pool of core's own runtime, not on the calling
    /// task's worker (speedtest13: `camera::run` held a worker for 0.93-1.15 s here).
    fn start_host(&self, launch: Process) {
        let home = self
            .inner
            .home
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok());
        match home {
            Some(home) => {
                let host = self.clone();
                drop(home.spawn_blocking(move || host.spawn_host(launch)));
            }
            None => self.spawn_host(launch),
        }
    }

    fn spawn_host(&self, launch: Process) {
        let _ = std::fs::remove_file(&launch.crash);
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&launch.bin, std::fs::Permissions::from_mode(0o755));
        }
        let (stdout, stderr) = match log_file(&launch.log) {
            Some(f) => (
                f.try_clone()
                    .map(Stdio::from)
                    .unwrap_or_else(|_| Stdio::inherit()),
                Stdio::from(f),
            ),
            None => (Stdio::inherit(), Stdio::inherit()),
        };
        let child = tokio::process::Command::new(&launch.bin)
            .arg(&self.inner.sock_path)
            .arg(&launch.crash)
            .envs(launch.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[core] cannot start output, media has nowhere to go: {e}");
                let mut st = self.state();
                st.unavailable = true;
                self.reset(&mut st);
                return;
            }
        };
        let host = self.clone();
        tokio::spawn(async move {
            let status = child.wait().await;
            eprintln!("[core] output exited: {status:?}");
            if let Ok(st) = &status {
                use std::os::unix::process::ExitStatusExt;
                if st.signal().is_some()
                    && let Ok(trace) = std::fs::read_to_string(&launch.crash)
                {
                    eprintln!(
                        "[core] output crash backtrace ({}):\n{trace}",
                        launch.crash.display()
                    );
                }
            }
            let mut st = host.state();
            host.reset(&mut st);
        });
    }

    fn reset(&self, st: &mut State) {
        st.running = false;
        st.host_connected = false;
        st.prepared = false;
        st.out = None;
        st.feed_path = None;
        if let Some(waiter) = st.feed_waiter.take() {
            let _ = waiter.send(String::new());
        }
        if let Some(task) = st.accept_task.take() {
            task.abort();
        }
    }

    async fn accept(self, listener: UnixListener) {
        while let Ok((stream, _)) = listener.accept().await {
            let conn = self.inner.next_conn.fetch_add(1, Ordering::Relaxed);
            let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
            let (mut rd, mut wr) = stream.into_split();
            {
                let mut st = self.state();
                if st.tap {
                    let _ = tx.send(frame(OP_VISUALIZER, 0, &[1]));
                }
                if st.cameras {
                    let _ = tx.send(frame(OP_CAMERAS_WATCH, 0, &[]));
                }
                if st.muted {
                    let _ = tx.send(frame(OP_AUDIO_MUTE, 0, &[1]));
                }
                if !st.eq.is_empty() {
                    let _ = tx.send(frame(OP_AUDIO_EQ, 0, &st.eq));
                }
                let waiting = st.queue.len();
                for queued in st.queue.drain(..) {
                    let _ = tx.send(queued);
                }
                st.out = Some((conn, tx));
                if !st.host_connected {
                    st.host_connected = true;
                    println!(
                        "[core] media host connected, {:.2} s after its start ({waiting} commands were waiting)",
                        st.host_started.map_or(0.0, |at| at.elapsed().as_secs_f64())
                    );
                }
            }
            tokio::spawn(async move {
                while let Some(buf) = rx.recv().await {
                    if wr.write_all(&buf).await.is_err() {
                        break;
                    }
                }
            });
            let host = self.clone();
            tokio::spawn(async move {
                let mut framer = Framer::new();
                let mut buf = vec![0u8; 64 * 1024];
                'read: while let Ok(n) = rd.read(&mut buf).await {
                    // OpenP2000: when the answer was read, for the audio stream's line.
                    let read = Instant::now();
                    if n == 0 {
                        break;
                    }
                    framer.push(&buf[..n]);
                    while let Some(msg) = framer.next_message() {
                        let Ok(msg) = msg else { break 'read };
                        host.on_reply(msg.op, msg.id, &msg.rest, read);
                    }
                }
                let mut st = host.state();
                if st.out.as_ref().is_some_and(|(c, _)| *c == conn) {
                    st.out = None;
                }
            });
        }
    }

    fn send(&self, buf: Vec<u8>) {
        self.start();
        let mut st = self.state();
        if st.unavailable {
            return;
        }
        match &st.out {
            Some((_, tx)) => {
                let _ = tx.send(buf);
            }
            None => st.queue.push(buf),
        }
    }

    fn on_reply(&self, op: u8, id: u32, rest: &[u8], read: Instant) {
        let u16_at = |at: usize| {
            rest.get(at..at + 2)
                .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
        };
        let u32_at = |at: usize| {
            rest.get(at..at + 4)
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        match op {
            REPLY_PORT => {
                if let Some(w) = self.state().port_waiters.remove(&id) {
                    let _ = w.send(u16_at(0));
                }
            }
            REPLY_CONFIG => {
                let codec = if rest.first() == Some(&1) {
                    VideoCodec::H265
                } else {
                    VideoCodec::H264
                };
                let atom = rest.get(1..).unwrap_or_default().to_vec();
                let _ = self.inner.events.send(OutputEvent::Config {
                    plane: id,
                    codec,
                    atom,
                });
            }
            REPLY_STARTED => {
                let _ = self.inner.events.send(OutputEvent::Started {
                    plane: id,
                    sent_ms: livi_output_proto::parse_started(rest),
                    read,
                });
            }
            REPLY_AUDIO_PORTS => {
                if let Some(w) = self.state().audio_waiters.remove(&id) {
                    let ports = if rest.len() >= 4 {
                        (u16_at(0), u16_at(2))
                    } else {
                        (0, 0)
                    };
                    let matched = Instant::now();
                    let _ = w.send((ports, crate::waitstat::Arrival { read, matched }));
                }
            }
            REPLY_AUDIO_STARTED => {
                let _ = self.inner.events.send(OutputEvent::AudioStarted {
                    stream: id,
                    first_sample: u32_at(0),
                });
            }
            REPLY_VISUALIZER => {
                let bands = rest
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect();
                let _ = self.inner.events.send(OutputEvent::Spectrum { bands });
            }
            REPLY_FEED => {
                if let Some(w) = self.state().feed_waiter.take() {
                    let _ = w.send(String::from_utf8_lossy(rest).into_owned());
                }
            }
            REPLY_AUDIO_DELAY => {
                let _ = self.inner.events.send(OutputEvent::AudioDelay {
                    stream: id,
                    ms: u32_at(0),
                });
            }
            REPLY_AUDIO_INFO => {
                let info = livi_output_proto::audio::parse_audio_info(rest);
                let _ = self.inner.events.send(OutputEvent::AudioHeard(info));
            }
            REPLY_CAMERAS => {
                let list = livi_output_proto::parse_cameras_body(rest);
                let _ = self.inner.events.send(OutputEvent::Cameras { list });
            }
            REPLY_FILE_TAGS => {
                if let Some(tags) = livi_output_proto::audio::parse_file_tags(rest) {
                    let _ = self
                        .inner
                        .events
                        .send(OutputEvent::FileTags { stream: id, tags });
                }
            }
            REPLY_KEYFRAME_WANTED => {
                let _ = self.inner.events.send(OutputEvent::KeyframeWanted {
                    plane: id,
                    asked_ms: livi_output_proto::parse_keyframe_wanted(rest),
                    read,
                });
            }
            REPLY_URL_STATUS => {
                if let Some(status) = livi_output_proto::parse_url_status(rest) {
                    let _ = self
                        .inner
                        .events
                        .send(OutputEvent::UrlStatus { plane: id, status });
                }
            }
            _ => {}
        }
    }

    pub async fn open_feed(&self) -> String {
        let _one_at_a_time = self.inner.feed_lock.lock().await;
        if let Some(path) = self.state().feed_path.clone() {
            return path;
        }
        let path = self.inner.feed_path.display().to_string();
        let (tx, rx) = oneshot::channel();
        self.state().feed_waiter = Some(tx);
        self.send(frame(OP_FEED_OPEN, 0, path.as_bytes()));
        let bound = tokio::time::timeout(ANSWER_TIMEOUT, rx)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let mut st = self.state();
        st.feed_waiter = None;
        if !bound.is_empty() {
            st.feed_path = Some(bound.clone());
        }
        bound
    }

    pub async fn open_video_receiver(
        &self,
        plane: u32,
        key: &[u8; 32],
        cluster: bool,
    ) -> (u16, u32) {
        let receiver = self.next_id();
        let (tx, rx) = oneshot::channel();
        self.state().port_waiters.insert(receiver, tx);
        let mut rest = plane.to_le_bytes().to_vec();
        rest.push(u8::from(cluster));
        rest.extend_from_slice(key);
        let asked = Instant::now();
        self.send(frame(OP_LISTEN, receiver, &rest));
        let host = self.host_now(asked);
        let port = tokio::time::timeout(ANSWER_TIMEOUT, rx)
            .await
            .ok()
            .and_then(Result::ok);
        if port.is_none() {
            self.state().port_waiters.remove(&receiver);
        }
        self.say_answer(
            "screen receiver",
            asked,
            &host,
            port.map(|p| format!("port {p}")),
        );
        (port.unwrap_or(0), receiver)
    }

    pub fn set_active_feeder(&self, receiver: u32, active: bool) {
        self.send(frame(OP_SET_ACTIVE, receiver, &[u8::from(active)]));
    }

    pub fn close_video_receiver(&self, receiver: u32) {
        self.send(frame(OP_TEARDOWN, receiver, &[]));
    }

    pub fn open_feed_route(&self, target: FeedTarget, active: bool) -> u32 {
        let id = self.next_id();
        let (kind, target) = match target {
            FeedTarget::Plane(plane) => (0u8, plane),
            FeedTarget::Audio(stream) => (1, stream),
        };
        let mut rest = vec![kind];
        rest.extend_from_slice(&target.to_le_bytes());
        rest.push(u8::from(active));
        self.send(frame(OP_FEED_ROUTE, id, &rest));
        id
    }

    pub fn close_feed_route(&self, id: u32) {
        self.send(frame(OP_FEED_CLOSE, id, &[]));
    }

    pub async fn open_audio(&self, key: &[u8; 32], o: &AudioOpts) -> (u32, u16, u16) {
        let stream = self.next_id();
        let (tx, rx) = oneshot::channel();
        self.state().audio_waiters.insert(stream, tx);
        let rest = livi_output_proto::audio::encode_audio_open(key, o);
        // OpenP2000: what core and the system do in the wait, and when it was asked.
        let before = crate::waitstat::Sample::now();
        let asked_up = crate::waitstat::uptime();
        let asked = Instant::now();
        self.send(frame(OP_AUDIO_OPEN, stream, &rest));
        let host = self.host_now(asked);
        let answer = tokio::time::timeout(ANSWER_TIMEOUT, rx)
            .await
            .ok()
            .and_then(Result::ok);
        let resumed = Instant::now();
        if answer.is_none() {
            self.state().audio_waiters.remove(&stream);
        }
        let ports = answer.map(|(ports, _)| ports);
        self.say_answer(
            "audio stream",
            asked,
            &host,
            ports.map(|(d, c)| format!("ports {d}/{c}")),
        );
        println!(
            "{}",
            answer_trace(
                stream,
                &asked_up,
                asked,
                answer.map(|(_, arrival)| arrival),
                resumed
            )
        );
        if resumed.duration_since(asked) >= SLOW_ANSWER {
            println!(
                "[core] audio stream 0x{stream:x} wait: {}",
                before.report(&crate::waitstat::Sample::now())
            );
        }
        let (data, control) = ports.unwrap_or((0, 0));
        (stream, data, control)
    }

    pub fn push_audio(&self, stream: u32, samples: &[u8]) {
        self.send(frame(OP_AUDIO_DATA, stream, samples));
    }

    pub fn play_file(&self, stream: u32, uri: &str, from: f64) {
        let rest = livi_output_proto::audio::file_body(from, uri);
        self.send(frame(OP_FILE_OPEN, stream, &rest));
    }

    pub fn set_visualizer_tap(&self, on: bool) {
        let connected = {
            let mut st = self.state();
            st.tap = on;
            st.out.is_some()
        };
        if connected {
            self.send(frame(OP_VISUALIZER, 0, &[u8::from(on)]));
        } else if on {
            self.start();
        }
    }

    fn host_now(&self, now: Instant) -> String {
        let st = self.state();
        host_text(st.host_started, st.host_connected, now)
    }

    /// OpenP2000: one line per answer core waits for, with the wait and the host's state when
    /// asked (livi-core.log; a phone's SETUP waits as long).
    fn say_answer(&self, what: &str, asked: Instant, host: &str, answer: Option<String>) {
        let ms = asked.elapsed().as_millis();
        match answer {
            Some(a) => println!(
                "[core] media host answered the {what} in {ms} ms: {a} (host {host} when asked)"
            ),
            None => eprintln!(
                "[core] media host gave no {what} within {} s (host {host} when asked): port 0",
                ANSWER_TIMEOUT.as_secs()
            ),
        }
    }

    /// OpenP2000: a session is coming (a phone's control connection): the host loads the plugins
    /// of its first streams now, once, not while the phone waits for its stream SETUPs. Sent at
    /// most once per host start.
    pub fn prepare(&self) {
        {
            let mut st = self.state();
            if st.prepared {
                return;
            }
            st.prepared = true;
        }
        self.send(frame(OP_PREPARE, 0, &[]));
    }

    /// Start the media host now, before anything is asked of it: its start (GStreamer's plugin
    /// scan) can take longer than a phone waits for an answer to its first stream.
    pub fn warm_up(&self) {
        self.start();
    }

    pub fn watch_cameras(&self) {
        let connected = {
            let mut st = self.state();
            st.cameras = true;
            st.out.is_some()
        };
        if connected {
            self.send(frame(OP_CAMERAS_WATCH, 0, &[]));
        } else {
            self.start();
        }
    }

    pub fn open_camera(&self, plane: u32, order: &livi_output_proto::CameraOrder) {
        self.send(frame(
            OP_CAMERA_OPEN,
            plane,
            &livi_output_proto::camera_body(order),
        ));
    }

    pub fn set_audio_volume(&self, stream: u32, level: f64, ramp_ms: u32) {
        let mut rest = level.to_le_bytes().to_vec();
        rest.extend_from_slice(&ramp_ms.to_le_bytes());
        self.send(frame(OP_AUDIO_VOLUME, stream, &rest));
    }

    pub fn set_audio_output(&self, device: &str) {
        if self.state().running {
            self.send(frame(OP_AUDIO_OUTPUT, 0, device.as_bytes()));
        }
    }

    pub fn set_audio_muted(&self, muted: bool) {
        let connected = {
            let mut st = self.state();
            st.muted = muted;
            st.out.is_some()
        };
        if connected {
            self.send(frame(OP_AUDIO_MUTE, 0, &[u8::from(muted)]));
        }
    }

    pub fn set_audio_eq(&self, profile: Option<&livi_output_proto::eq::Profile>) {
        let body = livi_output_proto::eq::encode(profile);
        let connected = {
            let mut st = self.state();
            st.eq = body.clone();
            st.out.is_some()
        };
        if connected {
            self.send(frame(OP_AUDIO_EQ, 0, &body));
        }
    }

    pub fn set_audio_active(&self, stream: u32, active: bool) {
        self.send(frame(OP_AUDIO_ACTIVE, stream, &[u8::from(active)]));
    }

    pub fn close_audio(&self, stream: u32) {
        self.set_sounding(stream, false);
        self.state().audio_waiters.remove(&stream);
        self.send(frame(OP_AUDIO_STOP, stream, &[]));
    }

    pub fn open_mic(&self, key: &[u8; 32], o: &MicOpts) -> u32 {
        let id = self.next_id();
        let rest = livi_output_proto::audio::encode_mic_open(key, o);
        self.send(frame(OP_MIC_OPEN, id, &rest));
        id
    }

    pub fn close_mic(&self, id: u32) {
        self.send(frame(OP_MIC_STOP, id, &[]));
    }

    pub fn open_mic_tap(&self, path: &str, sample_rate: u32, channels: u8, device: &str) -> u32 {
        let id = self.next_id();
        let mut rest = sample_rate.to_le_bytes().to_vec();
        rest.push(channels);
        rest.push(device.len() as u8);
        rest.extend_from_slice(device.as_bytes());
        rest.extend_from_slice(path.as_bytes());
        self.send(frame(OP_TAP_OPEN, id, &rest));
        id
    }

    pub fn close_mic_tap(&self, id: u32) {
        self.send(frame(OP_TAP_STOP, id, &[]));
    }

    pub fn create_player(&self, plane: u32, codec: VideoCodec, codec_data: &[u8]) {
        self.send(frame(
            OP_CREATE,
            plane,
            &livi_output_proto::plane_body(codec, codec_data),
        ));
    }

    pub fn play_url(&self, plane: u32, url: &str, audio_device: &str) {
        self.set_sounding(plane, true);
        self.send(frame(
            OP_PLAY_URL,
            plane,
            &livi_output_proto::url_body(url, audio_device),
        ));
    }

    pub fn set_play_rate(&self, plane: u32, rate: f64) {
        self.send(frame(OP_PLAY_RATE, plane, &rate.to_le_bytes()));
    }

    pub fn seek(&self, plane: u32, seconds: f64) {
        self.send(frame(OP_PLAY_SEEK, plane, &seconds.to_le_bytes()));
    }

    pub fn set_play_muted(&self, plane: u32, muted: bool) {
        self.send(frame(OP_PLAY_MUTE, plane, &[u8::from(muted)]));
    }

    pub fn stop(&self, plane: u32) {
        self.set_sounding(plane, false);
        self.send(frame(OP_STOP, plane, &[]));
    }
}

fn log_file(path: &std::path::Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::File::create(path).ok()
}

/// OpenP2000: `LIVI_GST_CODECS`, the decoders as JSON, for example
/// `{"h264":{"hw":true,"sw":true},"h265":{"hw":false,"sw":false}}`, as the P2000 image sets
/// it. Read when `LIVI_CODECS` (the same list in the probe's own line format) is unset; then
/// [`probe_codecs`] answers with it and starts no probe process (a GStreamer start with a
/// full plugin scan, which can take seconds on a slow CPU). Codecs left out count as absent.
/// Anything unreadable falls back to the probe.
pub const CODECS_ENV: &str = "LIVI_GST_CODECS";

fn fixed_codecs(var: Option<&str>) -> Option<livi_output_proto::Probe> {
    let text = var?.trim();
    if text.is_empty() {
        return None;
    }
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(text) else {
        eprintln!("[core] {CODECS_ENV} is not a JSON object, probing instead");
        return None;
    };
    let words: Vec<String> = map
        .iter()
        .map(|(name, kinds)| {
            let has = |kind: &str| kinds[kind].as_bool() == Some(true);
            let kinds = match (has("hw"), has("sw")) {
                (true, true) => "hw+sw",
                (true, false) => "hw",
                (false, true) => "sw",
                (false, false) => "-",
            };
            format!("{name}={kinds}")
        })
        .collect();
    words
        .join(" ")
        .parse()
        .inspect_err(|e| eprintln!("[core] {CODECS_ENV}: {e}, probing instead"))
        .ok()
}

pub fn board_codecs() -> Option<livi_output_proto::Probe> {
    let Ok(line) = std::env::var("LIVI_CODECS") else {
        return fixed_codecs(std::env::var(CODECS_ENV).ok().as_deref());
    };
    line.parse()
        .inspect_err(|e| eprintln!("[core] LIVI_CODECS unreadable: {e}"))
        .ok()
}
pub async fn probe_codecs(launch: &Launch) -> Option<livi_output_proto::Probe> {
    if let Some(codecs) = board_codecs() {
        return Some(codecs);
    }
    let launch = match launch {
        Launch::Process(process) => process,
        Launch::InProcess(host) => {
            let host = host.clone();
            return tokio::task::spawn_blocking(move || host.probe()).await.ok();
        }
    };
    let run = tokio::process::Command::new(&launch.bin)
        .arg("--probe")
        .envs(launch.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match tokio::time::timeout(Duration::from_secs(10), run).await {
        Ok(Ok(out)) => String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .inspect_err(|e| eprintln!("[core] output codec probe unreadable: {e}"))
            .ok(),
        _ => {
            eprintln!("[core] output codec probe failed");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use livi_output_proto::encode_reply;
    use tokio::net::UnixStream;

    use super::*;
    use crate::test_dir::TempDir;

    struct FakeHost {
        stream: UnixStream,
        framer: Framer,
    }

    impl FakeHost {
        async fn connect(host: &Output) -> Self {
            host.start();
            let stream = UnixStream::connect(&host.inner.sock_path).await.unwrap();
            Self {
                stream,
                framer: Framer::new(),
            }
        }

        async fn next(&mut self) -> livi_output_proto::Message {
            let mut buf = [0u8; 4096];
            loop {
                if let Some(m) = self.framer.next_message() {
                    return m.unwrap();
                }
                let n = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut buf))
                    .await
                    .unwrap()
                    .unwrap();
                assert!(n > 0, "core closed the socket");
                self.framer.push(&buf[..n]);
            }
        }

        async fn reply(&mut self, op: u8, id: u32, rest: &[u8]) {
            self.stream
                .write_all(&encode_reply(op, id, rest))
                .await
                .unwrap();
        }
    }

    #[test]
    fn fixed_codecs_take_the_place_of_the_probe() {
        use livi_output_proto::VideoCodec;
        let set = r#"{"h264":{"hw":true,"sw":true},"h265":{"hw":false,"sw":false}}"#;
        let fixed = fixed_codecs(Some(set)).unwrap();
        assert!(fixed.get(VideoCodec::H264).hw && fixed.get(VideoCodec::H264).sw);
        assert!(!fixed.get(VideoCodec::H265).hw && !fixed.get(VideoCodec::H265).sw);
        assert!(!fixed.get(VideoCodec::Vp9).hw);
        assert!(fixed_codecs(None).is_none());
        assert!(fixed_codecs(Some("  ")).is_none());
        assert!(fixed_codecs(Some("h264")).is_none());
        assert!(fixed_codecs(Some("[1]")).is_none());
    }

    fn host(dir: &TempDir) -> Output {
        Output::new(dir.0.join("gst.sock"))
    }

    #[test]
    fn the_answer_trace_has_each_step_after_the_ask() {
        let asked = Instant::now();
        let at = |ms| asked + Duration::from_millis(ms);
        let arrival = crate::waitstat::Arrival {
            read: at(572),
            matched: at(573),
        };
        assert_eq!(
            answer_trace(0x7b00_0001, "28.15", asked, Some(arrival), at(1490)),
            "[core] audio stream 0x7b000001 answer: asked at uptime 28.15; read +572 ms, matched +573 ms, handler resumed +1490 ms"
        );
        assert_eq!(
            answer_trace(2, "1.00", asked, None, at(4000)),
            "[core] audio stream 0x2 answer: asked at uptime 1.00; none, handler resumed +4000 ms"
        );
    }

    #[tokio::test]
    async fn an_audio_answer_carries_when_it_was_read() {
        let dir = TempDir::new();
        let gst = host(&dir);
        let (tx, rx) = oneshot::channel();
        gst.state().audio_waiters.insert(5, tx);
        let read = Instant::now();
        gst.on_reply(REPLY_AUDIO_PORTS, 5, &[1, 0, 2, 0], read);
        let (ports, arrival) = rx.await.unwrap();
        assert_eq!(ports, (1, 2));
        assert_eq!(arrival.read, read);
        assert!(arrival.matched >= read);
        assert!(gst.state().audio_waiters.is_empty());
    }

    #[tokio::test]
    async fn a_keyframe_ask_becomes_an_event() {
        let dir = TempDir::new();
        let gst = host(&dir);
        let mut events = gst.subscribe();
        let read = Instant::now();
        gst.on_reply(REPLY_KEYFRAME_WANTED, 0x7a00_0001, &[], read);
        assert_eq!(
            events.recv().await.unwrap(),
            OutputEvent::KeyframeWanted {
                plane: 0x7a00_0001,
                asked_ms: None,
                read
            }
        );
        // OpenP2000: with the host's clock at the ask
        let body = livi_output_proto::keyframe_wanted_body(22_717);
        gst.on_reply(REPLY_KEYFRAME_WANTED, 0x7a00_0001, &body, read);
        assert_eq!(
            events.recv().await.unwrap(),
            OutputEvent::KeyframeWanted {
                plane: 0x7a00_0001,
                asked_ms: Some(22_717),
                read
            }
        );
    }

    #[test]
    fn host_text_says_how_far_the_start_came() {
        let now = Instant::now();
        assert_eq!(host_text(None, false, now), "not started");
        let at = now.checked_sub(Duration::from_millis(2500)).unwrap();
        assert_eq!(
            host_text(Some(at), false, now),
            "still starting, 2.5 s after its start"
        );
        assert_eq!(host_text(Some(at), true, now), "connected");
    }

    #[tokio::test]
    async fn the_host_state_follows_its_start_connection_and_end() {
        let dir = TempDir::new();
        let gst = host(&dir);
        assert!(gst.host_now(Instant::now()).starts_with("not started"));
        gst.warm_up();
        assert!(gst.host_now(Instant::now()).starts_with("still starting"));
        let fake = FakeHost::connect(&gst).await;
        // the accept task marks it connected
        for _ in 0..100 {
            if gst.state().host_connected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(gst.host_now(Instant::now()), "connected");
        drop(fake);
        let mut st = gst.state();
        gst.reset(&mut st);
        assert!(!st.host_connected);
    }

    #[tokio::test]
    async fn prepare_goes_to_the_host_once_per_start() {
        let dir = TempDir::new();
        let gst = host(&dir);
        gst.prepare();
        gst.prepare();
        let mut fake = FakeHost::connect(&gst).await;
        gst.stop(0x7a00_0001);
        assert_eq!(fake.next().await.op, OP_PREPARE);
        assert_eq!(
            fake.next().await.op,
            OP_STOP,
            "a second prepare is not sent"
        );
        // a restarted host is prepared again
        drop(fake);
        {
            let mut st = gst.state();
            gst.reset(&mut st);
        }
        gst.prepare();
        let mut again = FakeHost::connect(&gst).await;
        assert_eq!(again.next().await.op, OP_PREPARE);
    }

    #[tokio::test]
    async fn warm_up_starts_the_host_before_any_command() {
        let dir = TempDir::new();
        let gst = host(&dir);
        assert!(!gst.state().running);
        gst.warm_up();
        assert!(gst.state().running);
        assert!(dir.0.join("gst.sock").exists());
        let mut fake = FakeHost::connect(&gst).await;
        gst.stop(0x7a00_0001);
        assert_eq!(fake.next().await.op, OP_STOP);
    }

    #[tokio::test]
    async fn commands_wait_for_the_host_then_arrive_in_order() {
        let dir = TempDir::new();
        let gst = host(&dir);
        gst.set_visualizer_tap(true);
        gst.stop(0x7a00_0001);
        let mut fake = FakeHost::connect(&gst).await;
        let first = fake.next().await;
        assert_eq!(
            (first.op, first.rest.as_slice()),
            (OP_VISUALIZER, &[1u8][..])
        );
        assert_eq!(fake.next().await.op, OP_STOP);
        gst.create_player(0x7a00_0001, VideoCodec::H265, &[9, 9]);
        let create = fake.next().await;
        assert_eq!((create.op, create.id), (OP_CREATE, 0x7a00_0001));
        assert_eq!(create.rest, [&[4u8][..], b"h265", &[9, 9]].concat());
    }

    #[tokio::test]
    async fn the_tap_follows_the_host_through_a_restart_and_brings_the_bands() {
        let dir = TempDir::new();
        let gst = host(&dir);
        let mut events = gst.subscribe();
        gst.set_visualizer_tap(true);
        let mut first = FakeHost::connect(&gst).await;
        assert_eq!(first.next().await.rest, [1]);
        let bands: Vec<u8> = [0.25f32, 1.0]
            .iter()
            .flat_map(|b| b.to_le_bytes())
            .collect();
        first.reply(REPLY_VISUALIZER, 0, &bands).await;
        assert_eq!(
            events.recv().await.unwrap(),
            OutputEvent::Spectrum {
                bands: vec![0.25, 1.0]
            }
        );
        let status = livi_output_proto::UrlStatus {
            position: Some(2.0),
            ..Default::default()
        };
        first
            .reply(
                REPLY_URL_STATUS,
                0x7a00_0002,
                &livi_output_proto::url_status_body(&status),
            )
            .await;
        first.reply(REPLY_URL_STATUS, 0x7a00_0002, &[1]).await;
        assert_eq!(
            events.recv().await.unwrap(),
            OutputEvent::UrlStatus {
                plane: 0x7a00_0002,
                status
            }
        );
        drop(first);

        let mut again = FakeHost::connect(&gst).await;
        assert_eq!(
            (again.next().await.op, gst.state().tap),
            (OP_VISUALIZER, true)
        );
        gst.set_visualizer_tap(false);
        assert_eq!(again.next().await.rest, [0]);
    }

    #[tokio::test]
    async fn a_new_output_reaches_a_running_host_and_starts_none() {
        let dir = TempDir::new();
        let gst = host(&dir);
        gst.set_audio_output("headphones");
        assert!(!gst.state().running);
        let mut fake = FakeHost::connect(&gst).await;
        gst.set_audio_output("headphones");
        let output = fake.next().await;
        assert_eq!(
            (output.op, output.rest.as_slice()),
            (OP_AUDIO_OUTPUT, &b"headphones"[..])
        );
    }

    #[tokio::test]
    async fn a_tap_switched_off_before_any_host_sends_nothing() {
        let dir = TempDir::new();
        let gst = host(&dir);
        gst.set_visualizer_tap(false);
        gst.stop(0x7a00_0001);
        let mut fake = FakeHost::connect(&gst).await;
        assert_eq!(fake.next().await.op, OP_STOP);
    }

    #[tokio::test]
    async fn a_feed_route_names_its_target_and_closes_again() {
        let dir = TempDir::new();
        let gst = host(&dir);
        let mut fake = FakeHost::connect(&gst).await;
        let video = gst.open_feed_route(FeedTarget::Plane(0x7a00_0001), true);
        let audio = gst.open_feed_route(FeedTarget::Audio(0x7b00_0009), false);
        assert_ne!(video, audio);
        let first = fake.next().await;
        assert_eq!((first.op, first.id), (OP_FEED_ROUTE, video));
        assert_eq!(first.rest, [0, 1, 0, 0, 0x7a, 1]);
        let second = fake.next().await;
        assert_eq!(
            (second.id, second.rest.as_slice()),
            (audio, &[1, 9, 0, 0, 0x7b, 0][..])
        );
        gst.close_feed_route(video);
        let close = fake.next().await;
        assert_eq!((close.op, close.id), (OP_FEED_CLOSE, video));
    }

    #[tokio::test]
    async fn a_screen_receiver_gets_its_port() {
        let dir = TempDir::new();
        let gst = host(&dir);
        let mut fake = FakeHost::connect(&gst).await;
        let open = tokio::spawn({
            let gst = gst.clone();
            async move { gst.open_video_receiver(0x7a00_0001, &[7; 32], false).await }
        });
        let listen = fake.next().await;
        assert_eq!(listen.op, OP_LISTEN);
        assert_eq!(&listen.rest[..5], &[1, 0, 0, 0x7a, 0]);
        assert_eq!(&listen.rest[5..], &[7; 32]);
        fake.reply(REPLY_PORT, listen.id, &7100u16.to_le_bytes())
            .await;
        assert_eq!(open.await.unwrap(), (7100, listen.id));
    }

    #[tokio::test]
    async fn audio_ports_and_events_come_back() {
        let dir = TempDir::new();
        let gst = host(&dir);
        let mut events = gst.subscribe();
        let mut fake = FakeHost::connect(&gst).await;
        let opts = AudioOpts {
            codec: AudioCodec::Opus,
            payload_type: 100,
            clock_rate: 48000,
            channels: 1,
            latency_ms: 1000,
            realtime: Some(true),
            fed: false,
            paced: false,
            device: "sink".into(),
            resend_port: 0,
        };
        let open = tokio::spawn({
            let gst = gst.clone();
            async move { gst.open_audio(&[1; 32], &opts).await }
        });
        let req = fake.next().await;
        assert_eq!(
            &req.rest[..14],
            &[1, 100, 0x80, 0xbb, 0, 0, 1, 0xe8, 3, 0, 0, 5, 0, 0]
        );
        assert_eq!(&req.rest[46..], b"sink");
        fake.reply(REPLY_AUDIO_PORTS, req.id, &[0x10, 0x27, 0x11, 0x27])
            .await;
        assert_eq!(open.await.unwrap(), (req.id, 10000, 10001));

        fake.reply(REPLY_CONFIG, 0x7a00_0001, &[1, 0xaa, 0xbb])
            .await;
        fake.reply(REPLY_AUDIO_STARTED, req.id, &5u32.to_le_bytes())
            .await;
        fake.reply(REPLY_AUDIO_DELAY, req.id, &120u32.to_le_bytes())
            .await;
        assert_eq!(
            events.recv().await.unwrap(),
            OutputEvent::Config {
                plane: 0x7a00_0001,
                codec: VideoCodec::H265,
                atom: vec![0xaa, 0xbb]
            }
        );
        assert_eq!(
            events.recv().await.unwrap(),
            OutputEvent::AudioStarted {
                stream: req.id,
                first_sample: 5
            }
        );
        assert_eq!(
            events.recv().await.unwrap(),
            OutputEvent::AudioDelay {
                stream: req.id,
                ms: 120
            }
        );
    }

    #[tokio::test]
    async fn an_unanswered_request_times_out_with_zeros() {
        let dir = TempDir::new();
        let gst = host(&dir);
        tokio::time::pause();
        let open = tokio::spawn({
            let gst = gst.clone();
            async move { gst.open_video_receiver(1, &[0; 32], true).await }
        });
        tokio::time::advance(ANSWER_TIMEOUT + Duration::from_millis(10)).await;
        assert_eq!(open.await.unwrap().0, 0);
        assert!(gst.state().port_waiters.is_empty());
    }

    #[tokio::test]
    async fn the_feed_is_opened_once() {
        let dir = TempDir::new();
        let gst = host(&dir);
        let mut fake = FakeHost::connect(&gst).await;
        let open = tokio::spawn({
            let gst = gst.clone();
            async move { gst.open_feed().await }
        });
        let req = fake.next().await;
        assert_eq!(req.op, OP_FEED_OPEN);
        fake.reply(REPLY_FEED, 0, &req.rest).await;
        let path = open.await.unwrap();
        assert!(path.ends_with("gst.sock.feed"));
        assert_eq!(gst.open_feed().await, path);
    }

    #[tokio::test]
    async fn a_missing_binary_makes_the_host_unavailable() {
        let dir = TempDir::new();
        let gst = host(&dir);
        gst.set_launch(Launch::Process(Process {
            bin: dir.0.join("no-such-host"),
            env: Vec::new(),
            log: dir.0.join("log/output.log"),
            crash: dir.0.join("crash.log"),
        }));
        assert_eq!(gst.open_feed().await, "");
        assert!(gst.state().unavailable);
    }

    struct EchoFeed;

    impl InProcessOutput for EchoFeed {
        fn serve(&self, sock: &Path) {
            use std::io::{Read, Write};
            let mut stream = std::os::unix::net::UnixStream::connect(sock).unwrap();
            let mut framer = Framer::new();
            let mut buf = [0u8; 4096];
            let req = loop {
                if let Some(m) = framer.next_message() {
                    break m.unwrap();
                }
                let n = stream.read(&mut buf).unwrap();
                framer.push(&buf[..n]);
            };
            stream
                .write_all(&encode_reply(REPLY_FEED, 0, &req.rest))
                .unwrap();
            while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
        }

        fn probe(&self) -> livi_output_proto::Probe {
            "h264=hw".parse().unwrap()
        }
    }

    #[tokio::test]
    async fn an_in_process_host_is_served_over_the_same_socket() {
        let dir = TempDir::new();
        let gst = host(&dir);
        gst.set_launch(Launch::InProcess(Arc::new(EchoFeed)));
        assert!(gst.open_feed().await.ends_with("gst.sock.feed"));
    }

    #[tokio::test]
    async fn a_held_host_starts_only_once_its_launch_arrives() {
        let dir = TempDir::new();
        let gst = host(&dir);
        gst.hold_launch();
        let feed = tokio::spawn({
            let gst = gst.clone();
            async move { gst.open_feed().await }
        });
        tokio::task::yield_now().await;
        assert!(!gst.state().running);
        assert!(!gst.inner.sock_path.exists());
        gst.set_launch(Launch::InProcess(Arc::new(EchoFeed)));
        assert!(feed.await.unwrap().ends_with("gst.sock.feed"));
    }

    #[tokio::test]
    async fn an_in_process_host_answers_the_probe_itself() {
        let probe = probe_codecs(&Launch::InProcess(Arc::new(EchoFeed))).await;
        assert_eq!(probe, Some("h264=hw".parse().unwrap()));
    }
}
