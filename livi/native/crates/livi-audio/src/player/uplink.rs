// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use gstreamer as gst;
use gstreamer_app as gst_app;

use crate::uplink::{
    Counters, Gaps, LateGate, RTP_HEADER_LEN, UplinkCodec, Verdict, seal_packet, skip_frames,
    to_wire_pcm,
};
use gst::prelude::*;
use livi_crypto::ChaCha;
use std::net::{IpAddr, SocketAddr, SocketAddrV6};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub struct UplinkConfig {
    pub codec: UplinkCodec,
    pub payload_type: u8,
    pub sample_rate: u32,
    pub channels: u8,
    pub bitrate: u32,
    pub frame_ms: u32,
    pub key: [u8; 32],
    pub device: Option<String>,
    pub phone: String,
    pub port: u16,
    pub label: String,
}

impl UplinkConfig {
    pub fn samples_per_packet(&self) -> u32 {
        (self.sample_rate * self.frame_ms).div_ceil(1000)
    }
}

fn phone_target(phone: &str, port: u16) -> Option<SocketAddr> {
    let (host, interface) = match phone.split_once('%') {
        Some((host, interface)) => (host, interface.parse().ok()?),
        None => (phone, 0),
    };
    match host.parse().ok()? {
        IpAddr::V4(ip) => Some(SocketAddr::from((ip, port))),
        IpAddr::V6(ip) => Some(SocketAddr::V6(SocketAddrV6::new(ip, port, 0, interface))),
    }
}

pub(crate) const SOURCE_NAME: &str = "audio-source";

pub(crate) fn source_device_property() -> &'static str {
    if cfg!(target_vendor = "apple") {
        "unique-id"
    } else {
        "device"
    }
}

/// Extra `opusenc` properties from `LIVI_UPLINK_OPUS_ARGS`, e.g. "complexity=3"
/// for slow single-core hosts (the encoder defaults to complexity 10).
fn opus_encoder_args() -> String {
    let extra = std::env::var("LIVI_UPLINK_OPUS_ARGS").unwrap_or_default();
    let extra = extra.trim();
    if extra.is_empty() || extra.contains('!') {
        String::new()
    } else {
        format!(" {extra}")
    }
}

/// The microphone front end between the source and the converter, from
/// `LIVI_UPLINK_MIC_CHANNEL` and `LIVI_UPLINK_MIC_GAIN` (both unset: nothing
/// is added, as before). A capture device that carries the microphone on one
/// channel of a stereo pair (the P2000's `ark_adc`: left only, right silent)
/// is halved by the plain stereo-to-mono average; `left` or `right` takes
/// that channel alone at full level. `GAIN` is a linear factor for the
/// `volume` element (0.1 to 16).
fn mic_front(channels: u8, channel: Option<&str>, gain: Option<&str>) -> String {
    let mut front = String::new();
    if channels == 1 {
        let pick = match channel.map(str::trim) {
            Some("left") => Some("1.0, 0.0"),
            Some("right") => Some("0.0, 1.0"),
            _ => None,
        };
        if let Some(row) = pick {
            front.push_str(&format!(
                "audio/x-raw,channels=2 ! audioconvert mix-matrix=\"<<(float){}>>\" ! ",
                row.replace(", ", ", (float)")
            ));
        }
    }
    if let Some(g) = gain
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|g| (0.1..=16.0).contains(g))
    {
        front.push_str(&format!("volume volume={g} ! "));
    }
    front
}

fn mic_front_from_env(channels: u8) -> String {
    mic_front(
        channels,
        std::env::var("LIVI_UPLINK_MIC_CHANNEL").ok().as_deref(),
        std::env::var("LIVI_UPLINK_MIC_GAIN").ok().as_deref(),
    )
}

const fn source_element() -> &'static str {
    if cfg!(target_vendor = "apple") {
        "osxaudiosrc"
    } else if cfg!(target_os = "android") {
        "aaudiosrc"
    } else if cfg!(livi_os) {
        "alsasrc"
    } else {
        "pulsesrc"
    }
}

pub fn pipeline_desc(cfg: &UplinkConfig) -> String {
    let source = format!("{} name={SOURCE_NAME}", source_element());

    let rate = cfg.sample_rate;
    let channels = cfg.channels;
    match cfg.codec {
        UplinkCodec::Opus => format!(
            "{source} ! {front}audioconvert ! {resample} ! \
             audio/x-raw,rate={rate},channels={channels} ! \
             opusenc bitrate={bitrate} frame-size={frame}{extra} ! rtpopuspay ! \
             appsink name=out sync=false",
            bitrate = cfg.bitrate,
            frame = cfg.frame_ms,
            extra = opus_encoder_args(),
            front = mic_front_from_env(channels),
            resample = super::resampler_from_env(),
        ),
        UplinkCodec::Pcm => format!(
            "{source} ! {front}audioconvert ! {resample} ! \
             audio/x-raw,format=S16LE,layout=interleaved,rate={rate},channels={channels} ! \
             appsink name=out sync=false",
            front = mic_front_from_env(channels),
            resample = super::resampler_from_env(),
        ),
    }
}

