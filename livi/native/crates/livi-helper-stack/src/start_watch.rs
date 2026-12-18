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
//! Decisions: no session within `window` of the start: log and send the start once more
//! (the access point may be back). Again nothing within `window`: log and give up the
//! iAP2 link (the caller drops the accessory); BlueZ's Bluetooth connection is left to the
//! reconnect loop, which already disconnects a link without a session after 10 s. A session
//! that arrives, at any time, ends the watch for good. Wired CarPlay is never watched.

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

/// `LIVI_BT_START_WINDOW_S`: the window in seconds; 0 switches the watchdog off.
pub fn window_from(var: Option<String>) -> Option<Duration> {
    match var.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(0) => None,
        Some(secs) => Some(Duration::from_secs(secs)),
        None => Some(START_WINDOW),
    }
}

/// Watches one Bluetooth link. `sent` fires for each start the accessory sent over it,
/// `resend` asks it for one more. Returns only when the link is to be given up; while the
/// session is fine, or the transport is wired, or the watchdog is off, it never returns.
pub async fn guard(
    transport: Transport,
    peer: &str,
    state: &HelperState,
    window: Option<Duration>,
    mut sent: mpsc::UnboundedReceiver<()>,
    resend: impl Fn(),
) {
    let Some(window) = window.filter(|_| transport != Transport::Wired) else {
        return std::future::pending().await;
    };
    if sent.recv().await.is_none() {
        return std::future::pending().await;
    }
    let (began, gen_at_start) = (Instant::now(), state.tunnels());
    let up = || state.tunnels() != gen_at_start || state.wireless_active(peer);
    for attempt in 1..=2u32 {
        let waited = tokio::time::timeout(window, async {
            loop {
                let seen = state.tunnel_seen();
                if up() {
                    return;
                }
                seen.await;
            }
        })
        .await;
        if waited.is_ok() || up() {
            println!(
                "[cp] start watchdog: the session came up {} ms after the first start",
                began.elapsed().as_millis()
            );
            return std::future::pending().await;
        }
        if attempt == 1 {
            println!(
                "[cp] start watchdog: no session {} s after the start (the phone did not join the access point), sending the start once more",
                window.as_secs()
            );
            // The start asked for now is not the one being waited for: drop the signals.
            resend();
            while sent.try_recv().is_ok() {}
        } else {
            println!(
                "[cp] start watchdog: still no session {} s after the second start, giving up the iAP2 link so paging can retry",
                began.elapsed().as_secs()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    const PEER: &str = "AA:BB:CC:DD:EE:FF";

    struct Rig {
        state: Arc<HelperState>,
        resends: Arc<AtomicU32>,
        sent: mpsc::UnboundedSender<()>,
        done: tokio::task::JoinHandle<()>,
    }

    fn rig(transport: Transport, window: Option<Duration>) -> Rig {
        let state = Arc::new(HelperState::default());
        let resends = Arc::new(AtomicU32::new(0));
        let (sent, rx) = mpsc::unbounded_channel();
        let (s, r) = (state.clone(), resends.clone());
        let done = tokio::spawn(async move {
            guard(transport, PEER, &s, window, rx, || {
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
        let r = rig(Transport::Wireless, Some(START_WINDOW));
        r.sent.send(()).unwrap();
        secs(2).await;
        r.state.wireless_up(PEER);
        secs(120).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_without_a_known_phone_address_counts_too() {
        let r = rig(Transport::Wireless, Some(START_WINDOW));
        r.sent.send(()).unwrap();
        secs(2).await;
        r.state.wireless_up("");
        secs(120).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn no_session_means_one_resend_then_the_link_is_given_up_and_no_more() {
        let r = rig(Transport::Wireless, Some(START_WINDOW));
        r.sent.send(()).unwrap();
        secs(14).await;
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
        assert!(!r.done.is_finished());
        secs(2).await;
        assert_eq!(r.resends.load(Ordering::SeqCst), 1);
        assert!(!r.done.is_finished());
        // The resent start reports itself; it must not start another round.
        r.sent.send(()).unwrap();
        secs(14).await;
        assert!(!r.done.is_finished());
        secs(2).await;
        assert!(
            r.done.is_finished(),
            "the link is given up after two windows"
        );
        assert_eq!(r.resends.load(Ordering::SeqCst), 1, "only one resend");
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_after_the_resend_saves_the_link() {
        let r = rig(Transport::Wireless, Some(START_WINDOW));
        r.sent.send(()).unwrap();
        secs(16).await;
        assert_eq!(r.resends.load(Ordering::SeqCst), 1);
        secs(5).await;
        r.state.wireless_up(PEER);
        secs(120).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wired_session_is_never_watched() {
        let r = rig(Transport::Wired, Some(START_WINDOW));
        r.sent.send(()).unwrap();
        secs(300).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_runs_before_a_start_was_sent() {
        let r = rig(Transport::Wireless, Some(START_WINDOW));
        secs(300).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn the_watchdog_can_be_switched_off() {
        let r = rig(Transport::Wireless, window_from(Some("0".into())));
        r.sent.send(()).unwrap();
        secs(300).await;
        assert!(!r.done.is_finished());
        assert_eq!(r.resends.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_window_comes_from_the_environment() {
        assert_eq!(window_from(None), Some(START_WINDOW));
        assert_eq!(
            window_from(Some("20".into())),
            Some(Duration::from_secs(20))
        );
        assert_eq!(window_from(Some("0".into())), None);
        assert_eq!(window_from(Some("x".into())), Some(START_WINDOW));
    }
}
