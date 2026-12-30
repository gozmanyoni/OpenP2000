// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use livi_core_proto::helper::HelperSockets;
use livi_helper_stack::bluez_wait::{self, Owner};
use livi_helper_stack::bringup::CpConfig;
use livi_helper_stack::bt;
use livi_helper_stack::driver::spawn_link;
use livi_helper_stack::ident::Identity;
use livi_helper_stack::livi_sock::{Bluez, Broadcaster, run_bluetooth};
use livi_helper_stack::mfi_async::SharedCoprocessor;
use livi_helper_stack::pairing::Pairing;
use livi_helper_stack::reconnect;
use livi_helper_stack::sco::ScoSink;
use livi_helper_stack::state::HelperState;
use livi_wifi::Security;
use tokio::sync::{mpsc, watch};

use crate::aa::{AaConfig, Told, WiredPhones, bootstrap, chosen_ap, stream};

const AP_IP: &str = "10.10.0.1";

pub struct Bluetooth {
    pub adapter: String,
    pub wireless: bt::Wireless,
    pub sockets: HelperSockets,
    pub auth: SharedCoprocessor,
    pub identity: Identity,
    pub cp: CpConfig,
    pub dongle_ap: bool,
    pub bcast: Broadcaster,
    pub state: Arc<HelperState>,
    pub bluez: Arc<watch::Sender<Option<Bluez>>>,
    pub aa_events: Broadcaster,
    pub wired_phones: WiredPhones,
    pub sco_sink: ScoSink,
    pub pairing: Pairing,
    pub network: watch::Receiver<bool>,
    /// OpenP2000: the BlueZ start already under way (`start_early`), or `None` to start it here.
    pub early: Option<EarlyStart>,
}

pub fn session_cp(cp: &CpConfig, dongle_ap: bool) -> CpConfig {
    if !dongle_ap {
        return cp.clone();
    }
    CpConfig {
        ap_mac: livi_link_host::ap::mac().or_else(|| cp.ap_mac.clone()),
        av_address: livi_link_host::link::address(),
        ..cp.clone()
    }
}

async fn resolve_cp(cp: &CpConfig, dongle_ap: bool) -> CpConfig {
    let base = cp.clone();
    tokio::task::spawn_blocking(move || session_cp(&base, dongle_ap))
        .await
        .unwrap_or_else(|_| cp.clone())
}

