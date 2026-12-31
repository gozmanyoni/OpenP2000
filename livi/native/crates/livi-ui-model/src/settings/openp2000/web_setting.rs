// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// OpenP2000 (fork only): Settings > System > Web interface, the on/off switch
// of the unit's web page (unit data and DSP/EQ tuning at http://openp2000.local
// on the hotspot; docs in the P2000 research tree, research/webui-integration.md).
//
// The choice lives in a small file the root reads at boot:
//
//   /var/lib/openp2000/webui.conf      `enabled=1` or `enabled=0` (kept in the NAND state)
//
// This UI runs outside the root image, which is mounted at /newroot, so the
// default paths are the root's, seen from here. A change writes the file
// (temporary file, then rename) and then starts or stops the server at once
// with `sh <openp2000-services> start web` / `stop web` on a helper thread, so
// the UI thread never waits. When it is on, the page shows the two addresses
// (with the scheme: the server speaks plain http only, nothing listens for
// https) and the pairing code the server drew at its start
// (`/run/openp2000-webui/pair-code`). The code gives access to the unit's web
// page for the Wi-Fi's guests, exactly as long as it is shown.
//
// A start that fails is shown, with its reason, in the Status row: the script
// exits non-zero and says why on stderr, and leaves the reason in `error`
// beside the pairing code, so a failed start at boot (nobody ran the script
// from here) shows as well.
//
// "Show Wi-Fi password" (`wifi_rows`): to open the page a phone must join the
// unit's own access point, whose passphrase is made per unit and is in no image.
// The row shows the network name and the passphrase when it is pushed, read at
// that moment from the access point's own configuration (the file hostapd runs
// with, `/carry/hostapd.conf` or `/tmp/hostapd-essential.conf`, as About reads
// the network name), until the page is left (`forget_wifi`). Neither is kept,
// logged or written anywhere.
//
// The page exists only where the server and its control script do
// (`available()`); on the desktop and in the simulator it is not part of the
// schema. Paths can be moved for tests: OPENP2000_WEBUI_FILE, OPENP2000_WEBUI_CTL,
// OPENP2000_WEBUI_BIN, OPENP2000_WEBUI_PAIR.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::settings::custom::{info, mono};
use crate::settings::node::{CustomPage, Kind, Label, Node};
use crate::settings::view::{Change, Row, RowKind};

/// The unit's host name and the access point's address, in one place for the
/// OpenP2000 -> OpenP2000 rename (the server's own names are in the root image).
pub const HOST: &str = "openp2000.local";
pub const ADDRESS: &str = "192.168.43.1";

pub const VAR_FILE: &str = "/newroot/var/lib/openp2000/webui.conf";
pub const CTL: &str = "/newroot/usr/local/sbin/openp2000-services";
pub const BIN: &str = "/newroot/usr/lib/openp2000/openp2000-webui";
pub const PAIR_FILE: &str = "/run/openp2000-webui/pair-code";
/// Beside the pairing code: why the last start failed (one line, written by the script).
const ERROR_NAME: &str = "error";
/// The longest reason the Status row shows ("Failed: " and this fit the row at 1280x480).
const REASON_CHARS: usize = 30;
/// The config object the page's rows read and write (never sent to core).
pub const CONFIG_KEY: &str = "webUi";
pub const ROUTE: &str = "webInterface";
const APPLY_TIMEOUT: Duration = Duration::from_secs(20);

fn env_path(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(default), PathBuf::from)
}

pub fn var_file() -> PathBuf {
    env_path("OPENP2000_WEBUI_FILE", VAR_FILE)
}

fn ctl() -> PathBuf {
    env_path("OPENP2000_WEBUI_CTL", CTL)
}

fn bin() -> PathBuf {
    env_path("OPENP2000_WEBUI_BIN", BIN)
}

fn pair_file() -> PathBuf {
    env_path("OPENP2000_WEBUI_PAIR", PAIR_FILE)
}

/// Whether this system has the server and the script that starts it.
pub fn available() -> bool {
    ctl().is_file() && bin().is_file()
}

/// `enabled=1` is on; anything else, or no file, is off (the default).
pub fn parse(text: &str) -> bool {
    text.lines().any(|l| l == "enabled=1")
}

pub fn load() -> bool {
    std::fs::read_to_string(var_file()).is_ok_and(|t| parse(&t))
}

