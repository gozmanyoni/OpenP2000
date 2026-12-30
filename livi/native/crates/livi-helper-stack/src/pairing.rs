// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use livi_core_proto::aa_events::AaHelperEvent;
use tokio::time::Instant;

use crate::livi_sock::Broadcaster;

/// How long a pairing request waits for the user. 25 s, not 10: a driver needs a moment to
/// find the prompt on the car's screen and the code on the phone, and BlueZ waits longer than
/// this for its agent. (OpenP2000.)
pub const ANSWER_WAIT: Duration = Duration::from_secs(25);
const PIN_WAIT: Duration = Duration::from_secs(50);

/// How long a phone that asked to pair is protected after the request and again after the
/// user accepts it: the reconnect loop neither drops its link for want of a CarPlay session
/// nor pages any phone. An iPhone finishes its side of the pairing and asks "Use CarPlay?"
/// only after the unit's prompt is answered; dropping the link 10 s after the answer (the
/// rule for a known phone with no session) cut that set-up and the phone asked to pair again
/// (stick-20261221-forget-pairing). The grace ends early when that phone's session starts,
/// and at once when the request is declined or goes unanswered. (OpenP2000.)
pub const PAIR_GRACE: Duration = Duration::from_secs(90);

/// `LIVI_BT_PAIR_GRACE_MS`: the grace in milliseconds; `0` switches it off (the phone is then
/// protected only while the prompt is open, as before). Anything else unreadable means the
/// default. (OpenP2000.)
fn grace_from(var: Option<String>) -> Duration {
    var.and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(PAIR_GRACE, Duration::from_millis)
}

fn grace() -> Duration {
    grace_from(std::env::var("LIVI_BT_PAIR_GRACE_MS").ok())
}

type Answer = Box<dyn FnOnce(bool) + Send>;

#[derive(Clone, Default)]
pub struct Pairing {
    events: Broadcaster,
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    next: u32,
    /// The open requests: the phone's address and what answers it.
    waiting: HashMap<u32, (String, Answer)>,
    dialing: Option<String>,
    pin: Option<tokio::sync::oneshot::Sender<String>>,
    /// Phones in their pairing grace, by upper-case address, and when it ends. (OpenP2000.)
    grace: HashMap<String, Instant>,
    /// When the unit last removed a phone's bond on request (Forget), until the reconnect
    /// loop has acted on it. (OpenP2000.)
    removed_at: Option<Instant>,
}

impl Inner {
    fn start_grace(&mut self, mac: &str) {
        let len = grace();
        if !len.is_zero() {
            self.grace.insert(mac.to_uppercase(), Instant::now() + len);
        }
    }

    fn graced(&self, mac: &str) -> bool {
        self.grace
            .get(&mac.to_uppercase())
            .is_some_and(|end| Instant::now() < *end)
    }
}

impl Pairing {
    pub fn new(events: Broadcaster) -> Self {
        Self {
            events,
            inner: Arc::default(),
        }
    }

    pub fn events(&self) -> Broadcaster {
        self.events.clone()
    }

    pub fn ask(
        &self,
        mac: &str,
        name: &str,
        passkey: Option<u32>,
        then: impl FnOnce(bool) + Send + 'static,
    ) -> u32 {
        let id = {
            let mut inner = self.inner.lock().unwrap();
            inner.next = inner.next.wrapping_add(1);
            let id = inner.next;
            inner.waiting.insert(id, (mac.to_string(), Box::new(then)));
            inner.start_grace(mac);
            id
        };
        println!("[pairing] {mac} asks to pair, waiting for the user");
        self.events.push_json(
            AaHelperEvent::Pairing {
                id,
                mac: mac.to_string(),
                name: name.to_string(),
                passkey,
            }
            .to_line(),
        );
        id
    }

    pub async fn asked(&self, mac: &str, name: &str, passkey: Option<u32>) -> bool {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let id = self.ask(mac, name, passkey, move |accept| {
            let _ = tx.send(accept);
        });
        match tokio::time::timeout(ANSWER_WAIT, rx).await {
            Ok(Ok(accept)) => accept,
            _ => {
                self.answer(id, false);
                false
            }
        }
    }

