// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! `openp2000-keys`: forwards the iDrive controller's key events to `livi-core`.
//!
//! The MCU listener writes `{"key":"Name","pressed":bool}` lines to a FIFO
//! (default `/run/p2000-keys`). This process reads them and sends
//! `ToCore::Input { Input::Key { code, down } }` over core's socket, the same
//! message the LIVI UI sends for a keyboard key, so a headless core
//! (`LIVI_NO_UI=1`) can be driven from the car's controls. See `keys.rs`.

mod keys;
mod night;

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use livi_core_client::{Client, Event};
use livi_core_proto::input::Input;
use livi_core_proto::message::Action;
use serde_json::{Value, json};

use keys::{Bindings, Held, parse_line, parse_name};
use night::night_action;

const DEFAULT_FIFO: &str = "/run/p2000-keys";
const RECONNECT: Duration = Duration::from_secs(1);
/// Most key log lines per second; the rest are counted.
const LOG_PER_SECOND: u32 = 20;
const MAX_LINE: usize = 4096;
const BOUND_ROTATION: [(&str, &str); 2] =
    [("knobLeft", "BracketLeft"), ("knobRight", "BracketRight")];

#[derive(Debug, Clone)]
pub struct Options {
    pub fifo: PathBuf,
    pub socket: PathBuf,
    pub bind_rotation: bool,
    /// Pass the listener's headlight signal to core as `nightMode`.
    pub headlight_night: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Exit {
    /// Core speaks another protocol version.
    Protocol(String),
    /// The key FIFO could not be opened or read.
    Fifo(String),
}

enum Msg {
    Line(String),
    FifoFailed(String),
    Welcome {
        generation: u64,
        version: String,
        config: Value,
    },
    ConfigChanged {
        generation: u64,
        config: Value,
    },
    Gone {
        generation: u64,
        reason: String,
    },
}

/// Allows `LOG_PER_SECOND` lines a second and reports how many it swallowed.
struct Limiter {
    window: Instant,
    used: u32,
    suppressed: u32,
}

impl Limiter {
    fn new() -> Self {
        Limiter {
            window: Instant::now(),
            used: 0,
            suppressed: 0,
        }
    }

    fn allow(&mut self) -> Option<u32> {
        if self.window.elapsed() >= Duration::from_secs(1) {
            self.window = Instant::now();
            self.used = 0;
        }
        if self.used >= LOG_PER_SECOND {
            self.suppressed += 1;
            return None;
        }
        self.used += 1;
        Some(std::mem::take(&mut self.suppressed))
    }
}

fn log(limiter: &mut Limiter, text: String) {
    if let Some(skipped) = limiter.allow() {
        if skipped > 0 {
            eprintln!("openp2000-keys: ({skipped} log lines suppressed)");
        }
        eprintln!("openp2000-keys: {text}");
    }
}

fn read_fifo(path: PathBuf, tx: Sender<Msg>) {
    // Read-write: this process is then also a writer, so the FIFO never
    // reports end of file when the listener restarts (the simulator does the
    // same).
    let file = match OpenOptions::new().read(true).write(true).open(&path) {
        Ok(f) => f,
        Err(e) => {
            let _ = tx.send(Msg::FifoFailed(format!(
                "cannot open {}: {e}",
                path.display()
            )));
            return;
        }
    };
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => {
                let _ = tx.send(Msg::FifoFailed("key FIFO reported end of file".into()));
                return;
            }
            Ok(_) if buf.len() > MAX_LINE => {}
            Ok(_) => {
                if tx
                    .send(Msg::Line(String::from_utf8_lossy(&buf).into_owned()))
                    .is_err()
                {
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                let _ = tx.send(Msg::FifoFailed(format!("read {}: {e}", path.display())));
                return;
            }
        }
    }
}

