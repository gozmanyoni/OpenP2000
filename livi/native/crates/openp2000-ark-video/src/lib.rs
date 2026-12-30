// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! H.264 ingress shared by CarPlay and Android Auto, independent of GStreamer.
//!
//! A prepared packet is encoded data, not evidence that an ASIC decoded it.
//! The bounded pool applies backpressure rather than dropping reference frames.

pub mod framing;
pub mod legacy;
pub mod pool;
pub mod presentation;

pub use framing::{AvcConfig, Error, NalSummary, inspect_annex_b};
pub use pool::{FrameToken, InputPool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    CarPlay,
    AndroidAuto,
}

/// Common CP/AA stream ingress. Configuration does not manufacture phone state.
pub struct H264Ingress {
    config: Option<AvcConfig>,
    pool: InputPool,
    waiting_for_idr: bool,
    active_source: Option<Source>,
    maximum_packet: usize,
}

impl H264Ingress {
    pub fn new(slots: usize, maximum_packet: usize) -> Result<Self, Error> {
        Ok(Self {
            config: None,
            pool: InputPool::new(slots, maximum_packet)?,
            waiting_for_idr: true,
            active_source: None,
            maximum_packet,
        })
    }

    /// A changed avcC record requires a new IDR. In-flight input is not reused.
    pub fn configure_carplay(&mut self, avcc: &[u8]) -> Result<(), Error> {
        let config = AvcConfig::parse(avcc, self.maximum_packet)?;
        self.config = Some(config);
        self.waiting_for_idr = true;
        Ok(())
    }

    /// On transport loss, callers must request a fresh keyframe.
    pub fn discontinuity(&mut self) {
        self.waiting_for_idr = true;
    }

    pub fn prepare(
        &mut self,
        source: Source,
        data: &[u8],
        timestamp_ns: u64,
    ) -> Result<FrameToken, Error> {
        let config = &self.config;
        let waiting = self.waiting_for_idr || self.active_source != Some(source);
        let maximum = self.maximum_packet;
        let token = self.pool.prepare_with(source, timestamp_ns, |output| {
            let summary = match source {
                Source::CarPlay => config
                    .as_ref()
                    .ok_or(Error::MissingConfiguration)?
                    .write_annex_b(data, waiting, output)?,
                Source::AndroidAuto => {
                    if data.len() > maximum {
                        return Err(Error::PacketTooLarge);
                    }
                    let summary = inspect_annex_b(data)?;
                    output.clear();
                    output.extend_from_slice(data);
                    summary
                }
            };
            if waiting && summary.has_slice && !summary.has_idr {
                return Err(Error::WaitingForIdr);
            }
            Ok(summary)
        })?;
        if self.pool.metadata(token)?.nals.has_idr {
            self.waiting_for_idr = false;
            self.active_source = Some(source);
        }
        Ok(token)
    }

    pub fn pool(&self) -> &InputPool {
        &self.pool
    }

    pub fn pool_mut(&mut self) -> &mut InputPool {
        &mut self.pool
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Vec<u8> {
        vec![
            1, 66, 0, 30, 0xff, 0xe1, 0, 2, 0x67, 0x42, 1, 0, 2, 0x68, 0xce,
        ]
    }

    #[test]
    fn carplay_and_android_auto_share_the_same_decoder_input() {
        let mut ingress = H264Ingress::new(2, 1024).unwrap();
        ingress.configure_carplay(&config()).unwrap();
        let cp = ingress
            .prepare(Source::CarPlay, &[0, 0, 0, 2, 0x65, 0x88], 42)
            .unwrap();
        let cp_bytes = ingress.pool().bytes(cp).unwrap().to_vec();
        let aa = ingress.prepare(Source::AndroidAuto, &cp_bytes, 43).unwrap();
        assert_eq!(ingress.pool().bytes(aa).unwrap(), cp_bytes);
        assert_eq!(ingress.pool().metadata(cp).unwrap().source, Source::CarPlay);
        assert_eq!(
            ingress.pool().metadata(aa).unwrap().source,
            Source::AndroidAuto
        );
    }

    #[test]
    fn backpressure_does_not_silently_drop_a_reference_frame() {
        let mut ingress = H264Ingress::new(1, 1024).unwrap();
        let first = ingress
            .prepare(Source::AndroidAuto, &[0, 0, 1, 0x65, 0x88], 1)
            .unwrap();
        let delta = [0, 0, 1, 0x41, 0x99];
        assert_eq!(
            ingress.prepare(Source::AndroidAuto, &delta, 2),
            Err(Error::Backpressure)
        );
        ingress.pool_mut().submit(first).unwrap();
        ingress.pool_mut().consumed(first).unwrap();
        let retried = ingress.prepare(Source::AndroidAuto, &delta, 2).unwrap();
        assert_eq!(ingress.pool().bytes(retried).unwrap(), delta);
    }

    #[test]
    fn discontinuity_requires_an_idr_before_more_slices() {
        let mut ingress = H264Ingress::new(2, 1024).unwrap();
        assert_eq!(
            ingress.prepare(Source::AndroidAuto, &[0, 0, 1, 0x41], 0),
            Err(Error::WaitingForIdr)
        );
        let token = ingress
            .prepare(Source::AndroidAuto, &[0, 0, 1, 0x65], 0)
            .unwrap();
        ingress.pool_mut().submit(token).unwrap();
        ingress.pool_mut().consumed(token).unwrap();
        ingress.discontinuity();
        assert_eq!(
            ingress.prepare(Source::AndroidAuto, &[0, 0, 1, 0x41], 1),
            Err(Error::WaitingForIdr)
        );
    }

    #[test]
    fn switching_phone_protocol_cannot_reuse_the_previous_reference_chain() {
        let mut ingress = H264Ingress::new(2, 1024).unwrap();
        ingress.configure_carplay(&config()).unwrap();
        ingress
            .prepare(Source::AndroidAuto, &[0, 0, 1, 0x65], 0)
            .unwrap();
        assert_eq!(
            ingress.prepare(Source::CarPlay, &[0, 0, 0, 1, 0x41], 1),
            Err(Error::WaitingForIdr)
        );
    }
}