    /// A pairing request from this phone waits for the user. The reconnect loop leaves such a
    /// phone alone: its link has no session yet, and dropping it would end the pairing.
    /// (OpenP2000.)
    pub fn pending(&self, mac: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .waiting
            .values()
            .any(|(m, _)| m.eq_ignore_ascii_case(mac))
    }

    /// The unit forgot this phone: its pairing grace (if any) is dropped, so it does not hold
    /// the radio from the other phones. (OpenP2000.)
    pub fn forget(&self, mac: &str) {
        self.inner.lock().unwrap().grace.remove(&mac.to_uppercase());
    }

    /// The unit removed a phone's bond on request (Forget, Forget all): the reconnect loop
    /// powers the adapter off and on once the removals are done. (OpenP2000.)
    pub fn bond_removed(&self) {
        self.inner.lock().unwrap().removed_at = Some(Instant::now());
    }

    /// When the last bond removal was, until `removal_done` with that time. (OpenP2000.)
    pub fn removed_at(&self) -> Option<Instant> {
        self.inner.lock().unwrap().removed_at
    }

    /// The loop acted on the removal at `at`; a later one stays. (OpenP2000.)
    pub fn removal_done(&self, at: Instant) {
        let mut inner = self.inner.lock().unwrap();
        if inner.removed_at == Some(at) {
            inner.removed_at = None;
        }
    }

    /// The phone has a pairing request open or is in its pairing grace (`PAIR_GRACE`).
    /// (OpenP2000.)
    pub fn protected(&self, mac: &str) -> bool {
        self.pending(mac) || self.inner.lock().unwrap().graced(mac)
    }

