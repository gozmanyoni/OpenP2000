// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: one button for calls, as on a car's wheel: it answers a call that
//! rings and ends one that goes on. Without a call it does nothing: the same key
//! could make some phones call the last number again.

use livi_aa_stack::CallState;
use livi_cp::manager::CallPhase;

use super::{Key, Link, Projection};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Now {
    #[default]
    None,
    Rings,
    GoesOn,
}

impl From<CallPhase> for Now {
    fn from(phase: CallPhase) -> Self {
        match phase {
            CallPhase::Ringing => Self::Rings,
            CallPhase::Active => Self::GoesOn,
            CallPhase::Ended => Self::None,
        }
    }
}

/// A second call that rings while one goes on is what the button is for.
pub(super) fn of_android(calls: impl Iterator<Item = CallState>) -> Now {
    calls.fold(Now::None, |now, state| match state {
        CallState::Incoming => Now::Rings,
        CallState::InCall | CallState::OnHold | CallState::Conferenced | CallState::Muted
            if now == Now::None =>
        {
            Now::GoesOn
        }
        _ => now,
    })
}

/// What tells of a session's call. The phone's own word comes first; a call that
/// is heard goes on, whatever the phone said last (one of two calls has ended).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Signs {
    pub said: Now,
    /// CarPlay's call audio is up.
    pub audio: bool,
}

impl Signs {
    fn now(self, heard: bool) -> Now {
        match self.said {
            Now::None if self.audio || heard => Now::GoesOn,
            said => said,
        }
    }
}

impl Projection {
    pub(super) fn call_signs(&mut self, link: Link, change: impl FnOnce(&mut Signs)) {
        if let Some(entry) = self.by_link(link) {
            change(&mut entry.call);
        }
    }

    pub(super) fn answer_or_end_call(&mut self) {
        let Some((link, signs)) = self.active().map(|s| (s.link, s.call)) else {
            return println!("[core] call button: no phone");
        };
        // (Android Auto's calls are heard over Bluetooth)
        let now = signs.now(matches!(link, Link::Aa(_)) && self.hands_free.call);
        println!("[core] call button: {now:?} ({signs:?})");
        let key = match now {
            Now::None => return,
            Now::Rings => Key::AcceptPhone,
            Now::GoesOn => Key::RejectPhone,
        };
        match link {
            Link::Cp(id) => self.cp_key(id, key),
            Link::Aa(id) => self.aa_key(id, key, true),
            Link::Ap(_) => {}
        }
    }
}
