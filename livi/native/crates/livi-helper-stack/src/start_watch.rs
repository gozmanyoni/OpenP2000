// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: a watchdog for the Wi-Fi leg of a wireless CarPlay start.
//!
//! After `CarPlayStartSession` went out over Bluetooth the phone has to join the access
//! point and open its control connection to core. Core's `RECORD` opens the iAP2 relay
//! tunnel to the helper (`CpRequest::Tunnel`, which marks `HelperState::wireless_up`): that
//! is the signal that the session really started. On the car the whole step takes 1 to 3 s.
//! When the Wi-Fi chip is dead the phone can never join, and without this watchdog the
//! Bluetooth link was held forever with no log line.
//!
//! Decisions: no session within `START_WINDOW` of the start: log and send the start once
//! more (the access point may be back). Again nothing within `DROP_WINDOW`: log and give up
//! the iAP2 link (the caller drops the accessory); BlueZ's Bluetooth connection is left to
//! the reconnect loop, which already disconnects a link without a session after 10 s. The
//! link is not given up while a hands-free call is active (it waits for the call to end),
//! and never for a phone core does not list as remembered (it may be pairing for the first
//! time; the Bluetooth pairing prompt itself comes before the iAP2 link, but the phone's own
//! "Use CarPlay?" prompt is not visible to the helper). A session that arrives, at any time,
//! ends the watch for good. Wired CarPlay is never watched.

use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::ident::Transport;
use crate::state::HelperState;

/// How long the phone gets, after each start, to bring its session up. The normal case
/// takes 1 to 3 s from the start to the tunnel, so this is five times that: late enough not
/// to hit a slow join (a busy phone, a 5 GHz scan), early enough that a dead access point
/// shows up in half a minute (two windows) instead of never.
pub const START_WINDOW: Duration = Duration::from_secs(15);

/// How long the phone gets after the second start before the link is given up. Longer than
/// the first window because the second start may be answered by a person: a first-time
/// phone is never given up (see `Block`), but a known phone may sit at a prompt too.
pub const DROP_WINDOW: Duration = Duration::from_secs(60);

/// The two waits. `first` None: the watchdog is off. `drop` None: the start is sent once
/// more but the link is never given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Windows {
    pub first: Option<Duration>,
    pub drop: Option<Duration>,
}

fn seconds(var: Option<String>, default: Duration) -> Option<Duration> {
    match var.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(0) => None,
        Some(secs) => Some(Duration::from_secs(secs)),
        None => Some(default),
    }
}

impl Windows {
    /// `LIVI_BT_START_WINDOW_S` (first window, 0 = watchdog off) and
    /// `LIVI_BT_START_DROP_S` (second window, 0 = never give up the link).
    pub fn from_env(window: Option<String>, drop: Option<String>) -> Self {
        Self {
            first: seconds(window, START_WINDOW),
            drop: seconds(drop, DROP_WINDOW),
        }
    }
}

/// Why the link is not given up when the second window ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    /// A hands-free call is active: giving up the link leads to the whole Bluetooth
    /// connection being cut after 10 s (`reconnect::STALE`).
    Call,
    /// Core does not list the phone as remembered, so it may be a first-time phone.
    Unknown,
}

fn blocked(state: &HelperState, peer: &str) -> Option<Block> {
    if state.in_call() {
        return Some(Block::Call);
    }
    let known = state
        .reconnect_targets()
        .iter()
        .any(|(mac, _)| mac.eq_ignore_ascii_case(peer));
    (!known).then_some(Block::Unknown)
}

/// How often a link held back by a call is looked at again.
const CALL_POLL: Duration = Duration::from_secs(5);

