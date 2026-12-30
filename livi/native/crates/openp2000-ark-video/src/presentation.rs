// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Explicit decoded-surface ownership for an asynchronous presenter.
//!
//! This ledger cannot create a release signal the original framebuffer lacks.
//! The backend must call `scanout_retired` only after a verified latch/fence.

use crate::Error;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PictureId(pub u64);

#[derive(Clone, Copy, Debug, Default)]
struct Holds {
    codec_reference: bool,
    queued: bool,
    scanning: bool,
}

/// Tracks presentation and H.264 reference ownership independently.
#[derive(Default)]
pub struct PictureHolds(BTreeMap<PictureId, Holds>);

impl PictureHolds {
    pub fn register(&mut self, id: PictureId, codec_reference: bool) -> Result<(), Error> {
        if self.0.contains_key(&id) {
            return Err(Error::InvalidTransition);
        }
        self.0.insert(
            id,
            Holds {
                codec_reference,
                ..Holds::default()
            },
        );
        Ok(())
    }

    pub fn queue(&mut self, id: PictureId) -> Result<(), Error> {
        let holds = self.0.get_mut(&id).ok_or(Error::InvalidToken)?;
        if holds.queued || holds.scanning {
            return Err(Error::InvalidTransition);
        }
        holds.queued = true;
        Ok(())
    }

    /// A newly decoded picture may supersede queued presentation, not references.
    pub fn discard_queued_presentation(&mut self, id: PictureId) -> Result<(), Error> {
        let holds = self.0.get_mut(&id).ok_or(Error::InvalidToken)?;
        if !holds.queued || holds.scanning {
            return Err(Error::InvalidTransition);
        }
        holds.queued = false;
        Ok(())
    }

    pub fn scanout_started(&mut self, id: PictureId) -> Result<(), Error> {
        let holds = self.0.get_mut(&id).ok_or(Error::InvalidToken)?;
        if !holds.queued || holds.scanning {
            return Err(Error::InvalidTransition);
        }
        holds.queued = false;
        holds.scanning = true;
        Ok(())
    }

    pub fn scanout_retired(&mut self, id: PictureId) -> Result<(), Error> {
        let holds = self.0.get_mut(&id).ok_or(Error::InvalidToken)?;
        if !holds.scanning {
            return Err(Error::InvalidTransition);
        }
        holds.scanning = false;
        Ok(())
    }

    pub fn reference_released(&mut self, id: PictureId) -> Result<(), Error> {
        let holds = self.0.get_mut(&id).ok_or(Error::InvalidToken)?;
        if !holds.codec_reference {
            return Err(Error::InvalidTransition);
        }
        holds.codec_reference = false;
        Ok(())
    }

    pub fn reusable(&self, id: PictureId) -> Result<bool, Error> {
        let holds = self.0.get(&id).ok_or(Error::InvalidToken)?;
        Ok(!holds.codec_reference && !holds.queued && !holds.scanning)
    }

    pub fn retire(&mut self, id: PictureId) -> Result<(), Error> {
        if !self.reusable(id)? {
            return Err(Error::InvalidTransition);
        }
        self.0.remove(&id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_stale_picture_does_not_drop_a_codec_reference() {
        let id = PictureId(1);
        let mut holds = PictureHolds::default();
        holds.register(id, true).unwrap();
        holds.queue(id).unwrap();
        holds.discard_queued_presentation(id).unwrap();
        assert!(!holds.reusable(id).unwrap());
        assert_eq!(holds.retire(id), Err(Error::InvalidTransition));
        holds.reference_released(id).unwrap();
        assert!(holds.reusable(id).unwrap());
        holds.retire(id).unwrap();
    }

    #[test]
    fn releasing_a_reference_does_not_release_scanout() {
        let id = PictureId(2);
        let mut holds = PictureHolds::default();
        holds.register(id, true).unwrap();
        holds.queue(id).unwrap();
        holds.scanout_started(id).unwrap();
        holds.reference_released(id).unwrap();
        assert!(!holds.reusable(id).unwrap());
        assert_eq!(
            holds.discard_queued_presentation(id),
            Err(Error::InvalidTransition)
        );
        holds.scanout_retired(id).unwrap();
        assert!(holds.reusable(id).unwrap());
        assert_eq!(holds.scanout_retired(id), Err(Error::InvalidTransition));
    }
}
