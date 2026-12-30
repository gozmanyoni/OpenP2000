// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the helper's Bluetooth start against a private dbus-daemon and a stand-in
//! for bluetoothd (`org.bluez`) that comes late, never, or restarts. Skipped (with a line on
//! stderr) where there is no dbus-daemon; `platform/p2000/test-helper-bus.sh` runs these in
//! the P2000 root, which has one.
#![cfg(all(target_os = "linux", feature = "bluez"))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use livi_helper_stack::bluez_wait::{self, Owner};
use livi_helper_stack::bt::{self, IAP_SERVER_UUID, Wireless};
use livi_helper_stack::pairing::Pairing;
use zbus::connection::Builder;
use zbus::{Connection, ObjectPath, OwnedVariant};

const DAEMON: &str = "/usr/bin/dbus-daemon";

/// A private bus in a directory of its own; killed and removed when dropped.
struct Bus {
    dir: PathBuf,
    daemon: Option<Child>,
}

impl Bus {
    /// A directory with the bus's config; the daemon itself is started by `start`.
    fn new(tag: &str) -> Option<Self> {
        if !Path::new(DAEMON).exists() {
            eprintln!("no {DAEMON}: skipped");
            return None;
        }
        let dir = std::env::temp_dir().join(format!("livi-bus-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>custom</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.display()
        );
        std::fs::write(dir.join("bus.conf"), config).unwrap();
        Some(Self { dir, daemon: None })
    }

    fn address(&self) -> String {
        format!("unix:path={}/bus", self.dir.display())
    }

    async fn start(&mut self) {
        let child = Command::new(DAEMON)
            .arg(format!("--config-file={}/bus.conf", self.dir.display()))
            .arg("--nofork")
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon starts");
        self.daemon = Some(child);
        for _ in 0..200 {
            if self.dir.join("bus").exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the private bus did not come up");
    }

    async fn connect(&self) -> Connection {
        Builder::address(self.address().as_str())
            .build()
            .await
            .unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        if let Some(mut d) = self.daemon.take() {
            let _ = d.kill();
            let _ = d.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the stand-in for bluetoothd was told, in order.
type Told = Arc<Mutex<Vec<String>>>;

struct Managers(Told);

#[zbus::interface(name = "org.bluez.ProfileManager1")]
impl Managers {
    fn register_profile(
        &self,
        _path: ObjectPath<'_>,
        uuid: String,
        _options: HashMap<String, OwnedVariant>,
    ) {
        self.0.lock().unwrap().push(format!("profile {uuid}"));
    }
}

struct Agents(Told);

#[zbus::interface(name = "org.bluez.AgentManager1")]
impl Agents {
    fn register_agent(&self, path: ObjectPath<'_>, capability: String) {
        self.0
            .lock()
            .unwrap()
            .push(format!("agent {} {capability}", path.as_str()));
    }
    fn request_default_agent(&self, path: ObjectPath<'_>) {
        self.0
            .lock()
            .unwrap()
            .push(format!("default agent {}", path.as_str()));
    }
}

struct Adapter {
    told: Told,
    alias: String,
    powered: bool,
    discoverable: bool,
    pairable: bool,
    timeout: u32,
}

#[zbus::interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn address(&self) -> String {
        "00:11:22:33:44:55".into()
    }
    #[zbus(property)]
    fn alias(&self) -> String {
        self.alias.clone()
    }
    #[zbus(property)]
    fn set_alias(&mut self, v: String) {
        self.told.lock().unwrap().push(format!("Alias={v}"));
        self.alias = v;
    }
    #[zbus(property)]
    fn powered(&self) -> bool {
        self.powered
    }
    #[zbus(property)]
    fn set_powered(&mut self, v: bool) {
        self.told.lock().unwrap().push(format!("Powered={v}"));
        self.powered = v;
    }
    #[zbus(property)]
    fn discoverable(&self) -> bool {
        self.discoverable
    }
    #[zbus(property)]
    fn set_discoverable(&mut self, v: bool) {
        self.told.lock().unwrap().push(format!("Discoverable={v}"));
        self.discoverable = v;
    }
    #[zbus(property)]
    fn pairable(&self) -> bool {
        self.pairable
    }
    #[zbus(property)]
    fn set_pairable(&mut self, v: bool) {
        self.told.lock().unwrap().push(format!("Pairable={v}"));
        self.pairable = v;
    }
    #[zbus(property)]
    fn discoverable_timeout(&self) -> u32 {
        self.timeout
    }
    #[zbus(property)]
    fn set_discoverable_timeout(&mut self, v: u32) {
        self.timeout = v;
    }
}

/// A stand-in for bluetoothd on `bus`: org.bluez with the two managers and hci0.
async fn bluetoothd(bus: &Bus, told: &Told) -> Connection {
    Builder::address(bus.address().as_str())
        .name("org.bluez")
        .serve_at("/org/bluez", Managers(told.clone()))
        .serve_at("/org/bluez", Agents(told.clone()))
        .serve_at(
            "/org/bluez/hci0",
            Adapter {
                told: told.clone(),
                alias: String::new(),
                powered: false,
                discoverable: false,
                pairable: false,
                timeout: 180,
            },
        )
        .build()
        .await
        .unwrap()
}

fn carplay() -> Wireless {
    Wireless {
        carplay: true,
        android_auto: false,
    }
}

fn registered(told: &Told) -> bool {
    let t = told.lock().unwrap();
    t.iter().any(|l| l == &format!("profile {IAP_SERVER_UUID}"))
        && t.iter().any(|l| l.starts_with("agent /livi/cp/agent"))
        && t.iter().any(|l| l == "default agent /livi/cp/agent")
        && t.iter().any(|l| l == "Alias=Car")
        && t.iter().any(|l| l == "Powered=true")
        && t.iter().any(|l| l == "Discoverable=true")
        && t.iter().any(|l| l == "Pairable=true")
}

#[tokio::test]
async fn a_system_bus_that_comes_late_is_waited_for() {
    let Some(mut bus) = Bus::new("late-bus") else {
        return;
    };
    let address = bus.address();
    let waiting = tokio::spawn(async move {
        bluez_wait::bus_with("test bus", Duration::from_millis(50), || {
            let address = address.clone();
            async move { Builder::address(address.as_str()).build().await }
        })
        .await
    });
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        !waiting.is_finished(),
        "connected to a bus that is not there"
    );
    bus.start().await;
    let conn = tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("connected once the bus was up")
        .unwrap();
    assert!(conn.unique_name().is_some());
}

#[tokio::test]
async fn without_the_wait_a_start_before_bluetoothd_fails() {
    // what the helper did before: register at once, and give Bluetooth up on the error
    let Some(mut bus) = Bus::new("no-wait") else {
        return;
    };
    bus.start().await;
    let conn = bus.connect().await;
    let started = bt::start_on(conn, "hci0", "Car", carplay(), Pairing::default()).await;
    assert!(
        started.is_err(),
        "registered with a bluetoothd that is not there"
    );
}

#[tokio::test]
async fn a_bluetoothd_that_comes_late_is_registered_with() {
    let Some(mut bus) = Bus::new("late-bluez") else {
        return;
    };
    bus.start().await;
    let told = Told::default();
    let conn = bus.connect().await;
    let helper = tokio::spawn(async move {
        let mut owner = Owner::follow(&conn, bluez_wait::BLUEZ).await.unwrap();
        owner.owned("bluetoothd").await.unwrap();
        bt::start_on(conn, "hci0", "Car", carplay(), Pairing::default())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!helper.is_finished(), "went ahead without bluetoothd");
    let _bluez = bluetoothd(&bus, &told).await;
    tokio::time::timeout(Duration::from_secs(30), helper)
        .await
        .expect("registered once bluetoothd was there")
        .unwrap()
        .unwrap();
    assert!(registered(&told), "told: {:?}", told.lock().unwrap());
}

#[tokio::test]
async fn a_bluetoothd_that_never_comes_is_waited_for_without_giving_up() {
    let Some(mut bus) = Bus::new("never") else {
        return;
    };
    bus.start().await;
    let conn = bus.connect().await;
    let mut owner = Owner::follow(&conn, bluez_wait::BLUEZ).await.unwrap();
    assert_eq!(owner.current(), None);
    let waited = tokio::time::timeout(Duration::from_millis(1500), owner.owned("bluetoothd")).await;
    assert!(
        waited.is_err(),
        "the wait ended without bluetoothd: {waited:?}"
    );
}

#[tokio::test]
async fn a_restarted_bluetoothd_is_registered_with_again() {
    let Some(mut bus) = Bus::new("restart") else {
        return;
    };
    bus.start().await;
    let first = Told::default();
    let bluez = bluetoothd(&bus, &first).await;
    let conn = bus.connect().await;
    let mut owner = Owner::follow(&conn, bluez_wait::BLUEZ).await.unwrap();
    let was = owner.owned("bluetoothd").await.unwrap();
    let (conn, _incoming, _held) = bt::start_on(conn, "hci0", "Car", carplay(), Pairing::default())
        .await
        .unwrap();
    assert!(registered(&first));

    // bluetoothd goes away...
    bluez.release_name("org.bluez").await.unwrap();
    drop(bluez);
    let gone = tokio::time::timeout(Duration::from_secs(10), owner.changed())
        .await
        .expect("saw bluetoothd leave")
        .unwrap();
    assert_eq!(gone, None);

    // ...and comes back as a new process that knows nothing of LIVI
    let second = Told::default();
    let _bluez = bluetoothd(&bus, &second).await;
    let back = tokio::time::timeout(Duration::from_secs(10), owner.changed())
        .await
        .expect("saw bluetoothd come back")
        .unwrap();
    assert!(back.is_some() && back.as_deref() != Some(was.as_str()));
    assert!(second.lock().unwrap().is_empty());
    bt::register_again(&conn, "hci0", "Car", carplay())
        .await
        .unwrap();
    assert!(registered(&second), "told: {:?}", second.lock().unwrap());
}
