// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::livi_sock::SharedTag;
use crate::vehicle::{Vehicle, VehicleFeed};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Notify;

#[derive(Default)]
pub struct HelperState {
    reconnect_targets: Mutex<Vec<(String, Option<String>)>>,
    targets_changed: Notify,
    carkit: Mutex<Vec<SharedTag>>,
    links: Mutex<HashMap<String, usize>>,
    wireless: Mutex<HashMap<String, Arc<Notify>>>,
    vehicle: Vehicle,
    wired: Mutex<HashMap<String, Wired>>,
    redo: Mutex<HashSet<String>>,
    on_usb: Mutex<HashSet<String>>,
    wireless_tunnels: Mutex<HashMap<String, usize>>,
    // OpenP2000: the phone whose wireless session came up last (upper case), for paging order.
    last_session: Mutex<Option<String>>,
    // OpenP2000: counts the wireless tunnels ever opened (the start watchdog's signal).
    tunnels: AtomicU64,
    tunnel_opened: Notify,
    // OpenP2000: asks whether a hands-free call is going (set where HFP runs).
    call_probe: Mutex<Option<Arc<dyn Fn() -> bool + Send + Sync>>>,
}

struct Wired {
    restart: Arc<Notify>,
    again: Arc<Notify>,
    reset: Arc<Notify>,
}

impl HelperState {
    pub fn vehicle(&self) -> &Vehicle {
        &self.vehicle
    }

    pub fn vehicle_feed(&self) -> VehicleFeed {
        self.vehicle.feed()
    }

    pub fn wired_started(
        &self,
        serial: &str,
        restart: Arc<Notify>,
        again: Arc<Notify>,
    ) -> Arc<Notify> {
        let reset = Arc::new(Notify::new());
        self.wired.lock().unwrap().insert(
            serial.to_string(),
            Wired {
                restart,
                again,
                reset: reset.clone(),
            },
        );
        reset
    }

    pub fn reset_wired(&self, serial: &str) -> bool {
        let wired = self.wired.lock().unwrap();
        wired
            .get(serial)
            .inspect(|w| w.reset.notify_one())
            .is_some()
    }

    pub fn wired_ended(&self, serial: &str) {
        self.wired.lock().unwrap().remove(serial);
    }

    pub fn restart_wired(&self) -> usize {
        let wired = self.wired.lock().unwrap();
        let mut redo = self.redo.lock().unwrap();
        for (serial, w) in wired.iter() {
            redo.insert(serial.clone());
            w.restart.notify_one();
        }
        wired.len()
    }

    pub fn start_wired_again(&self, serial: &str) -> bool {
        let wired = self.wired.lock().unwrap();
        wired
            .get(serial)
            .inspect(|w| w.again.notify_one())
            .is_some()
    }

    pub fn wireless_started(&self, mac: &str) -> Arc<Notify> {
        let again = Arc::new(Notify::new());
        self.wireless
            .lock()
            .unwrap()
            .insert(mac.to_uppercase(), again.clone());
        again
    }

    pub fn wireless_ended(&self, mac: &str, again: &Arc<Notify>) {
        self.wireless
            .lock()
            .unwrap()
            .retain(|m, a| !(m.eq_ignore_ascii_case(mac) && Arc::ptr_eq(a, again)));
    }

    pub fn start_wireless_again(&self, mac: &str) -> bool {
        self.wireless
            .lock()
            .unwrap()
            .get(&mac.to_uppercase())
            .inspect(|again| again.notify_one())
            .is_some()
    }

    /// The phones on the cable that wired CarPlay is still working on (usbmux, lockdown,
    /// carkit). Bluetooth holds its start while one of them has no wired session yet.
    pub fn set_on_usb(&self, serials: impl IntoIterator<Item = String>) {
        *self.on_usb.lock().unwrap() = serials.into_iter().collect();
    }

    pub fn on_usb(&self) -> Vec<String> {
        self.on_usb.lock().unwrap().iter().cloned().collect()
    }