async fn adapter(chosen: &str) -> String {
    let adapter = crate::or(chosen, "hci0");
    if adapter != livi_link_host::link::CHOICE {
        return adapter;
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let ours = Arc::new(AtomicBool::new(false));
    let lost = ours.clone();
    livi_link_host::bt::attach(
        move |index| {
            ours.store(true, Ordering::Relaxed);
            if tx.send(index).is_err() {
                eprintln!("[bt] the dongle's controller came back, starting over with it");
                std::process::exit(1);
            }
        },
        move || {
            if lost.load(Ordering::Relaxed) {
                eprintln!("[bt] the dongle's controller is gone, starting over");
                std::process::exit(1);
            }
        },
    );
    match rx.recv().await {
        Some(index) => format!("hci{index}"),
        None => {
            eprintln!("[bt] the dongle's controller is out of reach, starting over");
            std::process::exit(1);
        }
    }
}

/// OpenP2000: the system bus and bluetoothd may come after the helper (the start-up runs
/// core before Bluetooth is up). Both are waited for, without a limit, instead of Bluetooth
/// being given up for good; a start that fails because bluetoothd left the bus meanwhile
/// starts over on a new connection. Returns the started BlueZ side and a follower of
/// bluetoothd's name made before the start, for its restarts.
async fn start_when_there(
    adapter: &str,
    alias: &str,
    wireless: bt::Wireless,
    pairing: &Pairing,
) -> Result<(BtStarted, Owner), Box<dyn Error>> {
    loop {
        // OpenP2000: one line per step before the profiles (the car log showed 1.2 s between
        // "Bluetooth starts first" and the profiles' start, with nothing to place it).
        let conn = bluez_wait::system_bus().await;
        println!("[bt] system bus connected ({})", bt::uptime());
        Owner::follow(&conn, bluez_wait::BLUEZ)
            .await?
            .owned("bluetoothd")
            .await?;
        println!("[bt] bluetoothd on the bus ({})", bt::uptime());
        let _ = tokio::task::spawn_blocking(move || livi_helper_stack::bluetoothd::setup(wireless))
            .await;
        println!("[bt] bluetoothd settings checked ({})", bt::uptime());
        // made after setup, which restarts bluetoothd where systemd runs it: this follower
        // starts from the owner that the registration below meets
        let mut restarts = Owner::follow(&conn, bluez_wait::BLUEZ).await?;
        let before = restarts.owned("bluetoothd").await?;
        println!(
            "[helper] starting BlueZ profile on {adapter} (wireless CarPlay {}, wireless Android Auto {})",
            if wireless.carplay { "on" } else { "off" },
            if wireless.android_auto { "on" } else { "off" }
        );
        match bt::start_on(conn.clone(), adapter, alias, wireless, pairing.clone()).await {
            Ok(started) => return Ok((started, restarts)),
            Err(e) => {
                let now = Owner::follow(&conn, bluez_wait::BLUEZ).await?;
                if now.current() == Some(before.as_str()) {
                    return Err(e.into());
                }
                println!(
                    "[bt] bluetoothd left the system bus during the start ({e}), starting over"
                );
            }
        }
    }
}

type BtStarted = (
    bluez_wait::Connection,
    mpsc::UnboundedReceiver<bt::IncomingConn>,
    bt::Held,
);

type Started = (String, BtStarted, Owner);

/// `LIVI_BT_ADAPTER_FIRST`: the BlueZ start (system bus, bluetoothd, profiles, then the
/// adapter powered) begins as the helper's first step, on its own task, instead of after the
/// MFi probe, the sockets and the announcements. The steps and their order are the same;
/// only their start is sooner. `0` starts it where it started before. On unless `0`.
/// (OpenP2000.)
pub fn adapter_first(var: Option<String>) -> bool {
    var.is_none_or(|v| v.trim() != "0")
}

/// The BlueZ start begun ahead of the rest of the helper; `serve` takes it over. Dropped
/// before that, the start is called off. (OpenP2000.)
pub struct EarlyStart(Option<tokio::task::JoinHandle<Result<Started, String>>>);

impl EarlyStart {
    async fn wait(mut self) -> Result<Started, Box<dyn Error>> {
        let Some(task) = self.0.take() else {
            return Err("the early Bluetooth start was already taken".into());
        };
        match task.await {
            Ok(started) => started.map_err(Into::into),
            Err(e) => Err(format!("the early Bluetooth start ended: {e}").into()),
        }
    }
}

impl Drop for EarlyStart {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

/// Starts the BlueZ side now: waits for the system bus and bluetoothd, registers the agent
/// and profiles and powers the adapter, exactly as `serve` does when it starts it itself.
pub fn start_early(
    chosen: String,
    alias: String,
    wireless: bt::Wireless,
    pairing: Pairing,
) -> EarlyStart {
    println!("[helper] Bluetooth starts first ({})", bt::uptime());
    EarlyStart(Some(tokio::spawn(async move {
        let adapter = adapter(&chosen).await;
        start_when_there(&adapter, &alias, wireless, &pairing)
            .await
            .map(|(started, restarts)| (adapter, started, restarts))
            .map_err(|e| e.to_string())
    })))
}

/// What a bluetoothd that restarted is told again: the agent, the profiles, the adapter's
/// state, HFP, the media player and (when on) Android Auto. The objects stay served on the
/// same connection, so connections still arrive where they did. (OpenP2000.)
struct Again {
    conn: bluez_wait::Connection,
    adapter: String,
    alias: String,
    wireless: bt::Wireless,
    hfp: livi_helper_stack::hfp::Hfp,
    events: Broadcaster,
}

impl Again {
    async fn follow(self, mut owner: Owner) {
        loop {
            match owner.changed().await {
                Err(e) => {
                    eprintln!("[bt] bluetoothd is no longer followed: {e}");
                    return;
                }
                Ok(None) => {
                    println!("[bt] bluetoothd left the system bus, Bluetooth waits for it");
                }
                Ok(Some(_)) => {
                    println!("[bt] bluetoothd is back on the system bus, registering again");
                    self.register().await;
                }
            }
        }
    }

    async fn register(&self) {
        let (conn, adapter) = (&self.conn, self.adapter.as_str());
        if let Err(e) = bt::register_again(conn, adapter, &self.alias, self.wireless).await {
            eprintln!("[bt] registering again failed: {e}");
            return;
        }
        if let Err(e) = bt::start_hfp(conn, adapter, self.hfp.clone()).await {
            eprintln!("[hfp] profile registration failed: {e}");
        }
        if self.wireless.android_auto
            && let Err(e) = bt::register_aa(conn).await
        {
            eprintln!("[aa] profile registration failed: {e}");
        }
        if let Err(e) = bt::start_media_player(conn, adapter, self.events.clone()).await {
            eprintln!("[bt] media player failed: {e}");
        }
        println!("[helper] adapter on {adapter} up again");
    }
}

pub async fn serve(b: Bluetooth, mut stop: watch::Receiver<bool>) -> Result<(), Box<dyn Error>> {
    let wireless = b.wireless;
    let (adapter, (conn, mut incoming, held), restarts) = match b.early {
        Some(early) => early.wait().await?,
        None => {
            let adapter = adapter(&b.adapter).await;
            let (started, restarts) =
                start_when_there(&adapter, &b.identity.name, wireless, &b.pairing).await?;
            (adapter, started, restarts)
        }
    };
    let bt_mac = bt::adapter_address(&conn, &adapter).await?;
    println!(
        "[helper] adapter {} up (RFCOMM ch {})",
        livi_base::hex::mac(&bt_mac),
        bt::IAP_CHANNEL
    );
    println!("[bt] {adapter} up ({})", bt::uptime());
    livi_helper_stack::start_nice::end("the adapter is up");
    let identity = Identity {
        bt_mac,
        ..b.identity.clone()
    };
    let _ = b.bluez.send(Some(Bluez {
        bus: conn.clone(),
        adapter: adapter.clone(),
        bt_mac,
    }));

    tokio::spawn(livi_helper_stack::lost_bond::watch(
        conn.clone(),
        adapter.clone(),
    ));
    tokio::spawn(reconnect::run(
        reconnect::Bluez {
            conn: conn.clone(),
            adapter: adapter.clone(),
            ap_iface: b.cp.wifi_iface.clone(),
            pairing: b.pairing.clone(),
            refusals: Default::default(),
            alias: b.identity.name.clone(),
            wireless,
        },
        b.state.clone(),
    ));

    let hfp = livi_helper_stack::hfp::Hfp::default();
    hfp.set_events(b.aa_events.clone());
    // OpenP2000: the CarPlay start watchdog does not give up a link during a call.
    b.state.set_call_probe({
        let hfp = hfp.clone();
        Arc::new(move || hfp.in_call())
    });
    if let Err(e) = bt::start_hfp(&conn, &adapter, hfp.clone()).await {
        eprintln!("[hfp] profile registration failed: {e}");
    }
    livi_helper_stack::sco::serve(
        b.sockets.sco_mic.clone(),
        b.aa_events.clone(),
        b.sco_sink.clone(),
    );

    if wireless.android_auto {
        tokio::spawn(bt::offer_network(
            conn.clone(),
            adapter.clone(),
            b.network.clone(),
        ));
        crate::aa::serve_wifi(
            livi_aa::consts::TCP_PORT,
            b.sockets.sessions.clone(),
            b.aa_events.clone(),
        );
        let android_auto = bt::start_aa(&conn, &adapter)
            .await
            .map_err(|e| e.to_string());
        match android_auto {
            Ok(incoming) => {
                let cfg = AaConfig {
                    ssid: b.cp.ssid.clone(),
                    passphrase: b.cp.passphrase.clone(),
                    channel: b.cp.channel,
                    wifi_iface: b.cp.wifi_iface.clone(),
                    ap_ip: std::env::var("LIVI_AP_IP").unwrap_or_else(|_| AP_IP.into()),
                    port: livi_aa::consts::TCP_PORT,
                };
                if let Err(e) = bt::start_ble_ad(&conn, &adapter, &identity.name).await {
                    eprintln!("[aa] BLE advertisement failed: {e}");
                }
                tokio::spawn(watch_android_auto(
                    incoming,
                    cfg,
                    b.aa_events.clone(),
                    b.wired_phones.clone(),
                    b.state.clone(),
                    b.dongle_ap,
                ));
            }
            Err(e) => eprintln!("[aa] profile registration failed: {e}"),
        }
    }

    let shared_events = b.pairing.events();
    tokio::spawn(livi_helper_stack::avrcp_keys::watch(shared_events.clone()));
    let mpris = match bt::start_media_player(&conn, &adapter, shared_events.clone()).await {
        Ok(handle) => Some(handle),
        Err(e) => {
            eprintln!("[bt] media player failed: {e}");
            None
        }
    };
    {
        let bus = conn.clone();
        let player = mpris.clone();
        let deps = livi_helper_stack::shared_sock::SharedSockDeps {
            adapter: adapter.clone(),
            wifi_iface: b.cp.wifi_iface.clone(),
            events: shared_events,
            set_playback_status: Box::new(move |state| {
                let Some(h) = mpris.clone() else { return };
                let status = match state {
                    "playing" => "Playing",
                    "paused" => "Paused",
                    _ => "Stopped",
                };
                tokio::spawn(async move { h.set_status(status).await });
            }),
            set_track: Box::new(move |track| {
                let Some(h) = player.clone() else { return };
                tokio::spawn(async move { h.set_track(track).await });
            }),
            deauth_dongle: b
                .dongle_ap
                .then_some(livi_link_host::ap::deauth as fn() -> Option<usize>),
            bluetooth: None,
            pairing: b.pairing.clone(),
        };
        let path = b.sockets.shared.clone();
        tokio::spawn(async move {
            if let Err(e) = livi_helper_stack::shared_sock::serve(&path, Some(bus), deps).await {
                eprintln!("[shared-sock] ended: {e}");
            }
        });
    }

    let again = tokio::spawn(
        Again {
            conn: conn.clone(),
            adapter: adapter.clone(),
            alias: b.identity.name.clone(),
            wireless,
            hfp,
            events: b.pairing.events(),
        }
        .follow(restarts),
    );
    let _again = AbortOnDrop(again);

    let bus = conn.clone();
    loop {
        tokio::select! {
            _ = stop.changed() => {
                bt::let_go(&conn, &adapter, &held).await;
                return Ok(());
            }
            conn = incoming.recv(), if wireless.carplay => {
                let Some(conn) = conn else { return Ok(()) };
                let cp = CpConfig { on_cable: Some(bt::on_cable(b.state.clone(), &bus, &adapter)), ..resolve_cp(&b.cp, b.dongle_ap).await };
                run_bluetooth(|cfg| spawn_link(conn.fd, cfg, false), b.auth.clone(), identity.clone(), cp, b.bcast.clone(), b.state.clone(), conn.peer_mac);
            }
        }
    }
}

async fn access_point(cfg: &AaConfig, dongle_ap: bool) -> Told {
    let base = cfg.clone();
    tokio::task::spawn_blocking(move || {
        let wifi = if dongle_ap {
            livi_link_host::link::CHOICE
        } else {
            &base.wifi_iface
        };
        chosen_ap(&base, base.passphrase.clone(), wifi)
    })
    .await
    .unwrap_or_else(|_| (cfg.clone(), Security::default(), String::new()))
}

async fn watch_android_auto(
    mut incoming: mpsc::UnboundedReceiver<bt::IncomingConn>,
    cfg: AaConfig,
    bcast: Broadcaster,
    wired: WiredPhones,
    state: Arc<HelperState>,
    dongle_ap: bool,
) {
    while let Some(conn) = incoming.recv().await {
        println!("[aa] phone connected mac={}", conn.peer_mac);
        let (cfg, bcast, wired, state) = (cfg.clone(), bcast.clone(), wired.clone(), state.clone());
        tokio::spawn(async move {
            let mac = conn.peer_mac;
            match stream(conn.fd) {
                Ok(sock) => {
                    let told = access_point(&cfg, dongle_ap).await;
                    bootstrap(sock, &mac, told, &bcast, &wired, &state).await;
                }
                Err(e) => eprintln!("[aa] {mac}: {e}"),
            }
        });
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_adapter_starts_first_unless_switched_off_with_zero() {
        assert!(adapter_first(None));
        assert!(adapter_first(Some("1".into())));
        assert!(adapter_first(Some(String::new())));
        assert!(!adapter_first(Some("0".into())));
        assert!(!adapter_first(Some(" 0\n".into())));
    }

    #[tokio::test]
    async fn an_early_start_that_is_dropped_is_called_off() {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _tx = tx;
            std::future::pending::<Result<Started, String>>().await
        });
        drop(EarlyStart(Some(task)));
        assert!(rx.await.is_err(), "the start's task still runs");
    }

    #[tokio::test]
    async fn an_early_start_that_failed_fails_serve_as_before() {
        let early = EarlyStart(Some(tokio::spawn(async { Err("no adapter".to_string()) })));
        let e = early.wait().await.err().expect("an error");
        assert_eq!(e.to_string(), "no adapter");
    }
}
