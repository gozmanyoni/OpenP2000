// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! One CarPlay audio stream from its RTP packets to the sink.

mod fade;
pub mod uplink;

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_audio as gst_audio;
use livi_output_proto::audio::{PIPEWIRE_SINK, sink_for};

use crate::stream::{
    Codec, OPUS_RTP_CLOCK_RATE, RTP_HEADER_LEN, aac_raw_caps, alac_caps, opus_timestamp_scale,
    reframe_aac, rtp_caps, scale_rtp_timestamp,
};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

pub struct Config {
    pub codec: Codec,
    pub payload_type: u8,
    pub clock_rate: u32,
    pub channels: u8,
    pub latency_ms: u32,
    pub realtime: bool,
    pub paced: bool,
    pub device: Option<String>,
    pub label: String,
    pub codec_data: Vec<u8>,
}

/// The AAC decoder of the platform: `faad` on Linux (and for DAB units
/// everywhere), FFmpeg's elsewhere.
const fn default_aac_decoder(codec: Codec) -> &'static str {
    if cfg!(target_os = "linux") || matches!(codec, Codec::AacRaw) {
        "faad"
    } else {
        "avdec_aac"
    }
}

/// `LIVI_AUDIO_AAC_DECODER` names another AAC decoder element, e.g.
/// "avdec_aac" where gst-libav is installed: FFmpeg's decoder has NEON code,
/// libfaad is plain C. A name that is not an installed element is ignored.
fn aac_decoder(wanted: Option<&str>, installed: impl Fn(&str) -> bool) -> Option<String> {
    let name = wanted?.trim();
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain && installed(name) {
        return Some(name.to_owned());
    }
    eprintln!("[cp_audio] LIVI_AUDIO_AAC_DECODER={name}: no such element, keeping the default");
    None
}

fn aac_decoder_from_env() -> Option<String> {
    let wanted = std::env::var("LIVI_AUDIO_AAC_DECODER").ok();
    aac_decoder(wanted.as_deref(), |name| {
        ensure_init();
        gst::ElementFactory::find(name).is_some()
    })
}

fn decoder_chain(codec: Codec, aac: Option<&str>) -> Option<String> {
    let aac = aac.unwrap_or(default_aac_decoder(codec));
    match codec {
        Codec::Pcm | Codec::PcmLe | Codec::Pcm24 => None,
        Codec::Opus => Some("rtpjitterbuffer latency={latency} ! rtpopusdepay ! opusdec".into()),
        Codec::AacRaw => Some(format!("aacparse ! {aac}")),
        Codec::Alac | Codec::Alac24 => Some("avdec_alac".into()),
        Codec::AacEld => Some(
            "rtpjitterbuffer latency={latency} ! rtpmp4gdepay ! \
             audio/mpeg,rate={rate},channels=2 ! avdec_aac"
                .into(),
        ),
        Codec::AacLc => Some(format!(
            "rtpjitterbuffer latency={{latency}} ! rtpmp4gdepay ! aacparse ! {aac}"
        )),
    }
}

const JITTER_MIN_MS: u32 = 100;
const RESERVE_MS: usize = 80;
const DRAINED: Duration = Duration::from_millis(200);

fn reserve(cfg: &Config) -> Vec<u8> {
    if cfg.codec != Codec::PcmLe || cfg.realtime || cfg.paced {
        return Vec::new();
    }
    let frames = cfg.clock_rate as usize * RESERVE_MS / 1000;
    vec![0; frames * cfg.channels as usize * 2]
}

fn jitter_ms(latency_ms: u32) -> u32 {
    latency_ms.max(JITTER_MIN_MS)
}

/// OpenP2000: a low-latency 16-bit PCM stream goes through the RTP jitter buffer
/// (`rtpL16depay`) like Opus instead of straight to the converter. CarPlay over
/// the cable sends Siri, calls and prompts as PCM with `audioLatencyMs` 32; its
/// packets come through the USB network in bursts, and stamped on arrival with no
/// buffer the output ran dry and a Siri answer was cut or silent (car, wired,
/// 2026-12-16). `LIVI_AUDIO_PCM_JITTER=0` keeps the earlier direct path.
fn pcm_through_jitter(cfg: &Config) -> bool {
    pcm_jitter_with(cfg, std::env::var("LIVI_AUDIO_PCM_JITTER").ok().as_deref())
}

fn pcm_jitter_with(cfg: &Config, wanted: Option<&str>) -> bool {
    cfg.realtime && cfg.codec == Codec::Pcm && wanted.is_none_or(|v| v.trim() != "0")
}

/// RTP caps of 16-bit big-endian PCM (RFC 3551 L16) for `rtpL16depay`.
fn l16_rtp_caps(payload_type: u8, clock_rate: u32, channels: u8) -> String {
    format!(
        "application/x-rtp,media=(string)audio,clock-rate=(int){clock_rate},\
         encoding-name=(string)L16,encoding-params=(string){channels},\
         channels=(int){channels},payload=(int){payload_type}"
    )
}

fn target_ms(cfg: &Config) -> Option<u32> {
    if cfg.realtime || cfg.paced {
        return Some(cfg.latency_ms);
    }
    decoder_chain(cfg.codec, None)
        .is_some_and(|chain| chain.starts_with("rtpjitterbuffer"))
        .then(|| jitter_ms(cfg.latency_ms))
}

const SINK_NAME: &str = "audio-sink";
const FRAME_BYTES: usize = 4;
const OUT_RATE: u64 = 48_000;
const SERVO_START_EXTRA_MS: f64 = 20.0;
const SERVO_BAND_MS: f64 = 5.0;
const SERVO_WEIGHT: f64 = 0.05;
const SERVO_SECS: f64 = 5.0;
const SERVO_MAX_RATE: f64 = 0.01;
const SERVO_SLEW_PER_S: f64 = 0.005;
const QUIET_PAUSE: Duration = Duration::from_secs(1);
const QUIET_POLL: Duration = Duration::from_millis(250);

struct Servo {
    target_ms: f64,
    level_ms: Option<f64>,
    rate: f64,
    carry: f64,
}

impl Servo {
    fn new(target_ms: f64) -> Self {
        Self {
            target_ms,
            level_ms: None,
            rate: 0.0,
            carry: 0.0,
        }
    }

    fn step(&mut self, delay: std::time::Duration, frames: usize) -> i32 {
        let now = delay.as_secs_f64() * 1000.0;
        let level = self.level_ms.map_or(now, |l| l + SERVO_WEIGHT * (now - l));
        self.level_ms = Some(level);
        let error = self.target_ms - level;
        let wanted = if error.abs() <= SERVO_BAND_MS {
            0.0
        } else {
            (error / (SERVO_SECS * 1000.0)).clamp(-SERVO_MAX_RATE, SERVO_MAX_RATE)
        };
        let slew = SERVO_SLEW_PER_S * frames as f64 / OUT_RATE as f64;
        self.rate += (wanted - self.rate).clamp(-slew, slew);
        self.carry += self.rate * frames as f64;
        let whole = self.carry.trunc();
        self.carry -= whole;
        whole as i32
    }
}

fn nudged_frames(buffer: &gst::Buffer, step: i32) -> Option<Vec<u8>> {
    let map = buffer.map_readable().ok()?;
    let data = map.as_slice();
    let frames = data.len() / FRAME_BYTES;
    let out_frames = usize::try_from(frames as i64 + i64::from(step)).ok()?;
    if frames < 2 || out_frames < 2 {
        return None;
    }
    let at = |frame: usize, ch: usize| {
        let i = frame * FRAME_BYTES + ch * 2;
        f64::from(i16::from_le_bytes([data[i], data[i + 1]]))
    };
    let mut out = Vec::with_capacity(out_frames * FRAME_BYTES);
    for j in 0..out_frames {
        let x = j as f64 * frames as f64 / out_frames as f64;
        let i = (x as usize).min(frames - 1);
        let next = (i + 1).min(frames - 1);
        let t = x - i as f64;
        for ch in 0..2 {
            let v = at(i, ch) + t * (at(next, ch) - at(i, ch));
            out.extend_from_slice(&(v.round() as i16).to_le_bytes());
        }
    }
    Some(out)
}

fn nudge(buffer: gst::Buffer, step: i32) -> gst::Buffer {
    let Some(nudged) = nudged_frames(&buffer, step) else {
        return buffer;
    };
    let frames = (nudged.len() / FRAME_BYTES) as u64;
    let mut out = gst::Buffer::from_mut_slice(nudged);
    if let Some(b) = out.get_mut() {
        b.set_pts(buffer.pts());
        b.set_duration(gst::ClockTime::from_nseconds(
            frames * 1_000_000_000 / OUT_RATE,
        ));
    }
    out
}

/// A low-latency stream that comes through the RTP jitter buffer (Siri and
/// other Opus speech). Its sink syncs on the timestamps itself instead of the
/// media chain's `clocksync ! sink sync=false`: with `sync=false` the sink
/// writes each buffer right after the previous one, and once it has run dry
/// (the decoder fell behind for a moment) that position is in the past for
/// the audio server, which drops what is written there (PulseAudio and
/// pipewire-pulse keep playing through an underrun because the sink asks for
/// prebuf=0). A starved low-latency stream then goes silent rather than
/// choppy. With `sync=true` the base sink realigns to the clock after a gap
/// and every buffer that arrives is played.
fn syncs_in_sink(cfg: &Config) -> bool {
    cfg.realtime && (matches!(cfg.codec, Codec::Opus | Codec::AacLc) || pcm_through_jitter(cfg))
}

