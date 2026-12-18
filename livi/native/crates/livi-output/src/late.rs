// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: an audio output that is built and started on a thread of its own.
//!
//! The media host answers core's commands on its main loop, which also reads the phone's video.
//! Building and starting the first media audio output of a run there took 5.4 s on the car
//! (2026-12-18): core waits 4 s for the stream's ports, the phone's SETUP waits with it, and the
//! screen got no new picture meanwhile. [`Late::spawn`] starts the build; the stream's sockets
//! are bound meanwhile, then [`Late::settle`] waits a short time for the output; if it is not
//! ready by then, the ports are answered and the output takes over when it is ready. What
//! arrives before that is held, up to [`BACKLOG_MAX`] packets, the oldest dropped first, and is
//! played first; settings made in between are applied when it is ready.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::Speaker;
use livi_output_proto::eq::Profile;

/// Packets (or sample blocks) held while the output starts: about 1.5 s of AAC or 1.3 s of
/// 20 ms Opus.
pub const BACKLOG_MAX: usize = 64;

/// How long the command loop waits for an output before it answers without it,
/// `LIVI_AUDIO_START_WAIT_MS` (a ready output took 43 ms on the car).
pub const START_WAIT: Duration = Duration::from_millis(250);

pub fn start_wait(wanted: Option<&str>) -> Duration {
    wanted
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(START_WAIT, Duration::from_millis)
}

/// OpenP2000: how long the low-latency and microphone prewarms wait after the first media
/// output of a run, `LIVI_AUDIO_PREWARM_DELAY_MS` (unset or not a number: none, as before).
pub fn prewarm_delay(wanted: Option<&str>) -> Duration {
    wanted
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(Duration::ZERO, Duration::from_millis)
}

enum Held {
    Rtp(Vec<u8>),
    Samples(Vec<u8>),
}

#[derive(Default)]
struct Pending {
    backlog: VecDeque<Held>,
    dropped: u64,
    volume: Option<(f64, u64)>,
    eq: Option<Option<Profile>>,
    visualizer: Option<bool>,
    answered_at: Option<Instant>,
    failed: bool,
    gone: bool,
}

impl Pending {
    fn keep(&mut self, held: Held) {
        self.backlog.push_back(held);
        while self.backlog.len() > BACKLOG_MAX {
            self.backlog.pop_front();
            self.dropped += 1;
        }
    }
}

struct Shared<S> {
    ready: OnceLock<S>,
    pending: Mutex<Pending>,
    label: String,
}

impl<S: Speaker> Shared<S> {
    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The output is built (or failed): play what was held, apply what was set, hand over.
    fn finish(&self, speaker: Option<S>) {
        let mut p = self.pending();
        let Some(speaker) = speaker else {
            p.failed = true;
            p.backlog.clear();
            if p.answered_at.is_some() {
                eprintln!(
                    "[cp_audio:{}] output FAILED after the ports were answered; the stream is not played",
                    self.label
                );
            }
            return;
        };
        if p.gone {
            drop(p);
            drop(speaker);
            return;
        }
        if let Some((level, ms)) = p.volume.take() {
            speaker.set_volume(level, ms);
        }
        if let Some(profile) = p.eq.take() {
            speaker.set_eq(profile.as_ref());
        }
        if let Some(on) = p.visualizer.take() {
            speaker.set_visualizer_enabled(on);
        }
        let held = p.backlog.len();
        for h in p.backlog.drain(..) {
            match h {
                Held::Rtp(rtp) => speaker.push_rtp(&rtp),
                Held::Samples(s) => speaker.push_samples(&s),
            }
        }
        if let Some(at) = p.answered_at {
            eprintln!(
                "[cp_audio:{}] output ready {} ms after the ports were answered: {held} held packets played, {} dropped (uptime {})",
                self.label,
                at.elapsed().as_millis(),
                p.dropped,
                crate::startlog::uptime()
            );
        }
        // Set while the lock is held: a push waiting for it then finds the output.
        let _ = self.ready.set(speaker);
    }

    /// `f` on the output when it is ready, else `hold` on what waits for it (not after a failure).
    fn with(&self, f: impl FnOnce(&S), hold: impl FnOnce(&mut Pending)) {
        if let Some(s) = self.ready.get() {
            return f(s);
        }
        let mut p = self.pending();
        if let Some(s) = self.ready.get() {
            drop(p);
            return f(s);
        }
        if !p.failed {
            hold(&mut p);
        }
    }
}

