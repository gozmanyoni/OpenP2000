// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;
#[cfg(feature = "bluez")]
use zbus::Connection;

use crate::state::HelperState;

pub const PING_TIMEOUT: Duration = Duration::from_secs(1);
const FAST_INTERVAL: Duration = Duration::from_secs(1);
const FAST_ATTEMPTS: u32 = 15;
const SLOW_INTERVAL: Duration = Duration::from_secs(30);
/// The longest wait between pages of a phone that keeps failing. (OpenP2000.)
const SLOWEST_INTERVAL: Duration = Duration::from_secs(120);

/// The wait before the next page after `failed` failed pages in a row (at least
/// `FAST_ATTEMPTS`): `SLOW_INTERVAL`, doubled for each further run of `FAST_ATTEMPTS`
/// failures, at most `SLOWEST_INTERVAL`. A phone that answered pages is paged again at once,
/// and a phone coming into range connects by itself. On the P2000 (RTL8761B over UART) a
/// quarter of an hour of pages to a phone that refused them every time left the controller
/// taking no incoming connection until Bluetooth was switched off and on (2026-12-17); paging
/// less often is meant to make that less likely, it is not shown to prevent it. (OpenP2000.)
fn slow_wait(failed: u32) -> Duration {
    let runs = failed.saturating_sub(FAST_ATTEMPTS) / FAST_ATTEMPTS;
    SLOW_INTERVAL
        .saturating_mul(1u32 << runs.min(8))
        .min(SLOWEST_INTERVAL)
}
const STALE: Duration = Duration::from_secs(10);
/// The same for Android Auto: after the hands-free link the phone opens the setup channel,
/// joins the access point and connects there before there is a session. (OpenP2000.)
const STALE_ANDROID: Duration = Duration::from_secs(30);
const HFP_AG_UUID: &str = "0000111f-0000-1000-8000-00805f9b34fb";

/// How long a link may stay without a session; `wake` is the profile the phone is paged with.
fn stale_after(wake: Option<&str>) -> Duration {
    if wake == Some(HFP_AG_UUID) {
        STALE_ANDROID
    } else {
        STALE
    }
}

/// Failed pages in a row that are retried one interval apart; after them the wait doubles
/// from `FIRST_SLOW` up to `SLOW_INTERVAL`. (OpenP2000.)
const FAST_TRIES: u32 = 3;
const FIRST_SLOW: Duration = Duration::from_secs(5);

/// The wait before the next page of a phone after `failed` failed pages in a row, or none
/// for the plain interval. The first `FAST_TRIES` failures keep the interval, so a phone that
/// is a moment late at start-up still connects at once; after that 5, 10, 20 s, then 30 s,
/// and `slow_wait` from `FAST_ATTEMPTS` on. Fifteen pages 1 s apart to a phone that did not
/// take them preceded the controller's "busy" state on the car (2026-12-21). (OpenP2000.)
fn retry_wait(failed: u32) -> Option<Duration> {
    if failed < FAST_TRIES {
        None
    } else if failed >= FAST_ATTEMPTS {
        Some(slow_wait(failed))
    } else {
        Some(
            FIRST_SLOW
                .saturating_mul(1u32 << (failed - FAST_TRIES).min(8))
                .min(SLOW_INTERVAL),
        )
    }
}

/// Why a phone refused a page, as far as BlueZ's answer shows it. (OpenP2000.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// BlueZ's `br-connection-key-missing`: the phone answered "PIN or Key Missing" (HCI
    /// 0x06), so it no longer holds the bond with this unit ("Forget this car" on an iPhone).
    KeyMissing,
    /// `org.bluez.Error.AuthenticationFailed` or `...Rejected`: authentication failed
    /// without saying why.
    AuthFailed,
    /// `br-connection-refused` (or a plain "Connection refused"): the phone turned the
    /// connection down, as an iPhone that forgot the unit does (2026-12-21).
    Refused,
    /// Not an answer to a page: the link came up and no CarPlay session followed within
    /// `STALE`, so the loop dropped it.
    NoSession,
}

impl Refusal {
    fn text(self) -> &'static str {
        match self {
            Refusal::KeyMissing => "key missing",
            Refusal::AuthFailed => "authentication failed",
            Refusal::Refused => "connection refused",
            Refusal::NoSession => "connected but no session",
        }
    }
}

/// The refusal in a failed page's error text; timeouts, a busy controller and every other
/// failure are none (a phone that is away must stay paired). (OpenP2000.)
pub fn refusal_of(error: &str) -> Option<Refusal> {
    if error.contains("br-connection-key-missing") {
        Some(Refusal::KeyMissing)
    } else if error.contains("org.bluez.Error.AuthenticationFailed")
        || error.contains("org.bluez.Error.AuthenticationRejected")
    {
        Some(Refusal::AuthFailed)
    } else if error.contains("br-connection-refused") || error.contains("Connection refused") {
        Some(Refusal::Refused)
    } else {
        None
    }
}

/// A page answer that says BlueZ or the controller is still busy with an earlier connection
/// attempt: `br-connection-busy` (`org.bluez.Error.InProgress`), or SDP's "Operation already in
/// progress". (OpenP2000.)
pub fn busy_of(error: &str) -> bool {
    error.contains("br-connection-busy")
        || error.contains("org.bluez.Error.InProgress")
        || error.contains("Operation already in progress")
}

/// Busy answers (`busy_of`) with no session and no link in between after which the adapter is
/// powered off and on. Pages go out one at a time (`Paging::page_running`), so a busy answer
/// means BlueZ or the controller still holds an attempt the loop no longer waits for; one can
/// be a race with the phone's own connection or core's wake, two in a row is the state seen
/// on the car (2026-12-17 and 2026-12-21) that only Bluetooth off and on, or a reboot, ended.
/// (OpenP2000.)
const BUSY_RESETS: u32 = 2;
/// At most one adapter power cycle for busy answers in this time.
const BUSY_RESET_GAP: Duration = Duration::from_secs(300);
/// The power cycle after Forget waits this long after the last bond removal, so that the
/// removals of "Forget all" are done first.
const FORGET_SETTLE: Duration = Duration::from_secs(3);
/// No power cycle after Forget within this time of the last one.
const FORGET_GAP: Duration = Duration::from_secs(30);
/// A power cycle after Forget that stays held back (a session, a call, a pairing, a link) for
/// this long is dropped.
const FORGET_GIVE_UP: Duration = Duration::from_secs(60);
/// How often the loop asks BlueZ whether a link is up while a power cycle after Forget waits.
const QUIET_RECHECK: Duration = Duration::from_secs(5);

/// `LIVI_BT_BUSY_RESET` (default on, `0` switches it off): the adapter power cycles after busy
/// answers and after Forget. (OpenP2000.)
fn busy_reset(var: Option<String>) -> bool {
    var.is_none_or(|v| v.trim() != "0")
}

/// What keeps an adapter power cycle back, which would drop every Bluetooth link: a CarPlay
/// session (or one being set up), a hands-free call, a phone that pairs. A link with no
/// session (audio, say) is checked separately (`Paging::quiet`). (OpenP2000.)
fn reset_blocker(session: bool, call: bool, pairing: bool) -> Option<&'static str> {
    if session {
        Some("a CarPlay session is up")
    } else if call {
        Some("a call is up")
    } else if pairing {
        Some("a phone is pairing")
    } else {
        None
    }
}

/// Strikes in a row after which a phone is not paged again this boot; its bond is kept. A
/// strike is an authentication failure, a refused connection or a link dropped for want of
/// a session. Only a session or a new pairing clears them: a page that brings the link up
/// is no success if no session follows. Page timeouts are no strikes, so a phone that is
/// away is paged on (with a growing wait). (OpenP2000.)
const STRIKES: u32 = 2;

/// What the loop does with a refused page or a link without a session. A phone that says it
/// has no key is not paged again this boot and its bond on the unit is removed: the bond
/// cannot work any more, and with it gone the phone pairs afresh like a new one (the adapter
/// stays discoverable and pairable). Any other refusal stops the pages only after `STRIKES`
/// in a row and keeps the bond. Either way the phone may still connect by itself; a session
/// or a new pairing makes it a normal target again, and forgetting it drops the mark.
/// (OpenP2000.)
async fn refused(
    radio: &impl Paging,
    mac: &str,
    why: Refusal,
    held: &mut HashMap<String, Refusal>,
    strikes: &mut HashMap<String, u32>,
) {
    match why {
        Refusal::KeyMissing => {
            held.insert(mac.to_string(), why);
            strikes.remove(mac);
            let removed = radio.forget_bond(mac).await;
            println!(
                "[bt] {mac} refused the page: key missing (the phone forgot this unit); not paged \
                 again this boot, its bond {}; pair it again from the phone",
                if removed {
                    "removed"
                } else {
                    "could not be removed"
                }
            );
        }
        Refusal::AuthFailed | Refusal::Refused | Refusal::NoSession => {
            let n = strikes.entry(mac.to_string()).or_insert(0);
            *n += 1;
            let what = why.text();
            if *n >= STRIKES {
                held.insert(mac.to_string(), why);
                println!(
                    "[bt] {mac} strike {n} of {STRIKES}: {what}; not paged again this boot (until \
                     it brings up a session, pairs again or is forgotten), bond kept"
                );
            } else {
                println!("[bt] {mac} strike {n} of {STRIKES}: {what}");
            }
        }
    }
}