fn connect(o: &Options, generation: u64, tx: &Sender<Msg>) -> std::io::Result<Client> {
    let stream = UnixStream::connect(&o.socket)?;
    let tx = tx.clone();
    Client::start(stream, "openp2000-keys", move |event, state| {
        let _ = tx.send(match event {
            Event::Welcome { version } => Msg::Welcome {
                generation,
                version,
                config: state.lock().unwrap_or_else(|e| e.into_inner()).json["config"].clone(),
            },
            Event::Changed(parts) if parts.contains("config") => Msg::ConfigChanged {
                generation,
                config: state.lock().unwrap_or_else(|e| e.into_inner()).json["config"].clone(),
            },
            Event::Gone(reason) => Msg::Gone { generation, reason },
            _ => return,
        });
    })
}

/// Run until `stop` is set (tests) or a fatal condition ends it.
pub fn run(o: &Options, stop: &AtomicBool) -> Result<(), Exit> {
    let (tx, rx) = mpsc::channel();
    {
        let (path, tx) = (o.fifo.clone(), tx.clone());
        std::thread::Builder::new()
            .name("key-fifo".into())
            .spawn(move || read_fifo(path, tx))
            .map_err(|e| Exit::Fifo(e.to_string()))?;
    }
    let mut limiter = Limiter::new();
    let mut unknown_logged = std::collections::HashSet::new();
    let mut generation = 0u64;
    let mut client: Option<Client> = None;
    let mut ready = false;
    let mut bindings = Bindings::default();
    let mut held = Held::default();
    let mut next_try = Instant::now();
    let mut last_connect_error = String::new();
    let mut dropped = 0u32;
    // The headlight state core was last told as nightMode.
    let mut night: Option<bool> = None;

    while !stop.load(Ordering::Relaxed) {
        if client.is_none() && Instant::now() >= next_try {
            generation += 1;
            match connect(o, generation, &tx) {
                Ok(c) => client = Some(c),
                Err(e) => {
                    // Log a failure once per distinct reason, not every second.
                    let text = format!("cannot reach core at {}: {e}", o.socket.display());
                    if text != last_connect_error {
                        log(&mut limiter, format!("{text}; retrying"));
                        last_connect_error = text;
                    }
                    next_try = Instant::now() + RECONNECT;
                }
            }
        }
        let msg = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Exit::Fifo("internal channel closed".into()));
            }
        };
        match msg {
            Msg::FifoFailed(e) => return Err(Exit::Fifo(e)),
            Msg::Welcome {
                generation: g,
                version,
                config,
            } if g == generation => {
                bindings = Bindings::from_config(&config);
                ready = true;
                last_connect_error.clear();
                log(&mut limiter, format!("connected to core {version}"));
                if bindings.knob_unbound() {
                    if o.bind_rotation {
                        let bindings: serde_json::Map<String, Value> = BOUND_ROTATION
                            .iter()
                            .map(|(k, v)| (k.to_string(), json!(v)))
                            .collect();
                        if let Some(c) = &client {
                            c.act(Action::SetConfig {
                                patch: json!({ "bindings": bindings }),
                            });
                        }
                        log(
                            &mut limiter,
                            "knobLeft/knobRight unbound: binding them (--bind-rotation)".into(),
                        );
                    } else {
                        log(
                            &mut limiter,
                            "knobLeft/knobRight unbound in core: rotation is sent as left/right"
                                .into(),
                        );
                    }
                }
            }
            Msg::ConfigChanged {
                generation: g,
                config,
            } if g == generation => {
                bindings = Bindings::from_config(&config);
            }
            Msg::Gone {
                generation: g,
                reason,
            } if g == generation => {
                if !ready && reason.contains("protocol") {
                    return Err(Exit::Protocol(reason));
                }
                log(
                    &mut limiter,
                    format!("core connection lost ({reason}); reconnecting"),
                );
                client = None;
                ready = false;
                night = None;
                held.clear();
                next_try = Instant::now() + RECONNECT;
            }
            Msg::Welcome { .. } | Msg::ConfigChanged { .. } | Msg::Gone { .. } => {}
            Msg::Line(text) => {
                if let Some((signal, on)) = keys::parse_signal(&text) {
                    // The listener repeats the state; act on changes, and
                    // again after core came back (it starts without one).
                    if signal == "headlight" && o.headlight_night && night != Some(on) {
                        // Without core it is said when the listener repeats it.
                        if ready && let Some(c) = &client {
                            c.act(night_action(on));
                            night = Some(on);
                            log(
                                &mut limiter,
                                format!("headlights {}: nightMode {on}", if on { "on" } else { "off" }),
                            );
                        }
                    }
                    continue;
                }
                let line = match parse_line(&text) {
                    Ok(Some(l)) => l,
                    Ok(None) => continue,
                    Err(e) => {
                        log(&mut limiter, format!("ignored line {:?}: {e}", text.trim()));
                        continue;
                    }
                };
                let Some(name) = parse_name(&line.name) else {
                    if unknown_logged.insert(line.name.clone()) {
                        log(
                            &mut limiter,
                            format!(
                                "key name {:?} is not one this bridge knows; ignored",
                                line.name
                            ),
                        );
                    }
                    continue;
                };
                let Some(c) = client.as_ref().filter(|_| ready) else {
                    // Do not queue keys for a core that comes back later.
                    dropped += 1;
                    if dropped == 1 || dropped % 50 == 0 {
                        log(
                            &mut limiter,
                            format!("core not connected: {dropped} key events dropped so far"),
                        );
                    }
                    continue;
                };
                let sent = if line.pressed {
                    bindings.code(name).map(|code| held.press(name, code))
                } else {
                    held.release(name)
                };
                match sent {
                    Some((code, down)) => {
                        c.input(Input::Key {
                            code: code.clone(),
                            down,
                        });
                        log(
                            &mut limiter,
                            format!(
                                "{} {} -> {code} {}",
                                line.name,
                                if line.pressed { "press" } else { "release" },
                                if down { "down" } else { "up" }
                            ),
                        );
                    }
                    None if line.pressed => log(
                        &mut limiter,
                        format!("{:?} has no binding in core; dropped", line.name),
                    ),
                    None => {}
                }
            }
        }
    }
    Ok(())
}

