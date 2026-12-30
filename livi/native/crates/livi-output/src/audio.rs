// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use super::*;
use livi_output_proto::audio;

/// OpenP2000: how long an audio stream's answer waits for its output (`late`).
fn start_wait() -> std::time::Duration {
    crate::late::start_wait(std::env::var("LIVI_AUDIO_START_WAIT_MS").ok().as_deref())
}

/// OpenP2000: a media stream's answer does not wait for its output (`late::answer_first`); a
/// low-latency stream (Siri, calls) waits as before.
fn answer_wait(realtime: Option<bool>) -> std::time::Duration {
    if realtime != Some(true)
        && crate::late::answer_first(std::env::var("LIVI_AUDIO_ANSWER_FIRST").ok().as_deref())
    {
        return std::time::Duration::ZERO;
    }
    start_wait()
}

impl<O: Outside> Host<O> {
    pub(super) fn open_audio(&mut self, id: u32, rest: &[u8]) {
        let Some((open, key)) = audio::parse_audio_open(rest) else {
            eprintln!("livi: audio 0x{id:x} open is malformed");
            return;
        };
        // OpenP2000: when the command was taken up, for the answer's line below.
        let asked = std::time::Instant::now();
        let fed = open.fed;
        let resend_port = open.resend_port;
        let cfg = AudioConfig {
            codec: open.codec,
            payload_type: open.payload_type,
            clock_rate: open.clock_rate,
            channels: open.channels,
            latency_ms: open.latency_ms,
            realtime: open.realtime,
            paced: open.paced,
            device: Some(open.device).filter(|d| !d.is_empty()),
            key,
            codec_data: if open.codec == audio::AudioCodec::AacRaw {
                audio::aac_raw_asc(&key).to_vec()
            } else {
                Vec::new()
            },
        };

        // OpenP2000: when the command was taken up, on the clock of core's log.
        let asked_up = crate::startlog::uptime_precise();
        let Some(speaker) = self.fresh_speaker(&cfg, None) else {
            eprintln!("livi: create audio 0x{id:x} FAILED");
            return;
        };
        if self.muted {
            speaker.set_volume(0.0, 0);
        }
        let speaker = Output::new(speaker);

        let active = Arc::new(AtomicBool::new(false));
        let feed = AudioFeed::<O> {
            speaker: speaker.clone(),
            wire: self.wire.clone(),
            id,
            active: active.clone(),
        };
        let (ears, data_port, control_port) = if fed {
            (None, 0, 0)
        } else {
            match self
                .outside
                .listen_audio(cfg.key, Box::new(feed), resend_port)
            {
                Some((ears, data, control)) => (Some(ears), data, control),
                None => return,
            }
        };
        // OpenP2000: the answer is only the two ports, so they are bound while the output is
        // still being built (it starts on a thread of its own); only then is it waited for, a
        // short time (LIVI_AUDIO_START_WAIT_MS), and for a media stream not at all
        // (`answer_wait`): it is answered now and its output takes over when it is ready.
        let bound_ms = asked.elapsed().as_millis();
        if !speaker.get().settle(answer_wait(cfg.realtime)) {
            eprintln!("livi: create audio 0x{id:x} FAILED");
            return;
        }
        let speaker_ms = asked.elapsed().as_millis();

        self.audio.borrow_mut().insert(
            id,
            AudioStream {
                speaker,
                cfg,
                level: None,
                active,
                told_delay_ms: None,
                smoothed_delay_ms: None,
                activated: 0,
                smoothed_ahead_ms: None,
                _ears: ears,
            },
        );
        let mut ports = data_port.to_le_bytes().to_vec();
        ports.extend_from_slice(&control_port.to_le_bytes());
        let write_from = asked.elapsed().as_millis();
        self.wire.reply(REPLY_AUDIO_PORTS, id, &ports);
        let written = asked.elapsed().as_millis();
        // OpenP2000: one line per audio stream (core logs when it asked): the wait before this
        // command was taken up is core's wait less this one. The stamps say when it was taken
        // up, the sockets were bound, the output wait ended and the answer was written to core.
        eprintln!(
            "[output] audio stream 0x{id:x} ({:?}) answered: ports {data_port}/{control_port} in {written} ms, output {speaker_ms} ms (uptime {}); asked at {asked_up}, sockets bound +{bound_ms} ms, write +{write_from}..+{written} ms",
            open.codec,
            crate::startlog::uptime_precise()
        );
    }