/// `LIVI_BT_PAGE_AT_ONCE=1`: page the first reconnect target as soon as the adapter is up
/// instead of one interval later, and while there is none, look again as soon as core names
/// one. A look that could not page yet because BlueZ does not know the phone yet or the
/// access point has no link-local address yet is repeated after a short wait (a bounded number
/// of times) instead of a whole interval. The interval and the backoff between paging attempts
/// stay as they are. Off by default. (OpenP2000.)
fn pages_at_once(var: Option<String>) -> bool {
    var.is_some_and(|v| v.trim() == "1")
}

/// `LIVI_BT_PAGE_LAST_FIRST` (default on, `0` switches it off): the phone of the last CarPlay
/// session gets the first `FIRST_PAGES` pages before any other paired device is paged, and
/// no other device is paged while a session is up or being set up. The phone of the last
/// session is the one that came up last in this run, else the first target core names (core
/// sorts its list by last use, kept in `devices.json`, which survives a restart). (OpenP2000.)
fn last_first(var: Option<String>) -> bool {
    var.is_none_or(|v| v.trim() != "0")
}

/// Pages the preferred phone gets before any other device is paged.
const FIRST_PAGES: u32 = 2;

/// Which target to look at: the preferred one while it has pages left, else round-robin.
fn pick(
    targets: &[(String, Option<String>)],
    preferred: Option<&str>,
    first_left: u32,
    turn: usize,
) -> usize {
    if first_left > 0
        && let Some(i) = preferred.and_then(|p| targets.iter().position(|(m, _)| m == p))
    {
        return i;
    }
    turn % targets.len()
}

/// The phone to page first: the last session's, if it is a target, else the first target.
fn preferred_of(targets: &[(String, Option<String>)], last: Option<&str>) -> Option<String> {
    last.filter(|l| targets.iter().any(|(m, _)| m == l))
        .map(str::to_string)
        .or_else(|| targets.first().map(|(m, _)| m.clone()))
}

/// The wait after a look that found the phone or the access point not ready yet.
const QUICK_INTERVAL: Duration = Duration::from_millis(200);
/// Quick looks in a row before the loop falls back to the interval (5 s of them).
const QUICK_LOOKS: u32 = 25;

/// Why a look did not page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotReady {
    UnknownDevice,
    NoLinkLocal,
}

/// How long the loop waits before its next look: one interval, except for the very first
/// look with `at_once` and, with `at_once`, after a look that found something not ready yet.
struct Pace {
    at_once: bool,
    first: bool,
    soon: bool,
    quick_left: u32,
    told: Option<NotReady>,
}

impl Pace {
    fn new(at_once: bool) -> Self {
        Self {
            at_once,
            first: true,
            soon: false,
            quick_left: QUICK_LOOKS,
            told: None,
        }
    }

    fn wait(&mut self) -> Option<Duration> {
        let first = std::mem::replace(&mut self.first, false);
        let soon = std::mem::replace(&mut self.soon, false);
        if !self.at_once {
            return Some(FAST_INTERVAL);
        }
        if first {
            return None;
        }
        if soon && self.quick_left > 0 {
            self.quick_left -= 1;
            return Some(QUICK_INTERVAL);
        }
        Some(FAST_INTERVAL)
    }

    /// A look stopped short of paging; returns true when that reason is new (worth a line).
    fn not_ready(&mut self, why: NotReady) -> bool {
        self.soon = true;
        self.at_once && self.told.replace(why) != Some(why)
    }

    /// A look got past the checks: the quick looks are available again.
    fn ready(&mut self) {
        self.quick_left = QUICK_LOOKS;
        self.told = None;
    }
}

pub enum Link {
    Up,
    Down,
    Unknown,
}

pub trait Paging {
    fn ready(&self) -> bool;

    fn page(&self, mac: &str, wake: Option<&str>) -> impl Future<Output = Option<bool>> + Send;

    fn alive(&self) -> bool {
        true
    }

    fn wanted(&self, _wake: Option<&str>) -> bool {
        true
    }

    fn served(&self, _mac: &str, _wake: Option<&str>) -> bool {
        false
    }

    fn link(&self, _mac: &str) -> impl Future<Output = Link> + Send {
        async { Link::Down }
    }

    fn pairing(&self, _mac: &str) -> impl Future<Output = bool> + Send {
        async { false }
    }

    fn poke(&self, _mac: &str, _wake: Option<&str>) -> impl Future<Output = ()> + Send {
        async {}
    }

    fn disconnect(&self, _mac: &str) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// The phone has a pairing request waiting for the user, or is in the grace after one
    /// (`pairing::PAIR_GRACE`): it is neither paged nor dropped meanwhile. (OpenP2000.)
    fn pairing(&self, _mac: &str) -> bool {
        false
    }

    /// Some phone is pairing or in its pairing grace: no phone is paged meanwhile. Ends the
    /// grace of each phone for which `has_session` holds. (OpenP2000.)
    fn pairing_any(&self, _has_session: &(dyn Fn(&str) -> bool + Sync)) -> bool {
        false
    }

    /// Why the last page of this phone was refused, if its answer said so; taken once. The
    /// answer may come after the loop stopped waiting for it. (OpenP2000.)
    fn refused(&self, _mac: &str) -> Option<Refusal> {
        None
    }

    /// Removes the unit's bond with this phone; true if it is gone. (OpenP2000.)
    fn forget_bond(&self, _mac: &str) -> impl Future<Output = bool> + Send {
        async { false }
    }

    /// A page sent earlier still has no answer: BlueZ goes on with a Connect after the loop
    /// stopped waiting for it (`PING_TIMEOUT`). No new page goes out meanwhile. (OpenP2000.)
    fn page_running(&self) -> bool {
        false
    }

    /// Busy answers (`busy_of`) to pages since the last call, late ones included; taken.
    /// (OpenP2000.)
    fn take_busy(&self) -> u32 {
        0
    }

    /// No Bluetooth link of the adapter is up, with any device. Asked only when a power cycle
    /// is due; false when unsure. (OpenP2000.)
    fn quiet(&self) -> impl Future<Output = bool> + Send {
        async { true }
    }

    /// Powers the adapter off and on and applies the start-up settings again. (OpenP2000.)
    fn reset_radio(&self) -> impl Future<Output = Result<(), String>> + Send {
        async { Err("no adapter to reset".to_string()) }
    }

    /// When the unit last removed a phone's bond on request (Forget), until
    /// `forgotten_done` with that time. (OpenP2000.)
    fn forgotten(&self) -> Option<Instant> {
        None
    }

    fn forgotten_done(&self, _at: Instant) {}
}

pub async fn run(radio: impl Paging, state: Arc<HelperState>) {
    let resets = busy_reset(std::env::var("LIVI_BT_BUSY_RESET").ok());
    run_with(radio, state, resets).await
}

/// Adapter power cycles: after busy answers and after Forget. (OpenP2000.)
#[derive(Default)]
struct Resets {
    busy: u32,
    last: Option<Instant>,
    /// The rate limit was told for the current run of busy answers.
    told: bool,
    /// When BlueZ may next be asked whether a link is up (Forget).
    next_quiet_check: Option<Instant>,
}

impl Resets {
    async fn cycle(&mut self, radio: &impl Paging, why: &str) {
        let line = match radio.reset_radio().await {
            Ok(()) => "adapter powered off and on, discoverable and pairable again".to_string(),
            Err(e) => format!("failed: {e}"),
        };
        println!("[bt] radio reset ({why}): {line}");
        self.last = Some(Instant::now());
        self.busy = 0;
        self.told = false;
        self.next_quiet_check = None;
    }

    fn since_last(&self) -> Option<Duration> {
        self.last.map(|t| t.elapsed())
    }

    /// The busy recovery: once `BUSY_RESETS` busy answers came with no session and no link
    /// in between, at most once per `BUSY_RESET_GAP`.
    async fn after_busy(&mut self, radio: &impl Paging, blocked: Option<&str>) {
        if self.busy < BUSY_RESETS || blocked.is_some() {
            return;
        }
        if let Some(since) = self.since_last().filter(|s| *s < BUSY_RESET_GAP) {
            if !std::mem::replace(&mut self.told, true) {
                println!(
                    "[bt] busy answers ({} in a row), radio reset again in {} s at the soonest",
                    self.busy,
                    (BUSY_RESET_GAP - since).as_secs()
                );
            }
            return;
        }
        if !radio.quiet().await {
            // A link is up, so the radio works: start counting again.
            println!(
                "[bt] busy answers ({} in a row) but a Bluetooth link is up: no radio reset",
                self.busy
            );
            self.busy = 0;
            return;
        }
        let why = format!("{} busy answers in a row", self.busy);
        self.cycle(radio, &why).await;
    }

