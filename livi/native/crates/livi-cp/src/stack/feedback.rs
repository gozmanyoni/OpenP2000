// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use super::*;

impl<M: Media> Conn<M> {
    pub(super) fn audio_started(&mut self, stream: u32, first_sample: u32) {
        let Some(a) = self.audio.iter_mut().find(|a| a.host_stream == stream) else {
            return;
        };
        a.origin = Some((first_sample, Instant::now()));
        let profile = a.profile.clone();
        self.emit(StackEvent::AudioActive {
            profile,
            active: true,
        });
        self.open_planned_mic(stream);
    }

    /// Opens the microphone a stream planned at SETUP. A call waits here (the
    /// caller asks again on its timer) while its echo canceller starts.
    pub(super) fn open_planned_mic(&mut self, stream: u32) {
        self.mic_waiting = None;
        let Some(a) = self.audio.iter_mut().find(|a| a.host_stream == stream) else {
            return;
        };
        if a.mic.is_some() {
            return;
        }
        let Some((key, mut req)) = a.mic_plan.clone() else {
            return;
        };
        if a.profile.kind == AudioKind::Call
            && let Some(call_mic) = self.call_mic.as_mut()
        {
            match call_mic.state() {
                call_mic::CallMicState::Starting => {
                    self.mic_waiting = Some(stream);
                    return;
                }
                call_mic::CallMicState::Ready(device) => req.device = device,
                call_mic::CallMicState::Unavailable => {}
            }
        }
        let (rate, channels) = (req.sample_rate, req.channels);
        a.mic = Some(self.ctx.media.open_mic(key, req));
        self.emit(StackEvent::MicActive {
            active: true,
            rate,
            channels,
        });
    }

    pub(super) fn build_feedback(&self) -> Response {
        if self.audio.is_empty() {
            return status(200);
        }
        let streams = self
            .audio
            .iter()
            .map(|a| {
                let mut s = vec![
                    ("type".to_string(), Value::Int(a.stream_type)),
                    (
                        "sampleRate".to_string(),
                        Value::Int(u64::from(a.sample_rate)),
                    ),
                ];
                if let Some((first, at)) = a.origin {
                    let output = self
                        .ctx
                        .media
                        .audio_output_delay(a.host_stream)
                        .unwrap_or(0);
                    let play = sounding_sample(
                        first,
                        at.elapsed().as_secs_f64(),
                        a.playout_latency_ms + output,
                        a.sample_rate,
                    );
                    let ntp = self
                        .timing
                        .as_ref()
                        .map_or_else(ntp64_now, TimingSync::synced_ntp);
                    s.push(("streamConnectionID".to_string(), a.connection_id.clone()));
                    s.push(("timestamp".to_string(), Value::Int(ntp)));
                    s.push(("timestampRawNs".to_string(), Value::Int(mono_ns())));
                    s.push(("sampleTime".to_string(), Value::Int(u64::from(play))));
                }
                Value::Dict(s)
            })
            .collect();
        plist_response(&dict([("streams", Value::Array(streams))]))
    }
}