    pub fn wired_setting_up(&self) -> bool {
        let wired = self.wired.lock().unwrap();
        self.on_usb
            .lock()
            .unwrap()
            .iter()
            .any(|serial| !wired.contains_key(serial))
    }

    /// A wireless CarPlay session runs for this phone (its iAP2 tunnel is up).
    pub fn wireless_up(&self, bt_mac: &str) {
        self.tunnels.fetch_add(1, Ordering::SeqCst);
        self.tunnel_opened.notify_waiters();
        if !bt_mac.is_empty() {
            *self.last_session.lock().unwrap() = Some(bt_mac.to_uppercase());
        }
        *self
            .wireless_tunnels
            .lock()
            .unwrap()
            .entry(bt_mac.to_uppercase())
            .or_default() += 1;
    }

    /// The phone's wireless session ended; wired sessions that held their start for it
    /// are asked again.
    pub fn wireless_down(&self, bt_mac: &str) {
        let key = bt_mac.to_uppercase();
        let last = {
            let mut wireless = self.wireless_tunnels.lock().unwrap();
            match wireless.get_mut(&key) {
                Some(n) if *n > 1 => {
                    *n -= 1;
                    false
                }
                Some(_) => {
                    wireless.remove(&key);
                    true
                }
                None => false,
            }
        };
        if last {
            for w in self.wired.lock().unwrap().values() {
                w.again.notify_one();
            }
        }
    }

    /// OpenP2000: how many wireless tunnels were opened so far, any phone (a tunnel may
    /// come without a Bluetooth address).
    pub fn tunnels(&self) -> u64 {
        self.tunnels.load(Ordering::SeqCst)
    }