/// The `pipewiresink` element for a stream: `sync` as for `pulsesink` (only a low-latency
/// stream that syncs in the sink), none of the audio base sink's buffer properties. A
/// low-latency stream also takes the `sync=` of `LIVI_AUDIO_REALTIME_SINK_ARGS` (the car sets
/// `sync=false` there; the other words are `pulsesink`'s) so that the switch changes the
/// sink and nothing else.
fn pipewire_chain(cfg: &Config, extra: &str, realtime_args: &str) -> String {
    let sync = cfg.realtime && syncs_in_sink(cfg);
    let sync_arg = if cfg.realtime {
        realtime_args
            .split_whitespace()
            .filter(|w| w.starts_with("sync="))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };
    format!(
        "{} name={SINK_NAME} sync={sync} {sync_arg} {extra}",
        PIPEWIRE_SINK.0
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
}

/// OpenP2000: the streams that never take `pipewiresink`: the low-latency ones, and Android
/// Auto's plain PCM. Android Auto opens three outputs at once and leaves them silent between
/// sounds; as `pipewiresink` streams they stopped the whole PipeWire graph, so nothing played.
fn pulse_only(cfg: &Config) -> bool {
    cfg.realtime || cfg.paced || cfg.codec == Codec::PcmLe
}

fn sink_chain(cfg: &Config) -> String {
    let (element, _device_property) = sink_for(pulse_only(cfg));
    // OpenP2000: `pipewiresink` (LIVI_AUDIO_SINK) is not an audio base sink: it has no
    // buffer-time or latency-time, the stream's own latency is the graph's. Extra properties
    // for it come from `LIVI_AUDIO_PW_SINK_ARGS`.
    if element == PIPEWIRE_SINK.0 {
        let extra = std::env::var("LIVI_AUDIO_PW_SINK_ARGS").unwrap_or_default();
        let realtime = std::env::var("LIVI_AUDIO_REALTIME_SINK_ARGS").unwrap_or_default();
        return pipewire_chain(cfg, &extra, &realtime);
    }
    if cfg.realtime {
        // Extra sink properties for the low-latency streams (Siri, calls), for
        // hosts whose audio server quantum is larger than the sink's default
        // 10 ms segments, e.g. "buffer-time=120000 latency-time=45000".
        // Later properties win, so this can also override `sync`.
        let extra = std::env::var("LIVI_AUDIO_REALTIME_SINK_ARGS").unwrap_or_default();
        let sync = syncs_in_sink(cfg);
        format!("{element} name={SINK_NAME} sync={sync} {extra}")
            .trim_end()
            .to_string()
    } else if cfg.paced {
        format!("{element} name={SINK_NAME} sync=false buffer-time=40000 latency-time=10000")
    } else {
        format!("{element} name={SINK_NAME} sync=false buffer-time=300000 latency-time=30000")
    }
}

/// Jitter buffer depth. `LIVI_AUDIO_REALTIME_LATENCY_MS` overrides it for the
/// low-latency streams (a diagnostic knob; the negotiated value is the default).
fn jitter_latency_ms(cfg: &Config) -> u32 {
    let negotiated = cfg.latency_ms.max(100);
    if !cfg.realtime {
        return negotiated;
    }
    std::env::var("LIVI_AUDIO_REALTIME_LATENCY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|ms| *ms > 0)
        .unwrap_or(negotiated)
}

/// Rate the sender counts the RTP timestamps of an Opus stream at. The SETUP
/// code passes it as `clock_rate`; `LIVI_OPUS_RTP_CLOCK_RATE` overrides it
/// for diagnosis (48000 restores the behaviour of treating every stream as
/// 48 kHz-stamped).
fn opus_sender_clock_rate(cfg: &Config) -> u32 {
    std::env::var("LIVI_OPUS_RTP_CLOCK_RATE")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|r| *r > 0)
        .unwrap_or(cfg.clock_rate)
}

/// What the chain hands the sink unless `LIVI_AUDIO_SINK_CAPS` says otherwise.
const SINK_CAPS: &str = "audio/x-raw,format=S16LE,rate=48000,channels=2";

/// The output shape. The default is one fixed shape, so `audioconvert` and
/// `audioresample` bring every stream to it in this process.
/// `LIVI_AUDIO_SINK_CAPS` replaces it, e.g. "audio/x-raw" to pass each stream
/// on in the decoder's own format, rate and channel count and leave the
/// conversion to the audio server (PulseAudio and pipewire-pulse take any of
/// them). A value that is not raw audio caps is ignored.
fn sink_caps(wanted: Option<&str>) -> String {
    wanted
        .map(str::trim)
        .filter(|v| v.starts_with("audio/x-raw") && !v.contains(['!', ' ']))
        .unwrap_or(SINK_CAPS)
        .to_owned()
}

/// `audioresample`, with `quality=N` (0 to 10; the element's default is 4)
/// when `LIVI_AUDIO_RESAMPLE_QUALITY` names one. On a host without a
/// vectorised resampler the default costs several times what 1 does.
pub(crate) fn resampler(quality: Option<&str>) -> String {
    match quality
        .and_then(|v| v.trim().parse::<u8>().ok())
        .filter(|q| *q <= 10)
    {
        Some(quality) => format!("audioresample quality={quality}"),
        None => "audioresample".to_owned(),
    }
}

/// `rtpopusdepay` takes an Opus stream for stereo unless its caps say
/// otherwise, and the decoder then writes a mono stream into two channels.
/// Where the output shape leaves the channel count open, a mono stream is
/// declared as one, so it stays mono up to the audio server.
fn opus_stays_mono(cfg: &Config, sink_caps: &str) -> bool {
    cfg.codec == Codec::Opus && cfg.channels == 1 && !sink_caps.contains("channels=")
}

fn sink_caps_from_env() -> String {
    sink_caps(std::env::var("LIVI_AUDIO_SINK_CAPS").ok().as_deref())
}

pub(crate) fn resampler_from_env() -> String {
    resampler(std::env::var("LIVI_AUDIO_RESAMPLE_QUALITY").ok().as_deref())
}

pub fn pipeline_desc(cfg: &Config) -> String {
    desc_with(
        cfg,
        &sink_caps_from_env(),
        &resampler_from_env(),
        aac_decoder_from_env().as_deref(),
    )
}

/// Upper bound of the audio a low-latency stream may hold back before the
/// sink, from `LIVI_AUDIO_REALTIME_MAX_DELAY_MS` (unset: no bound, as
/// before). Neither the sink nor the queue before it ever drops audio that
/// is late, so once the chain has fallen behind (a busy CPU, a slow sink
/// start) a call or a Siri reply stays that much behind to its end. With a
/// bound the output queue keeps only the newest `ms` and the jitter buffer
/// never holds more than its latency: the oldest audio is dropped instead.
fn realtime_max_delay_ms(cfg: &Config, wanted: Option<&str>) -> Option<u32> {
    if !cfg.realtime {
        return None;
    }
    wanted
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|ms| *ms > 0)
}

/// How a buffered music stream (CarPlay's main media) is protected from a busy
/// CPU. Its packets arrive about `audioLatencyMs` (1 s) before they are due,
/// but `clocksync` holds the thread that decodes: the next packet is decoded
/// only when the one before it is let go, so a decoder that gets no CPU for
/// longer than the audio server holds (a cycle or two) is heard. Each part is
/// off unless its variable is set, and none of them moves the time a sample
/// plays at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MediaPace {
    /// `LIVI_AUDIO_MEDIA_AHEAD_MS` (100 to 800): a queue of up to this much
    /// decoded audio between the decoder and `clocksync`, so the decoder works
    /// ahead at normal priority and may stall for as long.
    ahead_ms: u32,
    /// `LIVI_AUDIO_MEDIA_THREAD_PRIO` (1 to 99, `SCHED_FIFO`): for the two
    /// threads after the decoded queue, which wait, scale and copy only. The
    /// decoder keeps the process's priority. Keep it below the low-latency
    /// streams' `LIVI_AUDIO_REALTIME_THREAD_PRIO`.
    prio: Option<i32>,
}

/// The queue of decoded audio before `clocksync` (`MediaPace::ahead_ms`).
const AHEAD_NAME: &str = "ahead";

fn media_pace(cfg: &Config, ahead: Option<&str>, prio: Option<&str>) -> Option<MediaPace> {
    // Only a stream with a jitter buffer has audio waiting to be decoded ahead.
    let buffered =
        decoder_chain(cfg.codec, None).is_some_and(|chain| chain.starts_with("rtpjitterbuffer"));
    if cfg.realtime || cfg.paced || !buffered {
        return None;
    }
    Some(MediaPace {
        ahead_ms: ahead?
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|ms| (100..=800).contains(ms))?,
        prio: prio
            .and_then(|v| v.trim().parse::<i32>().ok())
            .filter(|p| (1..=99).contains(p)),
    })
}

fn media_pace_from_env(cfg: &Config) -> Option<MediaPace> {
    let var = |name| std::env::var(name).ok();
    media_pace(
        cfg,
        var("LIVI_AUDIO_MEDIA_AHEAD_MS").as_deref(),
        var("LIVI_AUDIO_MEDIA_THREAD_PRIO").as_deref(),
    )
}

/// `SCHED_FIFO` priority for the client loop of `pipewiresink`, from
/// `LIVI_AUDIO_PW_LOOP_PRIO` (1 to 99; unset: normal priority, as before).
/// That element takes part in the audio graph from its own loop thread, which
/// nothing raises (`pulsesink`'s audio is played by the audio server's
/// real-time thread instead): when the thread gets no CPU within one graph
/// cycle, the cycle plays silence, however much audio is queued. It copies one
/// buffer per cycle. Keep it below the audio server's own priority.
fn pw_loop_prio(wanted: Option<&str>) -> Option<i32> {
    wanted
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|p| (1..=99).contains(p))
}

/// The name of that thread ("pipewire-main-loop", as the kernel cuts it).
#[cfg(target_os = "linux")]
const PW_LOOP_THREAD: &str = "pipewire-main-l";

/// Raises the client loops of `pipewiresink` in this process. The element has
/// no message for its loop, so the thread is found by its name, once the sink
/// has connected.
#[cfg(target_os = "linux")]
fn raise_pw_loops(label: &str, prio: i32) {
    let mut found = 0;
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let named = std::fs::read_to_string(task.path().join("comm"))
            .is_ok_and(|name| name.trim_end() == PW_LOOP_THREAD);
        let Some(tid) = task
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<libc::pid_t>().ok())
            .filter(|_| named)
        else {
            continue;
        };
        found += 1;
        // SAFETY: an all-zero sched_param is valid.
        let mut param: libc::sched_param = unsafe { std::mem::zeroed() };
        param.sched_priority = prio;
        // SAFETY: a plain call with an initialised parameter; a thread that has ended is refused.
        if unsafe { libc::sched_setscheduler(tid, libc::SCHED_FIFO, &param) } != 0 {
            eprintln!("[cp_audio:{label}] PipeWire client loop: SCHED_FIFO {prio} refused");
        }
    }
    if found == 0 {
        eprintln!("[cp_audio:{label}] PipeWire client loop not found, normal priority");
    }
}

#[cfg(not(target_os = "linux"))]
fn raise_pw_loops(_label: &str, _prio: i32) {}

/// The real-time priority of the streaming thread owned by the element `owner`.
fn thread_prio(realtime: Option<i32>, media: Option<MediaPace>, owner: &str) -> Option<i32> {
    realtime.or_else(|| {
        media
            .filter(|_| owner == AHEAD_NAME || owner == "out")
            .and_then(|m| m.prio)
    })
}

fn desc_with(cfg: &Config, caps: &str, resample: &str, aac: Option<&str>) -> String {
    let bound = realtime_max_delay_ms(
        cfg,
        std::env::var("LIVI_AUDIO_REALTIME_MAX_DELAY_MS")
            .ok()
            .as_deref(),
    );
    desc_paced(cfg, caps, resample, aac, bound, media_pace_from_env(cfg))
}

#[cfg(test)]
fn desc_bounded(
    cfg: &Config,
    caps: &str,
    resample: &str,
    aac: Option<&str>,
    bound: Option<u32>,
) -> String {
    desc_paced(cfg, caps, resample, aac, bound, None)
}

fn desc_paced(
    cfg: &Config,
    caps: &str,
    resample: &str,
    aac: Option<&str>,
    bound: Option<u32>,
    media: Option<MediaPace>,
) -> String {
    let chain = if pcm_through_jitter(cfg) {
        Some("rtpjitterbuffer latency={latency} ! rtpL16depay".to_string())
    } else {
        decoder_chain(cfg.codec, aac)
    };
    let head = match chain {
        Some(chain) => {
            let chain = chain
                .replace("{latency}", &jitter_latency_ms(cfg).to_string())
                .replace("{rate}", &cfg.clock_rate.to_string());
            let chain = match bound {
                Some(_) => chain.replacen(
                    "rtpjitterbuffer ",
                    "rtpjitterbuffer drop-on-latency=true ",
                    1,
                ),
                None => chain,
            };
            format!("{chain} ! ")
        }
        None => String::new(),
    };
    let queue = match bound {
        Some(ms) => format!(
            "queue name=out max-size-buffers=0 max-size-bytes=0 max-size-time={} leaky=downstream",
            u64::from(ms) * 1_000_000
        ),
        None => "queue name=out".to_owned(),
    };
    let pace = if syncs_in_sink(cfg) {
        String::new()
    } else if let Some(m) = media {
        format!(
            "queue name={AHEAD_NAME} max-size-buffers=0 max-size-bytes=0 max-size-time={} ! \
             clocksync sync=true ! ",
            u64::from(m.ahead_ms) * 1_000_000,
        )
    } else {
        format!("clocksync sync={} ! ", !cfg.paced)
    };
    format!(
        "appsrc name=src is-live=true format=time do-timestamp={stamp} ! \
         {head}audioconvert name=decoded ! {pace}volume name=vol ! \
         audioconvert ! {resample} ! {caps} ! \
         {queue} ! {sink}",
        stamp = cfg.codec != Codec::AacRaw,
        sink = sink_chain(cfg),
    )
}