pub struct Late<S: Speaker> {
    shared: Arc<Shared<S>>,
    // OpenP2000: the build's outcome, taken by `settle`.
    built: Mutex<Option<mpsc::Receiver<bool>>>,
}

impl<S: Speaker> Late<S> {
    /// Runs `make` on a thread of its own and waits up to `wait` for it. `None` when `make` gave
    /// no output within `wait` (as when it was built here); an output still starting after
    /// `wait` is returned as one that takes over when ready. Without a thread, `make` runs here.
    pub fn build(
        label: &str,
        wait: Duration,
        make: impl FnOnce() -> Option<S> + Send + 'static,
    ) -> Option<Self> {
        let late = Self::spawn(label, make)?;
        late.settle(wait).then_some(late)
    }

    /// OpenP2000: starts `make` on a thread of its own and returns at once, so the caller can
    /// bind the stream's sockets while the output is built; [`Late::settle`] then waits for it.
    /// Without a thread, `make` runs here (`None` when it gave no output).
    pub fn spawn(label: &str, make: impl FnOnce() -> Option<S> + Send + 'static) -> Option<Self> {
        let shared = Arc::new(Shared {
            ready: OnceLock::new(),
            pending: Mutex::new(Pending::default()),
            label: label.to_owned(),
        });
        let (tx, rx) = mpsc::channel();
        let building = shared.clone();
        let make = Arc::new(Mutex::new(Some(make)));
        let make_there = make.clone();
        let spawned = std::thread::Builder::new()
            .name("audio-start".into())
            .spawn(move || {
                let make = make_there.lock().ok().and_then(|mut m| m.take());
                let speaker = make.and_then(|make| make());
                let built = speaker.is_some();
                building.finish(speaker);
                let _ = tx.send(built);
            });
        if spawned.is_err() {
            let make = make.lock().ok().and_then(|mut m| m.take())?;
            shared.finish(Some(make()?));
            return Some(Self {
                shared,
                built: Mutex::new(None),
            });
        }
        Some(Self {
            shared,
            built: Mutex::new(Some(rx)),
        })
    }

    /// Waits up to `wait` for the output started by [`Late::spawn`]. False when it failed
    /// within `wait`; true when it is ready, or still starting after `wait` (it is then
    /// answered without it and takes over when ready).
    pub fn settle(&self, wait: Duration) -> bool {
        let Some(rx) = self.built.lock().ok().and_then(|mut b| b.take()) else {
            return self.is_ready() || !self.shared.pending().failed;
        };
        match rx.recv_timeout(wait) {
            Ok(true) => true,
            Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => false,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut p = self.shared.pending();
                if self.shared.ready.get().is_some() {
                    return true;
                }
                if p.failed {
                    return false;
                }
                p.answered_at = Some(Instant::now());
                drop(p);
                eprintln!(
                    "[cp_audio:{}] output not ready after {} ms, answered without it; it takes over when started (uptime {})",
                    self.shared.label,
                    wait.as_millis(),
                    crate::startlog::uptime()
                );
                true
            }
        }
    }

    pub fn is_ready(&self) -> bool {
        self.shared.ready.get().is_some()
    }
}

impl<S: Speaker> Drop for Late<S> {
    fn drop(&mut self) {
        self.shared.pending().gone = true;
    }
}

impl<S: Speaker> Speaker for Late<S> {
    fn settle(&self, wait: Duration) -> bool {
        Late::settle(self, wait)
    }

    fn push_rtp(&self, rtp: &[u8]) {
        self.shared
            .with(|s| s.push_rtp(rtp), |p| p.keep(Held::Rtp(rtp.to_vec())));
    }

    fn push_samples(&self, samples: &[u8]) {
        self.shared.with(
            |s| s.push_samples(samples),
            |p| p.keep(Held::Samples(samples.to_vec())),
        );
    }

    fn set_volume(&self, level: f64, ms: u64) {
        self.shared.with(
            |s| s.set_volume(level, ms),
            |p| p.volume = Some((level, ms)),
        );
    }

    fn set_eq(&self, profile: Option<&Profile>) {
        self.shared
            .with(|s| s.set_eq(profile), |p| p.eq = Some(profile.cloned()));
    }

    fn set_visualizer_enabled(&self, on: bool) {
        self.shared.with(
            |s| s.set_visualizer_enabled(on),
            |p| p.visualizer = Some(on),
        );
    }

