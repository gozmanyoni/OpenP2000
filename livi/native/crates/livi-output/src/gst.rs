// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use livi_audio::file::FileDecoder;
use livi_audio::player::uplink::{self, SocketTap, Uplink, UplinkConfig as UplinkPipeline};
use livi_audio::player::{Config as AudioPipeline, Player as AudioPipelinePlayer};
use livi_audio::stream::AudioSink;
use livi_output_proto::{Decoders, Probe};
use livi_screen_stream::ScreenSink;

use crate::late::Late;
use crate::{AudioConfig, MediaSink, Outside, Speaker, TapConfig, UplinkConfig, VideoCodec};

#[cfg_attr(in_process, path = "gst/in_process.rs")]
#[cfg_attr(ui_video, path = "gst/ui.rs")]
#[cfg_attr(not(any(ui_video, in_process)), path = "gst/linux.rs")]
mod platform;
#[cfg(not(ui_video))]
mod players;

pub struct Tap(#[allow(dead_code)] SocketTap);

pub struct Ears(#[allow(dead_code)] livi_screen_stream::receiver::ScreenReceiver);

pub struct AudioEars(#[allow(dead_code)] livi_audio::stream::receiver::AudioReceiver);

pub struct FeedEars(#[allow(dead_code)] crate::feed::FeedListener);

impl Speaker for AudioPipelinePlayer {
    fn push_rtp(&self, rtp: &[u8]) {
        AudioPipelinePlayer::push_rtp(self, rtp);
    }

    fn push_samples(&self, samples: &[u8]) {
        AudioPipelinePlayer::push_samples(self, samples);
    }

    fn set_volume(&self, level: f64, ms: u64) {
        AudioPipelinePlayer::set_volume(self, level, ms)
    }

    fn set_eq(&self, profile: Option<&livi_output_proto::eq::Profile>) {
        AudioPipelinePlayer::set_eq(self, profile)
    }

    fn set_visualizer_enabled(&self, on: bool) {
        AudioPipelinePlayer::set_visualizer_enabled(self, on)
    }

    fn take_visualizer(&self) -> Option<(Vec<u8>, u32)> {
        AudioPipelinePlayer::take_visualizer(self)
    }

    fn output_delay_ms(&self) -> Option<u32> {
        AudioPipelinePlayer::output_delay(self).and_then(|d| u32::try_from(d.as_millis()).ok())
    }

    fn ahead_ms(&self) -> Option<u32> {
        AudioPipelinePlayer::ahead(self).and_then(|d| u32::try_from(d.as_millis()).ok())
    }

    fn target_ms(&self) -> Option<u32> {
        AudioPipelinePlayer::target_ms(self)
    }

    fn decoded(&self) -> Option<(u32, u8)> {
        AudioPipelinePlayer::decoded(self)
    }
}

impl crate::FilePlay for FileDecoder {
    fn take_tags(&self) -> Option<livi_output_proto::audio::FileTags> {
        FileDecoder::take_tags(self)
    }

    fn status(&self) -> crate::UrlStatus {
        FileDecoder::status(self)
    }
}

pub struct Gst;

impl Outside for Gst {
    fn prepare(&self) {
        // On a thread of its own: loading the plugins reads megabytes from slow storage, and
        // the commands behind this one (the phone's screen receiver, which is answered
        // within a time limit) must not wait for it. GStreamer loads plugins under its own
        // lock, so a pipeline built meanwhile is safe. Without the thread, load here.
        // OpenP2000: on its thread, the audio part waits for a starting video and for any
        // audio output's build, and loads the AAC decoder last (`preload`). Started once: the
        // session's start asks again.
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        if std::thread::Builder::new()
            .name("gst-prepare".into())
            .spawn(|| {
                prepare_video_first();
                let nice =
                    crate::preload::nice(std::env::var("LIVI_GST_PREPARE_NICE").ok().as_deref());
                if crate::preload::lower_this_thread(nice) {
                    eprintln!(
                        "[gst_video] preload: audio part at nice {nice} (uptime {})",
                        crate::startlog::uptime_precise()
                    );
                }
                livi_video_player::prepare_with(&crate::preload::before);
                crate::preload::preload_done();
            })
            .is_err()
        {
            prepare_video_first();
            livi_video_player::prepare();
        }
    }

    type Plane = platform::Plane;
    type UrlPlayer = platform::Url;
    type FilePlayer = FileDecoder;

    fn open_file(&self, uri: &str, from: f64, push: livi_audio::file::Push) -> Option<FileDecoder> {
        FileDecoder::open(uri, from, push)
    }
    type Camera = platform::Camera;
    type Ears = Ears;
    type Speaker = Late<AudioPipelinePlayer>;
    type AudioEars = AudioEars;
    type Uplink = Uplink;
    type Tap = Tap;

    fn open_tap(&self, cfg: TapConfig) -> Option<Tap> {
        SocketTap::open(
            &cfg.path,
            cfg.sample_rate,
            cfg.channels,
            cfg.device.as_deref(),
            "tap",
        )
        .map(Tap)
    }

    fn create_plane(
        &self,
        id: u32,
        codec: VideoCodec,
        codec_data: &[u8],
    ) -> Option<platform::Plane> {
        platform::create_plane(id, codec, codec_data)
    }

    fn open_camera(&self, id: u32, order: &crate::CameraOrder) -> Option<platform::Camera> {
        platform::open_camera(id, order)
    }

    fn watch_cameras(&self, report: Box<dyn Fn(Vec<crate::CameraSeen>) + Send>) {
        livi_video_player::watch_cameras(report);
    }

    fn play_url(&self, id: u32, url: &str, audio_device: &str) -> Option<platform::Url> {
        platform::play_url(id, url, audio_device)
    }

    fn listen(&self, key: [u8; 32], sink: Box<dyn ScreenSink>) -> Option<(Ears, u16)> {
        match livi_screen_stream::receiver::ScreenReceiver::new(key, sink) {
            Ok((r, port)) => Some((Ears(r), port)),
            Err(e) => {
                eprintln!("[cp_screen] cannot listen: {e}");
                None
            }
        }
    }

    fn open_uplink(&self, cfg: UplinkConfig) -> Option<Uplink> {
        let uplink = Uplink::new(UplinkPipeline {
            codec: cfg.codec,
            payload_type: cfg.payload_type,
            sample_rate: cfg.sample_rate,
            channels: cfg.channels,
            bitrate: cfg.bitrate,
            frame_ms: cfg.frame_ms,
            key: cfg.key,
            device: cfg.device,
            phone: cfg.phone,
            port: cfg.port,
            label: String::from("mic"),
        })?;
        uplink.start();
        Some(uplink)
    }

    fn create_speaker(&self, cfg: &AudioConfig) -> Option<Late<AudioPipelinePlayer>> {
        let pipeline = AudioPipeline {
            codec: cfg.codec,
            payload_type: cfg.payload_type,
            clock_rate: cfg.clock_rate,
            channels: cfg.channels,
            latency_ms: cfg.latency_ms,
            realtime: cfg.realtime == Some(true),
            paced: cfg.paced,
            device: cfg.device.clone(),
            label: format!("{:?}", cfg.codec),
            codec_data: cfg.codec_data.clone(),
        };
        let prewarm = cfg.realtime != Some(true)
            && !cfg.paced
            && cfg.codec == livi_audio::stream::Codec::AacLc;
        // OpenP2000: built and started off the command loop (see `late`); the loop binds the
        // stream's sockets meanwhile and then waits for it a short time only (`settle`). A
        // media stream holds about 4 s meanwhile, a low-latency one 64 packets as before.
        let label = pipeline.label.clone();
        let hold = if cfg.realtime == Some(true) {
            crate::late::Hold::LOW_LATENCY
        } else {
            // the settle's cap on top: its packets are held as well (`audio_gate`)
            crate::late::Hold::media_from_env_plus(
                crate::audio_gate::Settle::from_env().extra_hold(),
            )
        };
        let realtime = cfg.realtime == Some(true);
        // OpenP2000: while a video's start is in progress, the media output's build waits for it
        // and the preload with it (`audio_gate::defer_for_settle`); the ask's release of the AAC
        // decoder then comes with the build.
        // OpenP2000: from this ask until the output is built (and started, or given up), the
        // preload loads nothing: it would load the same decoder and sink beside the build (run24:
        // it resumed 36 ms after the build began, in the gap between the settle and the build's
        // own hold, and ran alongside it).
        let pending = crate::preload::deferred();
        if !realtime && cfg.codec == livi_audio::stream::Codec::AacLc {
            // OpenP2000: the preload loads the AAC decoder now, even while a video starts.
            crate::preload::aac_asked();
        }
        Late::spawn(&label, hold, move || {
            // OpenP2000: on this thread, not the command loop: a media output is not built
            // while a video stream starts, no output before the audio server is up, and a
            // media output that fails is tried again (`audio_gate`).
            crate::audio_gate::defer_for_video(&pipeline.label, realtime);
            crate::audio_gate::defer_for_settle(&pipeline.label, realtime);
            // held through the audio server's wait, the build and any second try
            let _pending = pending;
            let tries = crate::audio_gate::build_tries_for(realtime);
            let pause = crate::audio_gate::RETRY_PAUSE;
            let player = crate::audio_gate::tries(&pipeline.label, tries, pause, || {
                crate::audio_gate::wait_for_audio_server(&pipeline.label);
                // OpenP2000: the preload loads nothing new while this builds (`preload`).
                let _building = crate::preload::building(&pipeline.label);
                let asked = std::time::Instant::now();
                let player = AudioPipelinePlayer::new(&pipeline);
                let built = asked.elapsed();
                let player = player?;
                player.start();
                // OpenP2000: one line per output, to tell a slow pipeline build from a slow
                // start (the sink connecting to the audio server).
                eprintln!(
                    "[cp_audio:{}] output built in {} ms, started in {} ms (uptime {})",
                    pipeline.label,
                    built.as_millis(),
                    (asked.elapsed() - built).as_millis(),
                    crate::startlog::uptime()
                );
                Some(player)
            })?;
            if prewarm {
                prewarm_after_first_media(pipeline.device.clone());
            }
            Some(player)
        })
    }

    fn listen_audio(
        &self,
        key: [u8; 32],
        sink: Box<dyn AudioSink + Send>,
        resend_port: u16,
    ) -> Option<(AudioEars, u16, u16)> {
        let stream = livi_audio::stream::AudioStream::new(key, sink);
        match livi_audio::stream::receiver::AudioReceiver::new(stream, resend_port) {
            Ok((r, data, control)) => Some((AudioEars(r), data, control)),
            Err(e) => {
                eprintln!("[cp_audio] cannot listen: {e}");
                None
            }
        }
    }

    type FeedEars = FeedEars;

    fn open_feed(&self, path: &str, sink: Box<dyn MediaSink>) -> Option<FeedEars> {
        match crate::feed::FeedListener::new(path, sink) {
            Ok(l) => Some(FeedEars(l)),
            Err(e) => {
                eprintln!("[feed] cannot listen on {path}: {e}");
                None
            }
        }
    }
}

/// OpenP2000: the elements of the screen's pipeline, the hardware decoder first, loaded before
/// the rest of the preload (`livi_video_player::prepare`, which then finds them loaded). That
/// list loads the decoder last, after a dozen audio elements: on the car (run15) the preload
/// took 4.1 s and was still running at the screen's SETUP, whose answer took 452 ms.
fn video_first(decoder: Option<&str>) -> Vec<&str> {
    decoder
        .into_iter()
        .chain(["h264parse", "appsrc", "queue", "appsink"])
        .collect()
}

/// OpenP2000: `LIVI_GST_PREPARE_VIDEO_FIRST=0` (or `LIVI_GST_PREPARE=0`) turns it off.
fn prepare_video_first() {
    use gstreamer::prelude::PluginFeatureExtManual;
    let off = |name| std::env::var(name).is_ok_and(|v| v.trim() == "0");
    if off("LIVI_GST_PREPARE_VIDEO_FIRST") || off("LIVI_GST_PREPARE") {
        return;
    }
    livi_video_player::ensure_init();
    let started = std::time::Instant::now();
    let sw_only = std::env::var_os("LIVI_GST_SWDEC").is_some();
    let decoder = livi_video::codec::decoder_candidates(VideoCodec::H264, sw_only)
        .iter()
        .filter_map(|name| name.to_str().ok())
        .find(|name| gstreamer::ElementFactory::find(name).is_some());
    let mut loaded = Vec::new();
    for name in video_first(decoder) {
        if gstreamer::ElementFactory::find(name).is_some_and(|f| f.load().is_ok()) {
            loaded.push(name);
        }
    }
    eprintln!(
        "[gst_video] video elements loaded first in {} ms (uptime {}): {}",
        started.elapsed().as_millis(),
        crate::startlog::uptime(),
        loaded.join(" ")
    );
}

/// With the first media stream of a run, build the low-latency outputs ahead (CarPlay's 24 kHz
/// Opus speech stream for Siri; with LIVI_AUDIO_PREWARM_OPUS_RATES also others, e.g. 16000 for
/// calls): on a slow host their start is longer than the head of the first reply. One after the
/// other, on a thread of their own. LIVI_AUDIO_PREWARM=0 turns this off.
fn prewarm_after_first_media(device: Option<String>) {
    static PREWARM: std::sync::Once = std::sync::Once::new();
    if std::env::var("LIVI_AUDIO_PREWARM").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let rates = livi_audio::player::prewarm_opus_rates(
        std::env::var("LIVI_AUDIO_PREWARM_OPUS_RATES")
            .ok()
            .as_deref(),
    );
    // OpenP2000: LIVI_UPLINK_PREWARM=1 (or a device name) also runs the
    // microphone path once, after the outputs (livi_audio uplink::prewarm).
    let mic = uplink::prewarm_device(std::env::var("LIVI_UPLINK_PREWARM").ok().as_deref());
    let mic_rate = rates.first().copied().unwrap_or(24000);
    // OpenP2000: LIVI_AUDIO_PREWARM_DELAY_MS holds the prewarms back (off: at once), out of the
    // first seconds of a session's video.
    let delay =
        crate::late::prewarm_delay(std::env::var("LIVI_AUDIO_PREWARM_DELAY_MS").ok().as_deref());
    // OpenP2000: then each one waits for a calm video and the gap after the one before
    // (`audio_gate::wait_for_calm`). Not at a lower priority: the outputs it builds are kept for
    // Siri and calls, and their threads would inherit it.
    let calm = crate::audio_gate::prewarm_calm();
    let gap = crate::audio_gate::prewarm_gap();
    let steps = rates.len() + usize::from(mic.is_some());
    PREWARM.call_once(|| {
        std::thread::spawn(move || {
            if !delay.is_zero() {
                eprintln!(
                    "[cp_audio] prewarms start in {} ms (uptime {})",
                    delay.as_millis(),
                    crate::startlog::uptime()
                );
                std::thread::sleep(delay);
            }
            let mut step = 0;
            let mut next = |what: &str| {
                if step > 0 && !gap.is_zero() {
                    std::thread::sleep(gap);
                }
                step += 1;
                let (waited, was_calm) =
                    crate::audio_gate::wait_for_calm(calm, crate::audio_gate::CALM_MAX);
                eprintln!(
                    "[cp_audio] prewarm {step} of {steps} ({what}) starts{}{} (uptime {})",
                    if waited.as_millis() > 0 {
                        format!(" after {} ms waiting for a calm video", waited.as_millis())
                    } else {
                        String::new()
                    },
                    if was_calm { "" } else { ", which did not come" },
                    crate::startlog::uptime_precise()
                );
            };
            for clock_rate in rates {
                next(&format!("Opus {clock_rate} Hz"));
                livi_audio::player::prewarm(&AudioPipeline {
                    codec: livi_audio::stream::Codec::Opus,
                    payload_type: 100,
                    clock_rate,
                    channels: 1,
                    latency_ms: 80,
                    realtime: true,
                    paced: false,
                    device: device.clone(),
                    label: "Opus".into(),
                    codec_data: Vec::new(),
                });
            }
            if let Some(device) = mic {
                next("microphone");
                uplink::prewarm(
                    mic_rate,
                    device.as_deref(),
                    std::time::Duration::from_secs(1),
                );
            }
        });
    });
}

pub fn probe() -> Probe {
    livi_video_player::ensure_init();
    let mut probe = Probe::of(|codec| {
        let (hw, sw) = livi_video_player::probe(codec);
        Decoders { hw, sw }
    });
    probe.url = livi_video_player::plays_urls();
    probe
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_preload_loads_the_decoder_first_and_no_audio_before_the_video() {
        assert_eq!(
            super::video_first(Some("v4l2slh264dec")),
            ["v4l2slh264dec", "h264parse", "appsrc", "queue", "appsink"]
        );
        assert_eq!(
            super::video_first(None),
            ["h264parse", "appsrc", "queue", "appsink"]
        );
    }
}