struct UnitClock {
    next: Option<gst::ClockTime>,
    frame: gst::ClockTime,
    headroom: gst::ClockTime,
}

const UNIT_HEADROOM: gst::ClockTime = gst::ClockTime::from_mseconds(250);

fn unit_duration(asc: &[u8]) -> gst::ClockTime {
    const RATES: [u64; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let (Some(&a), Some(&b)) = (asc.first(), asc.get(1)) else {
        return gst::ClockTime::from_mseconds(40);
    };
    let index = (((a & 0x07) << 1) | (b >> 7)) as usize;
    let rate = RATES.get(index).copied().unwrap_or(48000);
    let samples = if b & 0x04 != 0 { 960 } else { 1024 };
    gst::ClockTime::from_nseconds(samples * 1_000_000_000 / rate)
}

#[derive(Default)]
struct VizAcc {
    samples: Vec<i16>,
    rate: u32,
}

pub struct Player {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    fader: Arc<fade::Fader>,
    visualizer_enabled: Arc<AtomicBool>,
    visualizer: Arc<Mutex<VizAcc>>,
    codec: Codec,
    payload_type: u8,
    units: Mutex<UnitClock>,
    newest: Arc<AtomicU64>,
    played: Arc<AtomicU64>,
    target_ms: Option<u32>,
    eq: Arc<Mutex<Option<livi_base::eq::Filter>>>,
    quiet: Option<Arc<Mutex<Quiet>>>,
    reserve: Vec<u8>,
    /// Opus only: factor bringing the sender's RTP timestamps to 48 kHz.
    timestamp_scale: u32,
    /// The stream's RTP packets go in whole (see `pcm_through_jitter`).
    rtp_pcm: bool,
    pushed: AtomicU64,
    label: String,
    /// Set for an output that is kept running after its stream ends, for the
    /// next stream of the same shape (see `warm_key`).
    warm_key: Option<String>,
    /// Opus only: keeps the RTP sequence numbers and timestamps of successive
    /// streams on one warm output in one continuous series.
    series: Arc<Mutex<RtpSeries>>,
    /// Which parking this is of a parked output (`PARKINGS`); 0 in use.
    parking: u64,
}

/// A CarPlay phone starts every stream at the same sequence number and RTP
/// timestamp. Fed unchanged into a jitter buffer that already played the
/// previous stream, the new packets look like late duplicates and are dropped.
/// So a reused output shifts the next stream to continue after the last one,
/// with the timestamp advanced by the time that passed in between.
#[derive(Default)]
struct RtpSeries {
    last: Option<(u16, u32, std::time::Instant)>,
    rebase: bool,
    seq_add: u16,
    ts_add: u32,
}

impl RtpSeries {
    fn apply(&mut self, rtp: &mut [u8], now: std::time::Instant) {
        if rtp.len() < RTP_HEADER_LEN {
            return;
        }
        let seq = u16::from_be_bytes([rtp[2], rtp[3]]);
        let ts = u32::from_be_bytes([rtp[4], rtp[5], rtp[6], rtp[7]]);
        if std::mem::take(&mut self.rebase)
            && let Some((last_seq, last_ts, at)) = self.last
        {
            let gap = now.saturating_duration_since(at).as_micros() as u64;
            let ticks = (gap * u64::from(OPUS_RTP_CLOCK_RATE) / 1_000_000) as u32;
            self.seq_add = last_seq.wrapping_add(1).wrapping_sub(seq);
            self.ts_add = last_ts.wrapping_add(ticks).wrapping_sub(ts);
        }
        let (seq, ts) = (seq.wrapping_add(self.seq_add), ts.wrapping_add(self.ts_add));
        rtp[2..4].copy_from_slice(&seq.to_be_bytes());
        rtp[4..8].copy_from_slice(&ts.to_be_bytes());
        self.last = Some((seq, ts, now));
    }
}

/// Outputs kept running between streams. Building one costs a connection to
/// the audio server, a format probe stream and the real stream; on a slow
/// single-core host that is seconds, longer than the head of a Siri reply
/// (and the whole of its start chime), which then arrives late and is lost.
static WARM: Mutex<Vec<Player>> = Mutex::new(Vec::new());
const WARM_MAX: usize = 2;
/// The most outputs `LIVI_AUDIO_WARM_MAX` may keep parked.
const WARM_LIMIT: usize = 4;

/// How many outputs are kept parked: `LIVI_AUDIO_WARM_MAX` (1 to 4), else 2.
/// One more than the shapes in use (Siri, a call, a navigation prompt) keeps
/// one from pushing another out; each parked output is one more stream in
/// the audio server.
fn warm_max(wanted: Option<&str>) -> usize {
    wanted
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| (1..=WARM_LIMIT).contains(n))
        .unwrap_or(WARM_MAX)
}

fn warm_max_from_env() -> usize {
    warm_max(std::env::var("LIVI_AUDIO_WARM_MAX").ok().as_deref())
}

/// Whether one parked output serves every low-latency stream type of its
/// shape (main audio 100, alternate audio 101: navigation prompts) and every
/// `audioLatencyMs` that gives the same pipeline. The stream type only names
/// the RTP payload type, which a reused output rewrites to its own; the
/// latency only matters through the jitter buffer depth, which is in the
/// pipeline description. On with `LIVI_AUDIO_WARM_ACROSS_TYPES=1`; unset,
/// they are keyed apart, as before.
fn warm_across_types(wanted: Option<&str>) -> bool {
    wanted.is_some_and(|v| v.trim() == "1")
}

/// Identity of an output that can serve another stream unchanged: a
/// low-latency Opus stream (Siri, calls, navigation) with the same pipeline,
/// caps and device. `LIVI_AUDIO_WARM_REALTIME=0` turns the reuse off.
fn warm_key(cfg: &Config, desc: &str) -> Option<String> {
    warm_key_with(
        cfg,
        desc,
        warm_across_types(
            std::env::var("LIVI_AUDIO_WARM_ACROSS_TYPES")
                .ok()
                .as_deref(),
        ),
    )
}

fn warm_key_with(cfg: &Config, desc: &str, across_types: bool) -> Option<String> {
    if !(cfg.realtime && cfg.codec == Codec::Opus) {
        return None;
    }
    if std::env::var("LIVI_AUDIO_WARM_REALTIME").is_ok_and(|v| v.trim() == "0") {
        return None;
    }
    if across_types {
        return Some(format!(
            "{desc}|{}|{}|{:?}",
            opus_sender_clock_rate(cfg),
            cfg.channels,
            cfg.device
        ));
    }
    Some(format!(
        "{desc}|{}|{}|{}|{}|{:?}",
        cfg.payload_type,
        opus_sender_clock_rate(cfg),
        cfg.channels,
        cfg.latency_ms,
        cfg.device
    ))
}

/// Builds the low-latency output of `cfg` ahead of its first stream and parks
/// it: a few packets of Opus silence make the sink open its stream, which is
/// the slow part. Blocks for a few seconds; call it from a thread of its own.
/// Does nothing when `cfg` is not a shape that is kept warm, when one is
/// parked, or when the pool is full: parking one more would stop an output a
/// stream has already used.
pub fn prewarm(cfg: &Config) {
    ensure_init();
    let Some(key) = warm_key(cfg, &pipeline_desc(cfg)) else {
        return;
    };
    if WARM.lock().is_ok_and(|w| {
        !room_to_prewarm(
            w.iter().map(|p| p.warm_key.as_deref()),
            &key,
            warm_max_from_env(),
        )
    }) {
        return;
    }
    let Some(player) = Player::new(cfg) else {
        return;
    };
    player.start();
    // One 20 ms frame of Opus silence (CELT fullband, mono).
    const SILENCE: [u8; 3] = [0xf8, 0xff, 0xfe];
    let step = opus_sender_clock_rate(cfg) / 50;
    for n in 0..25u32 {
        let mut rtp = vec![0x80, cfg.payload_type & 0x7f];
        rtp.extend_from_slice(&(n as u16).to_be_bytes());
        rtp.extend_from_slice(&(n * step).to_be_bytes());
        rtp.extend_from_slice(&[0, 0, 0, 1]);
        rtp.extend_from_slice(&SILENCE);
        player.push_rtp(&rtp);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Leave the sink time to come up before a stream can take the output.
    std::thread::sleep(std::time::Duration::from_secs(4));
    eprintln!("[cp_audio:{}] low-latency output prewarmed", cfg.label);
}

/// Whether an output with `key` may be built ahead, given what is parked.
fn room_to_prewarm<'a>(
    parked: impl Iterator<Item = Option<&'a str>>,
    key: &str,
    max: usize,
) -> bool {
    let mut count = 0;
    for parked_key in parked {
        if parked_key == Some(key) {
            return false;
        }
        count += 1;
    }
    count < max
}

/// The low-latency Opus shapes to build ahead (`prewarm`), as the rates the
/// phone encodes at: CarPlay's Siri stream is 24 kHz, a telephony stream
/// 16 kHz. `LIVI_AUDIO_PREWARM_OPUS_RATES` lists them ("24000,16000"); unset
/// it is the speech stream alone. At most as many as the pool holds
/// (`LIVI_AUDIO_WARM_MAX`).
pub fn prewarm_opus_rates(wanted: Option<&str>) -> Vec<u32> {
    prewarm_opus_rates_max(wanted, warm_max_from_env())
}

fn prewarm_opus_rates_max(wanted: Option<&str>, max: usize) -> Vec<u32> {
    let mut rates = Vec::new();
    for rate in wanted.unwrap_or("24000").split(',') {
        if let Ok(rate) = rate.trim().parse::<u32>()
            && opus_timestamp_scale(rate) * rate == OPUS_RTP_CLOCK_RATE
            && !rates.contains(&rate)
            && rates.len() < max
        {
            rates.push(rate);
        }
    }
    rates
}

/// Real-time priority for the streaming threads of a low-latency stream, from
/// `LIVI_AUDIO_REALTIME_THREAD_PRIO` (1 to 99, `SCHED_FIFO`; unset: the
/// threads keep the process's policy, as before). On a single core the
/// decode chain otherwise competes with video, the UI and logging at normal
/// priority and falls behind real time while the network receive thread
/// (`SCHED_FIFO` 10) and the audio server (PipeWire's data loops) keep
/// going. Keep it below both, e.g. 5. Every thread waits on input or on the
/// sink, so a fixed priority cannot spin.
fn realtime_thread_prio(cfg: &Config, wanted: Option<&str>) -> Option<i32> {
    if !cfg.realtime {
        return None;
    }
    wanted
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|p| (1..=99).contains(p))
}

/// Gives the calling thread `SCHED_FIFO` at `prio`; false where not allowed.
pub(crate) fn raise_current_thread(prio: i32) -> bool {
    // SAFETY: an all-zero sched_param is valid.
    let mut param: libc::sched_param = unsafe { std::mem::zeroed() };
    param.sched_priority = prio;
    // SAFETY: plain call on the calling thread with an initialised parameter.
    unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param) == 0 }
}

/// Whether a parked output is flushed before it takes the next stream.
/// `LIVI_AUDIO_WARM_FLUSH=0` hands it over as it is.
///
/// While an output is parked its sink keeps the clock calibration of the
/// stream before. The audio server's clock drifts from the pipeline clock in
/// that time (on a slow host it lost several seconds in a minute), and
/// `audiobasesink` corrects such a skew by a 32nd per buffer, so the first
/// seconds of the next stream are mapped to ring positions the server has
/// already played and are lost. A flush drops what is still queued anywhere
/// in the chain, resets the jitter buffer, clears the server's buffer and
/// makes the sink take the whole skew in one step on the next buffer.
fn flush_on_reuse(wanted: Option<&str>) -> bool {
    !wanted.is_some_and(|v| v.trim() == "0")
}