    fn take_visualizer(&self) -> Option<(Vec<u8>, u32)> {
        self.shared.ready.get()?.take_visualizer()
    }

    fn output_delay_ms(&self) -> Option<u32> {
        self.shared.ready.get()?.output_delay_ms()
    }

    fn ahead_ms(&self) -> Option<u32> {
        self.shared.ready.get()?.ahead_ms()
    }

    fn target_ms(&self) -> Option<u32> {
        self.shared.ready.get()?.target_ms()
    }

    fn decoded(&self) -> Option<(u32, u8)> {
        self.shared.ready.get()?.decoded()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender};

    #[derive(Debug, Clone, PartialEq)]
    enum Call {
        Rtp(Vec<u8>),
        Samples(Vec<u8>),
        Volume(f64, u64),
        Eq(bool),
        Visualizer(bool),
    }

    #[derive(Clone, Default)]
    struct Rec {
        calls: Arc<Mutex<Vec<Call>>>,
        dropped: Arc<Mutex<bool>>,
    }

    impl Rec {
        fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }
        fn note(&self, c: Call) {
            self.calls.lock().unwrap().push(c);
        }
    }

    struct FakeOut(Rec);

    impl Drop for FakeOut {
        fn drop(&mut self) {
            *self.0.dropped.lock().unwrap() = true;
        }
    }

    impl Speaker for FakeOut {
        fn push_rtp(&self, rtp: &[u8]) {
            self.0.note(Call::Rtp(rtp.to_vec()));
        }
        fn push_samples(&self, samples: &[u8]) {
            self.0.note(Call::Samples(samples.to_vec()));
        }
        fn set_volume(&self, level: f64, ms: u64) {
            self.0.note(Call::Volume(level, ms));
        }
        fn set_eq(&self, profile: Option<&Profile>) {
            self.0.note(Call::Eq(profile.is_some()));
        }
        fn set_visualizer_enabled(&self, on: bool) {
            self.0.note(Call::Visualizer(on));
        }
        fn take_visualizer(&self) -> Option<(Vec<u8>, u32)> {
            None
        }
        fn output_delay_ms(&self) -> Option<u32> {
            Some(7)
        }
        fn ahead_ms(&self) -> Option<u32> {
            None
        }
        fn target_ms(&self) -> Option<u32> {
            None
        }
        fn decoded(&self) -> Option<(u32, u8)> {
            None
        }
    }

    /// A build that waits for `go` before it gives its output (or none).
    fn gated(
        rec: &Rec,
        give: bool,
    ) -> (Sender<()>, impl FnOnce() -> Option<FakeOut> + Send + use<>) {
        let (go, wait): (Sender<()>, Receiver<()>) = mpsc::channel();
        let rec = rec.clone();
        (go, move || {
            // Bounded, so a build that waited for it here fails the test instead of hanging.
            let _ = wait.recv_timeout(Duration::from_secs(3));
            give.then(|| FakeOut(rec))
        })
    }

    fn until(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !what() {
            assert!(Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn an_output_ready_in_time_is_used_directly() {
        let rec = Rec::default();
        let r = rec.clone();
        let late = Late::build("t", Duration::from_secs(5), move || Some(FakeOut(r))).unwrap();
        assert!(late.is_ready());
        late.push_rtp(&[1]);
        assert_eq!(rec.calls(), vec![Call::Rtp(vec![1])]);
        assert_eq!(late.output_delay_ms(), Some(7));
    }

    #[test]
    fn a_slow_output_does_not_hold_the_answer() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let started = Instant::now();
        let late = Late::build("t", Duration::from_millis(20), make).unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(!late.is_ready());
        assert_eq!(late.output_delay_ms(), None);
        drop(go);
        until(|| late.is_ready());
    }

    #[test]
    fn what_comes_before_the_output_is_played_first_in_order_with_its_settings() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let late = Late::build("t", Duration::from_millis(1), make).unwrap();
        late.push_rtp(&[1]);
        late.set_volume(0.5, 0);
        late.push_samples(&[2]);
        late.set_volume(0.25, 30);
        late.set_eq(None);
        late.set_visualizer_enabled(true);
        late.push_rtp(&[3]);
        go.send(()).unwrap();
        until(|| late.is_ready());
        late.push_rtp(&[4]);
        assert_eq!(
            rec.calls(),
            vec![
                Call::Volume(0.25, 30),
                Call::Eq(false),
                Call::Visualizer(true),
                Call::Rtp(vec![1]),
                Call::Samples(vec![2]),
                Call::Rtp(vec![3]),
                Call::Rtp(vec![4]),
            ]
        );
    }

    #[test]
    fn the_backlog_keeps_the_newest_packets() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let late = Late::build("t", Duration::from_millis(1), make).unwrap();
        let total = BACKLOG_MAX + 10;
        for n in 0..total {
            late.push_rtp(&[n as u8]);
        }
        go.send(()).unwrap();
        until(|| late.is_ready());
        let calls = rec.calls();
        assert_eq!(calls.len(), BACKLOG_MAX);
        assert_eq!(calls[0], Call::Rtp(vec![10]));
        assert_eq!(calls[BACKLOG_MAX - 1], Call::Rtp(vec![(total - 1) as u8]));
    }

    #[test]
    fn a_failed_output_in_time_is_none_as_before() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, false);
        go.send(()).unwrap();
        assert!(Late::build("t", Duration::from_secs(5), make).is_none());
    }

    #[test]
    fn a_late_failure_drops_what_was_held_and_what_follows() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, false);
        let late = Late::build("t", Duration::from_millis(1), make).unwrap();
        late.push_rtp(&[1]);
        let shared = late.shared.clone();
        go.send(()).unwrap();
        until(|| shared.pending().failed);
        late.push_rtp(&[2]);
        assert!(shared.pending().backlog.is_empty());
        assert!(!late.is_ready());
        assert!(rec.calls().is_empty());
    }

    #[test]
    fn an_output_ready_after_its_stream_closed_is_stopped() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let late = Late::build("t", Duration::from_millis(1), make).unwrap();
        late.push_rtp(&[1]);
        drop(late);
        go.send(()).unwrap();
        until(|| *rec.dropped.lock().unwrap());
        assert!(rec.calls().is_empty());
    }

    #[test]
    fn pushes_racing_the_handover_keep_their_order() {
        for _ in 0..50 {
            let rec = Rec::default();
            let (go, make) = gated(&rec, true);
            let late = Late::build("t", Duration::from_millis(1), make).unwrap();
            go.send(()).unwrap();
            for n in 0..40u8 {
                late.push_rtp(&[n]);
            }
            until(|| late.is_ready());
            let got: Vec<Call> = rec.calls();
            let want: Vec<Call> = (0..40u8).map(|n| Call::Rtp(vec![n])).collect();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn spawn_returns_while_the_output_is_still_built() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let started = Instant::now();
        let late = Late::spawn("t", make).unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(!late.is_ready());
        assert!(late.shared.pending().answered_at.is_none());
        late.push_rtp(&[1]);
        go.send(()).unwrap();
        assert!(late.settle(Duration::from_secs(5)));
        until(|| late.is_ready());
        assert_eq!(rec.calls(), vec![Call::Rtp(vec![1])]);
    }

    #[test]
    fn settle_answers_without_a_slow_output_and_reports_a_quick_failure() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let late = Late::spawn("t", make).unwrap();
        assert!(late.settle(Duration::from_millis(1)));
        assert!(late.shared.pending().answered_at.is_some());
        // asked again, it does not wait a second time
        assert!(late.settle(Duration::from_secs(5)));
        drop(go);
        until(|| late.is_ready());

        let (go, make) = gated(&rec, false);
        let late = Late::spawn("t", make).unwrap();
        go.send(()).unwrap();
        assert!(!late.settle(Duration::from_secs(5)));
        assert!(!late.settle(Duration::ZERO));
    }

    #[test]
    fn the_wait_is_configurable() {
        assert_eq!(start_wait(None), START_WAIT);
        assert_eq!(start_wait(Some(" 0 ")), Duration::ZERO);
        assert_eq!(start_wait(Some("4000")), Duration::from_secs(4));
        assert_eq!(start_wait(Some("x")), START_WAIT);
    }

    #[test]
    fn the_prewarm_delay_is_off_unless_asked_for() {
        assert_eq!(prewarm_delay(None), Duration::ZERO);
        assert_eq!(prewarm_delay(Some("")), Duration::ZERO);
        assert_eq!(prewarm_delay(Some("soon")), Duration::ZERO);
        assert_eq!(prewarm_delay(Some(" 8000 ")), Duration::from_secs(8));
    }
}
