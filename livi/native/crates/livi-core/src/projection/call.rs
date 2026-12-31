// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the wheel's buttons for calls. Where there is one, it answers a call that
//! rings and ends one that goes on. Without a call it does nothing: the same key
//! could make some phones call the last number again. Where there are two, see `call_button`.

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
    /// The assistant listens.
    listens: bool,
    /// Android Auto's voice is heard: the assistant, or the way.
    pub speaks: bool,
    /// The assistant was asked to end as a call is, and still listens.
    asked: bool,
}

impl Signs {
    pub fn assistant(&mut self, listens: bool) {
        (self.listens, self.asked) = (listens, false);
    }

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
        self.call_key(link, key);
    }

    /// A wheel with two buttons. The one that accepts starts the assistant while there is no
    /// call, and never ends one. The other ends a call, also one that only rings, or the
    /// assistant: that with the same key first, as other cars do; if it still listens at the
    /// next press, with Back. Without either it does nothing.
    pub(super) fn call_button(&mut self, end: bool) {
        let Some((link, signs)) = self.active().map(|s| (s.link, s.call)) else {
            return println!("[core] call button: no phone");
        };
        let now = signs.now(matches!(link, Link::Aa(_)) && self.hands_free.call);
        println!(
            "[core] call button, {}: {now:?} ({signs:?})",
            if end { "end" } else { "accept" }
        );
        let key = match (end, now) {
            (false, Now::Rings) => Key::AcceptPhone,
            (false, Now::GoesOn) => return,
            (false, Now::None) => Key::VoiceAssistant,
            (true, Now::Rings | Now::GoesOn) => Key::RejectPhone,
            (true, Now::None) if signs.listens && signs.asked => Key::Back,
            (true, Now::None) if signs.listens || signs.speaks => {
                self.call_signs(link, |c| c.asked = true);
                Key::RejectPhone
            }
            (true, Now::None) => return,
        };
        self.call_key(link, key);
    }

    fn call_key(&self, link: Link, key: Key) {
        match link {
            Link::Cp(id) => self.cp_key(id, key),
            Link::Aa(id) => {
                self.aa_key(id, key, true);
                if key == Key::VoiceAssistant {
                    self.aa_key(id, key, false);
                }
            }
            Link::Ap(_) => {}
        }
    }
}