    /// One power cycle after Forget / Forget all, once the removals are done and nothing
    /// holds it back; the state in which the owner needed a reboot (2026-12-21).
    async fn after_forget(&mut self, radio: &impl Paging, blocked: Option<&str>) {
        let Some(at) = radio.forgotten() else {
            return;
        };
        let waited = at.elapsed();
        if waited < FORGET_SETTLE {
            return;
        }
        if let Some(since) = self.since_last().filter(|s| *s < FORGET_GAP) {
            println!(
                "[bt] radio reset after forget skipped: one ran {} s ago",
                since.as_secs()
            );
            radio.forgotten_done(at);
            return;
        }
        let give_up = waited >= FORGET_GIVE_UP;
        if let Some(why) = blocked {
            if give_up {
                println!("[bt] radio reset after forget skipped: {why}");
                radio.forgotten_done(at);
            }
            return;
        }
        if self.next_quiet_check.is_some_and(|t| Instant::now() < t) {
            return;
        }
        if !radio.quiet().await {
            if give_up {
                println!("[bt] radio reset after forget skipped: a Bluetooth link is up");
                radio.forgotten_done(at);
                self.next_quiet_check = None;
            } else {
                self.next_quiet_check = Some(Instant::now() + QUIET_RECHECK);
            }
            return;
        }
        radio.forgotten_done(at);
        self.cycle(radio, "phones forgotten").await;
    }
}

async fn run_with(radio: impl Paging, state: Arc<HelperState>, resets_on: bool) {
    let mut resets = Resets::default();
    let mut turn: usize = 0;
    let mut attempts: HashMap<String, u32> = HashMap::new();
    let mut next_try: HashMap<String, Instant> = HashMap::new();
    let mut stale_since: HashMap<String, Instant> = HashMap::new();
    let at_once = pages_at_once(std::env::var("LIVI_BT_PAGE_AT_ONCE").ok());
    let mut pace = Pace::new(at_once);
    let mut idle = false;
    let last_first = last_first(std::env::var("LIVI_BT_PAGE_LAST_FIRST").ok());
    let mut first_for: Option<String> = None;
    let mut first_left: u32 = 0;
    let mut paused = false;
    let mut pair_paused = false;
    // OpenP2000: phones not paged again this boot, and authentication failures in a row.
    let mut held: HashMap<String, Refusal> = HashMap::new();
    let mut strikes: HashMap<String, u32> = HashMap::new();

    while radio.alive() {
        match pace.wait() {
            Some(wait) if at_once && idle => {
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = state.targets_changed() => {}
                }
            }
            Some(wait) => tokio::time::sleep(wait).await,
            None => {}
        }
        let targets: Vec<_> = state
            .reconnect_targets()
            .into_iter()
            .filter(|(_, wake)| radio.wanted(wake.as_deref()))
            .collect();
        let listed = |mac: &String| targets.iter().any(|(m, _)| m == mac);
        attempts.retain(|mac, _| listed(mac));
        next_try.retain(|mac, _| listed(mac));
        stale_since.retain(|mac, _| listed(mac));
        held.retain(|mac, _| listed(mac));
        strikes.retain(|mac, _| listed(mac));
        // OpenP2000: a phone that pairs gets the radio to itself until its grace is over.
        let pairing =
            radio.pairing_any(&|m: &str| state.link_active(m) || state.wireless_active(m));
        if pairing != pair_paused {
            pair_paused = pairing;
            if pairing {
                println!("[bt] paging paused: a phone is pairing");
            } else {
                println!("[bt] paging resumed: pairing over");
            }
        }
        // OpenP2000: the adapter power cycles, before the look at the targets (after Forget
        // all there are none).
        resets.busy += radio.take_busy();
        if state.session_active() {
            resets.busy = 0;
        }
        if resets_on {
            let blocked = reset_blocker(
                state.session_active() || state.wired_setting_up(),
                state.in_call(),
                pairing,
            );
            resets.after_forget(&radio, blocked).await;
            resets.after_busy(&radio, blocked).await;
        } else if let Some(at) = radio.forgotten() {
            radio.forgotten_done(at);
        }
        idle = targets.is_empty();
        if targets.is_empty() {
            continue;
        }
        if last_first {
            let session = state.session_active();
            if session != paused {
                paused = session;
                if session {
                    println!("[bt] paging others paused: session up");
                } else {
                    println!("[bt] paging others resumed: session ended");
                    first_for = None;
                }
            }
            let preferred = preferred_of(&targets, state.last_session().as_deref());
            if preferred != first_for {
                first_for = preferred;
                first_left = FIRST_PAGES;
                if let Some(p) = &first_for {
                    println!("[bt] paging {p} first: last session");
                }
            }
        }
        let i = if last_first {
            pick(&targets, first_for.as_deref(), first_left, turn)
        } else {
            turn % targets.len()
        };
        let (mac, wake) = &targets[i];
        let is_first = last_first && first_left > 0 && first_for.as_deref() == Some(mac.as_str());
        // After the preferred phone's own pages the round-robin goes on with the next device.
        turn = if is_first {
            i + 1
        } else {
            turn.wrapping_add(1)
        };
        let wake = wake.as_deref();

        if state.link_active(mac) || radio.served(mac, wake) {
            attempts.remove(mac);
            next_try.remove(mac);
            stale_since.remove(mac);
            if held.remove(mac).is_some() {
                println!("[bt] {mac} has a session: paged again when it is gone");
            }
            strikes.remove(mac);
            continue;
        }
        if radio.pairing(mac) {
            stale_since.remove(mac);
            // OpenP2000: a phone that pairs again starts afresh: no backoff, no strikes, and
            // one given up on (key missing) is paged again once its grace is over.
            attempts.remove(mac);
            next_try.remove(mac);
            strikes.remove(mac);
            if held.remove(mac).is_some() {
                println!("[bt] {mac} pairs again: paged again after its pairing");
            }
            continue;
        }
        // OpenP2000: an answer to an earlier page that came late, and phones given up on.
        if let Some(why) = radio.refused(mac) {
            refused(&radio, mac, why, &mut held, &mut strikes).await;
        }
        if held.contains_key(mac) {
            continue;
        }
        match radio.link(mac).await {
            Link::Unknown => {
                if pace.not_ready(NotReady::UnknownDevice) {
                    println!("[bt] reconnect: {mac} not known to BlueZ yet");
                }
                continue;
            }
            Link::Up => {
                pace.ready();
                if radio.pairing(mac).await {
                    stale_since.remove(mac);
                    continue;
                }
                // OpenP2000: a link is no success by itself: the page backoff goes on, and a
                // link that brings no session is a strike (an iPhone that forgot the unit
                // takes the link and refuses iAP2, 2026-12-21).
                let since = *stale_since.entry(mac.clone()).or_insert_with(Instant::now);
                if since.elapsed() >= stale_after(wake) {
                    stale_since.remove(mac);
                    println!("[bt] {mac} connected but no session, disconnecting");
                    radio.disconnect(mac).await;
                    refused(&radio, mac, Refusal::NoSession, &mut held, &mut strikes).await;
                } else {
                    radio.poke(mac, wake).await;
                }
                continue;
            }
            Link::Down => {
                stale_since.remove(mac);
            }
        }

        // OpenP2000: no page while a session is up or being set up, or while a phone pairs
        // (links, pokes and the stale-link drop above still run).
        if (last_first && paused) || pair_paused {
            continue;
        }
        if next_try.get(mac).is_some_and(|t| Instant::now() < *t) {
            continue;
        }
        // OpenP2000: one Connect at a time. A page whose answer is still out keeps every
        // other page back, for this phone and the rest: a second Connect for the same phone
        // only gets "br-connection-busy" from BlueZ, and the one radio pages one device at a
        // time anyway. The answer, late or not, comes within `LATE_ANSWER`; a late success
        // brings the link up as an answered page would.
        if radio.page_running() {
            continue;
        }
        if !radio.ready() {
            if pace.not_ready(NotReady::NoLinkLocal) {
                println!("[bt] reconnect: no link-local address on the access point yet");
            }
            continue;
        }
        pace.ready();
        if is_first {
            first_left -= 1;
        }
        match radio.page(mac, wake).await {
            None => continue,
            Some(true) => {
                resets.busy = 0;
                // OpenP2000: the end of a run of failed pages is worth a line.
                if let Some(failed) = attempts.remove(mac) {
                    println!("[bt] reconnect: {mac} answered the page after {failed} failed");
                }
                next_try.remove(mac);
                continue;
            }
            Some(false) => {
                if let Some(why) = radio.refused(mac) {
                    refused(&radio, mac, why, &mut held, &mut strikes).await;
                    if held.contains_key(mac) {
                        continue;
                    }
                }
            }
        }
        let n = attempts.entry(mac.clone()).or_insert(0);
        *n += 1;
        let wait = retry_wait(*n);
        if let Some(wait) = wait {
            next_try.insert(mac.clone(), Instant::now() + wait);
        }
        // OpenP2000: one line for the first failure, then one for every `FAST_ATTEMPTS`
        // (which is where the wait between pages changes), so that a phone that is away does
        // not flood the log.
        if failure_told(*n) {
            println!(
                "[bt] reconnect: page {mac} failed ({} in a row): {}; next page in {} s",
                *n,
                take_page_failure(),
                wait.unwrap_or(FAST_INTERVAL).as_secs()
            );
        }
    }
}

/// OpenP2000: whether the `n`th failed page in a row gets a log line: the first, and every
/// `FAST_ATTEMPTS`th, where the wait between pages changes (15, 30, 45) or stays at its cap.
fn failure_told(n: u32) -> bool {
    n == 1 || n.is_multiple_of(FAST_ATTEMPTS)
}