/// Watches one Bluetooth link. `sent` fires for each start the accessory sent over it,
/// `resend` asks it for one more. Returns only when the link is to be given up; while the
/// session is fine, or the transport is wired, or the watchdog is off, or the phone may be
/// a first-time one, it never returns. During a call the drop waits for the call to end.
pub async fn guard(
    transport: Transport,
    peer: &str,
    state: &HelperState,
    windows: Windows,
    mut sent: mpsc::UnboundedReceiver<()>,
    resend: impl Fn(),
) {
    let Some(first) = windows.first.filter(|_| transport != Transport::Wired) else {
        return std::future::pending().await;
    };
    if sent.recv().await.is_none() {
        return std::future::pending().await;
    }
    let (began, gen_at_start) = (Instant::now(), state.tunnels());
    let up = || state.tunnels() != gen_at_start || state.wireless_active(peer);
    let wait_up = |window: Duration| async move {
        tokio::time::timeout(window, async {
            loop {
                let seen = state.tunnel_seen();
                if up() {
                    return;
                }
                seen.await;
            }
        })
        .await
        .is_ok()
            || up()
    };
    let came = || {
        println!(
            "[cp] start watchdog: the session came up {} ms after the first start",
            began.elapsed().as_millis()
        );
    };
    if wait_up(first).await {
        came();
        return std::future::pending().await;
    }
    println!(
        "[cp] start watchdog: no session {} s after the start (the phone did not join the access point), sending the start once more",
        first.as_secs()
    );
    resend();
    // The start asked for now is not the one being waited for: drop the signals.
    while sent.try_recv().is_ok() {}
    let Some(second) = windows.drop else {
        println!("[cp] start watchdog: giving up the link is switched off, the link stays");
        let _ = wait_up(Duration::MAX / 4).await;
        came();
        return std::future::pending().await;
    };
    if wait_up(second).await {
        came();
        return std::future::pending().await;
    }
    let mut told = false;
    loop {
        match blocked(state, peer) {
            None => break,
            Some(Block::Unknown) => {
                println!(
                    "[cp] start watchdog: still no session {} s after the start; the phone is not a remembered one (first pairing?), the link stays",
                    began.elapsed().as_secs()
                );
                let _ = wait_up(Duration::MAX / 4).await;
                came();
                return std::future::pending().await;
            }
            Some(Block::Call) => {
                if !std::mem::replace(&mut told, true) {
                    println!(
                        "[cp] start watchdog: still no session {} s after the start, a call is active, the link stays until it ends",
                        began.elapsed().as_secs()
                    );
                }
                if wait_up(CALL_POLL).await {
                    came();
                    return std::future::pending().await;
                }
            }
        }
    }
    println!(
        "[cp] start watchdog: still no session {} s after the start, giving up the iAP2 link so paging can retry",
        began.elapsed().as_secs()
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    const PEER: &str = "AA:BB:CC:DD:EE:FF";

    struct Rig {
        state: Arc<HelperState>,
        resends: Arc<AtomicU32>,
        sent: mpsc::UnboundedSender<()>,
        done: tokio::task::JoinHandle<()>,
    }

    fn defaults() -> Windows {
        Windows::from_env(None, None)
    }

    fn rig(transport: Transport, windows: Windows) -> Rig {
        let state = Arc::new(HelperState::default());
        state.set_reconnect_targets(vec![(PEER.to_lowercase(), None)]);
        let resends = Arc::new(AtomicU32::new(0));
        let (sent, rx) = mpsc::unbounded_channel();
        let (s, r) = (state.clone(), resends.clone());
        let done = tokio::spawn(async move {
            guard(transport, PEER, &s, windows, rx, || {
                r.fetch_add(1, Ordering::SeqCst);
            })
            .await
        });
        Rig {
            state,
            resends,
            sent,
            done,
        }
    }

    async fn secs(n: u64) {
        tokio::time::sleep(Duration::from_secs(n)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_that_comes_in_time_leaves_everything_alone() {
        let r = rig(Transport::Wireless, defaults());
        r.sent.send(()).unwrap();
        secs(2).await;
        r.state.wireless_up(PEER);
        secs(300).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_without_a_known_phone_address_counts_too() {
        let r = rig(Transport::Wireless, defaults());
        r.sent.send(()).unwrap();
        secs(2).await;
        r.state.wireless_up("");
        secs(300).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn no_session_means_one_resend_then_after_60_s_the_link_is_given_up() {
        let r = rig(Transport::Wireless, defaults());
        r.sent.send(()).unwrap();
        secs(14).await;
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
        secs(2).await;
        assert_eq!(r.resends.load(Ordering::SeqCst), 1);
        // The resent start reports itself; it must not start another round.
        r.sent.send(()).unwrap();
        secs(58).await; // 74 s after the start: the second window (60 s) runs to 75 s
        assert!(!r.done.is_finished(), "not before the 60 s window is over");
        secs(2).await;
        assert!(r.done.is_finished(), "given up after the second window");
        assert_eq!(r.resends.load(Ordering::SeqCst), 1, "only one resend");
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_after_the_resend_saves_the_link() {
        let r = rig(Transport::Wireless, defaults());
        r.sent.send(()).unwrap();
        secs(16).await;
        assert_eq!(r.resends.load(Ordering::SeqCst), 1);
        secs(50).await; // a slow person at a prompt, 66 s after the start
        r.state.wireless_up(PEER);
        secs(300).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn with_the_drop_switched_off_the_start_is_resent_but_the_link_stays() {
        let r = rig(
            Transport::Wireless,
            Windows::from_env(None, Some("0".into())),
        );
        r.sent.send(()).unwrap();
        secs(3600).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn no_drop_during_a_call_but_right_after_it() {
        let r = rig(Transport::Wireless, defaults());
        let calling = Arc::new(AtomicBool::new(true));
        let c = calling.clone();
        r.state
            .set_call_probe(Arc::new(move || c.load(Ordering::SeqCst)));
        r.sent.send(()).unwrap();
        secs(600).await;
        assert!(!r.done.is_finished(), "a call holds the link");
        calling.store(false, Ordering::SeqCst);
        secs(6).await;
        assert!(r.done.is_finished(), "the call is over, the link goes");
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_during_a_call_still_ends_the_watch() {
        let r = rig(Transport::Wireless, defaults());
        r.state.set_call_probe(Arc::new(|| true));
        r.sent.send(()).unwrap();
        secs(100).await;
        r.state.wireless_up(PEER);
        secs(600).await;
        assert!(!r.done.is_finished());
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_core_does_not_remember_is_never_given_up() {
        let r = rig(Transport::Wireless, defaults());
        r.state.set_reconnect_targets(vec![]);
        r.sent.send(()).unwrap();
        secs(3600).await;
        assert!(!r.done.is_finished());
        assert_eq!(
            r.resends.load(Ordering::SeqCst),
            1,
            "the resend still happens"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_wired_session_is_never_watched() {
        let r = rig(Transport::Wired, defaults());
        r.sent.send(()).unwrap();
        secs(3600).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_runs_before_a_start_was_sent() {
        let r = rig(Transport::Wireless, defaults());
        secs(3600).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn the_watchdog_can_be_switched_off() {
        let r = rig(
            Transport::Wireless,
            Windows::from_env(Some("0".into()), None),
        );
        r.sent.send(()).unwrap();
        secs(3600).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_windows_come_from_the_environment() {
        let d = Windows::from_env(None, None);
        assert_eq!(d.first, Some(START_WINDOW));
        assert_eq!(d.drop, Some(DROP_WINDOW));
        let w = Windows::from_env(Some("20".into()), Some("90".into()));
        assert_eq!(w.first, Some(Duration::from_secs(20)));
        assert_eq!(w.drop, Some(Duration::from_secs(90)));
        assert_eq!(
            Windows::from_env(Some("x".into()), Some("0".into())).drop,
            None
        );
    }
}