/// Upper bound of the microphone audio the uplink may send late, from
/// `LIVI_UPLINK_MAX_DELAY_MS` (unset: no bound, as before). After the capture
/// chain has stalled (a busy CPU at call start), what the audio server kept
/// for it arrives in one burst, and the audio it let go leaves the sample
/// count behind the clock for the rest of the call. Sent unchanged, the RTP
/// timestamps then run that far behind real time and a phone that plays by
/// them hears the driver that much late. With a bound (`LateGate`): audio
/// older than `ms` is not sent, time the capture lost moves the RTP
/// timestamps and sequence numbers on by as much (the phone conceals the gap
/// as packet loss), and so does a gap in the capture's own timestamps.
fn uplink_max_delay(wanted: Option<&str>) -> Option<Duration> {
    wanted
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
}

/// `SCHED_FIFO` priority for the uplink's streaming threads (capture reader,
/// converter and encoder), from `LIVI_UPLINK_THREAD_PRIO` (1 to 99; unset:
/// the process's policy, as before). Keep it at or below the low-latency
/// outputs' `LIVI_AUDIO_REALTIME_THREAD_PRIO` and under the audio server.
fn uplink_thread_prio(wanted: Option<&str>) -> Option<i32> {
    wanted
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|p| (1..=99).contains(p))
}

/// How long lateness above the bound must last before it counts as time
/// the capture lost rather than a backlog still draining (a backlog drains
/// at the speed of the CPU, in tens of milliseconds).
const LOST_TIME_SETTLE: Duration = Duration::from_millis(200);

fn raise_threads(pipeline: &gst::Pipeline, label: &str, prio: Option<i32>) {
    let (Some(prio), Some(bus)) = (prio, pipeline.bus()) else {
        return;
    };
    let label = label.to_owned();
    let refused = AtomicBool::new(false);
    bus.set_sync_handler(move |_, msg| {
        let gst::MessageView::StreamStatus(status) = msg.view() else {
            return gst::BusSyncReply::Pass;
        };
        // Posted synchronously from the streaming thread, which goes back to a
        // pool shared with the music and video pipelines when it leaves.
        match status.get().0 {
            gst::StreamStatusType::Enter => {
                if !crate::realtime::enter(|| super::raise_current_thread(prio))
                    && !refused.swap(true, Ordering::Relaxed)
                {
                    eprintln!("[cp_mic:{label}] SCHED_FIFO {prio} refused, normal priority");
                }
            }
            gst::StreamStatusType::Leave => crate::realtime::leave(),
            _ => {}
        }
        gst::BusSyncReply::Drop
    });
}

pub struct Uplink {
    pipeline: gst::Pipeline,
    label: String,
    stale: std::sync::Arc<AtomicU64>,
}