const USAGE: &str = "usage: openp2000-keys [--fifo PATH] [--socket PATH] [--bind-rotation] [--headlight-night]\n  --headlight-night  tell core nightMode from the listener's headlight signal (lights on = night)\n  --fifo PATH       key FIFO written by p2000-mculisten (default /run/p2000-keys)\n  --socket PATH    core socket (default $LIVI_CORE_SOCKET or $XDG_RUNTIME_DIR/livi/core.sock)\n  --bind-rotation   if core's knobLeft/knobRight are unbound, set them (BracketLeft/BracketRight);\n                    otherwise rotation is sent as the left/right binding";

fn parse_args(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        fifo: DEFAULT_FIFO.into(),
        socket: livi_core_client::socket_path(),
        bind_rotation: false,
        headlight_night: false,
    };
    let mut args = args;
    while let Some(a) = args.next() {
        let mut value = |flag: &str| args.next().ok_or(format!("{flag} needs a value"));
        match a.as_str() {
            "--fifo" => o.fifo = value("--fifo")?.into(),
            "--socket" => o.socket = value("--socket")?.into(),
            "--bind-rotation" => o.bind_rotation = true,
            "--headlight-night" => o.headlight_night = true,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(o)
}

fn main() -> ExitCode {
    let o = match parse_args(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("openp2000-keys: {e}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    eprintln!(
        "openp2000-keys: fifo {} socket {}",
        o.fifo.display(),
        o.socket.display()
    );
    match run(&o, &AtomicBool::new(false)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Exit::Protocol(reason)) => {
            eprintln!(
                "openp2000-keys: protocol mismatch: {reason} (this build speaks {}); rebuild openp2000-keys from the same tree as livi-core",
                livi_core_proto::PROTOCOL
            );
            ExitCode::from(3)
        }
        Err(Exit::Fifo(e)) => {
            eprintln!("openp2000-keys: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};

    use livi_core_proto::frame::{Decoder, encode};
    use livi_core_proto::message::ToCore;

    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("openp2000-keys-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn mkfifo(p: &std::path::Path) {
        let c = CString::new(p.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    /// Fake core: answers hello with a welcome (or a refusal) and records
    /// every ToCore message until the connection ends.
    fn fake_core(sock: PathBuf, welcome: Value, seen: Arc<Mutex<Vec<ToCore>>>) {
        let l = UnixListener::bind(&sock).unwrap();
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let mut s = stream.unwrap();
                let seen = seen.clone();
                let welcome = welcome.clone();
                std::thread::spawn(move || {
                    let mut dec = Decoder::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = match s.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        dec.push(&buf[..n]);
                        while let Some(Ok(m)) = dec.next_message::<ToCore>() {
                            if matches!(m, ToCore::Hello { .. }) {
                                s.write_all(&encode(&welcome).unwrap()).unwrap();
                            }
                            seen.lock().unwrap().push(m);
                        }
                    }
                });
            }
        });
    }

    fn welcome(bindings: Value) -> Value {
        json!({"type":"welcome","protocol":livi_core_proto::PROTOCOL,"version":"test","rev":1,
               "state":{"config":{"bindings":bindings}}})
    }

    fn keys_seen(seen: &Arc<Mutex<Vec<ToCore>>>) -> Vec<(String, bool)> {
        seen.lock()
            .unwrap()
            .iter()
            .filter_map(|m| match m {
                ToCore::Input {
                    input: Input::Key { code, down },
                } => Some((code.clone(), *down)),
                _ => None,
            })
            .collect()
    }

    fn wait_for(seen: &Arc<Mutex<Vec<ToCore>>>, n: usize) {
        for _ in 0..100 {
            if keys_seen(seen).len() >= n {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn start(o: Options) -> (Arc<AtomicBool>, std::thread::JoinHandle<Result<(), Exit>>) {
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        (stop, std::thread::spawn(move || run(&o, &s2)))
    }

    #[test]
    fn forwards_keys_end_to_end() {
        let dir = tmp("e2e");
        let (fifo, sock) = (dir.join("keys"), dir.join("core.sock"));
        mkfifo(&fifo);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let b = json!({"left":"ArrowLeft","right":"ArrowRight","up":"ArrowUp","down":"ArrowDown",
                       "selectDown":"Enter","back":"Backspace","home":"KeyH",
                       "next":"KeyN","prev":"KeyB","voiceAssistant":"KeyV",
                       "knobLeft":"BracketLeft","knobRight":"BracketRight"});
        fake_core(sock.clone(), welcome(b), seen.clone());
        let (stop, h) = start(Options {
            fifo: fifo.clone(),
            socket: sock.clone(),
            bind_rotation: false,
            headlight_night: false,
        });
        std::thread::sleep(Duration::from_millis(500));
        let mut w = OpenOptions::new().write(true).open(&fifo).unwrap();
        for l in [
            r#"{"key":"RotateRight","pressed":true}"#,
            r#"{"key":"RotateRight","pressed":false}"#,
            r#"{"key":"Enter","pressed":true}"#,
            "garbage",
            r#"{"key":"Enter","pressed":false}"#,
            r#"{"key":"Volume","pressed":true}"#,
            r#"{"key":"Back","pressed":false}"#,
            r#"{"key":"Next","pressed":true}"#,
            r#"{"key":"Previous","pressed":true}"#,
            r#"{"key":"Voice","pressed":true}"#,
            r#"{"key":"Voice","pressed":false}"#,
        ] {
            writeln!(w, "{l}").unwrap();
        }
        wait_for(&seen, 8);
        assert_eq!(
            keys_seen(&seen),
            vec![
                ("BracketRight".into(), true),
                ("BracketRight".into(), false),
                ("Enter".into(), true),
                ("Enter".into(), false),
                ("KeyN".into(), true),
                ("KeyB".into(), true),
                ("KeyV".into(), true),
                ("KeyV".into(), false),
            ]
        );
        stop.store(true, Ordering::Relaxed);
        assert_eq!(h.join().unwrap(), Ok(()));
    }

    #[test]
    fn unbound_rotation_falls_back_and_bind_rotation_patches_config() {
        let dir = tmp("rot");
        let (fifo, sock) = (dir.join("keys"), dir.join("core.sock"));
        mkfifo(&fifo);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let b = json!({"left":"ArrowLeft","right":"ArrowRight","up":"ArrowUp","down":"ArrowDown",
                       "selectDown":"Enter","back":"Backspace","home":"KeyH","knobLeft":"","knobRight":""});
        fake_core(sock.clone(), welcome(b), seen.clone());
        let (stop, h) = start(Options {
            fifo: fifo.clone(),
            socket: sock,
            bind_rotation: true,
            headlight_night: false,
        });
        std::thread::sleep(Duration::from_millis(500));
        writeln!(
            OpenOptions::new().write(true).open(&fifo).unwrap(),
            r#"{{"key":"RotateLeft","pressed":true}}"#
        )
        .unwrap();
        wait_for(&seen, 1);
        assert_eq!(keys_seen(&seen), vec![("ArrowLeft".into(), true)]);
        let patched = seen.lock().unwrap().iter().any(|m| {
            matches!(m, ToCore::Action { action: Action::SetConfig { patch }, .. }
                if patch["bindings"]["knobLeft"] == "BracketLeft")
        });
        assert!(patched);
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap().unwrap();
    }

    #[test]
    fn the_headlights_reach_core_as_a_change_of_its_night_modes() {
        let dir = tmp("night");
        let (fifo, sock) = (dir.join("keys"), dir.join("core.sock"));
        mkfifo(&fifo);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let b = json!({"left":"ArrowLeft","right":"ArrowRight","knobLeft":"BracketLeft","knobRight":"BracketRight"});
        fake_core(sock.clone(), welcome(b), seen.clone());
        let (stop, h) = start(Options {
            fifo: fifo.clone(),
            socket: sock,
            bind_rotation: false,
            headlight_night: true,
        });
        std::thread::sleep(Duration::from_millis(500));
        let mut keys = OpenOptions::new().write(true).open(&fifo).unwrap();
        for on in [true, true, false] {
            writeln!(keys, r#"{{"signal":"headlight","on":{on}}}"#).unwrap();
        }
        wait_for(&seen, 2);
        let nights: Vec<Value> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|m| match m {
                ToCore::Action { action: Action::SetConfig { patch }, .. } => {
                    Some(patch["mainMapNightMode"].clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(nights, [json!(true), json!(false)], "changes only");
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap().unwrap();
    }

    #[test]
    fn a_protocol_mismatch_is_fatal_and_a_missing_core_is_not() {
        let dir = tmp("proto");
        let (fifo, sock) = (dir.join("keys"), dir.join("core.sock"));
        mkfifo(&fifo);
        let o = Options {
            fifo,
            socket: sock.clone(),
            bind_rotation: false,
            headlight_night: false,
        };
        // No core yet: keeps retrying until told to stop.
        let (stop, h) = start(o.clone());
        std::thread::sleep(Duration::from_millis(600));
        assert!(!h.is_finished());
        stop.store(true, Ordering::Relaxed);
        assert_eq!(h.join().unwrap(), Ok(()));
        // Core that refuses the protocol.
        let refuse = json!({"type":"refused","reason":"core speaks protocol 99, not 11"});
        fake_core(sock, refuse, Arc::new(Mutex::new(Vec::new())));
        let (_stop, h) = start(o);
        match h.join().unwrap() {
            Err(Exit::Protocol(r)) => assert!(r.contains("protocol 99")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_missing_fifo_is_fatal() {
        let dir = tmp("nofifo");
        let o = Options {
            fifo: dir.join("none"),
            socket: dir.join("s"),
            bind_rotation: false,
            headlight_night: false,
        };
        let (_stop, h) = start(o);
        assert!(matches!(h.join().unwrap(), Err(Exit::Fifo(_))));
    }

    #[test]
    fn limiter_caps_log_lines_per_second() {
        let mut l = Limiter::new();
        let allowed = (0..100).filter(|_| l.allow().is_some()).count();
        assert_eq!(allowed, LOG_PER_SECOND as usize);
    }

    #[test]
    fn arguments() {
        let o = parse_args(
            ["--fifo", "/x", "--socket", "/y", "--bind-rotation"]
                .map(String::from)
                .into_iter(),
        )
        .unwrap();
        assert_eq!(
            (o.fifo, o.socket, o.bind_rotation),
            ("/x".into(), "/y".into(), true)
        );
        assert!(parse_args(["--bogus"].map(String::from).into_iter()).is_err());
        assert!(parse_args(["--fifo"].map(String::from).into_iter()).is_err());
    }
}
