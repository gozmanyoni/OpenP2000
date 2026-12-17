// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// OpenP2000 (fork only): Settings > System > SSH access on the P2000 head unit
// (docs/SSH.md "Settings SSH access" and kernel-boot/k612/research/
// ssh-access.md in the P2000 research tree).
//
// SSH is off in every image and there is no password until the user makes
// one here. The page talks to one small privileged helper outside the
// Debian root, `/bin/p2000-ssh` (kernel-boot/k612/install/p2000-ssh), with
// exactly four commands and no other input:
//
//   status    key=value lines: enabled, running, reason, saved, password,
//             keys, password_login, hostkey, fingerprint, address, ...
//   on / off  SSH on or off, saved in the unit's flash state
//   newpass   a new password made on the unit from the kernel RNG; the
//             helper keeps only its crypt hash and prints the password once
//
// The password lives only in this process's memory, for as long as the
// page is open (`forget` when it is left), so the user can show it again
// while reading it off; it is never logged, saved or sent to core. Turning
// SSH on without any password makes one first. Every helper run happens on
// a thread of its own; the UI thread only reads what the last run found.
//
// The page exists only where the helper does (`available()`). The helper's
// path can be moved for tests: OPENP2000_SSH_HELPER.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::settings::custom::{info, mono};
use crate::settings::node::{CustomPage, Kind, Label, Node};
use crate::settings::view::{Change, Row, RowKind};

pub const HELPER: &str = "/bin/p2000-ssh";
pub const ROUTE: &str = "sshAccess";
/// The config object the page's rows patch (taken by `take`, never sent to core).
pub const CONFIG_KEY: &str = "sshAccess";
const RUN_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the output of a helper that has exited is still waited for. A program it started
/// and left running can keep its pipes open for good (Dropbear did, and the page stayed on
/// "working"); what the helper itself wrote has arrived by then. (OpenP2000.)
const DRAIN: Duration = Duration::from_millis(500);
/// A status older than this is read again when the page is drawn.
const STALE: Duration = Duration::from_secs(5);

fn helper() -> PathBuf {
    std::env::var_os("OPENP2000_SSH_HELPER")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(HELPER), PathBuf::from)
}

/// Whether this system has the helper.
pub fn available() -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(helper()).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The page, for the System section; `None` where the helper is not installed.
pub fn node() -> Option<Node> {
    available().then(page)
}

pub fn page() -> Node {
    Node::route(
        ROUTE,
        Label::plain("SSH access"),
        vec![Node::new(
            Kind::Custom(CustomPage::SshAccess),
            Label::plain("SSH access"),
            "",
        )],
    )
    .icon("wifiPassword")
}

/// What `p2000-ssh status` reports (no secret is in it).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub enabled: bool,
    pub running: bool,
    /// settings | stick-on | stick-off | legacy | default
    pub reason: String,
    /// false: no flash state, a change holds for this start only
    pub saved: bool,
    /// set | legacy | keys-only | none
    pub password: String,
    pub keys: u32,
    /// yes | no | unknown: whether this Dropbear build takes passwords
    pub password_login: String,
    /// userdata | state | ram | none
    pub hostkey: String,
    pub fingerprint: String,
    pub address: String,
    pub available: bool,
}

pub fn parse(text: &str) -> Status {
    let mut s = Status::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        match k {
            "enabled" => s.enabled = v == "on",
            "running" => s.running = v == "yes",
            "reason" => s.reason = v.into(),
            "saved" => s.saved = v == "yes",
            "password" => s.password = v.into(),
            "keys" => s.keys = v.parse().unwrap_or(0),
            "password_login" => s.password_login = v.into(),
            "hostkey" => s.hostkey = v.into(),
            "fingerprint" => s.fingerprint = v.into(),
            "address" => s.address = v.into(),
            "available" => s.available = v == "yes",
            _ => {}
        }
    }
    s
}