impl Uplink {
    pub fn new(cfg: UplinkConfig) -> Option<Self> {
        super::ensure_init();

        let desc = pipeline_desc(&cfg);
        let pipeline = match gst::parse::launch(&desc) {
            Ok(p) => p.downcast::<gst::Pipeline>().ok()?,
            Err(e) => {
                eprintln!("[cp_mic:{}] pipeline failed: {e}", cfg.label);
                return None;
            }
        };

        if let Some(device) = &cfg.device {
            let source = pipeline.by_name(SOURCE_NAME)?;
            source.set_property(source_device_property(), device.as_str());
        }

        let sink = pipeline
            .by_name("out")?
            .downcast::<gst_app::AppSink>()
            .ok()?;
        let Some(target) = phone_target(&cfg.phone, cfg.port) else {
            eprintln!(
                "[cp_mic:{}] no address to reach the phone: {}",
                cfg.label, cfg.phone
            );
            return None;
        };
        let socket = livi_netstack::SyncDatagram::bind_any(0).ok()?;
        raise_threads(
            &pipeline,
            &cfg.label,
            uplink_thread_prio(std::env::var("LIVI_UPLINK_THREAD_PRIO").ok().as_deref()),
        );
        let bound = uplink_max_delay(std::env::var("LIVI_UPLINK_MAX_DELAY_MS").ok().as_deref());
        let stale = std::sync::Arc::new(AtomicU64::new(0));
        let dropped = stale.clone();
        let weak = pipeline.downgrade();
        let uplink_label = cfg.label.clone();
        let late_label = cfg.label.clone();
        let label = cfg.label.clone();
        let send_failed = AtomicBool::new(false);
        let send = move |pkt: &[u8]| {
            if let Err(e) = socket.send_to(pkt, &target)
                && !send_failed.swap(true, Ordering::Relaxed)
            {
                eprintln!("[cp_mic:{label}] cannot send to {target}: {e}");
            }
        };
        let samples = cfg.samples_per_packet();
        let frame_bytes = (samples * u32::from(cfg.channels) * 2) as usize;
        let frame_ns = u64::from(samples) * 1_000_000_000 / u64::from(cfg.sample_rate.max(1));
        let gate = bound.map(|b| {
            LateGate::new(
                b.as_nanos() as u64,
                LOST_TIME_SETTLE.as_nanos() as u64,
                frame_ns,
            )
        });
        let state = Mutex::new((Counters::default(), Vec::<u8>::new(), Gaps::default(), gate));
        let key = ChaCha::new(&cfg.key);

        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let Ok(sample) = sink.pull_sample() else {
                        return Err(gst::FlowError::Eos);
                    };
                    let Some(buffer) = sample.buffer() else {
                        return Ok(gst::FlowSuccess::Ok);
                    };
                    let Ok(map) = buffer.map_readable() else {
                        return Ok(gst::FlowSuccess::Ok);
                    };
                    let Ok(mut guard) = state.lock() else {
                        return Ok(gst::FlowSuccess::Ok);
                    };
                    let (counters, pending, gaps, gate) = &mut *guard;
                    if let Some(gate) = gate.as_mut()
                        && let Some(pts) = buffer.pts()
                    {
                        let pts = pts.nseconds();
                        let end = pts + buffer.duration().map_or(frame_ns, |d| d.nseconds());
                        let mut missing = 0;
                        let now = weak.upgrade().and_then(|p| p.current_running_time());
                        if let Some(now) = now {
                            match gate.judge(now.nseconds(), end) {
                                Verdict::Send => {}
                                Verdict::Drop => {
                                    let ms = (end - pts) / 1_000_000;
                                    if dropped.fetch_add(ms, Ordering::Relaxed) == 0 {
                                        eprintln!(
                                            "[cp_mic:{late_label}] microphone audio {} ms late, dropped instead of sent (bound {} ms)",
                                            (now.nseconds().saturating_sub(end)) / 1_000_000,
                                            bound.map_or(0, |b| b.as_millis())
                                        );
                                    }
                                    return Ok(gst::FlowSuccess::Ok);
                                }
                                Verdict::Resync(frames) => {
                                    eprintln!(
                                        "[cp_mic:{late_label}] the capture lost {} ms; RTP time moved on by as much",
                                        u64::from(frames) * frame_ns / 1_000_000
                                    );
                                    missing += frames;
                                }
                            }
                        }
                        // a gap in the capture's timestamps, the dropped packets included
                        missing += gaps.missing(pts, end, frame_ns);
                        if missing > 0 {
                            // a partial PCM frame before the gap is not sent
                            pending.clear();
                            skip_frames(counters, missing, samples);
                        }
                    }

                    match cfg.codec {
                        UplinkCodec::Opus => {
                            let frame = map.get(RTP_HEADER_LEN..).unwrap_or(&map);
                            send(&seal_packet(
                                &key,
                                cfg.payload_type,
                                counters,
                                frame,
                                samples,
                            ));
                        }
                        UplinkCodec::Pcm => {
                            pending.extend_from_slice(&map);
                            while pending.len() >= frame_bytes {
                                let frame: Vec<u8> = pending.drain(..frame_bytes).collect();
                                send(&seal_packet(
                                    &key,
                                    cfg.payload_type,
                                    counters,
                                    &to_wire_pcm(&frame),
                                    samples,
                                ));
                            }
                        }
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );

        Some(Self {
            pipeline,
            label: uplink_label,
            stale,
        })
    }

    pub fn start(&self) {
        let _ = self.pipeline.set_state(gst::State::Playing);
    }
}

impl Drop for Uplink {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
        let stale = self.stale.load(Ordering::Relaxed);
        if stale > 0 {
            eprintln!(
                "[cp_mic:{}] {stale} ms of late microphone audio dropped",
                self.label
            );
        }
    }
}