/// Whether a parked output waits paused, `LIVI_AUDIO_WARM_PARK=paused`
/// (unset: it keeps playing silence, as before). Paused, its sink corks the
/// server stream: the stream leaves the audio graph, costs nothing between
/// streams, does not pin the graph's period to its own latency and collects
/// no xruns (each one sets a running stream's server clock back by a whole
/// period). The stream itself stays open, so taking the output is still
/// only an uncork. Where nothing else plays, the server may suspend the
/// device in between, and the next stream then waits for it to resume.
/// It is paused `PARK_DRAIN` after it was parked: the end of a prompt is still
/// in the jitter buffer and the server when its stream is closed, and paused
/// at once it would be cut off.
fn park_paused(wanted: Option<&str>) -> bool {
    wanted.is_some_and(|v| v.trim().eq_ignore_ascii_case("paused"))
}

/// Whether the streaming threads of every output get the real-time priority of
/// `realtime::promote` when `LIVI_AUDIO_REALTIME_THREAD_PRIO` names none.
/// `LIVI_AUDIO_PROMOTE_THREADS=0` keeps them at normal priority: on a
/// single-core host the media decode chain at `SCHED_FIFO` competes with
/// video and the UI.
fn promotes_threads(wanted: Option<&str>) -> bool {
    !wanted.is_some_and(|v| v.trim() == "0")
}

/// Whether the negotiated caps on `pad` are interleaved S16LE stereo.
fn pad_is_s16_stereo(pad: &gst::Pad) -> bool {
    pad.current_caps()
        .and_then(|caps| gst_audio::AudioInfo::from_caps(&caps).ok())
        .is_some_and(|info| {
            info.format() == gst_audio::AudioFormat::S16le
                && info.channels() == 2
                && info.layout() == gst_audio::AudioLayout::Interleaved
        })
}

/// How long a parked output keeps playing before it is paused: longer than the
/// chain and the server hold (the jitter buffer's 100 ms, the output queue's
/// bound, the server's buffer).
const PARK_DRAIN: Duration = Duration::from_millis(1000);

/// Pauses the output parked as `parking` after `PARK_DRAIN`, unless a stream
/// has taken it (or it was pushed out) meanwhile.
fn pause_after_drain(parking: u64) {
    let _ = std::thread::Builder::new()
        .name("audio-park".into())
        .spawn(move || {
            std::thread::sleep(PARK_DRAIN);
            // Under the lock, so that a stream takes the output either still
            // playing or wholly told to pause, and sets it playing after.
            if let Ok(warm) = WARM.lock()
                && let Some(parked) = warm.iter().find(|p| p.parking == parking)
            {
                let _ = parked.pipeline.set_state(gst::State::Paused);
            }
        });
}

/// Numbers each parking of an output.
static PARKINGS: AtomicU64 = AtomicU64::new(1);

fn take_warm(key: &str) -> Option<Player> {
    let mut warm = WARM.lock().ok()?;
    let at = warm
        .iter()
        .position(|p| p.warm_key.as_deref() == Some(key))?;
    Some(warm.remove(at))
}

#[derive(Default)]
struct Quiet {
    last: Option<Instant>,
    paused: bool,
}

impl Quiet {
    fn fed(&mut self, now: Instant) -> bool {
        self.last = Some(now);
        std::mem::take(&mut self.paused)
    }

    fn drained(&self, now: Instant) -> bool {
        self.last.is_none_or(|t| now.duration_since(t) >= DRAINED)
    }

    fn pause_due(&mut self, now: Instant) -> bool {
        let due = !self.paused
            && self
                .last
                .is_some_and(|t| now.duration_since(t) >= QUIET_PAUSE);
        self.paused |= due;
        due
    }
}

fn pause_when_quiet(pipeline: &gst::Pipeline) -> Arc<Mutex<Quiet>> {
    let quiet = Arc::new(Mutex::new(Quiet::default()));
    let (watch, weak) = (quiet.clone(), pipeline.downgrade());
    let _ = std::thread::Builder::new()
        .name("audio-quiet".into())
        .spawn(move || {
            while let Some(pipeline) = weak.upgrade() {
                if pipeline.current_state() == gst::State::Playing
                    && let Ok(mut q) = watch.lock()
                    && q.pause_due(Instant::now())
                {
                    let _ = pipeline.set_state(gst::State::Paused);
                }
                drop(pipeline);
                std::thread::sleep(QUIET_POLL);
            }
        });
    quiet
}

const UNSET: u64 = u64::MAX;