pub fn render(on: bool) -> String {
    format!(
        "# Written by the OpenP2000 Settings > System > Web interface page.\n\
         # Read at boot by openp2000-carplay (starts the web page late when enabled=1).\n\
         enabled={}\n",
        u8::from(on)
    )
}

/// Temporary file in the same directory, flushed, then renamed over the file.
pub fn write_atomic(path: &Path, on: bool) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("conf.tmp");
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(render(on).as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The pairing code the running server drew: exactly six digits, else none.
pub fn pairing_code() -> Option<String> {
    let text = std::fs::read_to_string(pair_file()).ok()?;
    let code = text.trim();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then(|| code.to_string())
}

fn shorten(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= REASON_CHARS {
        return text.to_string();
    }
    let cut: String = text.chars().take(REASON_CHARS - 3).collect();
    format!("{}...", cut.trim_end())
}

/// Why the last start failed, from the file the control script leaves; none after a good start.
pub fn start_error() -> Option<String> {
    let text = std::fs::read_to_string(pair_file().with_file_name(ERROR_NAME)).ok()?;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(shorten(line))
}

/// The reason in the script's last stderr line
/// (`openp2000-services: web: could not start: REASON (log FILE)`).
fn stderr_reason(err: &str) -> Option<String> {
    let line = err.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.strip_prefix("openp2000-services: ").unwrap_or(line);
    let line = line.strip_prefix("web: ").unwrap_or(line);
    let line = line.strip_prefix("could not start: ").unwrap_or(line);
    let line = line.rfind(" (log ").map_or(line, |at| &line[..at]);
    (!line.trim().is_empty()).then(|| shorten(line))
}

/// The page, for the System section; `None` where the server is not installed.
pub fn node() -> Option<Node> {
    // (not in this crate's own tests: they point the paths at test files, which would add the
    // page to the schema of the tests running beside them)
    (!cfg!(test) && available()).then(page)
}

pub fn page() -> Node {
    Node::route(
        ROUTE,
        Label::plain("Web interface"),
        vec![
            Node::toggle(Label::plain("Web interface"), "webUi.enabled").icon("connections"),
            // right under the switch: the network and passphrase appear just below the
            // button, where the focus stays
            Node::new(
                Kind::Custom(CustomPage::WifiPassword),
                Label::plain("Wi-Fi password"),
                "webUi.wifi",
            ),
            info_row("Status", "webUi.status", "webUi.statusText"),
            info_row("Address", "webUi.address", "webUi.addressText"),
            info_row("Or by number", "webUi.number", "webUi.numberText"),
            info_row("Pairing code", "webUi.code", "webUi.codeText"),
        ],
    )
    .icon("connections")
}

/// A row that only shows a text (the page's own value, not a choice).
fn info_row(label: &'static str, path: &'static str, text_path: &'static str) -> Node {
    // no choices: the row shows the text at `text_path` (the label_path fallback)
    let mut node = Node::select(Label::plain(label), path, vec![]).display_value();
    // A select without choices opens nothing (`View::opens`).
    if let Kind::Select { label_path, .. } = &mut node.kind {
        *label_path = Some(text_path);
    }
    node
}

/// Whether the node is the page or one of its rows (what needs the values).
pub fn is_page(node: &Node) -> bool {
    match &node.kind {
        Kind::Route { route, .. } => *route == ROUTE,
        _ => node.path.starts_with("webUi."),
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    Applying,
    Applied,
    Failed(String),
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
static APPLY: Mutex<()> = Mutex::new(());

pub fn status() -> Status {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set_status(s: Status) {
    if let Ok(mut g) = STATUS.lock() {
        *g = s;
    }
}

/// What the page's title says after a change; nothing before one.
pub fn title_note() -> Option<String> {
    match status() {
        Status::Idle => None,
        Status::Applying => Some("working...".into()),
        Status::Applied => None,
        // the reason is in the Status row
        Status::Failed(_) => Some("could not start".into()),
    }
}

/// What the read-only rows say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texts {
    pub status: String,
    /// `http://openp2000.local`, with the reminder that it is not https
    pub address: String,
    /// `http://192.168.43.1`
    pub number: String,
    pub code: String,
}

/// The rows for the saved choice, what the server shows right now (its pairing code) and
/// why its last start failed, if it did.
pub fn texts(on: bool, code: Option<&str>, error: Option<&str>) -> Texts {
    let dash = || "-".to_string();
    if !on {
        // a failed stop is the one thing to say while off
        let status = match status() {
            Status::Applying => "Stopping...".into(),
            Status::Failed(why) => format!("Failed: {why}"),
            _ => "Off".into(),
        };
        return Texts { status, address: dash(), number: dash(), code: dash() };
    }
    let address = format!("http://{HOST}  (not https)");
    let number = format!("http://{ADDRESS}");
    let (status, code) = match (code, error, status()) {
        // a pairing code is there exactly while the server runs
        (Some(c), _, _) => ("On".to_string(), c.to_string()),
        (None, _, Status::Applying) => ("Starting...".into(), dash()),
        (None, Some(why), _) => (format!("Failed: {why}"), dash()),
        (None, None, Status::Failed(why)) => (format!("Failed: {why}"), dash()),
        // saved as on, the server comes up a little after the CarPlay start at boot
        (None, None, _) => ("Starting after boot...".into(), dash()),
    };
    Texts { status, address, number, code }
}

/// `state` with the current values under `config.webUi`.
pub fn with_values(state: &Value) -> Value {
    let mut out = state.clone();
    let on = load();
    let t = texts(on, pairing_code().as_deref(), start_error().as_deref());
    if !out.is_object() {
        out = json!({});
    }
    if !out["config"].is_object() {
        out["config"] = json!({});
    }
    out["config"][CONFIG_KEY] = json!({
        "enabled": on,
        "status": 0,
        "statusText": t.status,
        "address": 0,
        "addressText": t.address,
        "number": 0,
        "numberText": t.number,
        "code": 0,
        "codeText": t.code,
    });
    out
}

fn exit_reason(code: Option<i32>) -> String {
    match code {
        Some(n) => format!("openp2000-services exit {n}"),
        None => "openp2000-services was stopped".into(),
    }
}

/// Runs the control script once and waits for it (bounded). Called on a helper thread.
fn run_ctl(on: bool) -> Result<(), String> {
    let mut child = Command::new("sh")
        .arg(ctl())
        .args([if on { "start" } else { "stop" }, "web"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start openp2000-services: {e}"))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < APPLY_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("openp2000-services did not finish".into());
            }
            Err(e) => return Err(format!("openp2000-services: {e}")),
        }
    };
    if status.success() {
        return Ok(());
    }
    let mut err = String::new();
    if let Some(mut s) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut s, &mut err);
    }
    let err = err.trim();
    if !err.is_empty() {
        println!("[ui] web interface: {}", err.replace('\n', " | "));
    }
    // the script's own reason (its last stderr line), else its exit status
    Err(stderr_reason(err).unwrap_or_else(|| exit_reason(status.code())))
}