/// The helper's password shape: four groups of four from its 32-letter alphabet.
pub fn password_ok(p: &str) -> bool {
    let groups: Vec<&str> = p.split('-').collect();
    groups.len() == 4
        && groups.iter().all(|g| {
            g.len() == 4
                && g.bytes()
                    .all(|b| matches!(b, b'a'..=b'k' | b'm' | b'n' | b'p'..=b'z' | b'2'..=b'9'))
        })
}

/// A password in memory, overwritten when dropped.
struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        // SAFETY: zero bytes keep the string valid UTF-8.
        unsafe { self.0.as_bytes_mut() }.iter_mut().for_each(|b| {
            unsafe { std::ptr::write_volatile(b, 0) };
        });
    }
}

#[derive(Default)]
struct Page {
    status: Option<Status>,
    read_at: Option<Instant>,
    busy: bool,
    error: Option<String>,
    shown: Option<Secret>,
    reveal: bool,
}

static PAGE: Mutex<Page> = Mutex::new(Page {
    status: None,
    read_at: None,
    busy: false,
    error: None,
    shown: None,
    reveal: false,
});
static RUN: Mutex<()> = Mutex::new(());

fn with<R>(f: impl FnOnce(&mut Page) -> R) -> R {
    let mut g = PAGE.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut g)
}

/// The last status read (tests and the simulator).
pub fn status() -> Option<Status> {
    with(|p| p.status.clone())
}

pub fn busy() -> bool {
    with(|p| p.busy)
}

pub fn error() -> Option<String> {
    with(|p| p.error.clone())
}

/// The password made while the page is open, if any (tests).
pub fn shown_password() -> Option<String> {
    with(|p| p.shown.as_ref().map(|s| s.0.clone()))
}

/// Leaving the page: the password is dropped (overwritten) and hidden again.
pub fn forget() {
    with(|p| {
        p.shown = None;
        p.reveal = false;
        p.error = None;
    });
}

/// Reads a pipe to its end in a thread: what came so far, and a signal once it is closed.
fn drain(pipe: Option<impl Read + Send + 'static>) -> (Arc<Mutex<Vec<u8>>>, mpsc::Receiver<()>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let (closed, done) = mpsc::channel();
    let into = got.clone();
    std::thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 512];
            while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                into.lock().unwrap().extend_from_slice(&chunk[..n]);
            }
        }
        let _ = closed.send(());
    });
    (got, done)
}

/// What a drained pipe gave, once it is closed or `DRAIN` has passed.
fn drained(got: &Mutex<Vec<u8>>, done: &mpsc::Receiver<()>) -> String {
    let _ = done.recv_timeout(DRAIN);
    String::from_utf8_lossy(&got.lock().unwrap()).into_owned()
}

/// Runs the helper once (bounded) and returns its stdout. Never logs stdout.
fn run(cmd: &'static str) -> Result<String, String> {
    run_with(&helper(), cmd)
}

fn run_with(helper: &std::path::Path, cmd: &'static str) -> Result<String, String> {
    let mut child = Command::new(helper)
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start p2000-ssh: {e}"))?;
    let (out, out_done) = drain(child.stdout.take());
    let (err_got, err_done) = drain(child.stderr.take());
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < RUN_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(25))
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("p2000-ssh did not finish".into());
            }
            Err(e) => return Err(format!("p2000-ssh: {e}")),
        }
    };
    let stdout = drained(&out, &out_done);
    if status.success() {
        return Ok(stdout);
    }
    let err = drained(&err_got, &err_done);
    // the helper's stderr has no secret in it (install/ssh-access-test.sh checks)
    let line = err.lines().last().unwrap_or("").trim().to_string();
    if !line.is_empty() {
        println!("[ui] ssh access: p2000-ssh {cmd}: {line}");
    }
    Err(match status.code() {
        Some(3) => "no password yet".into(),
        Some(4) => "unavailable: the access point is not up".into(),
        Some(5) => "busy, try again".into(),
        Some(n) => format!("p2000-ssh {cmd} failed (exit {n})"),
        None => "p2000-ssh was stopped".into(),
    })
}