    /// Some phone has a pairing request open or is in its grace: no phone is paged meanwhile,
    /// as a page on the one radio can collide with the pairing. First ends the grace of each
    /// phone for which `has_session` holds, and forgets graces that ran out, with a line for
    /// each. (OpenP2000.)
    pub fn open(&self, has_session: impl Fn(&str) -> bool) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let now = Instant::now();
        inner.grace.retain(|mac, end| {
            if has_session(mac) {
                println!("[pairing] {mac} has a session: pairing grace over");
                false
            } else if now >= *end {
                println!("[pairing] {mac} no session within the pairing grace: grace over");
                false
            } else {
                true
            }
        });
        !inner.waiting.is_empty() || !inner.grace.is_empty()
    }

    pub fn answer(&self, id: u32, accept: bool) -> bool {
        let Some((mac, then)) = ({
            let mut inner = self.inner.lock().unwrap();
            let found = inner.waiting.remove(&id);
            // OpenP2000: an accepted request starts the grace again from now; a declined or
            // unanswered one ends it, unless the same phone has another request open: BlueZ
            // rejects the pairing, no CarPlay set-up follows, so there is nothing to protect
            // and no reason to hold the other phones' pages back.
            if let Some((mac, _)) = &found {
                if accept {
                    inner.start_grace(mac);
                } else if !inner
                    .waiting
                    .values()
                    .any(|(m, _)| m.eq_ignore_ascii_case(mac))
                {
                    inner.grace.remove(&mac.to_uppercase());
                }
            }
            found
        }) else {
            return false;
        };
        println!(
            "[pairing] {} by the user",
            if accept { "accepted" } else { "declined" }
        );
        if accept && !grace().is_zero() {
            println!(
                "[pairing] {mac} kept and other phones not paged for up to {} s or until its session",
                grace().as_secs()
            );
        }
        then(accept);
        self.events
            .push_json(AaHelperEvent::PairingDone { id }.to_line());
        true
    }

    pub fn dial(&self, mac: Option<&str>) {
        let mut inner = self.inner.lock().unwrap();
        inner.dialing = mac.map(str::to_uppercase);
        inner.pin = None;
    }

    pub fn dials(&self, mac: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .dialing
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case(mac))
    }

    pub async fn pin(&self, mac: &str) -> Option<String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.inner.lock().unwrap().pin = Some(tx);
        println!("[pairing] {mac} wants a PIN, waiting for the user");
        self.events
            .push_json(AaHelperEvent::PairingPin { mac: mac.into() }.to_line());
        tokio::time::timeout(PIN_WAIT, rx).await.ok()?.ok()
    }

    pub fn show(&self, mac: &str, code: String) {
        if self.dials(mac) {
            let mac = mac.to_string();
            self.events
                .push_json(AaHelperEvent::PairingCode { mac, code }.to_line());
        }
    }

    pub fn enter(&self, pin: &str) -> bool {
        let waiting = self.inner.lock().unwrap().pin.take();
        waiting.is_some_and(|tx| tx.send(pin.to_string()).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_answer_reaches_the_asker_once() {
        let events = Broadcaster::default();
        let mut feed = events.subscribe();
        let pairing = Pairing::new(events);
        let asking = {
            let pairing = pairing.clone();
            tokio::spawn(async move { pairing.asked("aa:bb", "Phone", Some(123456)).await })
        };
        let asked: AaHelperEvent = serde_json::from_str(&feed.recv().await.unwrap()).unwrap();
        let AaHelperEvent::Pairing { id, passkey, .. } = asked else {
            panic!("{asked:?}");
        };
        assert_eq!(passkey, Some(123456));
        assert!(pairing.answer(id, true));
        assert!(!pairing.answer(id, false));
        assert!(asking.await.unwrap());
        let done: AaHelperEvent = serde_json::from_str(&feed.recv().await.unwrap()).unwrap();
        assert_eq!(done, AaHelperEvent::PairingDone { id });
    }

    #[tokio::test]
    async fn a_pin_reaches_the_device_being_paired() {
        let events = Broadcaster::default();
        let mut feed = events.subscribe();
        let pairing = Pairing::new(events);
        pairing.dial(Some("aa:bb"));
        assert!(pairing.dials("AA:BB") && !pairing.dials("AA:CC"));
        assert!(!pairing.enter("1234"));
        let asking = {
            let pairing = pairing.clone();
            tokio::spawn(async move { pairing.pin("AA:BB").await })
        };
        let asked: AaHelperEvent = serde_json::from_str(&feed.recv().await.unwrap()).unwrap();
        assert_eq!(
            asked,
            AaHelperEvent::PairingPin {
                mac: "AA:BB".into()
            }
        );
        assert!(pairing.enter("1234"));
        assert_eq!(asking.await.unwrap().as_deref(), Some("1234"));
        pairing.dial(None);
        assert!(!pairing.dials("AA:BB"));
    }

    #[tokio::test]
    async fn a_code_shows_only_for_the_device_being_paired() {
        let events = Broadcaster::default();
        let mut feed = events.subscribe();
        let pairing = Pairing::new(events);
        pairing.show("AA:BB", "000001".into());
        pairing.dial(Some("AA:BB"));
        pairing.show("AA:BB", "004521".into());
        let shown: AaHelperEvent = serde_json::from_str(&feed.recv().await.unwrap()).unwrap();
        assert_eq!(
            shown,
            AaHelperEvent::PairingCode {
                mac: "AA:BB".into(),
                code: "004521".into()
            }
        );
    }

    #[tokio::test]
    async fn a_request_is_pending_for_its_phone_until_answered() {
        let events = Broadcaster::default();
        let mut feed = events.subscribe();
        let pairing = Pairing::new(events);
        assert!(!pairing.pending("AA:BB:CC:DD:EE:FF"));
        let asking = {
            let pairing = pairing.clone();
            tokio::spawn(async move { pairing.asked("AA:BB:CC:DD:EE:FF", "Phone", None).await })
        };
        let asked: AaHelperEvent = serde_json::from_str(&feed.recv().await.unwrap()).unwrap();
        let AaHelperEvent::Pairing { id, .. } = asked else {
            panic!("{asked:?}");
        };
        assert!(pairing.pending("aa:bb:cc:dd:ee:ff"), "any case");
        assert!(!pairing.pending("11:22:33:44:55:66"), "only that phone");
        assert!(pairing.answer(id, true));
        assert!(asking.await.unwrap());
        assert!(!pairing.pending("AA:BB:CC:DD:EE:FF"));
    }

    #[tokio::test(start_paused = true)]
    async fn no_answer_declines() {
        let pairing = Pairing::default();
        assert!(!pairing.asked("aa:bb", "", None).await);
        assert!(pairing.inner.lock().unwrap().waiting.is_empty());
    }

    const PHONE: &str = "AA:BB:CC:DD:EE:FF";

    fn asked(pairing: &Pairing) -> u32 {
        pairing.ask(PHONE, "Phone", None, |_| {})
    }

    #[tokio::test(start_paused = true)]
    async fn a_pairing_phone_is_protected_through_its_grace() {
        let pairing = Pairing::default();
        let none = |_: &str| false;
        assert!(!pairing.open(none));
        let id = asked(&pairing);
        assert!(pairing.protected("aa:bb:cc:dd:ee:ff"));
        assert!(!pairing.protected("11:22:33:44:55:66"));
        tokio::time::advance(Duration::from_secs(20)).await;
        assert!(pairing.answer(id, true));
        // The answer starts the grace again: 20 s after the request plus 90 s still holds.
        tokio::time::advance(PAIR_GRACE - Duration::from_secs(1)).await;
        assert!(pairing.protected(PHONE), "grace extended by the answer");
        assert!(pairing.open(none), "other phones are not paged");
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(!pairing.protected(PHONE), "the grace runs out");
        assert!(!pairing.open(none));
    }

    #[tokio::test(start_paused = true)]
    async fn forgetting_a_phone_drops_its_grace() {
        let pairing = Pairing::default();
        let id = asked(&pairing);
        pairing.answer(id, true);
        assert!(pairing.protected(PHONE));
        pairing.forget(&PHONE.to_lowercase());
        assert!(!pairing.protected(PHONE), "no grace left");
        assert!(
            !pairing.open(|_: &str| false),
            "the radio is free for the others"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_bond_removal_is_kept_until_the_loop_acted_on_it() {
        let pairing = Pairing::default();
        assert_eq!(pairing.removed_at(), None);
        pairing.bond_removed();
        let first = pairing.removed_at().unwrap();
        tokio::time::advance(Duration::from_secs(1)).await;
        pairing.bond_removed();
        let second = pairing.removed_at().unwrap();
        assert!(second > first, "the last removal counts");
        pairing.removal_done(first);
        assert_eq!(pairing.removed_at(), Some(second), "a later removal stays");
        pairing.removal_done(second);
        assert_eq!(pairing.removed_at(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_ends_the_grace() {
        let pairing = Pairing::default();
        let id = asked(&pairing);
        pairing.answer(id, true);
        assert!(
            pairing.open(|m| m == "11:22:33:44:55:66"),
            "another phone's session"
        );
        assert!(!pairing.open(|m| m == PHONE));
        assert!(!pairing.protected(PHONE));
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_or_unanswered_pairing_ends_the_grace_at_once() {
        let pairing = Pairing::default();
        let id = asked(&pairing);
        assert!(pairing.open(|_| false));
        pairing.answer(id, false);
        assert!(!pairing.protected(PHONE));
        assert!(!pairing.open(|_| false));
        assert!(!pairing.asked(PHONE, "", None).await, "no answer declines");
        assert!(!pairing.protected(PHONE));
        assert!(!pairing.open(|_| false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_request_keeps_the_grace_of_another_open_one() {
        let pairing = Pairing::default();
        let first = asked(&pairing);
        let _second = asked(&pairing);
        pairing.answer(first, false);
        assert!(pairing.inner.lock().unwrap().graced(PHONE));
    }

    #[test]
    fn the_grace_is_read_in_milliseconds() {
        assert_eq!(grace_from(None), PAIR_GRACE);
        assert_eq!(grace_from(Some("5000".into())), Duration::from_secs(5));
        assert_eq!(grace_from(Some("0".into())), Duration::ZERO);
        assert_eq!(grace_from(Some("soon".into())), PAIR_GRACE);
    }
}