/// Starts or stops the server on a helper thread; `done` is called from that
/// thread afterwards (to redraw the page).
pub fn apply(on: bool, done: impl Fn() + Send + 'static) {
    set_status(Status::Applying);
    let spawned = std::thread::Builder::new()
        .name("web-setting".into())
        .spawn(move || {
            let _one_at_a_time = APPLY.lock();
            match run_ctl(on) {
                Ok(()) => {
                    println!("[ui] web interface: {}", if on { "started" } else { "stopped" });
                    set_status(Status::Applied);
                }
                Err(why) => {
                    println!("[ui] web interface: not {}: {why}", if on { "started" } else { "stopped" });
                    set_status(Status::Failed(why));
                }
            }
            done();
        });
    if let Err(e) = spawned {
        set_status(Status::Failed(format!("no thread: {e}")));
    }
}

/// Waits (tests) until no apply is running.
pub fn wait_idle(limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if status() != Status::Applying {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Takes the page's switch out of `changes` (it is not core's): writes the
/// file, then starts or stops the server. The rest goes on.
pub fn take(changes: Vec<Change>, done: impl Fn() + Send + 'static) -> Vec<Change> {
    let mut want = None;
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
        if let Some(show) = ours.get(REVEAL_KEY).and_then(Value::as_bool) {
            set_wifi_shown(show);
            continue;
        }
        match ours.get("enabled").and_then(Value::as_bool) {
            Some(on) => want = Some(on),
            None => println!("[ui] web interface: ignored {ours:?}"),
        }
    }
    if let Some(on) = want {
        let path = var_file();
        match write_atomic(&path, on) {
            Ok(()) => {
                println!("[ui] web interface: wrote {} (enabled={})", path.display(), u8::from(on));
                apply(on, done);
            }
            Err(e) => {
                println!("[ui] web interface: cannot write {}: {e}", path.display());
                set_status(Status::Failed(format!("cannot save: {e}")));
            }
        }
    }
    rest
}