    pub(super) fn set_audio_output(&mut self, rest: &[u8]) {
        let device = match core::str::from_utf8(rest) {
            Ok("") | Err(_) => None,
            Ok(name) => Some(name.to_owned()),
        };
        for (id, a) in self.audio.borrow_mut().iter_mut() {
            if a.cfg.device == device {
                continue;
            }
            let before = std::mem::replace(&mut a.cfg.device, device.clone());
            let Some(speaker) = self
                .fresh_speaker(&a.cfg, a.level)
                .filter(|s| s.settle(start_wait()))
            else {
                eprintln!("livi: audio 0x{id:x} cannot move to {device:?}, it stays");
                a.cfg.device = before;
                continue;
            };
            a.speaker.replace(speaker);
        }
    }

    pub(super) fn fresh_speaker(
        &self,
        cfg: &AudioConfig,
        level: Option<f64>,
    ) -> Option<O::Speaker> {
        let speaker = self.outside.create_speaker(cfg)?;
        if let Some(level) = level {
            speaker.set_volume(if self.muted { 0.0 } else { level }, 0);
        }
        if self.eq.is_some() {
            speaker.set_eq(self.eq.as_ref());
        }
        if self.visualizer_enabled {
            speaker.set_visualizer_enabled(true);
        }
        Some(speaker)
    }

    pub(super) fn open_uplink(&mut self, id: u32, rest: &[u8]) {
        let Some((open, key)) = audio::parse_mic_open(rest) else {
            eprintln!("livi: microphone 0x{id:x} open is malformed");
            return;
        };
        let cfg = UplinkConfig {
            codec: if open.pcm {
                UplinkCodec::Pcm
            } else {
                UplinkCodec::Opus
            },
            payload_type: open.payload_type,
            sample_rate: open.sample_rate,
            channels: open.channels,
            bitrate: open.bitrate,
            frame_ms: open.frame_ms,
            port: open.port,
            key,
            phone: open.phone,
            device: Some(open.device).filter(|d| !d.is_empty()),
        };

        match self.outside.open_uplink(cfg) {
            Some(uplink) => {
                self.uplinks.insert(id, uplink);
            }
            None => eprintln!("livi: open microphone 0x{id:x} FAILED"),
        }
    }
    pub(super) fn open_tap(&mut self, id: u32, rest: &[u8]) {
        const FIXED: usize = 6;
        if rest.len() < FIXED {
            return;
        }
        let device_len = usize::from(rest[FIXED - 1]);
        if rest.len() < FIXED + device_len {
            return;
        }
        let (device, path) = rest[FIXED..].split_at(device_len);
        let Ok(path) = core::str::from_utf8(path) else {
            return;
        };
        let cfg = TapConfig {
            sample_rate: u32::from_le_bytes(rest[0..4].try_into().unwrap()),
            channels: rest[4],
            device: match core::str::from_utf8(device) {
                Ok("") | Err(_) => None,
                Ok(name) => Some(name.to_owned()),
            },
            path: path.to_owned(),
        };
        match self.outside.open_tap(cfg) {
            Some(tap) => {
                self.taps.insert(id, tap);
            }
            None => eprintln!("livi: open microphone tap 0x{id:x} FAILED"),
        }
    }