impl Player {
    pub fn new(cfg: &Config) -> Option<Self> {
        ensure_init();

        let desc = pipeline_desc(cfg);
        let warm_key = warm_key(cfg, &desc);
        if let Some(mut player) = warm_key.as_deref().and_then(take_warm) {
            let flush = flush_on_reuse(std::env::var("LIVI_AUDIO_WARM_FLUSH").ok().as_deref());
            eprintln!(
                "[cp_audio:{}] warm output reused{}",
                cfg.label,
                if flush { ", flushed" } else { "" }
            );
            player.label = cfg.label.clone();
            player.parking = 0;
            if flush {
                player.flush();
            }
            // Parked paused: playing again before the first packet arrives.
            player.start();
            if let Ok(mut series) = player.series.lock() {
                series.rebase = true;
            }
            return Some(player);
        }
        if warm_key.is_some() {
            eprintln!(
                "[cp_audio:{}] cold low-latency output (payload {}, {} Hz, {} ch, {} ms)",
                cfg.label, cfg.payload_type, cfg.clock_rate, cfg.channels, cfg.latency_ms
            );
        }
        let pipeline = match gst::parse::launch(&desc) {
            Ok(p) => p.downcast::<gst::Pipeline>().ok()?,
            Err(e) => {
                eprintln!("[cp_audio:{}] pipeline failed: {e}", cfg.label);
                return None;
            }
        };

        if let Some(device) = cfg.device.as_deref().filter(|d| !d.is_empty()) {
            let (_, device_property) = sink_for(pulse_only(cfg));
            let sink = pipeline.by_name(SINK_NAME)?;
            let default = sink.property_value(device_property);
            sink.set_property(device_property, device);
            let there = sink.set_state(gst::State::Ready).is_ok();
            let _ = sink.set_state(gst::State::Null);
            if !there {
                eprintln!(
                    "[cp_audio:{}] {device} is not there, the default output plays",
                    cfg.label
                );
                sink.set_property_from_value(device_property, &default);
            }
        }

        let appsrc = pipeline
            .by_name("src")?
            .downcast::<gst_app::AppSrc>()
            .ok()?;
        // A CarPlay phone stamps Opus RTP at the stream's own rate (480 ticks
        // per 20 ms packet for 24 kHz), while rtpopusdepay only takes the 48 kHz
        // Opus RTP clock. Telling the jitter buffer 48 kHz for 24 kHz stamps
        // halves its idea of packet time: it resyncs every few packets and the
        // output runs seconds late. So the timestamps are rescaled on push.
        let timestamp_scale = if cfg.codec == Codec::Opus {
            let rate = opus_sender_clock_rate(cfg);
            let scale = opus_timestamp_scale(rate);
            eprintln!(
                "[cp_audio:{}] Opus RTP stamped at {rate} Hz, timestamps x{scale}",
                cfg.label
            );
            scale
        } else {
            1
        };
        let caps = match cfg.codec {
            Codec::AacRaw => aac_raw_caps(&cfg.codec_data, cfg.clock_rate, cfg.channels),
            Codec::Alac => alac_caps(cfg.clock_rate, cfg.channels, 16),
            Codec::Alac24 => alac_caps(cfg.clock_rate, cfg.channels, 24),
            Codec::Opus => rtp_caps(
                cfg.codec,
                cfg.payload_type,
                OPUS_RTP_CLOCK_RATE,
                cfg.channels,
            ),
            Codec::Pcm if pcm_through_jitter(cfg) => {
                l16_rtp_caps(cfg.payload_type, cfg.clock_rate, cfg.channels)
            }
            _ => rtp_caps(cfg.codec, cfg.payload_type, cfg.clock_rate, cfg.channels),
        };
        let caps = if opus_stays_mono(cfg, &sink_caps_from_env()) {
            format!("{caps},sprop-stereo=(string)0")
        } else {
            caps
        };
        let caps = gst::Caps::from_str(&caps).ok()?;
        appsrc.set_caps(Some(&caps));

        let volume = pipeline.by_name("vol")?;
        // Ramps (`set_volume` with a duration) attach a controller for their
        // length only; see `fade`.
        let fader = Arc::new(fade::Fader::new(&volume, "volume"));
        if let Some(sink_pad) = volume.static_pad("sink") {
            // Weak: the fader holds the element, which holds this probe.
            let fader = Arc::downgrade(&fader);
            sink_pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(buffer) = info.buffer()
                    && let Some(fader) = fader.upgrade()
                {
                    fader.before_buffer(buffer.pts());
                }
                gst::PadProbeReturn::Ok
            });
        }

        let visualizer_enabled = Arc::new(AtomicBool::new(false));
        let visualizer: Arc<Mutex<VizAcc>> = Default::default();
        if let Some(sink_pad) = volume.static_pad("sink") {
            let enabled = visualizer_enabled.clone();
            let acc = visualizer.clone();
            sink_pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                if enabled.load(Ordering::Relaxed)
                    && let Some(buffer) = info.buffer()
                    && let Some(caps) = pad.current_caps()
                    && let Ok(ainfo) = gst_audio::AudioInfo::from_caps(&caps)
                    && let Ok(map) = buffer.map_readable()
                {
                    let ch = ainfo.channels().max(1) as usize;
                    let mono: Vec<i16> = match ainfo.format() {
                        gst_audio::AudioFormat::S16le => map
                            .as_slice()
                            .as_chunks::<2>()
                            .0
                            .chunks(ch)
                            .map(|f| {
                                (f.iter().map(|b| i16::from_le_bytes(*b) as i32).sum::<i32>()
                                    / ch as i32) as i16
                            })
                            .collect(),
                        gst_audio::AudioFormat::F32le => map
                            .as_slice()
                            .as_chunks::<4>()
                            .0
                            .chunks(ch)
                            .map(|f| {
                                let avg = f.iter().map(|b| f32::from_le_bytes(*b)).sum::<f32>()
                                    / ch as f32;
                                (avg.clamp(-1.0, 1.0) * 32767.0) as i16
                            })
                            .collect(),
                        _ => return gst::PadProbeReturn::Ok,
                    };
                    if let Ok(mut a) = acc.lock() {
                        a.rate = ainfo.rate();
                        a.samples.extend_from_slice(&mono);
                        let cap = a.rate as usize / 5;
                        if cap > 0 && a.samples.len() > cap {
                            let overflow = a.samples.len() - cap;
                            a.samples.drain(..overflow);
                        }
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }

        let newest = Arc::new(AtomicU64::new(0));
        // OpenP2000: a stream that syncs in its sink, or an output shape other than the
        // fixed S16LE stereo the servo counts frames in, is not rate-nudged.
        if (cfg.realtime || cfg.paced)
            && !syncs_in_sink(cfg)
            && sink_caps_from_env() == SINK_CAPS
            && let Some(queue) = pipeline.by_name("out")
            && let Some(pad) = queue.static_pad("src")
        {
            let target_ms = f64::from(cfg.latency_ms);
            if cfg.realtime {
                let start_ms = target_ms + SERVO_START_EXTRA_MS;
                queue.set_property("min-threshold-time", (start_ms * 1e6) as u64);
            }
            let primed = AtomicBool::new(false);
            let held = queue.downgrade();
            let weak = pipeline.downgrade();
            let servo = Mutex::new(Servo::new(target_ms));
            let paced = cfg.paced.then(|| newest.clone());
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if !primed.swap(true, Ordering::Relaxed)
                    && let Some(queue) = held.upgrade()
                {
                    queue.set_property("min-threshold-time", 0u64);
                }
                let Some(pipeline) = weak.upgrade() else {
                    return gst::PadProbeReturn::Ok;
                };
                let delay = match &paced {
                    Some(newest) => {
                        let pts = info
                            .buffer()
                            .and_then(|b| b.pts())
                            .map_or(UNSET, |p| p.nseconds());
                        ahead(&pipeline, newest.load(Ordering::Relaxed), pts)
                    }
                    None => output_delay(&pipeline),
                };
                let Some(delay) = delay else {
                    return gst::PadProbeReturn::Ok;
                };
                let frames = match &info.data {
                    Some(gst::PadProbeData::Buffer(b)) => b.size() / FRAME_BYTES,
                    _ => 0,
                };
                let step = servo.lock().map_or(0, |mut s| s.step(delay, frames));
                if step != 0
                    && let Some(gst::PadProbeData::Buffer(buffer)) = info.data.take()
                {
                    info.data = Some(gst::PadProbeData::Buffer(nudge(buffer, step)));
                }
                gst::PadProbeReturn::Ok
            });
        }

        let media = media_pace_from_env(cfg);

        let played = Arc::new(AtomicU64::new(UNSET));
        if let Some(pad) = pipeline.by_name("out").and_then(|q| q.static_pad("src")) {
            let played = played.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(pts) = info.buffer().and_then(|b| b.pts()) {
                    played.store(pts.nseconds(), Ordering::Relaxed);
                }
                gst::PadProbeReturn::Ok
            });
        }

        let eq: Arc<Mutex<Option<livi_base::eq::Filter>>> = Default::default();
        if let Some(pad) = pipeline.by_name("out").and_then(|q| q.static_pad("sink")) {
            let eq = eq.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                let Ok(mut filter) = eq.lock() else {
                    return gst::PadProbeReturn::Ok;
                };
                // OpenP2000: with `LIVI_AUDIO_SINK_CAPS` left open the stream may not be
                // S16LE stereo here; the filter only reads that.
                if let Some(filter) = filter.as_mut()
                    && pad_is_s16_stereo(pad)
                    && let Some(gst::PadProbeData::Buffer(buffer)) = info.data.as_mut()
                    && let Ok(mut map) = buffer.make_mut().map_writable()
                {
                    filter.process_s16le(map.as_mut_slice());
                }
                gst::PadProbeReturn::Ok
            });
        }

        if let Some(bus) = pipeline.bus() {
            let label = cfg.label.clone();
            let prio = realtime_thread_prio(
                cfg,
                std::env::var("LIVI_AUDIO_REALTIME_THREAD_PRIO")
                    .ok()
                    .as_deref(),
            );
            let refused = AtomicBool::new(false);
            let promote =
                promotes_threads(std::env::var("LIVI_AUDIO_PROMOTE_THREADS").ok().as_deref());
            bus.set_sync_handler(move |_, msg| {
                match msg.view() {
                    gst::MessageView::Error(e) => eprintln!(
                        "[cp_audio:{label}] {} | {}",
                        e.error(),
                        e.debug().unwrap_or_default()
                    ),
                    // Posted synchronously from the streaming thread.
                    gst::MessageView::StreamStatus(status) => match status.get().0 {
                        gst::StreamStatusType::Enter => {
                            if let Some(prio) = thread_prio(prio, media, &status.get().1.name()) {
                                if !crate::realtime::enter(|| raise_current_thread(prio))
                                    && !refused.swap(true, Ordering::Relaxed)
                                {
                                    eprintln!(
                                        "[cp_audio:{label}] SCHED_FIFO {prio} refused, normal priority"
                                    );
                                }
                            } else if promote {
                                crate::realtime::enter(|| {
                                    crate::realtime::promote(&label);
                                    true
                                });
                            }
                        }
                        // The thread goes back to the pool: as it came.
                        gst::StreamStatusType::Leave
                            if promote
                                || thread_prio(prio, media, &status.get().1.name()).is_some() =>
                        {
                            crate::realtime::leave();
                        }
                        _ => {}
                    },
                    _ => {}
                }
                gst::BusSyncReply::Drop
            });
        }

        let quiet = (cfg.codec == Codec::PcmLe).then(|| pause_when_quiet(&pipeline));

        Some(Self {
            pipeline,
            appsrc,
            fader,
            visualizer_enabled,
            visualizer,
            codec: cfg.codec,
            payload_type: cfg.payload_type,
            units: Mutex::new(UnitClock {
                next: None,
                frame: unit_duration(&cfg.codec_data),
                headroom: if cfg.paced {
                    gst::ClockTime::ZERO
                } else {
                    UNIT_HEADROOM
                },
            }),
            newest,
            played,
            target_ms: target_ms(cfg),
            eq,
            quiet,
            reserve: reserve(cfg),
            timestamp_scale,
            rtp_pcm: pcm_through_jitter(cfg),
            pushed: AtomicU64::new(0),
            label: cfg.label.clone(),
            warm_key,
            series: Default::default(),
            parking: 0,
        })
    }

    pub fn set_visualizer_enabled(&self, on: bool) {
        self.visualizer_enabled.store(on, Ordering::Relaxed);
        if !on && let Ok(mut a) = self.visualizer.lock() {
            a.samples.clear();
        }
    }

    pub fn take_visualizer(&self) -> Option<(Vec<u8>, u32)> {
        let mut a = self.visualizer.lock().ok()?;
        if a.samples.is_empty() {
            return None;
        }
        let bytes = core::mem::take(&mut a.samples)
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        Some((bytes, a.rate))
    }

    pub fn start(&self) {
        let _ = self.pipeline.set_state(gst::State::Playing);
        if let Some(prio) = pw_loop_prio(std::env::var("LIVI_AUDIO_PW_LOOP_PRIO").ok().as_deref())
            && self
                .pipeline
                .by_name(SINK_NAME)
                .and_then(|sink| sink.factory())
                .is_some_and(|f| f.name() == PIPEWIRE_SINK.0)
        {
            raise_pw_loops(&self.label, prio);
        }
    }

    pub fn stop(&self) {
        if let Some(quiet) = &self.quiet
            && let Ok(mut q) = quiet.lock()
        {
            *q = Quiet::default();
        }
        let _ = self.pipeline.set_state(gst::State::Null);
    }

    /// Drops everything queued between the source and the sink (a flush with
    /// the running time kept): the sink resynchronises on the next buffer.
    pub fn flush(&self) {
        let src = self.appsrc.upcast_ref::<gst::Element>();
        src.send_event(gst::event::FlushStart::new());
        src.send_event(gst::event::FlushStop::new(false));
    }

    pub fn push_rtp(&self, rtp: &[u8]) -> bool {
        self.handed_in(None);
        let packet = match self.codec {
            Codec::AacLc | Codec::AacEld => reframe_aac(rtp, self.payload_type),
            Codec::Opus => {
                let mut packet = rtp.to_vec();
                scale_rtp_timestamp(&mut packet, self.timestamp_scale);
                if self.warm_key.is_some()
                    && let Ok(mut series) = self.series.lock()
                {
                    series.apply(&mut packet, std::time::Instant::now());
                    // A warm output may serve another stream type (payload
                    // type) than the one its caps were built for.
                    own_payload_type(&mut packet, self.payload_type);
                }
                packet
            }
            Codec::AacRaw => rtp.to_vec(),
            Codec::Pcm if self.rtp_pcm => rtp.to_vec(),
            Codec::Pcm | Codec::PcmLe | Codec::Pcm24 | Codec::Alac | Codec::Alac24 => {
                rtp[RTP_HEADER_LEN.min(rtp.len())..].to_vec()
            }
        };
        self.pushed.fetch_add(1, Ordering::Relaxed);
        self.appsrc
            .push_buffer(gst::Buffer::from_slice(packet))
            .is_ok()
    }

    pub fn push_samples(&self, samples: &[u8]) -> bool {
        if let Some(quiet) = &self.quiet
            && let Ok(mut q) = quiet.lock()
        {
            let now = Instant::now();
            let drained = q.drained(now);
            if q.fed(now) {
                let _ = self.pipeline.set_state(gst::State::Playing);
            }
            if drained && !self.reserve.is_empty() {
                let silence = gst::Buffer::from_slice(self.reserve.clone());
                let _ = self.appsrc.push_buffer(silence);
            }
        }
        let mut buffer = gst::Buffer::from_slice(samples.to_vec());
        if self.codec == Codec::AacRaw
            && let Ok(mut clock) = self.units.lock()
            && let Some(b) = buffer.get_mut()
        {
            let now = self
                .pipeline
                .current_running_time()
                .unwrap_or(gst::ClockTime::ZERO);
            let pts = match clock.next {
                Some(next) if next >= now => next,
                _ => now + clock.headroom,
            };
            b.set_pts(pts);
            b.set_duration(clock.frame);
            clock.next = Some(pts + clock.frame);
            self.handed_in(clock.next);
        } else {
            self.handed_in(None);
        }
        self.appsrc.push_buffer(buffer).is_ok()
    }

    fn handed_in(&self, end: Option<gst::ClockTime>) {
        if let Some(end) = end.or_else(|| self.pipeline.current_running_time()) {
            self.newest.fetch_max(end.nseconds(), Ordering::Relaxed);
        }
    }

    pub fn set_volume(&self, level: f64, ms: u64) {
        let target = level.clamp(0.0, 10.0);
        let now = self.pipeline.current_running_time();

        match now {
            Some(now) if ms > 0 => self.fader.ramp(now, target, ms),
            _ => self.fader.set(target),
        }
    }

    pub fn set_eq(&self, profile: Option<&livi_base::eq::Profile>) {
        let filter = profile.map(|p| livi_base::eq::Filter::new(p, OUT_RATE as f64));
        if let Ok(mut eq) = self.eq.lock() {
            *eq = filter;
        }
    }

    pub fn target_ms(&self) -> Option<u32> {
        self.target_ms
    }

    pub fn output_delay(&self) -> Option<std::time::Duration> {
        output_delay(&self.pipeline)
    }

    pub fn ahead(&self) -> Option<std::time::Duration> {
        ahead(
            &self.pipeline,
            self.newest.load(Ordering::Relaxed),
            self.played.load(Ordering::Relaxed),
        )
    }

    pub fn decoded(&self) -> Option<(u32, u8)> {
        let caps = self
            .pipeline
            .by_name("decoded")?
            .static_pad("sink")?
            .current_caps()?;
        let info = gst_audio::AudioInfo::from_caps(&caps).ok()?;
        Some((info.rate(), u8::try_from(info.channels()).ok()?))
    }
}

fn ahead(pipeline: &gst::Pipeline, newest: u64, played: u64) -> Option<std::time::Duration> {
    if newest == 0 || played == UNSET {
        return None;
    }
    let ring = pipeline
        .by_name(SINK_NAME)
        .and_then(|s| ring_ns(&s))
        .unwrap_or(0);
    Some(std::time::Duration::from_nanos(
        newest.saturating_sub(played) + ring,
    ))
}

fn output_delay(pipeline: &gst::Pipeline) -> Option<std::time::Duration> {
    let sink = pipeline.by_name(SINK_NAME)?;
    let queued = pipeline
        .by_name("out")
        .map_or(0, |q| u64::from(q.property::<u32>("current-level-bytes")));
    let queued_ns = queued * 1_000_000_000 / (OUT_RATE * FRAME_BYTES as u64);
    Some(std::time::Duration::from_nanos(queued_ns + ring_ns(&sink)?))
}