// ---- Show Wi-Fi password ---------------------------------------------------

const REVEAL_KEY: &str = "revealWifi";
static WIFI_SHOWN: Mutex<bool> = Mutex::new(false);

/// Whether the network name and passphrase are on screen now.
pub fn wifi_shown() -> bool {
    WIFI_SHOWN.lock().map(|g| *g).unwrap_or(false)
}

fn set_wifi_shown(on: bool) {
    if let Ok(mut g) = WIFI_SHOWN.lock() {
        *g = on;
    }
    // no secret in the log: only that the rows were shown or hidden
    println!("[ui] web interface: Wi-Fi password {}", if on { "shown" } else { "hidden" });
}

/// The page was left: the passphrase is hidden again (shown only on request).
pub fn forget_wifi() {
    if let Ok(mut g) = WIFI_SHOWN.lock() {
        *g = false;
    }
}

/// The access point's network name and passphrase (`wpa_passphrase=`), from
/// the configuration hostapd runs with; `None` where there is none.
pub fn wifi_credentials() -> Option<(String, String)> {
    let conf = crate::settings::sysinfo::hostapd_conf_text(&crate::settings::sysinfo::root())?;
    parse_wifi(&conf)
}

/// `ssid=` and `wpa_passphrase=` of a hostapd configuration (both needed).
pub fn parse_wifi(conf: &str) -> Option<(String, String)> {
    let ssid = crate::settings::sysinfo::parse_ssid(conf)?;
    let pass = conf
        .lines()
        .find_map(|l| l.strip_prefix("wpa_passphrase="))
        .map(|p| p.trim_end_matches('\r').to_string())
        .filter(|p| !p.is_empty())?;
    Some((ssid, pass))
}

fn reveal_button(label: &str, text: &str, show: bool) -> Row {
    Row {
        kind: RowKind::Button,
        label: label.into(),
        button: text.into(),
        outlined: true,
        enabled: true,
        change: Some(Change::Config(json!({ CONFIG_KEY: { REVEAL_KEY: show } }))),
        ..Row::default()
    }
}

