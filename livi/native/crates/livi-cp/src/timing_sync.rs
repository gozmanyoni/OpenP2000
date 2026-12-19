// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::net::{self, Datagram};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::timing::{PACKET_LEN, TimingClock};

const REQUEST_EVERY: Duration = Duration::from_secs(1);
/// OpenP2000: the first requests go out this far apart (`LIVI_TIMESYNC_FAST_FIRST`), so the
/// first two answers that step the clock arrive in about 0.1 s instead of 1 s.
const FAST_EVERY: Duration = Duration::from_millis(100);
const FAST_COUNT: u32 = 4;

/// OpenP2000: `LIVI_TIMESYNC_FAST_FIRST=0` restores one request a second from the start.
fn fast_first(wanted: Option<&str>) -> bool {
    !wanted.is_some_and(|v| v.trim() == "0")
}

/// Pause after the `sent`th request (1 based).
fn pause_after(sent: u32, fast: bool) -> Duration {
    if fast && sent < FAST_COUNT {
        FAST_EVERY
    } else {
        REQUEST_EVERY
    }
}

pub struct TimingSync {
    clock: Arc<Mutex<TimingClock>>,
    sock: Arc<Datagram>,
    heard: Arc<Mutex<Option<Instant>>>,
    port: u16,
    tasks: Vec<JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl TimingSync {
    pub fn listen() -> io::Result<Self> {
        let sock = Arc::new(net::udp_socket()?);
        let port = net::local_port(sock.local_addr());
        let clock = Arc::new(Mutex::new(TimingClock::new()));
        let heard = Arc::new(Mutex::new(None));
        let answering = crate::spawn(answer(sock.clone(), clock.clone(), heard.clone()));
        Ok(Self {
            clock,
            sock,
            heard,
            port,
            tasks: vec![answering],
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn start(&mut self, peer: SocketAddr) {
        let fast = fast_first(std::env::var("LIVI_TIMESYNC_FAST_FIRST").ok().as_deref());
        println!("[cpTiming] driving clock sync to {peer} (fast first requests: {fast})");
        let peer = net::v6(peer);
        let (sock, clock) = (self.sock.clone(), self.clock.clone());
        self.tasks.push(crate::spawn(async move {
            let mut sent = 0u32;
            loop {
                let pkt = lock(&clock).request();
                let _ = sock.send_to(&pkt, peer).await;
                sent = sent.saturating_add(1);
                tokio::time::sleep(pause_after(sent, fast)).await;
            }
        }));
    }

    pub fn synced_ntp(&self) -> u64 {
        lock(&self.clock).synced_ntp()
    }

    pub fn last_heard(&self) -> Option<Instant> {
        *lock(&self.heard)
    }
}

impl Drop for TimingSync {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

async fn answer(
    sock: Arc<Datagram>,
    clock: Arc<Mutex<TimingClock>>,
    heard: Arc<Mutex<Option<Instant>>>,
) {
    let mut buf = [0u8; 512];
    loop {
        match sock.recv_from(&mut buf).await {
            Ok((n, from)) => {
                if n >= PACKET_LEN {
                    *lock(&heard) = Some(Instant::now());
                }
                let reply = lock(&clock).on_packet(&buf[..n]);
                if let Some(reply) = reply {
                    let _ = sock.send_to(&reply, from).await;
                }
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::UdpSocket;

    use super::*;

    #[test]
    fn the_first_requests_are_close_together_and_the_switch_turns_it_off() {
        assert!(fast_first(None));
        assert!(fast_first(Some("1")));
        assert!(!fast_first(Some(" 0 ")));
        let fast: Vec<_> = (1..=5).map(|n| pause_after(n, true)).collect();
        assert_eq!(
            fast,
            [
                FAST_EVERY,
                FAST_EVERY,
                FAST_EVERY,
                REQUEST_EVERY,
                REQUEST_EVERY
            ]
        );
        assert!((1..=5).all(|n| pause_after(n, false) == REQUEST_EVERY));
    }

    #[tokio::test]
    async fn requests_go_out_and_requests_get_answered() {
        let phone = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut sync = TimingSync::listen().unwrap();
        assert!(sync.port() > 0);
        assert_eq!(sync.last_heard(), None);
        sync.start(phone.local_addr().unwrap());

        let mut buf = [0u8; 64];
        let (n, from) = phone.recv_from(&mut buf).await.unwrap();
        assert_eq!(n, PACKET_LEN);
        assert_eq!(buf[1], 210);
        assert_eq!(from.port(), sync.port());

        let mut ask = [0u8; PACKET_LEN];
        ask[0] = 0x80;
        ask[1] = 210;
        ask[24..32].copy_from_slice(&7u64.to_be_bytes());
        phone
            .send_to(&ask, ("127.0.0.1", sync.port()))
            .await
            .unwrap();
        loop {
            let (n, _) = phone.recv_from(&mut buf).await.unwrap();
            if buf[1] == 211 {
                assert_eq!(n, PACKET_LEN);
                assert_eq!(&buf[8..16], &7u64.to_be_bytes());
                break;
            }
        }
        assert!(sync.synced_ntp() > 0);
        assert!(sync.last_heard().is_some());
    }
}
