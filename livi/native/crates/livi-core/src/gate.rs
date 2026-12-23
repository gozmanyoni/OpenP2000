// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: on the unit's one slow core the drive scan, the radio's USB search and its
//! picture files wait until the phone's first picture is up. Elsewhere the gate is open.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::hub::Hub;

/// From the phone's first picture on, its stream still settles for a while.
const SETTLE: Duration = Duration::from_secs(5);
/// Without a phone, `LIVI_MEDIA_AFTER_S` seconds; 0 for no wait at all.
const NO_PHONE: Duration = Duration::from_secs(30);

pub struct Gate(watch::Sender<bool>);

impl Default for Gate {
    fn default() -> Self {
        Self(watch::Sender::new(!cfg!(feature = "p2000")))
    }
}

impl Gate {
    /// The driver asked for one of the sources, or the wait is over.
    pub fn open(&self) {
        self.0
            .send_if_modified(|open| !std::mem::replace(open, true));
    }

    pub async fn passed(&self) {
        let _ = self.0.subscribe().wait_for(|open| *open).await;
    }

    #[cfg(test)]
    pub fn close(&self) {
        self.0.send_replace(false);
    }
}

pub fn longest_wait(var: Option<String>) -> Duration {
    var.and_then(|v| v.trim().parse().ok())
        .map_or(NO_PHONE, Duration::from_secs)
}

pub async fn keep(hub: Arc<Hub>, longest: Duration) {
    let mut state = hub.watch();
    let picture = async {
        if state.wait_for(|s| s.sessions.video).await.is_ok() {
            tokio::time::sleep(SETTLE).await;
        }
    };
    let _ = tokio::time::timeout(longest, picture).await;
    hub.gate.open();
}

#[cfg(test)]
mod tests {
    use livi_core_proto::state::State;

    use super::*;

    fn closed() -> Arc<Hub> {
        let hub = Arc::new(Hub::new(State::default()));
        hub.gate.close();
        hub
    }

    async fn open_after(hub: &Hub) -> Duration {
        let from = tokio::time::Instant::now();
        hub.gate.passed().await;
        from.elapsed()
    }

    #[tokio::test(start_paused = true)]
    async fn it_opens_a_while_after_the_first_picture() {
        let hub = closed();
        tokio::spawn(keep(hub.clone(), NO_PHONE));
        let phone = hub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            phone.update(|s| s.sessions.video = true);
        });
        assert_eq!(open_after(&hub).await.as_secs(), 9);
    }

    #[tokio::test(start_paused = true)]
    async fn it_opens_without_a_phone_and_at_once_when_asked() {
        let hub = closed();
        tokio::spawn(keep(hub.clone(), NO_PHONE));
        assert_eq!(open_after(&hub).await.as_secs(), 30);
        let hub = closed();
        hub.gate.open();
        assert_eq!(open_after(&hub).await.as_secs(), 0);
    }

    #[test]
    fn the_wait_is_set_in_seconds() {
        assert_eq!(longest_wait(None), NO_PHONE);
        assert_eq!(longest_wait(Some("0".into())), Duration::ZERO);
        assert_eq!(longest_wait(Some("x".into())), NO_PHONE);
    }
}