/// Builds the microphone uplink's capture and encoder once and runs it for
/// `run`, then tears it down, so that the first Siri request or call of a
/// session finds the capture device open, the encoder's code loaded and the
/// audio server's capture path set up. Nothing is sent anywhere. Blocks for
/// about `run`; call it from a thread of its own.
pub fn prewarm(sample_rate: u32, device: Option<&str>, run: Duration) {
    super::ensure_init();
    let channels = 1;
    let desc = format!(
        "{} name={SOURCE_NAME} ! {front}audioconvert ! {resample} ! \
         audio/x-raw,rate={sample_rate},channels={channels} ! \
         opusenc bitrate=48000 frame-size=20{extra} ! fakesink sync=false",
        source_element(),
        front = mic_front_from_env(channels),
        resample = super::resampler_from_env(),
        extra = opus_encoder_args(),
    );
    let Ok(pipeline) = gst::parse::launch(&desc).map(|p| p.downcast::<gst::Pipeline>()) else {
        eprintln!("[cp_mic:prewarm] pipeline failed");
        return;
    };
    let Ok(pipeline) = pipeline else {
        return;
    };
    if let Some(source) = pipeline.by_name(SOURCE_NAME) {
        if let Some(device) = device {
            source.set_property(source_device_property(), device);
        }
        // Periods of 40 ms, not a call's 10 ms, so that this run does not
        // shrink the audio server's period under the music playing now.
        if source.has_property("latency-time") {
            source.set_property("latency-time", 40_000i64);
        }
    }
    let started = std::time::Instant::now();
    let _ = pipeline.set_state(gst::State::Playing);
    std::thread::sleep(run);
    let _ = pipeline.set_state(gst::State::Null);
    eprintln!(
        "[cp_mic:prewarm] microphone path built and run once ({} ms)",
        started.elapsed().as_millis()
    );
}

/// `LIVI_UPLINK_PREWARM`: unset or "0" off; "1" warms the default capture
/// device; any other value names the device.
pub fn prewarm_device(wanted: Option<&str>) -> Option<Option<String>> {
    match wanted.map(str::trim) {
        None | Some("" | "0") => None,
        Some("1") => Some(None),
        Some(device) => Some(Some(device.to_owned())),
    }
}

pub fn capture_desc(sample_rate: u32, channels: u8) -> String {
    let source = format!("{} name={SOURCE_NAME}", source_element());
    format!(
        "{source} ! {front}audioconvert ! {resample} ! \
         audio/x-raw,format=S16LE,layout=interleaved,rate={sample_rate},channels={channels} ! \
         appsink name=out sync=false",
        front = mic_front_from_env(channels),
        resample = super::resampler_from_env(),
    )
}

pub struct PcmCapture {
    pipeline: gst::Pipeline,
}