fn refresh_now() {
    match run("status") {
        Ok(text) => with(|p| {
            p.status = Some(parse(&text));
            p.read_at = Some(Instant::now());
        }),
        Err(e) => with(|p| {
            p.error = Some(e);
            p.read_at = Some(Instant::now());
        }),
    }
}

fn newpass_now() -> Result<(), String> {
    let out = run("newpass")?;
    let pw = Secret(out.trim().to_string());
    drop(out);
    if !password_ok(&pw.0) {
        return Err("p2000-ssh newpass gave no password".into());
    }
    println!("[ui] ssh access: a new password was made (shown on the page only)");
    with(|p| {
        p.shown = Some(pw);
        p.reveal = true;
    });
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Refresh,
    On,
    Off,
    NewPassword,
}

/// One helper job on a thread of its own, then the status again; `done` is
/// called from that thread afterwards (to redraw the page).
fn spawn(job: Job, done: impl Fn() + Send + 'static) {
    with(|p| {
        p.busy = true;
        if job != Job::Refresh {
            p.error = None;
        }
    });
    let spawned = std::thread::Builder::new()
        .name("ssh-access".into())
        .spawn(move || {
            let _one_at_a_time = RUN.lock();
            let result = match job {
                Job::Refresh => Ok(()),
                Job::Off => run("off").map(drop),
                Job::NewPassword => newpass_now(),
                Job::On => {
                    // no password and no older login: make one first, shown on the page
                    refresh_now();
                    let none = status().is_some_and(|s| s.password == "none");
                    let made = if none { newpass_now() } else { Ok(()) };
                    made.and_then(|()| run("on").map(drop))
                }
            };
            if let Err(e) = result {
                println!("[ui] ssh access: {job:?}: {e}");
                with(|p| p.error = Some(e));
            }
            refresh_now();
            with(|p| p.busy = false);
            done();
        });
    if let Err(e) = spawned {
        with(|p| {
            p.busy = false;
            p.error = Some(format!("no thread: {e}"));
        });
    }
}

/// Reads the status again if it is old and nothing runs (the page is drawn).
pub fn refresh_if_stale(done: impl Fn() + Send + 'static) {
    let stale = with(|p| !p.busy && p.read_at.is_none_or(|t| t.elapsed() > STALE));
    if stale && available() {
        spawn(Job::Refresh, done);
    }
}