/// The rows of `CustomPage::WifiPassword`: a button, and after a push the
/// same button (now to hide them) with the network name and its passphrase
/// below it.
pub fn wifi_rows() -> Vec<Row> {
    if !wifi_shown() {
        return vec![reveal_button("Show Wi-Fi password", "Show", true)];
    }
    let mut rows = vec![reveal_button("Hide Wi-Fi password", "Hide", false)];
    match wifi_credentials() {
        Some((ssid, pass)) => {
            rows.push(mono("Wi-Fi network".into(), ssid));
            rows.push(mono("Wi-Fi password".into(), pass));
        }
        None => rows.push(info("Wi-Fi password".into(), None, "Not found on this unit".into())),
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wifi_password_is_read_only_with_its_network_name() {
        let conf = "interface=wlan0\nssid=OpenP2000-TEST\nignore_broadcast_ssid=0\nwpa=2\nwpa_passphrase=fake-pass-1234\r\n";
        assert_eq!(
            parse_wifi(conf),
            Some(("OpenP2000-TEST".into(), "fake-pass-1234".into()))
        );
        assert_eq!(parse_wifi("ssid=x\nwpa_psk=00ff\n"), None, "a raw key is not a passphrase");
        assert_eq!(parse_wifi("wpa_passphrase=abc\n"), None, "no network name");
        assert_eq!(parse_wifi("ssid=x\nwpa_passphrase=\n"), None);
    }

    #[test]
    fn the_wifi_rows_show_the_password_only_after_a_push_until_the_page_is_left() {
        forget_wifi();
        let rows = wifi_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].label.as_str(), rows[0].button.as_str()), ("Show Wi-Fi password", "Show"));
        let push = rows[0].change.clone().unwrap();
        let other = Change::Act(livi_core_proto::message::Action::Quit);
        let rest = take(vec![push, other.clone()], || {});
        assert_eq!(rest, vec![other], "only the page's change is taken");
        assert!(wifi_shown());
        let rows = wifi_rows();
        assert_eq!(rows[0].button, "Hide", "the button stays first");
        // (no access point configuration in the test environment, or the test machine's own)
        assert!(rows.len() == 2 || rows.len() == 3, "{rows:?}");
        forget_wifi();
        assert!(!wifi_shown());
        assert_eq!(wifi_rows().len(), 1, "hidden again once the page is left");
        // the Hide button hides
        take(vec![Change::Config(json!({ CONFIG_KEY: { REVEAL_KEY: true } }))], || {});
        let hide = wifi_rows()[0].change.clone().unwrap();
        take(vec![hide], || {});
        assert!(!wifi_shown());
    }

    #[test]
    fn the_file_format_is_what_the_root_reads() {
        // openp2000-services and openp2000-carplay: grep -qx 'enabled=1'
        assert!(parse(&render(true)));
        assert!(!parse(&render(false)));
        assert!(render(true).lines().any(|l| l == "enabled=1"));
        assert!(!parse(""));
        for bad in ["enabled=2\n", "enabled=1 \n", "enabled = 1\n", "#enabled=1\n", "ENABLED=1\n"] {
            assert!(!parse(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_page_has_a_switch_and_two_read_only_rows() {
        let page = page();
        let labels: Vec<_> = page.children().iter().map(|c| c.label.text).collect();
        assert_eq!(
            labels,
            ["Web interface", "Wi-Fi password", "Status", "Address", "Or by number", "Pairing code"]
        );
        assert!(matches!(page.children()[0].kind, Kind::Toggle));
        assert!(matches!(page.children()[1].kind, Kind::Custom(CustomPage::WifiPassword)));
        for row in &page.children()[2..] {
            assert!(matches!(
                &row.kind,
                Kind::Select {
                    options,
                    source: None,
                    ..
                } if options.is_empty()
            ));
        }
        assert!(is_page(&page) && page.children().iter().all(is_page));
    }

    #[test]
    fn the_texts_follow_the_switch_and_the_server() {
        let t = texts(false, Some("123456"), None);
        assert_eq!((t.address.as_str(), t.number.as_str(), t.code.as_str()), ("-", "-", "-"), "never a code while off");
        let t = texts(true, Some("123456"), None);
        assert_eq!(t.address, "http://openp2000.local  (not https)", "the scheme is part of the address");
        assert_eq!(t.number, "http://192.168.43.1");
        assert_eq!(t.code, "123456");
        // a code means it runs, whatever an old error file says
        assert_eq!(texts(true, Some("123456"), Some("old")).status, "On");
    }

    #[test]
    fn the_reason_of_a_failed_start_is_the_scripts_own() {
        // what the unit printed on 2026-12-09 (the initramfs BusyBox has no nice)
        let err = "openp2000-services: web: could not start: exec: line 202: nice: not found (log /run/openp2000-webui.log)\n";
        assert_eq!(stderr_reason(err).as_deref(), Some("exec: line 202: nice: not f..."));
        assert_eq!(stderr_reason("first\nopenp2000-services: must run as root\n\n").as_deref(), Some("must run as root"));
        assert_eq!(stderr_reason(" \n"), None);
        let long = stderr_reason(&"x".repeat(200)).unwrap();
        assert!(long.chars().count() <= REASON_CHARS && long.ends_with("..."), "{long}");
    }

    /// Env, files and a fake control script: one test only (the process environment is shared).
    #[test]
    fn a_switch_is_saved_atomically_and_starts_and_stops_the_server() {
        use crate::i18n::Strings;
        use crate::settings::node::Node;
        use crate::settings::view::Settings;

        let dir = std::env::temp_dir().join(format!("web-setting-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctl = dir.join("openp2000-services");
        std::fs::write(
            &ctl,
            "echo \"$@\" >> \"$0.calls\"\nif [ \"$1\" = start ]; then mkdir -p \"$0.run\"; echo 482913 > \"$0.run/pair-code\"; else rm -rf \"$0.run\"; fi\n",
        )
        .unwrap();
        let bin = dir.join("openp2000-webui");
        let var = dir.join("state/webui.conf");
        unsafe {
            std::env::set_var("OPENP2000_WEBUI_CTL", &ctl);
            std::env::set_var("OPENP2000_WEBUI_BIN", dir.join("missing"));
            std::env::set_var("OPENP2000_WEBUI_FILE", &var);
            std::env::set_var("OPENP2000_WEBUI_PAIR", dir.join("openp2000-services.run/pair-code"));
        }
        assert!(!available(), "no server in the image: no page");
        std::fs::write(&bin, "").unwrap();
        unsafe { std::env::set_var("OPENP2000_WEBUI_BIN", &bin) };
        assert!(available());
        assert!(!load(), "off by default");
        assert_eq!(pairing_code(), None);

        // the page is in System, and the switch writes through `take`
        let s = Settings::new(Node::route(
            "settings",
            Label::plain("Settings"),
            vec![Node::route("system", Label::plain("System"), vec![page()])],
        ));
        let stack = s.find(&["system", ROUTE]).expect("the page is in System");
        let state = json!({"config": {}});
        let toggled = s.toggle(&stack, 0, &state).expect("a switch");
        assert_eq!(
            toggled,
            Change::Config(json!({"webUi": {"enabled": true}})),
            "off now, so the switch turns it on"
        );
        let other = Change::Act(livi_core_proto::message::Action::Quit);
        let rest = take(vec![toggled, other.clone()], || {});
        assert_eq!(rest, vec![other], "only the page's change is taken");
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(status(), Status::Applied);
        assert_eq!(std::fs::read_to_string(&var).unwrap(), render(true));
        assert!(!var.with_extension("conf.tmp").exists());
        assert!(load());
        assert_eq!(pairing_code().as_deref(), Some("482913"));
        let Some(crate::settings::view::Screen::List { rows, .. }) =
            s.screen(&stack, &state, &Strings::default())
        else {
            panic!("a list");
        };
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[1].label, "Show Wi-Fi password", "hidden until pushed");
        assert_eq!(start_error(), None);
        assert_eq!(texts(true, pairing_code().as_deref(), start_error().as_deref()).status, "On");

        // the switch now reads the saved value (on), so the next press turns it off
        let toggled = s.toggle(&stack, 0, &state).unwrap();
        assert_eq!(toggled, Change::Config(json!({"webUi": {"enabled": false}})));
        take(vec![toggled], || {});
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(std::fs::read_to_string(&var).unwrap(), render(false));
        assert_eq!(pairing_code(), None, "the code goes with the server");
        let calls = std::fs::read_to_string(dir.join("openp2000-services.calls")).unwrap();
        assert_eq!(calls.lines().collect::<Vec<_>>(), ["start web", "stop web"]);

        // a failing script is reported with its exit status; the choice stays saved
        std::fs::write(&ctl, "exit 3\n").unwrap();
        take(vec![Change::Config(json!({"webUi": {"enabled": true}}))], || {});
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(status(), Status::Failed("openp2000-services exit 3".into()));
        assert!(load());
        assert_eq!(
            texts(true, pairing_code().as_deref(), start_error().as_deref()).status,
            "Failed: openp2000-services exit 3"
        );
        assert_eq!(title_note().as_deref(), Some("could not start"));

        // the script's own reason wins (stderr), and the file it leaves is shown without a change
        // made here too: a failed start at boot
        std::fs::write(
            &ctl,
            "mkdir -p \"$0.run\"; echo 'nice: not found' > \"$0.run/error\"\necho \"openp2000-services: web: could not start: nice: not found (log /x)\" >&2; exit 1\n",
        )
        .unwrap();
        take(vec![Change::Config(json!({"webUi": {"enabled": true}}))], || {});
        assert!(wait_idle(Duration::from_secs(10)));
        assert_eq!(status(), Status::Failed("nice: not found".into()));
        set_status(Status::Idle);
        assert_eq!(start_error().as_deref(), Some("nice: not found"));
        let t = texts(true, pairing_code().as_deref(), start_error().as_deref());
        assert_eq!((t.status.as_str(), t.code.as_str()), ("Failed: nice: not found", "-"));

        // anything but a boolean is ignored, nothing written
        let before = std::fs::read(&var).unwrap();
        take(vec![Change::Config(json!({"webUi": {"enabled": "yes"}}))], || {});
        assert_eq!(std::fs::read(&var).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