fn ring_ns(sink: &gst::Element) -> Option<u64> {
    if !sink.is::<gst_audio::AudioBaseSink>() {
        return None;
    }
    // SAFETY: the element is a GstAudioBaseSink, its ring buffer lives as long as the sink.
    let ring_ns = unsafe {
        let base = sink.as_ptr() as *mut gst_audio::ffi::GstAudioBaseSink;
        let ring = (*base).ringbuffer;
        let next = (*base).next_sample;
        if ring.is_null()
            || next == u64::MAX
            || gst_audio::ffi::gst_audio_ring_buffer_is_acquired(ring) == 0
        {
            return None;
        }
        let rate = u64::try_from((*ring).spec.info.rate)
            .ok()
            .filter(|r| *r > 0)?;
        let pending = if writes_through(sink) {
            u64::from(gst_audio::ffi::gst_audio_ring_buffer_delay(ring))
        } else {
            next.checked_sub(gst_audio::ffi::gst_audio_ring_buffer_samples_done(ring))?
        };
        pending * 1_000_000_000 / rate
    };
    Some(ring_ns)
}

fn writes_through(sink: &gst::Element) -> bool {
    sink.factory().is_some_and(|f| f.name() == "pulsesink")
}

impl Drop for Player {
    fn drop(&mut self) {
        let pushed = self.pushed.load(Ordering::Relaxed);
        if pushed > 0 {
            eprintln!("[cp_audio:{}] {pushed} RTP packets pushed", self.label);
        }
        if let Some(key) = self.warm_key.take() {
            // The handles are reference counted: the parked player keeps the
            // same running pipeline.
            let parked = Player {
                reserve: std::mem::take(&mut self.reserve),
                pipeline: self.pipeline.clone(),
                appsrc: self.appsrc.clone(),
                fader: self.fader.clone(),
                visualizer_enabled: self.visualizer_enabled.clone(),
                visualizer: self.visualizer.clone(),
                codec: self.codec,
                payload_type: self.payload_type,
                units: Mutex::new(UnitClock {
                    next: None,
                    frame: self.units.lock().map(|u| u.frame).unwrap_or_default(),
                    headroom: self.units.lock().map_or(UNIT_HEADROOM, |u| u.headroom),
                }),
                newest: self.newest.clone(),
                played: self.played.clone(),
                target_ms: self.target_ms,
                eq: self.eq.clone(),
                quiet: self.quiet.clone(),
                timestamp_scale: self.timestamp_scale,
                rtp_pcm: self.rtp_pcm,
                pushed: AtomicU64::new(0),
                label: std::mem::take(&mut self.label),
                warm_key: Some(key),
                series: self.series.clone(),
                parking: PARKINGS.fetch_add(1, Ordering::Relaxed),
            };
            let parking = parked.parking;
            let mut evicted = match WARM.lock() {
                Ok(mut warm) => {
                    warm.push(parked);
                    (warm.len() > warm_max_from_env()).then(|| warm.remove(0))
                }
                Err(_) => None,
            };
            // Outside the lock, and no longer warm, so its drop stops it.
            if let Some(old) = evicted.as_mut() {
                old.warm_key = None;
            }
            if park_paused(std::env::var("LIVI_AUDIO_WARM_PARK").ok().as_deref()) {
                pause_after_drain(parking);
            }
            return;
        }
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Sets the RTP payload type of `rtp` to `payload_type`, keeping the marker bit.
fn own_payload_type(rtp: &mut [u8], payload_type: u8) {
    if let Some(b) = rtp.get_mut(1) {
        *b = (*b & 0x80) | (payload_type & 0x7f);
    }
}

pub fn ensure_init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = gst::init();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use livi_output_proto::audio::audio_sink;

    fn cfg(codec: Codec, realtime: bool) -> Config {
        Config {
            codec,
            payload_type: 96,
            clock_rate: 44100,
            channels: 2,
            latency_ms: 1000,
            realtime,
            paced: false,
            device: None,
            label: "music".into(),
            codec_data: Vec::new(),
        }
    }

    fn elements(desc: &str) -> Vec<String> {
        desc.split('!')
            .map(|p| p.split_whitespace().next().unwrap_or("").to_string())
            .collect()
    }

    #[test]
    fn the_aac_chain_runs_from_appsrc_to_the_sink() {
        let desc = pipeline_desc(&cfg(Codec::AacLc, false));

        assert_eq!(
            elements(&desc),
            vec![
                "appsrc",
                "rtpjitterbuffer",
                "rtpmp4gdepay",
                "aacparse",
                if cfg!(target_os = "linux") {
                    "faad"
                } else {
                    "avdec_aac"
                },
                "audioconvert",
                "clocksync",
                "volume",
                "audioconvert",
                "audioresample",
                "audio/x-raw,format=S16LE,rate=48000,channels=2",
                "queue",
                audio_sink().0,
            ]
        );
    }

    #[test]
    fn a_pipewire_sink_has_no_buffer_properties() {
        for (realtime, paced) in [(false, false), (false, true), (true, false)] {
            let mut c = cfg(Codec::Opus, realtime);
            c.paced = paced;
            let chain = pipewire_chain(&c, "", "");
            assert!(
                chain.starts_with("pipewiresink name=audio-sink sync="),
                "{chain}"
            );
            assert!(
                !chain.contains("buffer-time") && !chain.contains("latency-time"),
                "{chain}"
            );
        }
        let music = cfg(Codec::AacLc, false);
        assert_eq!(
            pipewire_chain(
                &music,
                "stream-properties=props,node.latency=1024/48000",
                "sync=true"
            ),
            "pipewiresink name=audio-sink sync=false stream-properties=props,node.latency=1024/48000"
        );
    }

    #[test]
    fn a_pipewire_sink_keeps_the_realtime_sync_word_only() {
        let call = cfg(Codec::Opus, true);
        assert_eq!(
            pipewire_chain(&call, "", "sync=false buffer-time=100000"),
            "pipewiresink name=audio-sink sync=true sync=false"
        );
        let c = cfg(Codec::AacLc, false);
        assert_eq!(
            pipewire_chain(&c, "", "sync=true"),
            "pipewiresink name=audio-sink sync=false"
        );
    }

    #[test]
    fn only_a_plain_pcm_feed_starts_with_a_reserve() {
        let plain = cfg(Codec::PcmLe, false);
        let bytes = plain.clock_rate as usize * plain.channels as usize * 2;
        assert_eq!(reserve(&plain).len(), bytes * RESERVE_MS / 1000);
        assert!(reserve(&cfg(Codec::PcmLe, true)).is_empty());
        assert!(reserve(&cfg(Codec::AacLc, false)).is_empty());
    }

    #[test]
    fn a_feed_is_drained_at_the_start_and_after_a_break() {
        let t = Instant::now();
        let mut q = Quiet::default();
        assert!(q.drained(t));
        q.fed(t);
        assert!(!q.drained(t + Duration::from_millis(40)));
        assert!(q.drained(t + DRAINED));
    }

    #[test]
    fn a_quiet_feed_pauses_once_and_the_next_samples_resume_it() {
        let t = Instant::now();
        let mut q = Quiet::default();
        assert!(!q.pause_due(t + QUIET_PAUSE), "nothing fed yet");

        assert!(!q.fed(t));
        assert!(!q.pause_due(t + QUIET_PAUSE / 2));
        assert!(q.pause_due(t + QUIET_PAUSE));
        assert!(!q.pause_due(t + QUIET_PAUSE * 2), "already paused");

        let back = t + QUIET_PAUSE * 3;
        assert!(q.fed(back), "the next samples resume");
        assert!(!q.fed(back), "only once");
        assert!(!q.pause_due(back + QUIET_PAUSE / 2));
    }

    #[test]
    fn the_output_shape_and_the_resampler_quality_are_fixed_unless_set() {
        assert_eq!(sink_caps(None), SINK_CAPS);
        assert_eq!(sink_caps(Some(" audio/x-raw ")), "audio/x-raw");
        assert_eq!(sink_caps(Some("fakesink ! audio/x-raw")), SINK_CAPS);
        assert_eq!(sink_caps(Some("audio/x-raw ! fakesink")), SINK_CAPS);
        assert_eq!(resampler(None), "audioresample");
        assert_eq!(resampler(Some("1")), "audioresample quality=1");
        assert_eq!(resampler(Some("11")), "audioresample");
        assert_eq!(resampler(Some("1 ! fakesink")), "audioresample");

        let media = cfg(Codec::AacLc, false);
        let native = desc_with(&media, "audio/x-raw", "audioresample quality=1", None);
        assert!(
            native.contains("audioresample quality=1 ! audio/x-raw ! queue"),
            "{native}"
        );
        // A mono Opus stream is declared mono only where nothing downstream
        // asks for two channels (the converter would then widen it again).
        let mut speech = cfg(Codec::Opus, true);
        assert!(!opus_stays_mono(&speech, "audio/x-raw"), "two channels");
        speech.channels = 1;
        assert!(opus_stays_mono(&speech, "audio/x-raw"));
        assert!(opus_stays_mono(&speech, "audio/x-raw,format=S16LE"));
        assert!(!opus_stays_mono(&speech, SINK_CAPS));
        let mut media = cfg(Codec::AacLc, false);
        media.channels = 1;
        assert!(!opus_stays_mono(&media, "audio/x-raw"));

        // A parked output is only reused by a stream built the same way.
        let speech = cfg(Codec::Opus, true);
        assert_ne!(
            warm_key(
                &speech,
                &desc_with(&speech, "audio/x-raw", "audioresample", None)
            ),
            warm_key(&speech, &pipeline_desc(&speech))
        );
    }

    #[test]
    fn another_aac_decoder_is_used_only_when_it_is_installed() {
        let have = |name: &str| name == "avdec_aac";
        assert_eq!(aac_decoder(None, have), None);
        assert_eq!(
            aac_decoder(Some(" avdec_aac "), have).as_deref(),
            Some("avdec_aac")
        );
        assert_eq!(aac_decoder(Some("fdkaacdec"), have), None);
        assert_eq!(aac_decoder(Some("avdec_aac ! fakesink"), |_| true), None);
        assert_eq!(aac_decoder(Some(""), |_| true), None);

        for codec in [Codec::AacLc, Codec::AacRaw] {
            let desc = desc_with(
                &cfg(codec, false),
                SINK_CAPS,
                "audioresample",
                Some("avdec_aac"),
            );
            assert!(
                desc.contains("aacparse ! avdec_aac ! audioconvert"),
                "{desc}"
            );
            assert!(!desc.contains("faad"), "{desc}");
        }
        let speech = desc_with(
            &cfg(Codec::Opus, true),
            SINK_CAPS,
            "audioresample",
            Some("avdec_aac"),
        );
        assert!(!speech.contains("avdec_aac"), "{speech}");
    }

    #[test]
    fn only_carplay_music_may_take_pipewiresink() {
        assert!(!pulse_only(&cfg(Codec::AacLc, false)), "CarPlay's music");
        assert!(pulse_only(&cfg(Codec::Opus, true)), "Siri and calls");
        assert!(pulse_only(&cfg(Codec::PcmLe, false)), "Android Auto, files");
    }

    #[test]
    fn the_sink_is_fed_the_same_way_on_both_systems() {
        let buffered = sink_chain(&cfg(Codec::AacLc, false));
        assert!(buffered.contains("sync=false"), "{buffered}");
        assert!(buffered.contains("buffer-time=300000"), "{buffered}");
        assert!(buffered.contains("latency-time=30000"), "{buffered}");
        let realtime = sink_chain(&cfg(Codec::Opus, true));
        assert!(realtime.contains("sync=true"), "{realtime}");
        assert!(!realtime.contains("buffer-time"), "{realtime}");
        // A low-latency PCM stream comes through the jitter buffer and syncs there too.
        let pcm_call = sink_chain(&cfg(Codec::Pcm, true));
        assert!(pcm_call.contains("sync=true"), "{pcm_call}");
    }

    #[test]
    fn a_realtime_rtp_stream_syncs_in_the_sink_and_media_keeps_clocksync() {
        let speech = pipeline_desc(&cfg(Codec::Opus, true));
        assert!(!speech.contains("clocksync"), "{speech}");
        assert!(speech.contains("sync=true"), "{speech}");
        let media = pipeline_desc(&cfg(Codec::AacLc, false));
        assert!(media.contains("clocksync sync=true"), "{media}");
        assert!(media.contains("sync=false buffer-time=300000"), "{media}");
        let call = pipeline_desc(&cfg(Codec::Pcm, true));
        assert!(!call.contains("clocksync"), "{call}");
        let pcm_media = pipeline_desc(&cfg(Codec::Pcm, false));
        assert!(pcm_media.contains("clocksync sync=true"), "{pcm_media}");
    }

    #[test]
    fn only_a_realtime_opus_stream_is_kept_warm_and_its_shape_is_the_key() {
        let speech = cfg(Codec::Opus, true);
        let key = warm_key(&speech, &pipeline_desc(&speech)).expect("speech is kept warm");
        let mut other = cfg(Codec::Opus, true);
        other.clock_rate = speech.clock_rate / 2;
        assert_ne!(warm_key(&other, &pipeline_desc(&other)), Some(key));
        let media = cfg(Codec::AacLc, false);
        assert_eq!(warm_key(&media, &pipeline_desc(&media)), None);
        let music = cfg(Codec::Opus, false);
        assert_eq!(warm_key(&music, &pipeline_desc(&music)), None);
    }

    #[test]
    fn outputs_are_built_ahead_only_into_free_room_and_for_listed_rates() {
        assert!(room_to_prewarm([].into_iter(), "call", WARM_MAX));
        assert!(room_to_prewarm(
            [Some("speech")].into_iter(),
            "call",
            WARM_MAX
        ));
        assert!(!room_to_prewarm(
            [Some("call")].into_iter(),
            "call",
            WARM_MAX
        ));
        let full = [Some("speech"), Some("other")];
        assert_eq!(full.len(), WARM_MAX);
        assert!(!room_to_prewarm(full.into_iter(), "call", WARM_MAX));
        assert!(room_to_prewarm(full.into_iter(), "call", 3));

        let rates = |w| prewarm_opus_rates_max(w, WARM_MAX);
        assert_eq!(rates(None), [24000]);
        assert_eq!(rates(Some("24000, 16000")), [24000, 16000]);
        assert_eq!(rates(Some("16000,16000,44100,x")), [16000]);
        assert_eq!(rates(Some("")), [] as [u32; 0]);
        assert!(rates(Some("48000,24000,16000,12000,8000")).len() <= WARM_MAX);
        assert_eq!(
            prewarm_opus_rates_max(Some("24000,16000,48000"), 3),
            [24000, 16000, 48000]
        );
    }

    #[test]
    fn the_pool_size_is_two_unless_set_within_bounds() {
        assert_eq!(warm_max(None), 2);
        assert_eq!(warm_max(Some(" 3 ")), 3);
        assert_eq!(warm_max(Some("4")), 4);
        assert_eq!(warm_max(Some("0")), 2);
        assert_eq!(warm_max(Some("5")), 2);
        assert_eq!(warm_max(Some("many")), 2);
    }

    #[test]
    fn one_warm_output_serves_every_stream_type_of_its_shape_when_asked() {
        assert!(!warm_across_types(None));
        assert!(!warm_across_types(Some("0")));
        assert!(warm_across_types(Some(" 1 ")));
        // Siri at 80 ms and a prompt at 60 ms both get the 100 ms jitter buffer.
        let mut speech = cfg(Codec::Opus, true);
        speech.latency_ms = 80;
        let mut nav = cfg(Codec::Opus, true);
        nav.payload_type = 101;
        nav.latency_ms = 60;
        let (ds, dn) = (
            desc_bounded(&speech, SINK_CAPS, "audioresample", None, None),
            desc_bounded(&nav, SINK_CAPS, "audioresample", None, None),
        );
        assert_eq!(
            warm_key_with(&speech, &ds, true),
            warm_key_with(&nav, &dn, true)
        );
        assert_ne!(
            warm_key_with(&speech, &ds, false),
            warm_key_with(&nav, &dn, false)
        );
        let mut slow = cfg(Codec::Opus, true);
        slow.clock_rate = speech.clock_rate / 2;
        assert_ne!(
            warm_key_with(&speech, &ds, true),
            warm_key_with(&slow, &ds, true)
        );

        let mut rtp = [0x80, 0x80 | 101, 0, 1];
        own_payload_type(&mut rtp, 100);
        assert_eq!(rtp[1], 0x80 | 100, "the marker bit stays");
        own_payload_type(&mut [0x80], 100);
    }

    #[test]
    fn only_a_realtime_stream_gets_a_thread_priority_and_only_a_valid_one() {
        let speech = cfg(Codec::Opus, true);
        assert_eq!(realtime_thread_prio(&speech, None), None);
        assert_eq!(realtime_thread_prio(&speech, Some(" 5 ")), Some(5));
        assert_eq!(realtime_thread_prio(&speech, Some("0")), None);
        assert_eq!(realtime_thread_prio(&speech, Some("100")), None);
        assert_eq!(realtime_thread_prio(&speech, Some("-1")), None);
        assert_eq!(realtime_thread_prio(&speech, Some("high")), None);
        assert_eq!(
            realtime_thread_prio(&cfg(Codec::AacLc, false), Some("5")),
            None
        );
    }

    #[test]
    fn only_a_buffered_media_stream_decodes_ahead_and_only_when_asked() {
        let music = cfg(Codec::AacLc, false);
        assert_eq!(media_pace(&music, None, Some("4")), None);
        for bad in ["", "0", "99", "801", "x"] {
            assert_eq!(media_pace(&music, Some(bad), None), None, "{bad}");
        }
        assert_eq!(
            media_pace(&music, Some(" 400 "), Some("4")),
            Some(MediaPace {
                ahead_ms: 400,
                prio: Some(4)
            })
        );
        for bad in [None, Some("0"), Some("100"), Some("high")] {
            let pace = media_pace(&music, Some("400"), bad).expect("still ahead");
            assert_eq!(pace.prio, None);
        }
        // Low latency, a paced feed, and streams with no jitter buffer to work ahead of.
        assert_eq!(
            media_pace(&cfg(Codec::Opus, true), Some("400"), Some("4")),
            None
        );
        let mut paced = cfg(Codec::AacLc, false);
        paced.paced = true;
        assert_eq!(media_pace(&paced, Some("400"), None), None);
        for codec in [Codec::Pcm, Codec::PcmLe, Codec::AacRaw] {
            assert_eq!(media_pace(&cfg(codec, false), Some("400"), None), None);
        }
    }

    #[test]
    fn the_decoded_queue_sits_between_the_decoder_and_the_clock() {
        let music = cfg(Codec::AacLc, false);
        let desc = |media| desc_paced(&music, "audio/x-raw", "audioresample", None, None, media);
        let before = desc(None);
        assert!(!before.contains("name=ahead"), "{before}");
        assert!(
            before.contains("audioconvert name=decoded ! clocksync sync=true ! volume"),
            "{before}"
        );
        let ahead = desc(media_pace(&music, Some("400"), None));
        assert_eq!(
            ahead.replace(
                "queue name=ahead max-size-buffers=0 max-size-bytes=0 max-size-time=400000000 ! ",
                ""
            ),
            before,
            "nothing else changes"
        );
        assert!(
            ahead.contains("max-size-time=400000000 ! clocksync sync=true ! volume"),
            "{ahead}"
        );
        assert_eq!(ahead.matches(" ! ").count(), ahead.matches('!').count());
    }

    #[test]
    fn a_media_stream_raises_the_threads_after_its_decoder_only() {
        let media = Some(MediaPace {
            ahead_ms: 400,
            prio: Some(4),
        });
        assert_eq!(thread_prio(None, media, "ahead"), Some(4));
        assert_eq!(thread_prio(None, media, "out"), Some(4));
        assert_eq!(thread_prio(None, media, "rtpjitterbuffer0"), None);
        assert_eq!(thread_prio(None, media, "src"), None);
        assert_eq!(thread_prio(None, None, "out"), None);
        // A low-latency stream raises them all.
        assert_eq!(thread_prio(Some(5), None, "rtpjitterbuffer0"), Some(5));
    }

    #[test]
    fn the_pipewire_loop_is_raised_only_to_a_valid_priority() {
        assert_eq!(pw_loop_prio(None), None);
        assert_eq!(pw_loop_prio(Some("")), None);
        assert_eq!(pw_loop_prio(Some("0")), None);
        assert_eq!(pw_loop_prio(Some("100")), None);
        assert_eq!(pw_loop_prio(Some(" 12 ")), Some(12));
    }

    /// `realtime::leave` relies on it: the message comes from the thread that
    /// ran the task, before the state change that ends the task returns.
    #[test]
    fn every_streaming_thread_says_that_it_leaves() {
        ensure_init();
        let pipeline =
            gst::parse::launch("fakesrc is-live=true do-timestamp=true ! queue ! fakesink")
                .unwrap()
                .downcast::<gst::Pipeline>()
                .unwrap();
        let running: Arc<Mutex<Vec<std::thread::ThreadId>>> = Default::default();
        let seen = Arc::new(AtomicU64::new(0));
        let (threads, entered) = (running.clone(), seen.clone());
        pipeline.bus().unwrap().set_sync_handler(move |_, msg| {
            if let gst::MessageView::StreamStatus(status) = msg.view() {
                let mut threads = threads.lock().unwrap();
                let me = std::thread::current().id();
                match status.get().0 {
                    gst::StreamStatusType::Enter => {
                        entered.fetch_add(1, Ordering::Relaxed);
                        threads.push(me);
                    }
                    gst::StreamStatusType::Leave => threads.retain(|t| *t != me),
                    _ => {}
                }
            }
            gst::BusSyncReply::Drop
        });
        let _ = pipeline.set_state(gst::State::Playing);
        let until = Instant::now() + Duration::from_secs(5);
        while seen.load(Ordering::Relaxed) < 2 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(running.lock().unwrap().len(), 2, "source and queue");
        let _ = pipeline.set_state(gst::State::Null);
        assert!(running.lock().unwrap().is_empty());
    }

    #[test]
    fn the_threads_are_promoted_unless_turned_off() {
        assert!(promotes_threads(None));
        assert!(promotes_threads(Some("1")));
        assert!(!promotes_threads(Some(" 0 ")));
    }

    #[test]
    fn an_output_is_parked_paused_only_when_asked() {
        assert!(!park_paused(None));
        assert!(!park_paused(Some("")));
        assert!(!park_paused(Some("playing")));
        assert!(park_paused(Some("paused")));
        assert!(park_paused(Some(" Paused ")));
    }

    #[test]
    fn a_reused_output_is_flushed_unless_turned_off() {
        assert!(flush_on_reuse(None));
        assert!(flush_on_reuse(Some("1")));
        assert!(flush_on_reuse(Some("")));
        assert!(!flush_on_reuse(Some("0")));
        assert!(!flush_on_reuse(Some(" 0 ")));
    }

    #[test]
    fn a_reused_output_continues_the_sequence_and_moves_the_time_on() {
        let packet = |seq: u16, ts: u32| {
            let mut p = vec![0x80, 96, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0xaa];
            p[2..4].copy_from_slice(&seq.to_be_bytes());
            p[4..8].copy_from_slice(&ts.to_be_bytes());
            p
        };
        let read = |p: &[u8]| {
            (
                u16::from_be_bytes([p[2], p[3]]),
                u32::from_be_bytes([p[4], p[5], p[6], p[7]]),
            )
        };
        let t0 = std::time::Instant::now();
        let mut series = RtpSeries::default();
        let mut a = packet(100, 5000);
        series.apply(&mut a, t0);
        let mut b = packet(101, 5960);
        series.apply(&mut b, t0);
        assert_eq!((read(&a), read(&b)), ((100, 5000), (101, 5960)));

        // The next stream starts where the first did, two seconds later.
        series.rebase = true;
        let later = t0 + std::time::Duration::from_secs(2);
        let mut c = packet(100, 5000);
        series.apply(&mut c, later);
        let mut d = packet(101, 5960);
        series.apply(&mut d, later);
        assert_eq!(read(&c), (102, 5960 + 2 * OPUS_RTP_CLOCK_RATE));
        assert_eq!(read(&d), (103, 5960 + 2 * OPUS_RTP_CLOCK_RATE + 960));
    }

    #[test]
    fn a_bounded_realtime_stream_drops_its_oldest_audio_instead_of_lagging() {
        let speech = cfg(Codec::Opus, true);
        assert_eq!(realtime_max_delay_ms(&speech, None), None);
        assert_eq!(realtime_max_delay_ms(&speech, Some("0")), None);
        assert_eq!(realtime_max_delay_ms(&speech, Some("x")), None);
        assert_eq!(realtime_max_delay_ms(&speech, Some(" 80 ")), Some(80));
        let media = cfg(Codec::AacLc, false);
        assert_eq!(realtime_max_delay_ms(&media, Some("80")), None);

        let unbounded = desc_bounded(&speech, SINK_CAPS, "audioresample", None, None);
        assert!(unbounded.contains("! queue name=out ! "), "{unbounded}");
        assert!(!unbounded.contains("leaky"), "{unbounded}");
        assert!(!unbounded.contains("drop-on-latency"), "{unbounded}");

        let bounded = desc_bounded(&speech, SINK_CAPS, "audioresample", None, Some(80));
        assert!(
            bounded.contains(
                "queue name=out max-size-buffers=0 max-size-bytes=0 max-size-time=80000000 leaky=downstream ! "
            ),
            "{bounded}"
        );
        assert!(
            bounded.contains("rtpjitterbuffer drop-on-latency=true latency="),
            "{bounded}"
        );
        assert_eq!(bounded.matches(" ! ").count(), bounded.matches('!').count());
        // A low-latency PCM stream gets the bounded jitter buffer as well.
        let pcm = desc_bounded(
            &cfg(Codec::Pcm, true),
            SINK_CAPS,
            "audioresample",
            None,
            Some(80),
        );
        assert!(pcm.contains("leaky=downstream"), "{pcm}");
        assert!(
            pcm.contains("rtpjitterbuffer drop-on-latency=true latency="),
            "{pcm}"
        );
        // Buffered PCM (not low latency) still has none.
        let buffered = desc_bounded(
            &cfg(Codec::Pcm, false),
            SINK_CAPS,
            "audioresample",
            None,
            None,
        );
        assert!(!buffered.contains("rtpjitterbuffer"), "{buffered}");
    }

    #[test]
    fn low_latency_pcm_is_depayed_as_l16_after_the_jitter_buffer() {
        let call = cfg(Codec::Pcm, true);
        let e = elements(&pipeline_desc(&call));
        assert_eq!(e[1], "rtpjitterbuffer");
        assert_eq!(e[2], "rtpL16depay");
        assert!(pcm_jitter_with(&call, None));
        assert!(!pcm_jitter_with(&call, Some("0")));
        assert!(!pcm_jitter_with(&cfg(Codec::Pcm, false), None));
        assert!(!pcm_jitter_with(&cfg(Codec::PcmLe, true), None));
        ensure_init();
        let caps = l16_rtp_caps(100, 24000, 1);
        assert!(caps.contains("encoding-name=(string)L16"), "{caps}");
        assert!(caps.contains("clock-rate=(int)24000"), "{caps}");
        assert!(caps.contains("channels=(int)1"), "{caps}");
        assert!(gst::Caps::from_str(&caps).is_ok(), "{caps}");
    }

    #[test]
    fn opus_depays_and_decodes_as_opus() {
        let desc = pipeline_desc(&cfg(Codec::Opus, false));
        let e = elements(&desc);

        assert!(e.contains(&"rtpopusdepay".to_string()));
        assert!(e.contains(&"opusdec".to_string()));
    }

    #[test]
    fn lpcm_goes_straight_from_the_source_to_the_converter() {
        let desc = pipeline_desc(&cfg(Codec::Pcm, false));
        let e = elements(&desc);

        assert_eq!(e[0], "appsrc");
        assert_eq!(e[1], "audioconvert");
        assert!(!desc.contains("rtpjitterbuffer"));
        assert!(!desc.contains("depay"));
    }

    #[test]
    fn the_jitter_buffer_takes_the_negotiated_depth() {
        let desc = pipeline_desc(&cfg(Codec::AacLc, false));

        assert!(desc.contains("rtpjitterbuffer latency=1000"));
    }

    #[test]
    fn a_depth_below_the_floor_is_raised() {
        let mut c = cfg(Codec::Opus, false);
        c.latency_ms = 10;

        assert!(pipeline_desc(&c).contains("rtpjitterbuffer latency=100"));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_paced_stream_is_not_held_back_again() {
        let mut paced = cfg(Codec::AacRaw, false);
        paced.paced = true;
        let desc = pipeline_desc(&paced);
        assert!(desc.contains("clocksync sync=false"), "{desc}");
        assert!(desc.contains("buffer-time=40000"), "{desc}");
        let music = pipeline_desc(&cfg(Codec::AacRaw, false));
        assert!(music.contains("clocksync sync=true"), "{music}");
    }

    #[test]
    fn the_target_is_what_the_stream_is_held_at() {
        assert_eq!(target_ms(&cfg(Codec::AacLc, false)), Some(1000));
        let mut siri = cfg(Codec::Opus, false);
        siri.latency_ms = 80;
        assert_eq!(target_ms(&siri), Some(JITTER_MIN_MS));
        let mut paced = cfg(Codec::AacRaw, false);
        assert_eq!(target_ms(&paced), None);
        paced.paced = true;
        paced.latency_ms = 200;
        assert_eq!(target_ms(&paced), Some(200));
        assert_eq!(target_ms(&cfg(Codec::Pcm, false)), None);
    }

    #[test]
    fn a_realtime_sink_keeps_its_own_ring_and_no_audio_is_thrown_away() {
        // OpenP2000: upstream gives the low-latency sink a 40 ms ring; the fork
        // keeps the sink's own ring, tuned per host with
        // LIVI_AUDIO_REALTIME_SINK_ARGS (the ring the P2000 runs with).
        let music = pipeline_desc(&cfg(Codec::AacLc, false));
        assert!(music.contains("buffer-time=300000"));
        let realtime = pipeline_desc(&cfg(Codec::AacLc, true));
        assert!(!realtime.contains("buffer-time=300000"));
        assert!(!realtime.contains("leaky"));
        let mut paced = cfg(Codec::AacRaw, false);
        paced.paced = true;
        assert!(pipeline_desc(&paced).contains("buffer-time=40000"));
    }

    #[test]
    fn the_servo_glides_toward_the_target() {
        let ms = std::time::Duration::from_millis;
        let mut servo = Servo::new(50.0);
        assert_eq!(servo.step(ms(52), 480), 0);
        assert_eq!(servo.rate, 0.0);

        let mut servo = Servo::new(50.0);
        servo.step(ms(600), 480);
        assert!(
            servo.rate < 0.0 && servo.rate >= -0.000_05,
            "one buffer moves the speed only a little: {}",
            servo.rate
        );
        let dropped: i32 = (0..300).map(|_| servo.step(ms(600), 480)).sum();
        assert_eq!(servo.rate, -SERVO_MAX_RATE, "capped at 1 %");
        assert!((-1100..-900).contains(&dropped), "{dropped}");

        let mut servo = Servo::new(50.0);
        let added: i32 = (0..300).map(|_| servo.step(ms(20), 480)).sum();
        assert!(added > 0, "below the target it slows down");

        let mut servo = Servo::new(50.0);
        servo.step(ms(50), 480);
        servo.step(ms(100), 480);
        assert_eq!(
            servo.rate, 0.0,
            "one outlier only moves the average a little"
        );
    }

    #[test]
    fn a_nudge_stretches_the_buffer_evenly() {
        ensure_init();
        let frame = |l: i16, r: i16| [l.to_le_bytes(), r.to_le_bytes()].concat();
        let input = [
            frame(0, 0),
            frame(100, -100),
            frame(200, -200),
            frame(300, -300),
        ]
        .concat();
        let bytes = |b: gst::Buffer| b.map_readable().unwrap().as_slice().to_vec();

        let added = bytes(nudge(gst::Buffer::from_slice(input.clone()), 1));
        let expected = [
            frame(0, 0),
            frame(80, -80),
            frame(160, -160),
            frame(240, -240),
            frame(300, -300),
        ];
        assert_eq!(added, expected.concat());
        let dropped = bytes(nudge(gst::Buffer::from_slice(input), -1));
        assert_eq!(
            dropped,
            [frame(0, 0), frame(133, -133), frame(267, -267)].concat()
        );
    }

    #[test]
    fn opus_caps_always_name_the_48k_rtp_clock() {
        let mut c = cfg(Codec::Opus, true);
        c.clock_rate = 24000;
        assert_eq!(opus_sender_clock_rate(&c), 24000);
        assert_eq!(opus_timestamp_scale(opus_sender_clock_rate(&c)), 2);
        assert!(
            rtp_caps(c.codec, c.payload_type, OPUS_RTP_CLOCK_RATE, c.channels)
                .contains("clock-rate=48000")
        );
    }

    #[test]
    fn a_music_stream_keeps_the_negotiated_jitter_depth() {
        assert_eq!(jitter_latency_ms(&cfg(Codec::AacLc, false)), 1000);
    }

    #[test]
    fn the_desc_never_carries_the_device_string() {
        let mut c = cfg(Codec::Opus, false);
        c.device =
            Some("AppleUSBAudioEngine:Unknown Manufacturer:USB PnP Audio Device:131200:1".into());

        let desc = pipeline_desc(&c);
        assert!(desc.contains(&format!("name={SINK_NAME}")), "desc = {desc}");
        assert!(!desc.contains("unique-id="), "desc = {desc}");
        assert!(!desc.contains(" device="), "desc = {desc}");
        assert!(
            !desc.contains("USB PnP"),
            "device string leaked into desc: {desc}"
        );
    }

    #[test]
    fn every_link_carries_a_space_on_both_sides() {
        let desc = pipeline_desc(&cfg(Codec::AacLc, false));

        assert_eq!(desc.matches(" ! ").count(), desc.matches('!').count());
    }

    #[test]
    fn dab_units_go_through_faad_with_their_own_timestamps() {
        let desc = pipeline_desc(&cfg(Codec::AacRaw, false));
        assert!(desc.contains("do-timestamp=false"));
        assert_eq!(&elements(&desc)[..3], ["appsrc", "aacparse", "faad"]);
        assert!(pipeline_desc(&cfg(Codec::Opus, false)).contains("do-timestamp=true"));
    }

    #[test]
    fn unit_duration_follows_the_core_rate_and_frame_length() {
        assert_eq!(
            unit_duration(&[0x13, 0x14, 0x56, 0xe5, 0x98]).mseconds(),
            40
        );
        assert_eq!(unit_duration(&[0x11, 0x94]).mseconds(), 20);
        assert_eq!(unit_duration(&[]).mseconds(), 40);
    }
}