/// Waits (tests) until no helper job runs.
pub fn wait_idle(limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if !busy() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn patch(key: &str, v: Value) -> Change {
    Change::Config(json!({ CONFIG_KEY: { key: v } }))
}

fn button(label: &str, text: &str, enabled: bool, change: Change) -> Row {
    Row {
        kind: RowKind::Button,
        label: label.into(),
        button: text.into(),
        outlined: true,
        enabled,
        change: Some(change),
        ..Row::default()
    }
}

fn state_text(s: &Status) -> String {
    let mut t = match (s.enabled, s.running) {
        (true, true) => "On".to_string(),
        (true, false) => "On, but not running".to_string(),
        (false, _) => "Off".to_string(),
    };
    match s.reason.as_str() {
        "stick-on" => t += " for this start (p2000-ssh.on on the USB stick)",
        "stick-off" => t += " for this start (p2000-ssh.off on the USB stick)",
        "legacy" => t += " (set up before this page; switch off to close it)",
        _ => {}
    }
    if !s.saved {
        t += "; not saved: holds until the next start";
    }
    t
}

fn password_text(s: &Status, shown: Option<&str>, reveal: bool) -> String {
    if let Some(p) = shown {
        return if reveal {
            p.to_string()
        } else {
            "••••-••••-••••-••••".into()
        };
    }
    match s.password.as_str() {
        "set" => "Set (shown only right after it is made)".into(),
        "legacy" => "Set before this page (make a new one to replace it)".into(),
        "keys-only" => "None (key login only)".into(),
        _ => "None yet".into(),
    }
}

/// The page's rows (`custom::rows` for `CustomPage::SshAccess`).
pub fn rows() -> Vec<Row> {
    let (s, busy, error, shown, reveal) = with(|p| {
        (
            p.status.clone(),
            p.busy,
            p.error.clone(),
            p.shown.as_ref().map(|s| s.0.clone()),
            p.reveal,
        )
    });
    let Some(s) = s else {
        return vec![info(
            "SSH access".into(),
            None,
            if busy { "Checking…" } else { "Not known yet" }.into(),
        )];
    };
    let mut rows = vec![Row {
        kind: RowKind::Switch,
        label: "SSH access".into(),
        checked: s.enabled,
        enabled: !busy && s.available,
        change: Some(patch("enabled", Value::from(!s.enabled))),
        ..Row::default()
    }];
    let state = if busy {
        "Working…".to_string()
    } else if let Some(e) = &error {
        format!("{} ({e})", state_text(&s))
    } else if !s.available {
        "Unavailable: the Wi-Fi access point is not up".into()
    } else {
        state_text(&s)
    };
    rows.push(info("Status".into(), None, state));
    rows.push(mono("Log in as".into(), s.address.clone()));
    rows.push(mono(
        "Host key".into(),
        if s.hostkey == "none" || s.fingerprint.is_empty() {
            "Made when SSH is first turned on".into()
        } else {
            s.fingerprint.clone()
        },
    ));
    rows.push(mono(
        "Password".into(),
        password_text(&s, shown.as_deref(), reveal),
    ));
    if shown.is_some() {
        rows.push(button(
            "Password on screen",
            if reveal { "Hide" } else { "Show" },
            true,
            patch("reveal", Value::from(!reveal)),
        ));
    }
    rows.push(button(
        "New password",
        "Generate",
        !busy,
        patch("newPassword", Value::from(true)),
    ));
    if s.password_login == "no" {
        rows.push(info(
            "Note".into(),
            None,
            "This SSH server takes keys only, no password".into(),
        ));
    }
    rows
}

/// Takes the page's changes out of `changes` (they are not core's) and
/// runs them; `done` redraws. The rest goes on.
pub fn take(changes: Vec<Change>, done: impl Fn() + Send + Clone + 'static) -> Vec<Change> {
    let mut rest = Vec::new();
    for change in changes {
        let Change::Config(patch) = &change else {
            rest.push(change);
            continue;
        };
        let Some(ours) = patch.get(CONFIG_KEY).and_then(Value::as_object) else {
            rest.push(change);
            continue;
        };
        for (key, v) in ours {
            match (key.as_str(), v.as_bool()) {
                ("enabled", Some(true)) => spawn(Job::On, done.clone()),
                ("enabled", Some(false)) => spawn(Job::Off, done.clone()),
                ("newPassword", Some(true)) => spawn(Job::NewPassword, done.clone()),
                ("reveal", Some(r)) => {
                    with(|p| p.reveal = r && p.shown.is_some());
                    done();
                }
                _ => println!("[ui] ssh access: ignored {key}"),
            }
        }
    }
    rest
}

/// Whether the node is the page (its rows need `refresh_if_stale`).
pub fn is_page(node: &Node) -> bool {
    matches!(&node.kind, Kind::Route { route, .. } if *route == ROUTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "enabled=on\nrunning=yes\nreason=legacy\nchoice=\nsaved=yes\npassword=legacy\nkeys=2\n\
        password_login=yes\nhostkey=userdata\nfingerprint=SHA256:abcDEF0123456789abcDEF0123456789abcDEF01234\n\
        address=root@192.168.43.1\navailable=yes\n";

    #[test]
    fn the_status_is_parsed() {
        let s = parse(STATUS);
        assert!(s.enabled && s.running && s.saved && s.available);
        assert_eq!(s.reason, "legacy");
        assert_eq!(s.password, "legacy");
        assert_eq!(s.keys, 2);
        assert_eq!(s.hostkey, "userdata");
        assert_eq!(s.address, "root@192.168.43.1");
        assert!(s.fingerprint.starts_with("SHA256:"));
        assert_eq!(parse(""), Status::default());
        assert!(!parse("enabled=off\nrunning=no\n").enabled);
    }

    #[test]
    fn the_password_shape_is_the_helpers() {
        assert!(password_ok("abcd-efgh-ijkm-2345"));
        for bad in [
            "",
            "abcd-efgh-ijkm",
            "abcd-efgh-ijkm-23456",
            "abcl-efgh-ijkm-2345",
            "abc0-efgh-ijkm-2345",
            "abco-efgh-ijkm-2345",
            "ABCD-efgh-ijkm-2345",
            "abcd efgh ijkm 2345",
            "abcd-efgh-ijkm-2345\n",
        ] {
            assert!(!password_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_page_is_one_custom_row_under_its_route() {
        let p = page();
        assert!(is_page(&p));
        assert_eq!(p.route_key(), Some(ROUTE));
        assert!(matches!(
            p.children()[0].kind,
            Kind::Custom(CustomPage::SshAccess)
        ));
        assert!(crate::icons::settings_icon(p.icon.unwrap()).is_some());
    }

    #[test]
    fn texts_say_where_ssh_stands_and_never_show_a_hash() {
        let mut s = parse(STATUS);
        assert_eq!(
            state_text(&s),
            "On (set up before this page; switch off to close it)"
        );
        s.reason = "stick-on".into();
        s.saved = false;
        assert_eq!(
            state_text(&s),
            "On for this start (p2000-ssh.on on the USB stick); not saved: holds until the next start"
        );
        s.enabled = false;
        s.reason = "default".into();
        s.saved = true;
        assert_eq!(state_text(&s), "Off");
        for (kind, text) in [
            ("set", "Set (shown only right after it is made)"),
            (
                "legacy",
                "Set before this page (make a new one to replace it)",
            ),
            ("keys-only", "None (key login only)"),
            ("none", "None yet"),
        ] {
            s.password = kind.into();
            assert_eq!(password_text(&s, None, true), text);
        }
        assert_eq!(
            password_text(&s, Some("abcd-efgh-ijkm-2345"), true),
            "abcd-efgh-ijkm-2345"
        );
        assert_eq!(
            password_text(&s, Some("abcd-efgh-ijkm-2345"), false),
            "••••-••••-••••-••••"
        );
    }

    /// A fake helper, the page's rows and changes end to end: one test only
    /// (the process environment and the page state are shared).
    #[test]
    fn a_program_the_helper_leaves_running_does_not_hold_the_page() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("ssh-access-drain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("p2000-ssh");
        // like "on" before the fix: a background program keeps the helper's stdout open
        std::fs::write(&tool, "#!/bin/sh\nsleep 30 &\necho enabled=on\nexit 0\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let out = run_with(&tool, "on");
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(out.as_deref(), Ok("enabled=on\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_page_drives_the_helper() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("ssh-access-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("p2000-ssh");
        // state in files next to the fake: enabled, password (none|set), the calls
        std::fs::write(
            &tool,
            r#"#!/bin/sh
d=$(dirname "$0"); echo "$*" >> "$d/calls"
[ $# = 1 ] || exit 2
en=$(cat "$d/en" 2>/dev/null || echo off); pw=$(cat "$d/pw" 2>/dev/null || echo none)
case $1 in
status) ;;
on) [ "$pw" = none ] && { echo "p2000-ssh: on: refused, no login yet" >&2; exit 3; }; echo on > "$d/en" ;;
off) echo off > "$d/en" ;;
newpass) echo set > "$d/pw"; n=$(cat "$d/n" 2>/dev/null || echo 2); echo $((n + 1)) > "$d/n"; echo "abcd-efgh-ijkm-23$n$n" ;;
*) exit 2 ;;
esac
en=$(cat "$d/en" 2>/dev/null || echo off); pw=$(cat "$d/pw" 2>/dev/null || echo none)
r=no; [ "$en" = on ] && r=yes
[ "$1" = status ] && printf 'enabled=%s\nrunning=%s\nreason=settings\nsaved=yes\npassword=%s\nkeys=0\npassword_login=yes\nhostkey=state\nfingerprint=SHA256:fakefp\naddress=root@192.168.43.1\navailable=yes\n' "$en" "$r" "$pw"
exit 0
"#,
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        unsafe { std::env::set_var("OPENP2000_SSH_HELPER", &tool) };
        assert!(available());
        let calls = || std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
        let wait = || assert!(wait_idle(Duration::from_secs(10)));

        // first draw: status read in the background
        assert_eq!(rows().len(), 1, "not known yet");
        refresh_if_stale(|| {});
        wait();
        let r = rows();
        assert_eq!(r[0].kind, RowKind::Switch);
        assert!(!r[0].checked, "off by default");
        assert_eq!(r[1].value, "Off");
        assert_eq!(r[3].value, "SHA256:fakefp");
        assert_eq!(r[4].value, "None yet");

        // turning on without a password: newpass first, then on; the password is on the page
        let other = Change::Act(livi_core_proto::message::Action::Quit);
        let rest = take(vec![r[0].change.clone().unwrap(), other.clone()], || {});
        assert_eq!(rest, vec![other], "only the page's change is taken");
        wait();
        assert_eq!(calls(), "status\nstatus\nnewpass\non\nstatus\n");
        let r = rows();
        assert!(r[0].checked);
        assert_eq!(r[1].value, "On");
        assert_eq!(r[4].value, "abcd-efgh-ijkm-2322", "shown once made");
        assert_eq!(shown_password().as_deref(), Some("abcd-efgh-ijkm-2322"));
        // hide, show again while the page is open
        assert_eq!(r[5].button, "Hide");
        take(vec![r[5].change.clone().unwrap()], || {});
        assert_eq!(rows()[4].value, "••••-••••-••••-••••");
        take(vec![rows()[5].change.clone().unwrap()], || {});
        assert_eq!(rows()[4].value, "abcd-efgh-ijkm-2322");

        // a new password replaces the shown one
        let generate = rows().into_iter().find(|r| r.button == "Generate").unwrap();
        take(vec![generate.change.unwrap()], || {});
        wait();
        assert_eq!(rows()[4].value, "abcd-efgh-ijkm-2333");

        // leaving the page forgets it; only "set" is known afterwards
        forget();
        assert_eq!(shown_password(), None);
        let r = rows();
        assert_eq!(r[4].value, "Set (shown only right after it is made)");
        assert!(r.iter().all(|r| r.button != "Hide" && r.button != "Show"));

        // off
        take(vec![r[0].change.clone().unwrap()], || {});
        wait();
        assert!(!rows()[0].checked);
        assert!(calls().ends_with("off\nstatus\n"));

        // on again with a password: no newpass
        let before = calls().matches("newpass").count();
        take(vec![rows()[0].change.clone().unwrap()], || {});
        wait();
        assert!(rows()[0].checked);
        assert_eq!(calls().matches("newpass").count(), before);
        assert_eq!(shown_password(), None);

        // a refusal is shown, not hidden
        std::fs::write(dir.join("pw"), "none").unwrap();
        std::fs::write(&tool, "#!/bin/sh\n[ \"$1\" = status ] && { printf 'enabled=off\\npassword=set\\navailable=yes\\n'; exit 0; }\nexit 3\n").unwrap();
        take(vec![patch("enabled", Value::from(true))], || {});
        wait();
        assert_eq!(error().as_deref(), Some("no password yet"));
        assert!(rows()[1].value.contains("no password yet"));
        forget();
        unsafe { std::env::remove_var("OPENP2000_SSH_HELPER") };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
