// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::{Error, NalSummary, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameToken {
    slot: usize,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameMetadata {
    pub source: Source,
    pub timestamp_ns: u64,
    pub nals: NalSummary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Free,
    Ready,
    InDecoder,
}

struct Slot {
    generation: u64,
    state: State,
    bytes: Vec<u8>,
    metadata: FrameMetadata,
}

/// Fixed-count encoded-input storage. No frame is silently evicted on overflow.
pub struct InputPool {
    slots: Vec<Slot>,
    maximum_packet: usize,
}

impl InputPool {
    pub fn new(count: usize, maximum_packet: usize) -> Result<Self, Error> {
        if count == 0 || maximum_packet == 0 || count > 16 || maximum_packet > 16 * 1024 * 1024 {
            return Err(Error::PacketTooLarge);
        }
        let mut slots = Vec::with_capacity(count);
        for _ in 0..count {
            slots.push(Slot {
                generation: 0,
                state: State::Free,
                bytes: Vec::with_capacity(maximum_packet),
                metadata: FrameMetadata {
                    source: Source::CarPlay,
                    timestamp_ns: 0,
                    nals: NalSummary::default(),
                },
            });
        }
        Ok(Self {
            slots,
            maximum_packet,
        })
    }

    pub fn store(
        &mut self,
        source: Source,
        timestamp_ns: u64,
        data: &[u8],
        nals: NalSummary,
    ) -> Result<FrameToken, Error> {
        if data.len() > self.maximum_packet {
            return Err(Error::PacketTooLarge);
        }
        self.prepare_with(source, timestamp_ns, |out| {
            out.clear();
            out.extend_from_slice(data);
            Ok(nals)
        })
    }

    pub fn prepare_with(
        &mut self,
        source: Source,
        timestamp_ns: u64,
        write: impl FnOnce(&mut Vec<u8>) -> Result<NalSummary, Error>,
    ) -> Result<FrameToken, Error> {
        let index = self
            .slots
            .iter()
            .position(|slot| slot.state == State::Free)
            .ok_or(Error::Backpressure)?;
        let slot = &mut self.slots[index];
        let nals = match write(&mut slot.bytes) {
            Ok(nals) => nals,
            Err(error) => {
                slot.bytes.clear();
                return Err(error);
            }
        };
        if slot.bytes.len() > self.maximum_packet {
            slot.bytes.clear();
            return Err(Error::PacketTooLarge);
        }
        slot.generation = slot.generation.checked_add(1).ok_or(Error::InvalidToken)?;
        slot.metadata = FrameMetadata {
            source,
            timestamp_ns,
            nals,
        };
        slot.state = State::Ready;
        Ok(FrameToken {
            slot: index,
            generation: slot.generation,
        })
    }

    fn slot(&self, token: FrameToken) -> Result<&Slot, Error> {
        self.slots
            .get(token.slot)
            .filter(|slot| slot.generation == token.generation && slot.state != State::Free)
            .ok_or(Error::InvalidToken)
    }

    fn slot_mut(&mut self, token: FrameToken) -> Result<&mut Slot, Error> {
        self.slots
            .get_mut(token.slot)
            .filter(|slot| slot.generation == token.generation && slot.state != State::Free)
            .ok_or(Error::InvalidToken)
    }

    pub fn bytes(&self, token: FrameToken) -> Result<&[u8], Error> {
        Ok(&self.slot(token)?.bytes)
    }

    pub fn metadata(&self, token: FrameToken) -> Result<FrameMetadata, Error> {
        Ok(self.slot(token)?.metadata)
    }

    pub fn submit(&mut self, token: FrameToken) -> Result<(), Error> {
        let slot = self.slot_mut(token)?;
        if slot.state != State::Ready {
            return Err(Error::InvalidTransition);
        }
        slot.state = State::InDecoder;
        Ok(())
    }

    /// Release only after the decoder has stopped reading this encoded input.
    pub fn consumed(&mut self, token: FrameToken) -> Result<(), Error> {
        let slot = self.slot_mut(token)?;
        if slot.state != State::InDecoder {
            return Err(Error::InvalidTransition);
        }
        slot.state = State::Free;
        slot.bytes.clear();
        Ok(())
    }

    pub fn available(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| slot.state == State::Free)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_flight_input_is_never_reused_and_stale_tokens_are_rejected() {
        let mut pool = InputPool::new(1, 100).unwrap();
        let first = pool
            .store(Source::AndroidAuto, 12, &[1, 2], NalSummary::default())
            .unwrap();
        assert_eq!(pool.consumed(first), Err(Error::InvalidTransition));
        pool.submit(first).unwrap();
        assert_eq!(pool.submit(first), Err(Error::InvalidTransition));
        assert_eq!(
            pool.store(Source::AndroidAuto, 13, &[3], NalSummary::default()),
            Err(Error::Backpressure)
        );
        assert_eq!(pool.bytes(first).unwrap(), [1, 2]);
        pool.consumed(first).unwrap();
        assert_eq!(pool.bytes(first), Err(Error::InvalidToken));
        let second = pool
            .store(Source::AndroidAuto, 14, &[4], NalSummary::default())
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(pool.submit(first), Err(Error::InvalidToken));
        assert_eq!(pool.metadata(second).unwrap().timestamp_ns, 14);
    }

    #[test]
    fn failed_preparation_does_not_occupy_a_slot() {
        let mut pool = InputPool::new(1, 100).unwrap();
        assert_eq!(
            pool.prepare_with(Source::CarPlay, 0, |bytes| {
                bytes.extend_from_slice(&[1, 2]);
                Err(Error::TruncatedNal)
            }),
            Err(Error::TruncatedNal)
        );
        assert_eq!(pool.available(), 1);
    }
}