    /// OpenP2000: resolves when a wireless tunnel opens after the call; create it before
    /// checking `tunnels()` so that no opening is missed.
    pub fn tunnel_seen(&self) -> impl Future<Output = ()> + '_ {
        self.tunnel_opened.notified()
    }

    /// OpenP2000: registers how to ask whether a hands-free call is active.
    pub fn set_call_probe(&self, probe: Arc<dyn Fn() -> bool + Send + Sync>) {
        *self.call_probe.lock().unwrap() = Some(probe);
    }

    /// OpenP2000: a hands-free call is active (false when nothing registered a probe).
    pub fn in_call(&self) -> bool {
        let probe = self.call_probe.lock().unwrap().clone();
        probe.is_some_and(|p| p())
    }

    /// OpenP2000: the phone whose wireless CarPlay session came up last in this run.
    pub fn last_session(&self) -> Option<String> {
        self.last_session.lock().unwrap().clone()
    }

    /// OpenP2000: a CarPlay session is up or being set up (a Bluetooth link with an iAP2
    /// accessory, a wireless tunnel or a wired session), whichever phone it is for.
    pub fn session_active(&self) -> bool {
        !self.links.lock().unwrap().is_empty()
            || !self.wireless_tunnels.lock().unwrap().is_empty()
            || !self.carkit.lock().unwrap().is_empty()
    }

    pub fn wireless_active(&self, bt_mac: &str) -> bool {
        !bt_mac.is_empty()
            && self
                .wireless_tunnels
                .lock()
                .unwrap()
                .contains_key(&bt_mac.to_uppercase())
    }

    pub fn take_redo(&self, serial: &str) -> bool {
        self.redo.lock().unwrap().remove(serial)
    }

    pub fn link_up(&self, mac: &str) {
        *self
            .links
            .lock()
            .unwrap()
            .entry(mac.to_uppercase())
            .or_default() += 1;
    }

    pub fn link_down(&self, mac: &str) {
        let mut links = self.links.lock().unwrap();
        let key = mac.to_uppercase();
        if let Some(n) = links.get_mut(&key) {
            *n -= 1;
            if *n == 0 {
                links.remove(&key);
            }
        }
    }

    pub fn link_active(&self, mac: &str) -> bool {
        self.links.lock().unwrap().contains_key(&mac.to_uppercase())
    }

    pub fn set_reconnect_targets(&self, targets: Vec<(String, Option<String>)>) {
        let normalized = targets
            .into_iter()
            .map(|(m, u)| (m.to_uppercase(), u))
            .collect();
        *self.reconnect_targets.lock().unwrap() = normalized;
        self.targets_changed.notify_one();
    }

    /// Resolves once the reconnect targets were set since the last call (a setting made
    /// before the call counts).
    pub async fn targets_changed(&self) {
        self.targets_changed.notified().await;
    }

    pub fn reconnect_targets(&self) -> Vec<(String, Option<String>)> {
        self.reconnect_targets.lock().unwrap().clone()
    }

    pub fn carkit_started(&self, tag: SharedTag) {
        self.carkit.lock().unwrap().push(tag);
    }

    pub fn carkit_ended(&self, tag: &SharedTag) {
        self.carkit.lock().unwrap().retain(|t| !Arc::ptr_eq(t, tag));
    }

    pub fn carkit_blocks(&self, bt_mac: &str) -> bool {
        let sessions = self.carkit.lock().unwrap();
        if bt_mac.is_empty() {
            return !sessions.is_empty();
        }
        sessions.iter().any(|t| {
            t.lock()
                .unwrap()
                .phone_id
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(bt_mac))
        })
    }

    pub fn carkit_claims(&self, bt_mac: &str) -> bool {
        let sessions = self.carkit.lock().unwrap();
        sessions.iter().any(|t| {
            t.lock()
                .unwrap()
                .phone_id
                .as_deref()
                .is_none_or(|p| p.eq_ignore_ascii_case(bt_mac))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventTag;

    fn tag(mac: Option<&str>) -> SharedTag {
        Arc::new(Mutex::new(EventTag {
            phone_id: mac.map(str::to_string),
            ..Default::default()
        }))
    }

    #[test]
    fn blocks_only_the_wired_phone() {
        let state = HelperState::default();
        let wired = tag(Some("0C:6A:C4:4E:F3:2A"));
        state.carkit_started(wired.clone());
        assert!(state.carkit_blocks("0c:6a:c4:4e:f3:2a"));
        assert!(!state.carkit_blocks("AA:BB:CC:DD:EE:FF"));
        state.carkit_ended(&wired);
        assert!(!state.carkit_blocks("0C:6A:C4:4E:F3:2A"));
    }

    #[test]
    fn no_mac_falls_back_to_any_carkit_session() {
        let state = HelperState::default();
        assert!(!state.carkit_blocks(""));
        let unlearned = tag(None);
        state.carkit_started(unlearned.clone());
        assert!(state.carkit_blocks(""));
        assert!(!state.carkit_blocks("AA:BB:CC:DD:EE:FF"));
        state.carkit_ended(&unlearned);
        assert!(!state.carkit_blocks(""));
    }

    #[test]
    fn carkit_claims_its_phone_and_any_it_has_not_identified() {
        let state = HelperState::default();
        assert!(!state.carkit_claims("0c:6a:c4:4e:f3:2a"));
        let unidentified = tag(None);
        state.carkit_started(unidentified.clone());
        assert!(state.carkit_claims("AA:BB:CC:DD:EE:FF"));
        unidentified.lock().unwrap().phone_id = Some("0C:6A:C4:4E:F3:2A".into());
        assert!(state.carkit_claims("0c:6a:c4:4e:f3:2a"));
        assert!(!state.carkit_claims("AA:BB:CC:DD:EE:FF"));
        state.carkit_ended(&unidentified);
        assert!(!state.carkit_claims("0c:6a:c4:4e:f3:2a"));
    }

    #[test]
    fn bluetooth_waits_only_while_a_phone_on_the_cable_has_no_wired_session() {
        let state = HelperState::default();
        assert!(!state.wired_setting_up());
        state.set_on_usb(["00008120".to_string()]);
        assert!(state.wired_setting_up());
        let (restart, again) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        state.wired_started("00008120", restart, again);
        assert!(!state.wired_setting_up());
        state.wired_ended("00008120");
        assert!(state.wired_setting_up());
        state.set_on_usb([]);
        assert!(!state.wired_setting_up());
    }

    #[tokio::test]
    async fn the_last_wireless_session_ending_asks_the_wired_ones_again() {
        let state = HelperState::default();
        let (restart, again) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        state.wired_started("00008120", restart, again.clone());
        assert!(!state.wireless_active("0c:6a:c4:4e:f3:2a"));
        assert!(!state.wireless_active(""));
        state.wireless_up("0c:6a:c4:4e:f3:2a");
        state.wireless_up("0C:6A:C4:4E:F3:2A");
        assert!(state.wireless_active("0C:6A:C4:4E:F3:2A"));
        state.wireless_down("0c:6a:c4:4e:f3:2a");
        assert!(state.wireless_active("0c:6a:c4:4e:f3:2a"));
        state.wireless_down("0c:6a:c4:4e:f3:2a");
        assert!(!state.wireless_active("0c:6a:c4:4e:f3:2a"));
        again.notified().await;
        state.wireless_down("0c:6a:c4:4e:f3:2a");
    }

    #[tokio::test]
    async fn a_wired_session_is_asked_for_another_start_without_being_ended() {
        let state = HelperState::default();
        let (restart, again) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        state.wired_started("00008120", restart.clone(), again.clone());

        assert!(!state.start_wired_again("00008030"));
        assert!(state.start_wired_again("00008120"));
        again.notified().await;
        assert!(!state.take_redo("00008120"));

        state.wired_ended("00008120");
        assert!(!state.start_wired_again("00008120"));
    }

    #[tokio::test]
    async fn a_stuck_wired_session_is_asked_for_a_usb_reset() {
        let state = HelperState::default();
        let reset =
            state.wired_started("00008120", Arc::new(Notify::new()), Arc::new(Notify::new()));

        assert!(!state.reset_wired("00008030"));
        assert!(state.reset_wired("00008120"));
        reset.notified().await;

        state.wired_ended("00008120");
        assert!(!state.reset_wired("00008120"));
    }

    #[tokio::test]
    async fn a_phone_on_bluetooth_is_asked_for_another_start_on_its_newest_link() {
        let state = HelperState::default();
        assert!(!state.start_wireless_again("0c:6a:c4:4e:f3:2a"));
        let old = state.wireless_started("0c:6a:c4:4e:f3:2a");
        let new = state.wireless_started("0C:6A:C4:4E:F3:2A");
        state.wireless_ended("0C:6A:C4:4E:F3:2A", &old);

        assert!(state.start_wireless_again("0c:6a:c4:4e:f3:2a"));
        new.notified().await;

        state.wireless_ended("0c:6a:c4:4e:f3:2a", &new);
        assert!(!state.start_wireless_again("0C:6A:C4:4E:F3:2A"));
    }

    #[test]
    fn a_phone_with_a_link_is_known_whatever_the_case_of_its_mac() {
        let state = HelperState::default();
        assert!(!state.link_active("0c:6a:c4:4e:f3:2a"));
        state.link_up("0c:6a:c4:4e:f3:2a");
        assert!(state.link_active("0C:6A:C4:4E:F3:2A"));
        state.link_down("0C:6A:C4:4E:F3:2A");
        assert!(!state.link_active("0c:6a:c4:4e:f3:2a"));
    }

    #[test]
    fn an_old_link_ending_keeps_the_new_one() {
        let state = HelperState::default();
        state.link_up("0C:6A:C4:4E:F3:2A");
        state.link_up("0C:6A:C4:4E:F3:2A");
        state.link_down("0C:6A:C4:4E:F3:2A");
        assert!(state.link_active("0C:6A:C4:4E:F3:2A"));
        state.link_down("0C:6A:C4:4E:F3:2A");
        assert!(!state.link_active("0C:6A:C4:4E:F3:2A"));
    }
}
