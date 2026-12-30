// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! An optional echo canceller that exists only while a phone call does.
//!
//! Off unless both `LIVI_CALL_MIC_HELPER` (an executable) and
//! `LIVI_CALL_MIC_DEVICE` (the capture device it provides) are set. When the
//! phone sets up a telephony stream the stack runs `<helper> start`; the
//! helper creates the canceller and exits 0 once the device can be opened.
//! The call's uplink then records from that device. When the stream closes
//! the stack runs `<helper> stop`. Every other stream (Siri) keeps the
//! configured input device, and so does a call whose helper failed or took
//! longer than `LIVI_CALL_MIC_WAIT_MS` (default 2000).

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const DEFAULT_WAIT: Duration = Duration::from_millis(2000);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CallMicState {
    /// `<helper> start` has not returned yet; ask again later.
    Starting,
    /// The canceller is up: record the call from this device.
    Ready(String),
    /// No canceller for this call: record from the configured device.
    Unavailable,
}

pub(super) struct CallMic {
    helper: PathBuf,
    device: String,
    wait: Duration,
    starting: Option<(Child, Instant)>,
    ready: bool,
    active: bool,
}

impl CallMic {
    pub(super) fn from_env() -> Option<Self> {
        let helper = std::env::var_os("LIVI_CALL_MIC_HELPER").filter(|v| !v.is_empty())?;
        let device = std::env::var("LIVI_CALL_MIC_DEVICE").ok()?;
        let wait = std::env::var("LIVI_CALL_MIC_WAIT_MS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .map_or(DEFAULT_WAIT, Duration::from_millis);
        Self::new(helper.into(), device.trim(), wait)
    }

    pub(super) fn new(helper: PathBuf, device: &str, wait: Duration) -> Option<Self> {
        (!device.is_empty()).then(|| Self {
            helper,
            device: device.to_owned(),
            wait,
            starting: None,
            ready: false,
            active: false,
        })
    }

    fn run(&self, verb: &str) -> Option<Child> {
        Command::new(&self.helper)
            .arg(verb)
            .stdin(Stdio::null())
            .spawn()
            .inspect_err(|e| eprintln!("[cpStack] call microphone helper {verb}: {e}"))
            .ok()
    }

    /// A telephony stream was set up. Does not wait for the helper.
    pub(super) fn start(&mut self) {
        if self.active {
            return;
        }
        self.active = true;
        self.ready = false;
        self.starting = self.run("start").map(|child| (child, Instant::now()));
    }

    pub(super) fn state(&mut self) -> CallMicState {
        if self.ready {
            return CallMicState::Ready(self.device.clone());
        }
        let Some((child, since)) = self.starting.as_mut() else {
            return CallMicState::Unavailable;
        };
        match child.try_wait() {
            Ok(None) if since.elapsed() < self.wait => return CallMicState::Starting,
            Ok(Some(status)) if status.success() => self.ready = true,
            Ok(Some(status)) => {
                eprintln!("[cpStack] call microphone helper failed ({status}), plain microphone");
            }
            Ok(None) | Err(_) => {
                eprintln!("[cpStack] call microphone helper is not ready, plain microphone");
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        self.starting = None;
        if self.ready {
            CallMicState::Ready(self.device.clone())
        } else {
            CallMicState::Unavailable
        }
    }

    /// The telephony stream closed. The helper's `stop` is not waited for.
    pub(super) fn stop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        self.ready = false;
        if let Some((mut child, _)) = self.starting.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(mut child) = self.run("stop") {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(mic: &mut CallMic) -> CallMicState {
        loop {
            match mic.state() {
                CallMicState::Starting => std::thread::sleep(Duration::from_millis(5)),
                done => return done,
            }
        }
    }

    #[test]
    fn a_helper_that_succeeds_gives_the_call_its_device() {
        let mut mic = CallMic::new("true".into(), "call_mic", DEFAULT_WAIT).unwrap();
        assert_eq!(mic.state(), CallMicState::Unavailable);
        mic.start();
        assert_eq!(settle(&mut mic), CallMicState::Ready("call_mic".into()));
        mic.stop();
        assert_eq!(mic.state(), CallMicState::Unavailable);
    }

    #[test]
    fn a_helper_that_fails_or_is_missing_leaves_the_plain_microphone() {
        let mut failing = CallMic::new("false".into(), "call_mic", DEFAULT_WAIT).unwrap();
        failing.start();
        assert_eq!(settle(&mut failing), CallMicState::Unavailable);
        let mut missing =
            CallMic::new("/nonexistent/helper".into(), "call_mic", DEFAULT_WAIT).unwrap();
        missing.start();
        assert_eq!(missing.state(), CallMicState::Unavailable);
    }

    #[test]
    fn a_slow_helper_is_given_up_on() {
        let mut slow = CallMic::new("yes".into(), "call_mic", Duration::from_millis(20)).unwrap();
        slow.start();
        assert_eq!(slow.state(), CallMicState::Starting);
        assert_eq!(settle(&mut slow), CallMicState::Unavailable);
    }

    #[test]
    fn no_device_means_no_helper() {
        assert!(CallMic::new("true".into(), "", DEFAULT_WAIT).is_none());
    }
}