/// OpenP2000: why the last page failed (a timeout leaves it empty), for the line that
/// `run` prints for some of the failures.
static PAGE_FAILURE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn note_page_failure(why: impl Into<String>) {
    *PAGE_FAILURE.lock().unwrap() = why.into();
}

fn take_page_failure() -> String {
    let why = std::mem::take(&mut *PAGE_FAILURE.lock().unwrap());
    if why.is_empty() {
        format!("no answer within {} s", PING_TIMEOUT.as_secs())
    } else {
        why
    }
}

#[cfg(feature = "bluez")]
pub struct Bluez {
    pub conn: Connection,
    pub adapter: String,
    pub ap_iface: String,
    /// The agent's open pairing requests (`Paging::pairing`). (OpenP2000.)
    pub pairing: crate::pairing::Pairing,
    /// Refusals read from page answers, by phone, until the loop takes them. (OpenP2000.)
    pub refusals: Refusals,
    /// The adapter's name and the wireless profiles, applied again after a power cycle.
    /// (OpenP2000.)
    pub alias: String,
    pub wireless: crate::bluetoothd::Wireless,
}

/// Refusals read from page answers, by phone, and the pages whose answer is still out.
/// (OpenP2000.)
#[cfg(feature = "bluez")]
#[derive(Clone, Default)]
pub struct Refusals {
    by_phone: Arc<std::sync::Mutex<HashMap<String, Refusal>>>,
    running: Arc<std::sync::atomic::AtomicU32>,
    busy: Arc<std::sync::atomic::AtomicU32>,
}

#[cfg(feature = "bluez")]
impl Refusals {
    fn note(&self, mac: &str, error: &str) {
        if let Some(why) = refusal_of(error) {
            self.by_phone.lock().unwrap().insert(mac.to_string(), why);
        }
        if busy_of(error) {
            self.busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn take(&self, mac: &str) -> Option<Refusal> {
        self.by_phone.lock().unwrap().remove(mac)
    }

    fn running(&self) -> bool {
        self.running.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// Counts a page as running until the returned guard is dropped.
    fn start(&self) -> Running {
        self.running
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Running(self.running.clone())
    }
}

#[cfg(feature = "bluez")]
struct Running(Arc<std::sync::atomic::AtomicU32>);

#[cfg(feature = "bluez")]
impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// How long the answer to a page is still read after the loop stopped waiting for it: BlueZ
/// goes on with the page, and an authentication failure comes after the page timeout and
/// the key exchange, mostly later than `PING_TIMEOUT`. (OpenP2000.)
#[cfg(feature = "bluez")]
const LATE_ANSWER: Duration = Duration::from_secs(30);

#[cfg(feature = "bluez")]
impl Paging for Bluez {
    fn ready(&self) -> bool {
        crate::net::wlan_link_local(&self.ap_iface).is_some()
    }

    async fn link(&self, mac: &str) -> Link {
        match device_is(&self.conn, &device_path(&self.adapter, mac), "Connected").await {
            Some(true) => Link::Up,
            Some(false) => Link::Down,
            None => Link::Unknown,
        }
    }

    async fn pairing(&self, mac: &str) -> bool {
        let path = device_path(&self.adapter, mac);
        device_is(&self.conn, &path, "Paired").await == Some(false)
    }

    async fn poke(&self, mac: &str, wake: Option<&str>) {
        if wake.is_some() {
            let path = device_path(&self.adapter, mac);
            let _ = tokio::time::timeout(PING_TIMEOUT, page(&self.conn, &path, wake)).await;
        }
    }

    async fn page(&self, mac: &str, wake: Option<&str>) -> Option<bool> {
        println!("[bt] paging {mac}");
        let path = device_path(&self.adapter, mac);
        let mut call = Box::pin({
            let (conn, wake) = (self.conn.clone(), wake.map(str::to_string));
            async move { page(&conn, &path, wake.as_deref()).await }
        });
        match tokio::time::timeout(PING_TIMEOUT, &mut call).await {
            Ok(Ok(())) => {
                println!("[bt] {mac} connected");
                Some(true)
            }
            Ok(Err(e)) => {
                let e = e.to_string();
                self.refusals.note(mac, &e);
                note_page_failure(e);
                Some(false)
            }
            Err(_) => {
                note_page_failure("");
                // OpenP2000: the answer still comes; a refusal in it is kept for the loop, and
                // until it comes (or `LATE_ANSWER` is over) no other page goes out.
                let (refusals, mac) = (self.refusals.clone(), mac.to_string());
                let running = refusals.start();
                let sent = Instant::now() - PING_TIMEOUT;
                tokio::spawn(async move {
                    let answer = tokio::time::timeout(LATE_ANSWER, call).await;
                    let after = sent.elapsed().as_secs();
                    match answer {
                        Ok(Ok(())) => {
                            println!("[bt] late answer for {mac} after {after} s: connected")
                        }
                        Ok(Err(e)) => {
                            let e = e.to_string();
                            println!("[bt] late answer for {mac} after {after} s: {e}");
                            refusals.note(&mac, &e);
                        }
                        Err(_) => {
                            println!("[bt] no answer for {mac} within {after} s; paging goes on")
                        }
                    }
                    drop(running);
                });
                Some(false)
            }
        }
    }

    async fn disconnect(&self, mac: &str) {
        // OpenP2000: the reason is on the loop's line before; a failure gets its own.
        if let Err(e) = disconnect(&self.conn, &device_path(&self.adapter, mac)).await {
            println!("[bt] {mac} disconnect failed: {e}");
        }
    }

    fn pairing(&self, mac: &str) -> bool {
        self.pairing.protected(mac)
    }

    fn pairing_any(&self, has_session: &(dyn Fn(&str) -> bool + Sync)) -> bool {
        self.pairing.open(has_session)
    }

    fn refused(&self, mac: &str) -> Option<Refusal> {
        self.refusals.take(mac)
    }

    fn page_running(&self) -> bool {
        self.refusals.running()
    }

    fn take_busy(&self) -> u32 {
        self.refusals
            .busy
            .swap(0, std::sync::atomic::Ordering::SeqCst)
    }

    async fn quiet(&self) -> bool {
        any_link_up(&self.conn, &self.adapter).await == Some(false)
    }

    async fn reset_radio(&self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            crate::bt::power_cycle(&self.conn, &self.adapter, &self.alias, self.wireless)
                .await
                .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("no BlueZ adapter here".to_string())
        }
    }

    fn forgotten(&self) -> Option<Instant> {
        self.pairing.removed_at()
    }

    fn forgotten_done(&self, at: Instant) {
        self.pairing.removal_done(at);
    }

    async fn forget_bond(&self, mac: &str) -> bool {
        let adapter = format!("/org/bluez/{}", self.adapter);
        let Ok(device) = zbus::ObjectPath::try_from(device_path(&self.adapter, mac)) else {
            return false;
        };
        self.conn
            .call_method(
                Some("org.bluez"),
                adapter.as_str(),
                Some("org.bluez.Adapter1"),
                "RemoveDevice",
                &(device,),
            )
            .await
            .is_ok()
    }
}

#[cfg(feature = "bluez")]
fn device_path(adapter: &str, mac: &str) -> String {
    format!(
        "/org/bluez/{}/dev_{}",
        adapter,
        mac.replace(':', "_").to_uppercase()
    )
}

/// Whether any device of the adapter has its link up (`Device1.Connected`); none when BlueZ
/// does not answer. One `GetManagedObjects`, asked only when a power cycle is due. (OpenP2000.)
#[cfg(feature = "bluez")]
async fn any_link_up(conn: &Connection, adapter: &str) -> Option<bool> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .ok()?;
    let objects: HashMap<
        zbus::OwnedObjectPath,
        HashMap<String, HashMap<String, zbus::OwnedVariant>>,
    > = reply.body().deserialize().ok()?;
    let prefix = format!("/org/bluez/{adapter}/dev_");
    Some(objects.iter().any(|(path, ifaces)| {
        path.as_str().starts_with(&prefix)
            && ifaces
                .get("org.bluez.Device1")
                .and_then(|props| props.get("Connected"))
                .and_then(|v| bool::try_from(v.try_clone().ok()?).ok())
                == Some(true)
    }))
}

#[cfg(feature = "bluez")]
async fn device_is(conn: &Connection, path: &str, property: &str) -> Option<bool> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.bluez.Device1", property),
        )
        .await
        .ok()?;
    let value: zbus::OwnedVariant = reply.body().deserialize().ok()?;
    bool::try_from(value).ok()
}

#[cfg(feature = "bluez")]
async fn page(conn: &Connection, path: &str, uuid: Option<&str>) -> Result<(), zbus::Error> {
    match uuid {
        Some(uuid) => {
            conn.call_method(
                Some("org.bluez"),
                path,
                Some("org.bluez.Device1"),
                "ConnectProfile",
                &(uuid,),
            )
            .await?;
        }
        None => {
            conn.call_method(
                Some("org.bluez"),
                path,
                Some("org.bluez.Device1"),
                "Connect",
                &(),
            )
            .await?;
        }
    }
    Ok(())
}

