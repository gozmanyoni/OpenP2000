// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The car's headlights as core's `nightMode`, for the framebuffer UI as a
//! core client (`--core`).
//!
//! The MCU listener writes `{"signal":"headlight","on":bool}` lines to the
//! FIFO the keys come from. `openp2000-keys --headlight-night` turned them into
//! core's `nightMode`; that bridge does not run beside this UI (a FIFO has
//! one reader), so the UI does it, with the same request
//! (`openp2000-keys/src/night.rs`). The request is made on a thread of its
//! own: the UI never waits for core's telemetry port.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use serde_json::Value;

const RETRY: Duration = Duration::from_secs(2);
const TRIES: u32 = 5;

/// The headlight state in a listener line, if it is that signal.
pub fn headlight(line: &Value) -> Option<bool> {
    (line["signal"] == "headlight")
        .then(|| line["on"].as_bool())
        .flatten()
}

/// What the lights were last heard to be, and the way to tell core.
#[derive(Debug, Default)]
pub struct Night {
    /// `None`: switched off (`--no-headlight-night`).
    tx: Option<Sender<bool>>,
    heard: Option<bool>,
}

impl Night {
    /// Starts the thread that talks to core's telemetry port at `addr`.
    pub fn start(addr: String) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("night".into())
            .spawn(move || {
                let push = |night| super::night_wire::push_night(&addr, night);
                tell(&rx, push, RETRY, |text| eprintln!("openp2000-ui: {text}"))
            })?;
        Ok(Self::to(tx))
    }

    fn to(tx: Sender<bool>) -> Self {
        Self {
            tx: Some(tx),
            heard: None,
        }
    }

    /// The listener said the lights are on or off. It repeats the state;
    /// only a change is passed on.
    pub fn heard(&mut self, on: bool) {
        if self.heard.replace(on) != Some(on) {
            self.send(on);
        }
    }

    /// Core is there again and starts without a night mode: say it again.
    pub fn core_is_back(&mut self) {
        if let Some(on) = self.heard {
            self.send(on);
        }
    }

    fn send(&self, on: bool) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(on);
        }
    }
}

/// Passes each value from `rx` to `push`, the newest one only, trying again
/// while core does not take it (it may still be starting).
fn tell(
    rx: &Receiver<bool>,
    mut push: impl FnMut(bool) -> std::io::Result<()>,
    retry: Duration,
    mut log: impl FnMut(String),
) {
    while let Ok(mut night) = rx.recv() {
        let mut failed = 0;
        let mut last_error = String::new();
        loop {
            while let Ok(newer) = rx.try_recv() {
                night = newer;
            }
            match push(night) {
                Ok(()) => {
                    let lights = if night { "on" } else { "off" };
                    log(format!("headlights {lights}: nightMode {night}"));
                    break;
                }
                Err(e) => {
                    failed += 1;
                    let text = e.to_string();
                    if text != last_error {
                        log(format!("nightMode not sent: {text}"));
                        last_error = text;
                    }
                    if failed >= TRIES {
                        break;
                    }
                    match rx.recv_timeout(retry) {
                        Ok(newer) => night = newer,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_headlight_signal_is_told_apart_from_keys_and_other_signals() {
        assert_eq!(
            headlight(&json!({"signal": "headlight", "on": true})),
            Some(true)
        );
        assert_eq!(
            headlight(&json!({"signal": "headlight", "on": false})),
            Some(false)
        );
        assert_eq!(headlight(&json!({"signal": "reverse", "on": true})), None);
        assert_eq!(headlight(&json!({"signal": "headlight"})), None);
        assert_eq!(headlight(&json!({"key": "Left", "pressed": true})), None);
    }

    #[test]
    fn only_changes_are_passed_on_and_again_when_core_is_back() {
        let (tx, rx) = mpsc::channel();
        let mut night = Night::to(tx);
        // Nothing heard yet: nothing to repeat to a core that connects.
        night.core_is_back();
        assert!(rx.try_recv().is_err());
        night.heard(true);
        night.heard(true);
        night.heard(true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [true]);
        night.core_is_back();
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [true]);
        night.heard(false);
        night.heard(false);
        night.heard(true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [false, true]);

        // Switched off: the signal is heard and goes nowhere.
        let mut off = Night::default();
        off.heard(true);
        off.core_is_back();
    }

    #[test]
    fn core_is_told_the_newest_state_and_asked_again_until_it_takes_it() {
        let (tx, rx) = mpsc::channel();
        // Three changes before core is asked: only the last one counts.
        for on in [true, true, false] {
            tx.send(on).unwrap();
        }
        drop(tx);
        let mut asked = Vec::new();
        let mut log = Vec::new();
        let push = |night| {
            asked.push(night);
            // Core's port is not up for the first two requests.
            if asked.len() < 3 {
                Err(std::io::Error::other("refused"))
            } else {
                Ok(())
            }
        };
        tell(&rx, push, Duration::from_millis(1), |text| log.push(text));
        // The sender is gone: the wait for a retry ends the loop at once, so
        // one failed request is all there is.
        assert_eq!(asked, [false]);
        assert_eq!(log, ["nightMode not sent: refused"]);

        // With the sender alive it tries again until core answers.
        let (tx, rx) = mpsc::channel();
        tx.send(true).unwrap();
        let mut asked = Vec::new();
        let mut log = Vec::new();
        let mut tx = Some(tx);
        let push = |night| {
            asked.push(night);
            if asked.len() < 3 {
                Err(std::io::Error::other("refused"))
            } else {
                // Answered: let the loop end after this value.
                tx.take();
                Ok(())
            }
        };
        tell(&rx, push, Duration::from_millis(1), |text| log.push(text));
        assert_eq!(asked, [true, true, true]);
        assert_eq!(
            log,
            [
                "nightMode not sent: refused",
                "headlights on: nightMode true"
            ]
        );
    }

    #[test]
    fn a_core_that_never_takes_it_is_given_up_on() {
        let (tx, rx) = mpsc::channel();
        tx.send(false).unwrap();
        let mut asked = 0;
        let mut tx = Some(tx);
        let push = |_| {
            asked += 1;
            if asked == TRIES {
                tx.take();
            }
            Err(std::io::Error::other("no port"))
        };
        tell(&rx, push, Duration::from_millis(1), |_| {});
        assert_eq!(asked, TRIES);
    }
}