impl PcmCapture {
    pub fn new(
        sample_rate: u32,
        channels: u8,
        device: Option<&str>,
        label: &str,
        mut on_pcm: impl FnMut(&[u8]) + Send + 'static,
    ) -> Option<Self> {
        super::ensure_init();
        let desc = capture_desc(sample_rate, channels);
        let pipeline = match gst::parse::launch(&desc) {
            Ok(p) => p.downcast::<gst::Pipeline>().ok()?,
            Err(e) => {
                eprintln!("[mic:{label}] pipeline failed: {e}");
                return None;
            }
        };
        if let Some(device) = device {
            let source = pipeline.by_name(SOURCE_NAME)?;
            source.set_property(source_device_property(), device);
        }
        let sink = pipeline
            .by_name("out")?
            .downcast::<gst_app::AppSink>()
            .ok()?;
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let Ok(sample) = sink.pull_sample() else {
                        return Err(gst::FlowError::Eos);
                    };
                    if let Some(buffer) = sample.buffer()
                        && let Ok(map) = buffer.map_readable()
                    {
                        on_pcm(&map);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        Some(Self { pipeline })
    }

    pub fn start(&self) {
        let _ = self.pipeline.set_state(gst::State::Playing);
    }

    pub fn stop(&self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

impl Drop for PcmCapture {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

pub struct SocketTap {
    capture: PcmCapture,
    sock: std::os::unix::net::UnixStream,
}

impl SocketTap {
    pub fn stop(&self) {
        self.hang_up();
        self.capture.stop()
    }

    fn hang_up(&self) {
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
    }

    pub fn open(
        path: &str,
        sample_rate: u32,
        channels: u8,
        device: Option<&str>,
        label: &str,
    ) -> Option<Self> {
        let mut sock = match std::os::unix::net::UnixStream::connect(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[mic:{label}] cannot reach {path}: {e}");
                return None;
            }
        };
        let closer = match sock.try_clone() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[mic:{label}] socket clone: {e}");
                return None;
            }
        };
        let tag = label.to_owned();
        let mut broken = false;
        let capture = PcmCapture::new(sample_rate, channels, device, label, move |pcm| {
            if broken {
                return;
            }
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            let record =
                livi_output_proto::feed::encode(livi_output_proto::feed::KIND_MIC, 0, ts, pcm);
            if std::io::Write::write_all(&mut sock, &record).is_err() {
                eprintln!("[mic:{tag}] the listener is gone");
                broken = true;
            }
        })?;
        capture.start();
        Some(Self {
            capture,
            sock: closer,
        })
    }
}

impl Drop for SocketTap {
    fn drop(&mut self) {
        self.hang_up();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uplink::UplinkCodec;

    const NASTY: &str = "AppleUSBAudioEngine:Unknown Manufacturer:USB PnP Audio Device:131200:1";

    fn cfg(codec: UplinkCodec, device: Option<String>) -> UplinkConfig {
        UplinkConfig {
            codec,
            payload_type: 0,
            sample_rate: 48_000,
            channels: 1,
            bitrate: 0,
            frame_ms: 20,
            key: [0; 32],
            device,
            phone: "127.0.0.1".into(),
            port: 0,
            label: "test".into(),
        }
    }

    fn desc_carries_no_device(desc: &str) {
        assert!(
            desc.contains(&format!("name={SOURCE_NAME}")),
            "desc = {desc}"
        );
        assert!(!desc.contains("unique-id="), "desc = {desc}");
        assert!(!desc.contains(" device="), "desc = {desc}");
        assert!(
            !desc.contains(NASTY),
            "device string leaked into desc: {desc}"
        );
    }

    #[test]
    fn pipeline_desc_never_carries_the_device_string() {
        desc_carries_no_device(&pipeline_desc(&cfg(UplinkCodec::Pcm, Some(NASTY.into()))));
        desc_carries_no_device(&pipeline_desc(&cfg(UplinkCodec::Opus, Some(NASTY.into()))));
    }

    #[test]
    fn capture_desc_never_carries_the_device_string() {
        desc_carries_no_device(&capture_desc(48_000, 1));
    }

    #[test]
    fn the_microphone_front_end_is_off_unless_asked_for() {
        assert_eq!(mic_front(1, None, None), "");
        assert_eq!(mic_front(1, Some("both"), Some("x")), "");
        assert!(!mic_front(1, None, Some("0.01")).contains("volume"));
        assert!(!mic_front(1, None, Some("99")).contains("volume"));
    }

    #[test]
    fn the_left_channel_alone_and_a_gain() {
        let front = mic_front(1, Some("left"), Some("2.0"));
        assert!(
            front.starts_with("audio/x-raw,channels=2 ! audioconvert mix-matrix="),
            "{front}"
        );
        assert!(front.contains("<<(float)1.0, (float)0.0>>"), "{front}");
        assert!(front.ends_with("volume volume=2 ! "), "{front}");
        assert!(mic_front(1, Some("right"), None).contains("<<(float)0.0, (float)1.0>>"));
        // a stereo uplink keeps both channels
        assert_eq!(mic_front(2, Some("left"), None), "");
    }

    #[test]
    fn late_microphone_audio_is_bounded_only_when_asked() {
        assert_eq!(uplink_max_delay(None), None);
        assert_eq!(uplink_max_delay(Some("0")), None);
        assert_eq!(uplink_max_delay(Some("x")), None);
        assert_eq!(
            uplink_max_delay(Some(" 150 ")),
            Some(Duration::from_millis(150))
        );
        assert_eq!(uplink_thread_prio(None), None);
        assert_eq!(uplink_thread_prio(Some(" 5 ")), Some(5));
        assert_eq!(uplink_thread_prio(Some("0")), None);
        assert_eq!(uplink_thread_prio(Some("100")), None);

        assert_eq!(prewarm_device(None), None);
        assert_eq!(prewarm_device(Some("0")), None);
        assert_eq!(prewarm_device(Some(" 1 ")), Some(None));
        assert_eq!(
            prewarm_device(Some("ark_adc")),
            Some(Some("ark_adc".into()))
        );
    }

    #[test]
    fn the_phone_is_reached_on_its_interface() {
        let link_local = phone_target("fe80::fe:6721:d43e:f866%41", 56505).unwrap();
        assert_eq!(
            link_local,
            "[fe80::fe:6721:d43e:f866%41]:56505".parse().unwrap()
        );
        assert_eq!(phone_target("10.0.0.3", 1), "10.0.0.3:1".parse().ok());
        assert_eq!(phone_target("fe80::2%wlan0", 1), None);
        assert_eq!(phone_target("phone", 1), None);
    }
}