#[cfg(feature = "bluez")]
async fn disconnect(conn: &Connection, path: &str) -> Result<(), zbus::Error> {
    conn.call_method(
        Some("org.bluez"),
        path,
        Some("org.bluez.Device1"),
        "Disconnect",
        &(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn a_phone_that_keeps_failing_is_paged_less_and_less_often() {
        assert_eq!(slow_wait(FAST_ATTEMPTS), SLOW_INTERVAL);
        assert_eq!(slow_wait(2 * FAST_ATTEMPTS - 1), SLOW_INTERVAL);
        assert_eq!(slow_wait(2 * FAST_ATTEMPTS), SLOW_INTERVAL * 2);
        assert_eq!(slow_wait(3 * FAST_ATTEMPTS), SLOW_INTERVAL * 4);
        assert_eq!(slow_wait(4 * FAST_ATTEMPTS), SLOWEST_INTERVAL);
        assert_eq!(slow_wait(u32::MAX), SLOWEST_INTERVAL);
    }

    /// A radio whose phone is out of reach; it counts pages and drops.
    struct Fake {
        looks: AtomicU32,
        pairing: bool,
        paged: Mutex<Vec<String>>,
        dropped: AtomicU32,
    }

    impl Paging for Fake {
        fn ready(&self) -> bool {
            true
        }
        fn alive(&self) -> bool {
            self.looks.fetch_sub(1, Ordering::SeqCst) > 0
        }
        async fn page(&self, mac: &str, _wake: Option<&str>) -> Option<bool> {
            self.paged.lock().unwrap().push(mac.to_string());
            Some(false)
        }
        async fn link(&self, _mac: &str) -> Link {
            Link::Down
        }
        async fn disconnect(&self, _mac: &str) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
        fn pairing(&self, _mac: &str) -> bool {
            self.pairing
        }
    }

    async fn looks(pairing: bool) -> (usize, u32) {
        let state = Arc::new(HelperState::default());
        state.set_reconnect_targets(vec![("AA:BB:CC:DD:EE:FF".into(), None)]);
        let fake = Arc::new(Fake {
            looks: AtomicU32::new(5),
            pairing,
            paged: Mutex::default(),
            dropped: AtomicU32::new(0),
        });
        struct Shared(Arc<Fake>);
        impl Paging for Shared {
            fn ready(&self) -> bool {
                self.0.ready()
            }
            fn alive(&self) -> bool {
                self.0.alive()
            }
            async fn page(&self, mac: &str, wake: Option<&str>) -> Option<bool> {
                self.0.page(mac, wake).await
            }
            async fn link(&self, mac: &str) -> Link {
                self.0.link(mac).await
            }
            async fn disconnect(&self, mac: &str) {
                self.0.disconnect(mac).await
            }
            fn pairing(&self, mac: &str) -> bool {
                self.0.pairing(mac)
            }
        }
        run(Shared(fake.clone()), state).await;
        let paged = fake.paged.lock().unwrap().len();
        (paged, fake.dropped.load(Ordering::SeqCst))
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_is_pairing_is_left_alone() {
        // Without a pairing the loop pages the phone; with one waiting for the user it does
        // nothing to it at all (no page, no drop) until the pairing is answered.
        let (paged, dropped) = looks(false).await;
        assert!(paged > 0, "paged without a pairing");
        assert_eq!(dropped, 0);
        assert_eq!(looks(true).await, (0, 0));
    }

    #[derive(Clone, Default)]
    struct Radio {
        pairing: Arc<AtomicBool>,
        cuts: Arc<AtomicU32>,
    }

    impl Paging for Radio {
        fn ready(&self) -> bool {
            true
        }

        async fn page(&self, _: &str, _: Option<&str>) -> Option<bool> {
            None
        }

        async fn link(&self, _: &str) -> Link {
            Link::Up
        }

        async fn pairing(&self, _: &str) -> bool {
            self.pairing.load(Ordering::SeqCst)
        }

        async fn disconnect(&self, _: &str) {
            self.cuts.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_without_a_session_is_cut_but_never_while_it_pairs() {
        let state = Arc::new(HelperState::default());
        state.set_reconnect_targets(vec![("aa:bb:cc:dd:ee:ff".into(), None)]);
        let radio = Radio::default();
        radio.pairing.store(true, Ordering::SeqCst);
        let running = tokio::spawn(run(radio.clone(), state));
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(radio.cuts.load(Ordering::SeqCst), 0);
        radio.pairing.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(9)).await;
        assert_eq!(radio.cuts.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(radio.cuts.load(Ordering::SeqCst), 1);
        running.abort();
    }

    #[test]
    fn failed_pages_are_told_rarely() {
        let told: Vec<u32> = (1..=100).filter(|n| failure_told(*n)).collect();
        assert_eq!(told, [1, 15, 30, 45, 60, 75, 90]);
    }

    #[test]
    fn a_timed_out_page_is_told_as_such() {
        note_page_failure("");
        assert_eq!(take_page_failure(), "no answer within 1 s");
        note_page_failure("rejected");
        assert_eq!(take_page_failure(), "rejected");
        assert_eq!(take_page_failure(), "no answer within 1 s");
    }

    #[test]
    fn paging_at_once_is_asked_for_with_one() {
        assert!(!pages_at_once(None));
        assert!(!pages_at_once(Some("0".into())));
        assert!(pages_at_once(Some("1".into())));
    }

    #[test]
    fn only_the_first_look_skips_the_interval() {
        let mut pace = Pace::new(true);
        assert_eq!(pace.wait(), None);
        assert_eq!(pace.wait(), Some(FAST_INTERVAL));
        assert_eq!(pace.wait(), Some(FAST_INTERVAL));
        let mut stock = Pace::new(false);
        assert_eq!(stock.wait(), Some(FAST_INTERVAL));
        assert_eq!(stock.wait(), Some(FAST_INTERVAL));
    }

    #[test]
    fn a_look_that_was_not_ready_is_repeated_soon_a_bounded_number_of_times() {
        let mut pace = Pace::new(true);
        assert_eq!(pace.wait(), None);
        assert!(
            pace.not_ready(NotReady::NoLinkLocal),
            "the first reason is told"
        );
        assert_eq!(pace.wait(), Some(QUICK_INTERVAL));
        assert!(!pace.not_ready(NotReady::NoLinkLocal), "told once");
        assert!(
            pace.not_ready(NotReady::UnknownDevice),
            "a new reason is told"
        );
        for _ in 1..QUICK_LOOKS {
            assert_eq!(pace.wait(), Some(QUICK_INTERVAL));
            pace.not_ready(NotReady::UnknownDevice);
        }
        assert_eq!(pace.wait(), Some(FAST_INTERVAL), "the quick looks run out");
        pace.ready();
        assert_eq!(
            pace.wait(),
            Some(FAST_INTERVAL),
            "a ready look keeps the interval"
        );
        pace.not_ready(NotReady::NoLinkLocal);
        assert_eq!(
            pace.wait(),
            Some(QUICK_INTERVAL),
            "and gives the quick looks back"
        );
    }

    #[test]
    fn without_at_once_nothing_changes() {
        let mut stock = Pace::new(false);
        assert!(!stock.not_ready(NotReady::NoLinkLocal), "no extra lines");
        assert_eq!(stock.wait(), Some(FAST_INTERVAL));
        stock.not_ready(NotReady::UnknownDevice);
        assert_eq!(stock.wait(), Some(FAST_INTERVAL));
    }

    #[tokio::test]
    async fn new_targets_wake_a_waiting_loop() {
        let state = HelperState::default();
        state.set_reconnect_targets(vec![("aa:bb:cc:dd:ee:ff".into(), None)]);
        tokio::time::timeout(Duration::from_secs(1), state.targets_changed())
            .await
            .expect("a setting made before the wait counts");
        assert!(
            tokio::time::timeout(Duration::from_millis(50), state.targets_changed())
                .await
                .is_err()
        );
    }

    /// A radio whose phones never answer; it records the order of the pages.
    struct Order(Arc<Mutex<Vec<String>>>, AtomicU32);

    impl Paging for Order {
        fn ready(&self) -> bool {
            true
        }
        fn alive(&self) -> bool {
            self.1.fetch_sub(1, Ordering::SeqCst) > 0
        }
        async fn page(&self, mac: &str, _wake: Option<&str>) -> Option<bool> {
            self.0.lock().unwrap().push(mac.to_string());
            Some(false)
        }
    }

    async fn order(state: Arc<HelperState>, looks: u32) -> Vec<String> {
        let log = Arc::new(Mutex::new(Vec::new()));
        run(Order(log.clone(), AtomicU32::new(looks)), state).await;
        let out = log.lock().unwrap().clone();
        out
    }

    fn two() -> Arc<HelperState> {
        let state = Arc::new(HelperState::default());
        state.set_reconnect_targets(vec![("AA".into(), None), ("BB".into(), None)]);
        state
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_phone_gets_the_first_two_pages() {
        // AA's third failed page starts its backoff, so the sixth look pages nobody.
        assert_eq!(order(two(), 6).await, ["AA", "AA", "BB", "AA", "BB"]);
        let state = two();
        state.wireless_up("bb");
        state.wireless_down("bb");
        assert_eq!(order(state, 4).await, ["BB", "BB", "AA", "BB"]);
    }

    #[tokio::test(start_paused = true)]
    async fn no_other_device_is_paged_while_a_session_is_up() {
        let state = two();
        state.wireless_up("AA");
        assert!(order(state.clone(), 6).await.is_empty());
        state.wireless_down("AA");
        assert!(!order(state, 4).await.is_empty());
    }

    #[test]
    fn the_preferred_phone_is_picked_while_it_has_pages_left() {
        let t = vec![("AA".to_string(), None), ("BB".to_string(), None)];
        assert_eq!(pick(&t, Some("BB"), 2, 0), 1);
        assert_eq!(pick(&t, Some("BB"), 0, 0), 0);
        assert_eq!(pick(&t, Some("ZZ"), 2, 1), 1);
        assert_eq!(preferred_of(&t, Some("BB")).as_deref(), Some("BB"));
        assert_eq!(preferred_of(&t, Some("ZZ")).as_deref(), Some("AA"));
        assert_eq!(preferred_of(&[], None), None);
    }

    #[test]
    fn last_first_is_on_unless_switched_off() {
        assert!(last_first(None));
        assert!(last_first(Some("1".into())));
        assert!(!last_first(Some("0".into())));
    }

    /// A radio whose phone's link is up with no session; it pages through a real `Pairing`.
    struct Linked {
        looks: AtomicU32,
        pairing: crate::pairing::Pairing,
        paged: AtomicU32,
        dropped: AtomicU32,
    }

    impl Paging for Arc<Linked> {
        fn ready(&self) -> bool {
            true
        }
        fn alive(&self) -> bool {
            self.looks.fetch_sub(1, Ordering::SeqCst) > 0
        }
        async fn page(&self, _mac: &str, _wake: Option<&str>) -> Option<bool> {
            self.paged.fetch_add(1, Ordering::SeqCst);
            Some(false)
        }
        async fn link(&self, mac: &str) -> Link {
            // BB's link is up until the loop drops it.
            if mac == "BB" && self.dropped.load(Ordering::SeqCst) == 0 {
                Link::Up
            } else {
                Link::Down
            }
        }
        async fn disconnect(&self, _mac: &str) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
        fn pairing(&self, mac: &str) -> bool {
            self.pairing.protected(mac)
        }
        fn pairing_any(&self, has_session: &(dyn Fn(&str) -> bool + Sync)) -> bool {
            self.pairing.open(has_session)
        }
    }

    fn linked(looks: u32) -> Arc<Linked> {
        Arc::new(Linked {
            looks: AtomicU32::new(looks),
            pairing: crate::pairing::Pairing::default(),
            paged: AtomicU32::new(0),
            dropped: AtomicU32::new(0),
        })
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_just_paired_keeps_its_link_and_no_phone_is_paged() {
        // Without a pairing, BB's idle link is dropped after 10 s and AA is paged.
        let radio = linked(30);
        run(radio.clone(), two()).await;
        assert!(radio.dropped.load(Ordering::SeqCst) > 0);
        assert!(radio.paged.load(Ordering::SeqCst) > 0);
        // After an accepted pairing, 60 s of looks neither drop it nor page anyone.
        let radio = linked(60);
        let id = radio.pairing.ask("BB", "Phone", None, |_| {});
        assert!(radio.pairing.answer(id, true));
        run(radio.clone(), two()).await;
        assert_eq!(radio.dropped.load(Ordering::SeqCst), 0);
        assert_eq!(radio.paged.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn the_grace_ends_with_the_session_and_paging_resumes() {
        let radio = linked(6);
        let id = radio.pairing.ask("BB", "Phone", None, |_| {});
        radio.pairing.answer(id, true);
        let state = two();
        state.wireless_up("BB");
        run(radio.clone(), state.clone()).await;
        assert!(
            !radio.pairing.protected("BB"),
            "the session ended the grace"
        );
        state.wireless_down("BB");
        radio.looks.store(20, Ordering::SeqCst);
        run(radio.clone(), state).await;
        assert!(radio.paged.load(Ordering::SeqCst) > 0, "paging resumed");
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_pairing_does_not_hold_paging_back() {
        let radio = linked(6);
        let id = radio.pairing.ask("BB", "Phone", None, |_| {});
        radio.pairing.answer(id, false);
        run(radio.clone(), two()).await;
        assert!(radio.paged.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn a_missing_key_is_told_apart_from_other_failures() {
        let k = Some(Refusal::KeyMissing);
        let a = Some(Refusal::AuthFailed);
        assert_eq!(
            refusal_of("org.bluez.Error.Failed: br-connection-key-missing"),
            k
        );
        assert_eq!(
            refusal_of("org.bluez.Error.AuthenticationFailed: Authentication Failed"),
            a
        );
        assert_eq!(refusal_of("org.bluez.Error.AuthenticationRejected"), a);
        for away in [
            "",
            "org.bluez.Error.InProgress: br-connection-busy",
            "org.bluez.Error.Failed: br-connection-page-timeout",
            "org.bluez.Error.Failed: br-connection-unknown",
            "org.bluez.Error.AuthenticationCanceled",
            "org.bluez.Error.NotAvailable",
        ] {
            assert_eq!(refusal_of(away), None, "{away}");
        }
    }

    /// A radio whose one phone refuses every page with `why` (or times out with none).
    struct Refusing {
        looks: AtomicU32,
        why: Option<Refusal>,
        last: Mutex<Option<Refusal>>,
        pairing: Mutex<bool>,
        paged: AtomicU32,
        forgotten: AtomicU32,
        /// Runs before each look with the number of looks left.
        script: Mutex<Box<dyn FnMut(u32) + Send>>,
    }

    impl Paging for Arc<Refusing> {
        fn ready(&self) -> bool {
            true
        }
        fn alive(&self) -> bool {
            let left = self.looks.fetch_sub(1, Ordering::SeqCst);
            (self.script.lock().unwrap())(left);
            left > 0
        }
        async fn page(&self, _mac: &str, _wake: Option<&str>) -> Option<bool> {
            self.paged.fetch_add(1, Ordering::SeqCst);
            *self.last.lock().unwrap() = self.why;
            Some(false)
        }
        fn pairing(&self, _mac: &str) -> bool {
            *self.pairing.lock().unwrap()
        }
        fn refused(&self, _mac: &str) -> Option<Refusal> {
            self.last.lock().unwrap().take()
        }
        async fn forget_bond(&self, _mac: &str) -> bool {
            self.forgotten.fetch_add(1, Ordering::SeqCst);
            true
        }
    }

    fn refusing(why: Option<Refusal>, looks: u32) -> Arc<Refusing> {
        Arc::new(Refusing {
            looks: AtomicU32::new(looks),
            why,
            last: Mutex::default(),
            pairing: Mutex::new(false),
            paged: AtomicU32::new(0),
            forgotten: AtomicU32::new(0),
            script: Mutex::new(Box::new(|_| {})),
        })
    }

    fn one() -> Arc<HelperState> {
        let state = Arc::new(HelperState::default());
        state.set_reconnect_targets(vec![("AA".into(), None)]);
        state
    }

    /// A phone whose link is up and brings no session; notes when it is dropped first.
    struct Waiting {
        start: Instant,
        dropped: Mutex<Option<Duration>>,
    }

    impl Paging for Arc<Waiting> {
        fn ready(&self) -> bool {
            true
        }
        fn alive(&self) -> bool {
            self.dropped.lock().unwrap().is_none() && self.start.elapsed().as_secs() < 100
        }
        async fn page(&self, _mac: &str, _wake: Option<&str>) -> Option<bool> {
            None
        }
        async fn link(&self, _mac: &str) -> Link {
            Link::Up
        }
        async fn disconnect(&self, _mac: &str) {
            *self.dropped.lock().unwrap() = Some(self.start.elapsed());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_android_phone_gets_longer_from_the_link_to_the_session() {
        for (wake, from, to) in [(None, 10, 13), (Some(HFP_AG_UUID), 30, 33)] {
            let radio = Arc::new(Waiting {
                start: Instant::now(),
                dropped: Mutex::default(),
            });
            let state = Arc::new(HelperState::default());
            state.set_reconnect_targets(vec![("AA".into(), wake.map(str::to_string))]);
            run(radio.clone(), state).await;
            let after = radio.dropped.lock().unwrap().expect("dropped").as_secs();
            assert!((from..=to).contains(&after), "{wake:?}: {after} s");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_without_the_key_is_not_paged_again_and_its_bond_goes() {
        let radio = refusing(Some(Refusal::KeyMissing), 300);
        run(radio.clone(), one()).await;
        assert_eq!(radio.paged.load(Ordering::SeqCst), 1);
        assert_eq!(radio.forgotten.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn plain_authentication_failures_stop_the_pages_but_keep_the_bond() {
        let radio = refusing(Some(Refusal::AuthFailed), 300);
        run(radio.clone(), one()).await;
        assert_eq!(radio.paged.load(Ordering::SeqCst), STRIKES);
        assert_eq!(radio.forgotten.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_is_away_stays_paired_and_is_paged_on() {
        let radio = refusing(None, 900);
        run(radio.clone(), one()).await;
        assert!(radio.paged.load(Ordering::SeqCst) > FAST_ATTEMPTS);
        assert_eq!(radio.forgotten.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_that_comes_late_counts_at_the_next_look() {
        // The page timed out; its answer, key missing, came afterwards.
        let radio = refusing(None, 3);
        *radio.last.lock().unwrap() = Some(Refusal::KeyMissing);
        run(radio.clone(), one()).await;
        assert_eq!(radio.paged.load(Ordering::SeqCst), 0);
        assert_eq!(radio.forgotten.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_makes_a_given_up_phone_a_target_again() {
        let radio = refusing(Some(Refusal::KeyMissing), 30);
        let state = one();
        *radio.script.lock().unwrap() = Box::new({
            let state = state.clone();
            move |left| match left {
                25 => state.link_up("AA"),
                23 => state.link_down("AA"),
                _ => {}
            }
        });
        run(radio.clone(), state).await;
        assert_eq!(
            radio.paged.load(Ordering::SeqCst),
            2,
            "paged again after the session"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_pairs_again_is_a_target_again() {
        let radio = refusing(Some(Refusal::KeyMissing), 30);
        *radio.script.lock().unwrap() = Box::new({
            let radio = Arc::downgrade(&radio);
            move |left| {
                if let Some(radio) = radio.upgrade() {
                    *radio.pairing.lock().unwrap() = (23..=25).contains(&left);
                }
            }
        });
        run(radio.clone(), one()).await;
        assert_eq!(
            radio.paged.load(Ordering::SeqCst),
            2,
            "paged again after the pairing"
        );
    }

    #[test]
    fn page_timeouts_back_off_after_three() {
        let waits: Vec<Option<u64>> = (1..=16)
            .map(|n| retry_wait(n).map(|d| d.as_secs()))
            .collect();
        assert_eq!(
            waits,
            [
                None,
                None,
                Some(5),
                Some(10),
                Some(20),
                Some(30),
                Some(30),
                Some(30),
                Some(30),
                Some(30),
                Some(30),
                Some(30),
                Some(30),
                Some(30),
                Some(30),
                Some(30)
            ]
        );
        assert_eq!(retry_wait(2 * FAST_ATTEMPTS), Some(SLOW_INTERVAL * 2));
        assert_eq!(retry_wait(u32::MAX), Some(SLOWEST_INTERVAL));
    }

    #[test]
    fn a_refused_connection_is_a_refusal() {
        for refused in [
            "org.bluez.Error.Failed: br-connection-refused",
            "org.bluez.Error.Failed: Connection refused (111)",
        ] {
            assert_eq!(refusal_of(refused), Some(Refusal::Refused), "{refused}");
        }
    }

    /// A scripted radio with one phone: page answers, a link that the phone takes after a
    /// page, and the time of every page. (OpenP2000.)
    #[derive(Default)]
    struct Sim {
        looks: AtomicU32,
        /// The phone takes the link from this page on (1-based); 0: never.
        up_from_page: u32,
        /// What each page's answer says.
        answer: Option<Refusal>,
        up: std::sync::atomic::AtomicBool,
        last: Mutex<Option<Refusal>>,
        pages: Mutex<Vec<Instant>>,
        drops: Mutex<Vec<Instant>>,
        /// Each page's answer is out this long after the page (BlueZ goes on with it).
        runs_for: Duration,
        running_until: Mutex<Option<Instant>>,
        /// Pages sent while an earlier one was still running.
        overlapping: AtomicU32,
        /// The late answer is a success: the phone's session comes up then (on this state).
        session_on_answer: Option<Arc<HelperState>>,
        sessions: Mutex<Vec<Instant>>,
        macs: Mutex<Vec<String>>,
        /// Every page is answered "br-connection-busy".
        busy_answer: bool,
        busy: AtomicU32,
        /// Some Bluetooth link of the adapter is up (not quiet).
        links_up: std::sync::atomic::AtomicBool,
        quiet_asked: AtomicU32,
        resets: Mutex<Vec<Instant>>,
        forgot: Mutex<Option<Instant>>,
    }

    impl Sim {
        fn new(looks: u32) -> Self {
            Self {
                looks: AtomicU32::new(looks),
                ..Self::default()
            }
        }
        fn paged(&self) -> usize {
            self.pages.lock().unwrap().len()
        }
        fn gaps(&self) -> Vec<u64> {
            let pages = self.pages.lock().unwrap();
            pages.windows(2).map(|w| (w[1] - w[0]).as_secs()).collect()
        }
    }

    impl Sim {
        /// Whether the last page's answer is still out; a late success brings the link up and
        /// then the session.
        fn running(&self) -> bool {
            let mut until = self.running_until.lock().unwrap();
            match *until {
                Some(t) if Instant::now() < t => true,
                Some(_) => {
                    *until = None;
                    if let Some(state) = &self.session_on_answer {
                        self.up.store(true, Ordering::SeqCst);
                        state.link_up("AA");
                        self.sessions.lock().unwrap().push(Instant::now());
                    }
                    false
                }
                None => false,
            }
        }
    }

    impl Paging for Arc<Sim> {
        fn ready(&self) -> bool {
            true
        }
        fn alive(&self) -> bool {
            self.running();
            self.looks.fetch_sub(1, Ordering::SeqCst) > 0
        }
        fn page_running(&self) -> bool {
            self.running()
        }
        async fn page(&self, mac: &str, _wake: Option<&str>) -> Option<bool> {
            if self.running() {
                self.overlapping.fetch_add(1, Ordering::SeqCst);
            }
            self.macs.lock().unwrap().push(mac.to_string());
            if !self.runs_for.is_zero() {
                *self.running_until.lock().unwrap() = Some(Instant::now() + self.runs_for);
            }
            let n = {
                let mut pages = self.pages.lock().unwrap();
                pages.push(Instant::now());
                pages.len() as u32
            };
            let took = self.up_from_page != 0 && n >= self.up_from_page;
            if took {
                self.up.store(true, Ordering::SeqCst);
            }
            *self.last.lock().unwrap() = if took { None } else { self.answer };
            if self.busy_answer {
                self.busy.fetch_add(1, Ordering::SeqCst);
            }
            Some(false)
        }
        async fn link(&self, _mac: &str) -> Link {
            self.running();
            if self.up.load(Ordering::SeqCst) {
                Link::Up
            } else {
                Link::Down
            }
        }
        async fn disconnect(&self, _mac: &str) {
            self.drops.lock().unwrap().push(Instant::now());
            self.up.store(false, Ordering::SeqCst);
        }
        fn refused(&self, _mac: &str) -> Option<Refusal> {
            self.last.lock().unwrap().take()
        }
        fn take_busy(&self) -> u32 {
            self.busy.swap(0, Ordering::SeqCst)
        }
        async fn quiet(&self) -> bool {
            self.quiet_asked.fetch_add(1, Ordering::SeqCst);
            !self.links_up.load(Ordering::SeqCst)
        }
        async fn reset_radio(&self) -> Result<(), String> {
            self.resets.lock().unwrap().push(Instant::now());
            Ok(())
        }
        fn forgotten(&self) -> Option<Instant> {
            *self.forgot.lock().unwrap()
        }
        fn forgotten_done(&self, at: Instant) {
            let mut forgot = self.forgot.lock().unwrap();
            if *forgot == Some(at) {
                *forgot = None;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_takes_the_link_without_a_session_is_given_up_after_two_drops() {
        // The car log of 2026-12-21: every page brought the link up, the phone refused iAP2,
        // and the unit dropped the link and paged again, four times, then 15 pages 1 s apart.
        let radio = Arc::new(Sim {
            up_from_page: 1,
            ..Sim::new(600)
        });
        run(radio.clone(), one()).await;
        assert_eq!(radio.paged(), 2, "no page after the second drop");
        assert_eq!(radio.drops.lock().unwrap().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_dropped_link_does_not_reset_the_page_backoff() {
        // Four pages time out (the wait is 10 s by then); the fifth brings a link without a
        // session, which is dropped after 10 s. The next page keeps the fifth failure's wait
        // (20 s) instead of starting again at 1 s.
        let radio = Arc::new(Sim {
            up_from_page: 5,
            ..Sim::new(200)
        });
        run(radio.clone(), one()).await;
        let gaps = radio.gaps();
        assert!(gaps.len() >= 5, "{gaps:?}");
        assert_eq!(&gaps[..4], [1, 1, 5, 10], "{gaps:?}");
        assert!(gaps[4] >= 20, "the drop kept the backoff: {gaps:?}");
        assert_eq!(radio.drops.lock().unwrap().len(), 2);
        assert_eq!(radio.paged(), 6, "held after the second drop");
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_connection_is_a_strike_and_a_drop_counts_with_it() {
        let radio = Arc::new(Sim {
            answer: Some(Refusal::Refused),
            ..Sim::new(300)
        });
        run(radio.clone(), one()).await;
        assert_eq!(radio.paged(), STRIKES as usize);
        // One refusal, then a link without a session: the second strike holds it too.
        let radio = Arc::new(Sim {
            answer: Some(Refusal::Refused),
            up_from_page: 2,
            ..Sim::new(300)
        });
        run(radio.clone(), one()).await;
        assert_eq!(radio.paged(), 2);
        assert_eq!(radio.drops.lock().unwrap().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_is_away_is_paged_less_often_but_never_given_up() {
        let radio = Arc::new(Sim::new(1200));
        run(radio.clone(), one()).await;
        let gaps = radio.gaps();
        assert_eq!(&gaps[..6], [1, 1, 5, 10, 20, 30], "{gaps:?}");
        assert!(radio.paged() > 20, "paged on: {}", radio.paged());
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_clears_the_strikes() {
        let radio = Arc::new(Sim {
            answer: Some(Refusal::Refused),
            ..Sim::new(60)
        });
        let state = one();
        let s = state.clone();
        // One strike, a session (which clears it), then one more strike: not held.
        let r = radio.clone();
        tokio::spawn(async move {
            while r.paged() < 1 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            s.link_up("AA");
            tokio::time::sleep(Duration::from_secs(3)).await;
            s.link_down("AA");
        });
        run(radio.clone(), state).await;
        assert_eq!(radio.paged(), 3, "the session cleared the first strike");
    }

    #[tokio::test(start_paused = true)]
    async fn no_page_goes_out_while_an_earlier_one_is_running() {
        // Each Connect runs 7 s inside BlueZ (the page times out after 5.12 s on the air).
        let radio = Arc::new(Sim {
            runs_for: Duration::from_secs(7),
            ..Sim::new(60)
        });
        run(radio.clone(), one()).await;
        assert_eq!(radio.overlapping.load(Ordering::SeqCst), 0);
        let gaps = radio.gaps();
        assert!(gaps.iter().all(|g| *g >= 7), "{gaps:?}");
        assert!(radio.paged() >= 3, "paged on: {gaps:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn no_other_phone_is_paged_while_a_page_is_running() {
        let radio = Arc::new(Sim {
            runs_for: Duration::from_secs(4),
            ..Sim::new(30)
        });
        run(radio.clone(), two()).await;
        assert_eq!(radio.overlapping.load(Ordering::SeqCst), 0);
        let gaps = radio.gaps();
        assert!(gaps.iter().all(|g| *g >= 4), "{gaps:?}");
        let macs = radio.macs.lock().unwrap().clone();
        assert!(
            macs.contains(&"BB".to_string()),
            "both are paged in turn: {macs:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_answers_the_first_page_late_connects_as_fast_as_before() {
        // Start-up: the first page times out after 1 s, the phone answers it 2 s after it
        // went out. That one page brings the session; no second page goes out meanwhile.
        let state = one();
        let radio = Arc::new(Sim {
            runs_for: Duration::from_secs(2),
            session_on_answer: Some(state.clone()),
            ..Sim::new(20)
        });
        let start = Instant::now();
        run(radio.clone(), state).await;
        let first = radio.pages.lock().unwrap()[0] - start;
        let session = radio.sessions.lock().unwrap()[0] - start;
        assert_eq!(first, Duration::from_secs(1), "first page one interval in");
        assert_eq!(
            session,
            Duration::from_secs(3),
            "session when the answer comes"
        );
        let pages = radio.pages.lock().unwrap().clone();
        assert_eq!(
            radio.paged(),
            1,
            "{:?}",
            pages.iter().map(|p| *p - start).collect::<Vec<_>>()
        );
    }

    #[test]
    fn busy_answers_are_told_apart() {
        assert!(busy_of("org.bluez.Error.InProgress: br-connection-busy"));
        assert!(busy_of("org.bluez.Error.InProgress: In Progress"));
        assert!(busy_of("Operation already in progress (114)"));
        assert!(!busy_of(
            "org.bluez.Error.Failed: br-connection-page-timeout"
        ));
        assert!(!busy_of(""));
    }

    #[test]
    fn the_busy_reset_is_on_unless_switched_off() {
        assert!(busy_reset(None));
        assert!(busy_reset(Some("1".into())));
        assert!(!busy_reset(Some("0".into())));
    }

    #[test]
    fn a_session_a_call_or_a_pairing_keeps_the_reset_back() {
        assert_eq!(reset_blocker(false, false, false), None);
        assert!(reset_blocker(true, false, false).is_some());
        assert!(reset_blocker(false, true, false).is_some());
        assert!(reset_blocker(false, false, true).is_some());
    }

    fn resets(radio: &Sim, start: Instant) -> Vec<u64> {
        let resets = radio.resets.lock().unwrap();
        resets.iter().map(|t| (*t - start).as_secs()).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn two_busy_answers_power_cycle_the_radio_at_most_once_per_five_minutes() {
        let radio = Arc::new(Sim {
            busy_answer: true,
            ..Sim::new(700)
        });
        let start = Instant::now();
        run_with(radio.clone(), one(), true).await;
        let at = resets(&radio, start);
        assert_eq!(at.first(), Some(&3), "after the second busy answer: {at:?}");
        assert_eq!(at.len(), 3, "{at:?}");
        assert!(at.windows(2).all(|w| w[1] - w[0] >= 300), "{at:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn no_power_cycle_while_a_link_is_up_or_a_call_runs_or_when_switched_off() {
        let radio = Arc::new(Sim {
            busy_answer: true,
            ..Sim::new(100)
        });
        radio.links_up.store(true, Ordering::SeqCst);
        run_with(radio.clone(), one(), true).await;
        assert!(radio.resets.lock().unwrap().is_empty(), "link up");

        let radio = Arc::new(Sim {
            busy_answer: true,
            ..Sim::new(100)
        });
        let state = one();
        state.set_call_probe(Arc::new(|| true));
        run_with(radio.clone(), state, true).await;
        assert!(radio.resets.lock().unwrap().is_empty(), "in a call");
        assert_eq!(radio.quiet_asked.load(Ordering::SeqCst), 0);

        let radio = Arc::new(Sim {
            busy_answer: true,
            ..Sim::new(100)
        });
        run_with(radio.clone(), one(), false).await;
        assert!(radio.resets.lock().unwrap().is_empty(), "switched off");
    }

    #[tokio::test(start_paused = true)]
    async fn no_power_cycle_during_a_session() {
        let radio = Arc::new(Sim {
            busy_answer: true,
            ..Sim::new(100)
        });
        let state = one();
        state.wireless_up("BB");
        run_with(radio.clone(), state, true).await;
        assert!(radio.resets.lock().unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn forgetting_phones_power_cycles_the_radio_once_the_removals_are_done() {
        // Forget all: no targets left, the last removal just now.
        let radio = Arc::new(Sim::new(30));
        *radio.forgot.lock().unwrap() = Some(Instant::now());
        let start = Instant::now();
        run_with(radio.clone(), Arc::new(HelperState::default()), true).await;
        assert_eq!(resets(&radio, start), [3]);
        assert_eq!(*radio.forgot.lock().unwrap(), None);
        // Switched off: nothing, and the mark goes.
        let radio = Arc::new(Sim::new(30));
        *radio.forgot.lock().unwrap() = Some(Instant::now());
        run_with(radio.clone(), Arc::new(HelperState::default()), false).await;
        assert!(radio.resets.lock().unwrap().is_empty());
        assert_eq!(*radio.forgot.lock().unwrap(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_forget_power_cycle_waits_for_quiet_and_gives_up_after_a_minute() {
        let radio = Arc::new(Sim::new(100));
        radio.links_up.store(true, Ordering::SeqCst);
        *radio.forgot.lock().unwrap() = Some(Instant::now());
        run_with(radio.clone(), Arc::new(HelperState::default()), true).await;
        assert!(radio.resets.lock().unwrap().is_empty());
        assert_eq!(*radio.forgot.lock().unwrap(), None, "given up");
        let asked = radio.quiet_asked.load(Ordering::SeqCst);
        assert!((10..=14).contains(&asked), "BlueZ asked every 5 s: {asked}");
        // The link drops within the minute: the cycle runs then.
        let radio = Arc::new(Sim::new(100));
        radio.links_up.store(true, Ordering::SeqCst);
        *radio.forgot.lock().unwrap() = Some(Instant::now());
        let r = radio.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            r.links_up.store(false, Ordering::SeqCst);
        });
        let start = Instant::now();
        run_with(radio.clone(), Arc::new(HelperState::default()), true).await;
        let at = resets(&radio, start);
        assert_eq!(at.len(), 1, "{at:?}");
        assert!((20..=25).contains(&at[0]), "{at:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_forget_power_cycle_waits_for_a_pairing() {
        let radio = Arc::new(Sim::new(30));
        *radio.forgot.lock().unwrap() = Some(Instant::now());
        // A phone pairs right after the forget: no cycle while its request is open.
        struct WithPairing(Arc<Sim>, crate::pairing::Pairing);
        impl Paging for WithPairing {
            fn ready(&self) -> bool {
                true
            }
            fn alive(&self) -> bool {
                self.0.alive()
            }
            async fn page(&self, mac: &str, wake: Option<&str>) -> Option<bool> {
                self.0.page(mac, wake).await
            }
            fn pairing_any(&self, has_session: &(dyn Fn(&str) -> bool + Sync)) -> bool {
                self.1.open(has_session)
            }
            async fn reset_radio(&self) -> Result<(), String> {
                self.0.reset_radio().await
            }
            fn forgotten(&self) -> Option<Instant> {
                self.0.forgotten()
            }
            fn forgotten_done(&self, at: Instant) {
                self.0.forgotten_done(at)
            }
        }
        let pairing = crate::pairing::Pairing::default();
        pairing.ask("CC", "Phone", None, |_| {});
        run_with(
            WithPairing(radio.clone(), pairing),
            Arc::new(HelperState::default()),
            true,
        )
        .await;
        assert!(radio.resets.lock().unwrap().is_empty());
    }
}