    pub(super) fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        for a in self.audio.borrow().values() {
            let level = if muted { 0.0 } else { a.level.unwrap_or(1.0) };
            a.speaker.get().set_volume(level, 0);
        }
        for (id, p) in &self.url_players {
            p.set_muted(muted || self.url_muted.contains(id));
        }
    }

    pub(super) fn set_eq(&mut self, rest: &[u8]) {
        let Some(profile) = livi_output_proto::eq::parse(rest) else {
            eprintln!("livi: eq is malformed");
            return;
        };
        self.eq = profile;
        for a in self.audio.borrow().values() {
            a.speaker.get().set_eq(self.eq.as_ref());
        }
    }

    pub(super) fn set_visualizer_enabled(&mut self, on: bool) {
        self.visualizer_enabled = on;
        self.spectrum.clear();
        for a in self.audio.borrow().values() {
            a.speaker.get().set_visualizer_enabled(on);
        }
    }

    pub fn pump_visualizer(&mut self) {
        if !self.visualizer_enabled {
            return;
        }
        for (id, a) in self.audio.borrow().iter() {
            if let Some((samples, rate)) = a.speaker.get().take_visualizer() {
                self.spectrum.push(*id, rate, &samples);
            }
        }
        if let Some(bands) = self.spectrum.pump() {
            let payload: Vec<u8> = bands.iter().flat_map(|b| b.to_le_bytes()).collect();
            self.wire.reply(REPLY_VISUALIZER, 0, &payload);
        }
    }

    pub fn pump_audio_delays(&self) {
        for (id, a) in self.audio.borrow_mut().iter_mut() {
            let Some(now) = a.speaker.get().output_delay_ms() else {
                continue;
            };
            let smoothed = a
                .smoothed_delay_ms
                .map_or(f64::from(now), |s| s + DELAY_WEIGHT * (f64::from(now) - s));
            a.smoothed_delay_ms = Some(smoothed);
            let ms = smoothed.round() as u32;
            if a.told_delay_ms
                .is_some_and(|told| told.abs_diff(ms) < DELAY_STEP_MS)
            {
                continue;
            }
            a.told_delay_ms = Some(ms);
            self.wire.reply(REPLY_AUDIO_DELAY, *id, &ms.to_le_bytes());
        }
    }

    pub fn pump_audio_info(&self) {
        let mut streams = self.audio.borrow_mut();
        let heard = streams
            .iter_mut()
            .filter(|(_, a)| a.active.load(Ordering::Relaxed))
            .max_by_key(|(_, a)| a.activated);
        let info = heard.and_then(|(id, a)| {
            let speaker = a.speaker.get();
            let now = f64::from(speaker.ahead_ms()?);
            let smoothed = a
                .smoothed_ahead_ms
                .map_or(now, |s| s + DELAY_WEIGHT * (now - s));
            a.smoothed_ahead_ms = Some(smoothed);
            let (rate, channels) = speaker
                .decoded()
                .unwrap_or((a.cfg.clock_rate, a.cfg.channels));
            let info = audio::AudioInfo {
                codec: a.cfg.codec,
                realtime: a.cfg.realtime,
                rate,
                channels,
                ahead_ms: smoothed.round() as u32,
                target_ms: speaker.target_ms(),
            };
            Some((*id, info))
        });
        let mut told = self.told_info.borrow_mut();
        let same = match (&*told, &info) {
            (None, None) => true,
            (Some((was_id, was)), Some((id, now))) => {
                was_id == id
                    && audio::AudioInfo {
                        ahead_ms: was.ahead_ms,
                        ..*now
                    } == *was
                    && was.ahead_ms.abs_diff(now.ahead_ms) < DELAY_STEP_MS
            }
            _ => false,
        };
        if same {
            return;
        }
        match &info {
            Some((id, i)) => self
                .wire
                .reply(REPLY_AUDIO_INFO, *id, &audio::encode_audio_info(i)),
            None => self.wire.reply(REPLY_AUDIO_INFO, 0, &[]),
        }
        *told = info;
    }

    pub fn pump_url_status(&self) {
        let report = |id: u32, tags: Option<audio::FileTags>, status: UrlStatus| {
            if let Some(tags) = tags {
                self.wire
                    .reply(REPLY_FILE_TAGS, id, &audio::file_tags_body(&tags));
            }
            self.wire
                .reply(REPLY_URL_STATUS, id, &url_status_body(&status));
        };
        for (id, p) in &self.url_players {
            report(*id, p.take_tags(), p.status());
        }
        for (id, p) in &self.files {
            report(*id, p.take_tags(), p.status());
        }
    }

    pub(super) fn open_file(&mut self, id: u32, rest: &[u8]) {
        let Some((from, uri)) = audio::parse_file_body(rest) else {
            eprintln!("livi: file 0x{id:x} open is malformed");
            return;
        };
        self.files.remove(&id);
        let Some((speaker, active)) = self
            .audio
            .borrow()
            .get(&id)
            .map(|a| (a.speaker.clone(), a.active.clone()))
        else {
            eprintln!("livi: file 0x{id:x} has no audio stream");
            return;
        };
        let push = Box::new(move |pcm: &[u8]| {
            if active.load(Ordering::Relaxed) {
                speaker.get().push_samples(pcm);
            }
        });
        match self.outside.open_file(&uri, from, push) {
            Some(player) => {
                self.files.insert(id, player);
            }
            None => eprintln!("livi: file 0x{id:x} {uri} FAILED"),
        }
    }
}
