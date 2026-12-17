// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the helper may start before the system bus and before bluetoothd. It waits
//! for both instead of giving Bluetooth up for good, and follows bluetoothd when it leaves
//! the bus and comes back (a restart), so that the caller can register again.

use std::future::Future;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
pub use zbus::Connection;
use zbus::{MatchRule, MessageStream};

/// BlueZ's name on the system bus.
pub const BLUEZ: &str = "org.bluez";

/// How often a system bus that is not there yet is tried again (a failed connect to a
/// missing socket costs one system call).
pub const BUS_POLL: Duration = Duration::from_millis(250);

/// How often a wait that goes on says so again in the log.
pub const STILL_WAITING: Duration = Duration::from_secs(30);

fn secs(since: Instant) -> String {
    format!("{:.1} s", since.elapsed().as_secs_f32())
}

/// Connects with `connect` until it works. The first failure and then one line every
/// `STILL_WAITING` go to the log; there is no last attempt.
pub async fn bus_with<F, Fut>(what: &str, poll: Duration, mut connect: F) -> Connection
where
    F: FnMut() -> Fut,
    Fut: Future<Output = zbus::Result<Connection>>,
{
    let started = Instant::now();
    let mut told: Option<Instant> = None;
    loop {
        match connect().await {
            Ok(conn) => {
                if told.is_some() {
                    println!("[bt] {what} is up after {}", secs(started));
                }
                return conn;
            }
            Err(e) => {
                let line = match told {
                    None => Some(format!("no {what} yet ({e}), waiting for it")),
                    Some(at) if at.elapsed() >= STILL_WAITING => {
                        Some(format!("still no {what} after {}", secs(started)))
                    }
                    Some(_) => None,
                };
                if let Some(line) = line {
                    println!("[bt] {line}");
                    told = Some(Instant::now());
                }
                tokio::time::sleep(poll).await;
            }
        }
    }
}

/// The system bus, waited for.
pub async fn system_bus() -> Connection {
    bus_with("system bus", BUS_POLL, Connection::system).await
}

const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

/// The unique name that owns `name` now, if any.
async fn owner_of(conn: &Connection, name: &str) -> Option<String> {
    let reply = conn
        .call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "GetNameOwner", &(name,))
        .await
        .ok()?;
    reply.body().deserialize::<String>().ok()
}

/// Follows the owner of one name on the bus.
pub struct Owner {
    conn: Connection,
    changes: MessageStream,
    name: &'static str,
    current: Option<String>,
}

impl Owner {
    /// Subscribes first and only then asks for the current owner, so that an owner who
    /// comes in between is seen either way.
    pub async fn follow(conn: &Connection, name: &'static str) -> zbus::Result<Self> {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(DBUS)
            .interface(DBUS)
            .member("NameOwnerChanged")
            .add_arg(name)
            .build()?;
        let changes = MessageStream::for_match_rule(rule, conn, None).await?;
        let current = owner_of(conn, name).await;
        Ok(Self {
            conn: conn.clone(),
            changes,
            name,
            current,
        })
    }

    /// The unique name that owns the name now, if any.
    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// Waits for the next change of owner; `None` when the name was released (its owner
    /// left), the new owner's unique name when it was taken. `Err` when the bus is gone.
    pub async fn changed(&mut self) -> zbus::Result<Option<String>> {
        loop {
            let Some(message) = self.changes.next().await else {
                return Err(zbus::Error::Failure(
                    "the system bus connection ended".into(),
                ));
            };
            let (name, _old, new): (String, String, String) = message?.body().deserialize()?;
            if name != self.name {
                continue;
            }
            let owner = (!new.is_empty()).then_some(new);
            if owner == self.current {
                continue;
            }
            self.current = owner.clone();
            return Ok(owner);
        }
    }

    /// Waits until the name has an owner (at once when it has one) and returns it. Says so
    /// in the log when it has to wait, and again every `STILL_WAITING`.
    pub async fn owned(&mut self, who: &str) -> zbus::Result<String> {
        if let Some(owner) = self.current.clone() {
            return Ok(owner);
        }
        // asked again: the first answer may have been lost to a bus that was still busy
        if let Some(owner) = owner_of(&self.conn, self.name).await {
            self.current = Some(owner.clone());
            return Ok(owner);
        }
        let started = Instant::now();
        println!("[bt] waiting for {who} ({}) on the system bus", self.name);
        loop {
            tokio::select! {
                changed = self.changed() => {
                    if let Some(owner) = changed? {
                        println!("[bt] {who} is on the system bus after {}", secs(started));
                        return Ok(owner);
                    }
                }
                _ = tokio::time::sleep(STILL_WAITING) => {
                    println!("[bt] still waiting for {who} ({}) after {}", self.name, secs(started));
                }
            }
        }
    }
}
