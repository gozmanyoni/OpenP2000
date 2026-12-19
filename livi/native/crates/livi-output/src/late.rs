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
//! arrives before that is held, the oldest dropped first ([`Hold`]: [`BACKLOG_MAX`] packets for
//! a low-latency stream, about 4 s for media), and is played first; settings made in between are
//! applied when it is ready.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::Speaker;
use livi_output_proto::eq::Profile;

/// Packets (or sample blocks) held while the output starts: about 1.5 s of AAC or 1.3 s of
/// 20 ms Opus. OpenP2000: low-latency streams (Siri, calls) only; media is held by [`Hold`].
pub const BACKLOG_MAX: usize = 64;

/// OpenP2000: what a media stream holds while its output is built (`LIVI_AUDIO_HOLD_MS`).
/// The first media output of a run took 3.9 s on the car (2026-12-18, run15) and the 64-packet
/// hold dropped 98 packets, about 2.3 s, before it.
pub const HOLD_MEDIA: Duration = Duration::from_millis(4000);

/// OpenP2000: of what was held, only the newest this much is played when the output is ready
/// (`LIVI_AUDIO_HOLD_PLAY_MS`, 0 plays all). The held packets go to the output at once and it
/// plays them in order at the normal rate, so the stream then stays behind the phone by what was
/// played from the hold for as long as it runs (no catch-up in the media pipeline: its sink does
/// not sync and nothing drops). One second keeps a resumed track close to the phone's controls
/// and is less than the 1.5 s the 64-packet hold left behind on the car.
pub const HOLD_PLAY: Duration = Duration::from_millis(1000);

/// OpenP2000: hard bounds of a media hold, whatever the timing: about 1,000 packets (4 s is
/// about 170 AAC packets or 400 10 ms blocks) and 1 MiB (4 s of AAC at 256 kbit/s is about
/// 128 kB; of 48 kHz 16-bit stereo PCM 768 kB).
pub const HOLD_PACKETS_MAX: usize = 1024;
pub const HOLD_BYTES_MAX: usize = 1 << 20;

/// OpenP2000: how an output that is not ready holds its stream. The duration is measured by
/// arrival: the phone sends in real time (run15: 162 AAC packets in 3.66 s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hold {
    /// Packets kept at most, the oldest dropped first.
    pub packets: usize,
    /// Arrival span kept at most (with [`HOLD_BYTES_MAX`]); `None` for the packet count only.
    pub span: Option<Duration>,
    /// When the output is ready, only the newest this much is played; `None` plays all.
    pub play: Option<Duration>,
}

impl Hold {
    /// As before: the newest [`BACKLOG_MAX`] packets, all played.
    pub const LOW_LATENCY: Hold = Hold {
        packets: BACKLOG_MAX,
        span: None,
        play: None,
    };

    /// A media stream's hold: `LIVI_AUDIO_HOLD_MS` (unset: [`HOLD_MEDIA`]; 0: as a low-latency
    /// stream, the earlier 64 packets) and `LIVI_AUDIO_HOLD_PLAY_MS` (unset: [`HOLD_PLAY`]; 0:
    /// all of it).
    pub fn media(hold_ms: Option<&str>, play_ms: Option<&str>) -> Hold {
        let ms = |v: Option<&str>| v.and_then(|v| v.trim().parse::<u64>().ok());
        let span = ms(hold_ms).map_or(HOLD_MEDIA, Duration::from_millis);
        if span.is_zero() {
            return Hold::LOW_LATENCY;
        }
        let play = ms(play_ms).map_or(HOLD_PLAY, Duration::from_millis);
        Hold {
            packets: HOLD_PACKETS_MAX,
            span: Some(span),
            play: (!play.is_zero()).then_some(play),
        }
    }

    /// As [`Hold::media_from_env`], the arrival span kept longer by `extra` (not when the hold
    /// is the low-latency one): the output's build waits for the video start by that much.
    pub fn media_from_env_plus(extra: Duration) -> Hold {
        let mut hold = Self::media_from_env();
        if let Some(span) = &mut hold.span {
            *span += extra;
        }
        hold
    }

    pub fn media_from_env() -> Hold {
        Hold::media(
            std::env::var("LIVI_AUDIO_HOLD_MS").ok().as_deref(),
            std::env::var("LIVI_AUDIO_HOLD_PLAY_MS").ok().as_deref(),
        )
    }
}

/// OpenP2000: whether a media stream (not low-latency) is answered as soon as its sockets are
/// bound, without waiting for its output (`LIVI_AUDIO_ANSWER_FIRST`, unset: yes; 0: it waits up
/// to `LIVI_AUDIO_START_WAIT_MS` as before). The wait ran on the command loop, which also reads
/// the phone's video: on the car (run15) it held the video start back by 250 ms.
pub fn answer_first(wanted: Option<&str>) -> bool {
    wanted.is_none_or(|v| v.trim() != "0")
}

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

impl Held {
    fn len(&self) -> usize {
        match self {
            Held::Rtp(b) | Held::Samples(b) => b.len(),
        }
    }
}

#[derive(Default)]
struct Pending {
    // OpenP2000: with its arrival, for a hold by duration.
    backlog: VecDeque<(Instant, Held)>,
    bytes: usize,
    dropped: u64,
    // OpenP2000: dropped when the output was ready, older than the newest `Hold::play`.
    trimmed: u64,
    volume: Option<(f64, u64)>,
    eq: Option<Option<Profile>>,
    visualizer: Option<bool>,
    answered_at: Option<Instant>,
    failed: bool,
    gone: bool,
}

impl Pending {
    fn keep(&mut self, at: Instant, held: Held, hold: &Hold) {
        self.bytes += held.len();
        self.backlog.push_back((at, held));
        while self.over(hold) {
            self.pop();
            self.dropped += 1;
        }
    }

    fn pop(&mut self) {
        if let Some((_, h)) = self.backlog.pop_front() {
            self.bytes -= h.len();
        }
    }

    /// Arrival span from the oldest held packet to the newest.
    fn span(&self) -> Duration {
        match (self.backlog.front(), self.backlog.back()) {
            (Some((first, _)), Some((last, _))) => last.saturating_duration_since(*first),
            _ => Duration::ZERO,
        }
    }

    fn over(&self, hold: &Hold) -> bool {
        let n = self.backlog.len();
        if n > hold.packets {
            return true;
        }
        n > 1
            && hold
                .span
                .is_some_and(|span| self.bytes > HOLD_BYTES_MAX || self.span() > span)
    }

    /// OpenP2000: keeps the newest `play` of the hold (`Hold::play`), for the output to start.
    fn trim(&mut self, hold: &Hold) {
        let Some(play) = hold.play else { return };
        while self.backlog.len() > 1 && self.span() > play {
            self.pop();
            self.trimmed += 1;
        }
    }
}

struct Shared<S> {
    ready: OnceLock<S>,
    pending: Mutex<Pending>,
    label: String,
    hold: Hold,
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
        p.trim(&self.hold);
        let held = p.backlog.len();
        let played_ms = p.span().as_millis();
        p.bytes = 0;
        for (_, h) in p.backlog.drain(..) {
            match h {
                Held::Rtp(rtp) => speaker.push_rtp(&rtp),
                Held::Samples(s) => speaker.push_samples(&s),
            }
        }
        if let Some(at) = p.answered_at {
            // OpenP2000: with a media hold, what was played and why the rest was dropped.
            let detail = match (self.hold.span, self.hold.play) {
                (Some(span), Some(play)) => format!(
                    " (about {played_ms} ms of the stream; {} over the {} ms hold, {} older than the newest {} ms)",
                    p.dropped,
                    span.as_millis(),
                    p.trimmed,
                    play.as_millis()
                ),
                (Some(span), None) => format!(
                    " (about {played_ms} ms of the stream, all of the hold; {} over the {} ms hold)",
                    p.dropped,
                    span.as_millis()
                ),
                (None, _) => String::new(),
            };
            eprintln!(
                "[cp_audio:{}] output ready {} ms after the ports were answered: {held} held packets played, {} dropped{detail} (uptime {})",
                self.label,
                at.elapsed().as_millis(),
                p.dropped + p.trimmed,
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
        let late = Self::spawn(label, Hold::LOW_LATENCY, make)?;
        late.settle(wait).then_some(late)
    }

    /// OpenP2000: starts `make` on a thread of its own and returns at once, so the caller can
    /// bind the stream's sockets while the output is built; [`Late::settle`] then waits for it.
    /// Without a thread, `make` runs here (`None` when it gave no output). OpenP2000: what
    /// comes meanwhile is held as `hold` says.
    pub fn spawn(
        label: &str,
        hold: Hold,
        make: impl FnOnce() -> Option<S> + Send + 'static,
    ) -> Option<Self> {
        let shared = Arc::new(Shared {
            ready: OnceLock::new(),
            pending: Mutex::new(Pending::default()),
            label: label.to_owned(),
            hold,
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
        let hold = &self.shared.hold;
        self.shared.with(
            |s| s.push_rtp(rtp),
            |p| p.keep(Instant::now(), Held::Rtp(rtp.to_vec()), hold),
        );
    }

    fn push_samples(&self, samples: &[u8]) {
        let hold = &self.shared.hold;
        self.shared.with(
            |s| s.push_samples(samples),
            |p| p.keep(Instant::now(), Held::Samples(samples.to_vec()), hold),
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
        let late = Late::spawn("t", Hold::LOW_LATENCY, make).unwrap();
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
        let late = Late::spawn("t", Hold::LOW_LATENCY, make).unwrap();
        assert!(late.settle(Duration::from_millis(1)));
        assert!(late.shared.pending().answered_at.is_some());
        // asked again, it does not wait a second time
        assert!(late.settle(Duration::from_secs(5)));
        drop(go);
        until(|| late.is_ready());

        let (go, make) = gated(&rec, false);
        let late = Late::spawn("t", Hold::LOW_LATENCY, make).unwrap();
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

    // OpenP2000: the media hold is by duration, bounded, and only its newest part is played.

    fn aac(n: u8) -> Held {
        Held::Rtp(vec![n; 700])
    }

    #[test]
    fn the_settle_cap_lengthens_a_media_hold_but_not_a_low_latency_one() {
        let base = Hold::media(None, None);
        let plus = {
            let mut h = base;
            if let Some(s) = &mut h.span {
                *s += Duration::from_millis(2500);
            }
            h
        };
        assert_eq!(plus.span, Some(HOLD_MEDIA + Duration::from_millis(2500)));
        // 6.5 s of AAC (one packet per 23 ms) is held whole
        let mut p = Pending::default();
        let t = Instant::now();
        for n in 0..282u64 {
            p.keep(
                t + Duration::from_millis(n * 23),
                Held::Rtp(vec![0; 300]),
                &plus,
            );
        }
        assert_eq!(p.dropped, 0);
        assert_eq!(p.backlog.len(), 282);
        // the earlier 4 s hold dropped the oldest
        let mut q = Pending::default();
        for n in 0..282u64 {
            q.keep(
                t + Duration::from_millis(n * 23),
                Held::Rtp(vec![0; 300]),
                &base,
            );
        }
        assert!(q.dropped > 100);
    }

    #[test]
    fn a_media_hold_keeps_about_four_seconds_not_64_packets() {
        let hold = Hold::media(None, None);
        let t0 = Instant::now();
        let mut p = Pending::default();
        // AAC-LC at 44.1 kHz: one packet every 23.2 ms, for 7 s.
        for k in 0..300u32 {
            p.keep(
                t0 + Duration::from_micros(u64::from(k) * 23_220),
                aac(k as u8),
                &hold,
            );
        }
        assert!(p.span() <= HOLD_MEDIA, "{:?}", p.span());
        assert!(p.span() > HOLD_MEDIA - Duration::from_millis(30));
        assert_eq!(p.backlog.len(), 173);
        assert_eq!(p.dropped, 300 - 173);
        assert_eq!(p.bytes, 173 * 700);
    }

    #[test]
    fn a_media_hold_is_bounded_by_bytes_and_packets_whatever_the_timing() {
        let hold = Hold::media(None, None);
        let t0 = Instant::now();
        let mut p = Pending::default();
        for _ in 0..3000 {
            p.keep(t0, Held::Samples(vec![0; 2000]), &hold);
        }
        assert!(p.bytes <= HOLD_BYTES_MAX);
        assert_eq!(p.backlog.len(), HOLD_BYTES_MAX / 2000);
        let mut p = Pending::default();
        for _ in 0..3000 {
            p.keep(t0, Held::Rtp(vec![1]), &hold);
        }
        assert_eq!(p.backlog.len(), HOLD_PACKETS_MAX);
    }

    #[test]
    fn a_low_latency_hold_is_64_packets_as_before() {
        let t0 = Instant::now();
        let mut p = Pending::default();
        for k in 0..100u64 {
            p.keep(
                t0 + Duration::from_millis(k * 20),
                aac(1),
                &Hold::LOW_LATENCY,
            );
        }
        assert_eq!(p.backlog.len(), BACKLOG_MAX);
        p.trim(&Hold::LOW_LATENCY);
        assert_eq!(p.backlog.len(), BACKLOG_MAX);
    }

    #[test]
    fn only_the_newest_second_of_the_hold_is_played() {
        let hold = Hold::media(None, None);
        let t0 = Instant::now();
        let mut p = Pending::default();
        for k in 0..173u64 {
            p.keep(t0 + Duration::from_millis(k * 23), aac(k as u8), &hold);
        }
        p.trim(&hold);
        assert!(p.span() <= HOLD_PLAY);
        assert_eq!(p.backlog.len(), 44);
        assert_eq!(p.trimmed, 173 - 44);
        assert!(matches!(p.backlog.back(), Some((_, Held::Rtp(b))) if b[0] == 172));

        let all = Hold::media(None, Some("0"));
        let mut p = Pending::default();
        for k in 0..173u64 {
            p.keep(t0 + Duration::from_millis(k * 23), aac(1), &all);
        }
        p.trim(&all);
        assert_eq!(p.backlog.len(), 173);
    }

    #[test]
    fn the_media_hold_is_configurable() {
        assert_eq!(
            Hold::media(None, None),
            Hold {
                packets: HOLD_PACKETS_MAX,
                span: Some(HOLD_MEDIA),
                play: Some(HOLD_PLAY)
            }
        );
        assert_eq!(Hold::media(Some("0"), None), Hold::LOW_LATENCY);
        assert_eq!(Hold::media(Some("x"), Some("y")), Hold::media(None, None));
        let h = Hold::media(Some(" 2500 "), Some("0"));
        assert_eq!(h.span, Some(Duration::from_millis(2500)));
        assert_eq!(h.play, None);
    }

    #[test]
    fn a_media_stream_holds_more_than_64_packets_for_a_slow_output() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let late = Late::spawn("t", Hold::media(None, None), make).unwrap();
        assert!(late.settle(Duration::ZERO));
        for n in 0..150u8 {
            late.push_rtp(&[n]);
        }
        go.send(()).unwrap();
        until(|| late.is_ready());
        let calls = rec.calls();
        assert_eq!(calls.len(), 150);
        assert_eq!(calls[0], Call::Rtp(vec![0]));
    }

    #[test]
    fn a_zero_wait_answers_before_the_output_exists() {
        let rec = Rec::default();
        let (go, make) = gated(&rec, true);
        let late = Late::spawn("t", Hold::media(None, None), make).unwrap();
        let started = Instant::now();
        assert!(late.settle(Duration::ZERO));
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(!late.is_ready());
        assert!(late.shared.pending().answered_at.is_some());
        go.send(()).unwrap();
        until(|| late.is_ready());
    }

    #[test]
    fn the_answer_first_switch() {
        assert!(answer_first(None));
        assert!(answer_first(Some("1")));
        assert!(!answer_first(Some(" 0 ")));
    }

    #[test]
    fn the_prewarm_delay_is_off_unless_asked_for() {
        assert_eq!(prewarm_delay(None), Duration::ZERO);
        assert_eq!(prewarm_delay(Some("")), Duration::ZERO);
        assert_eq!(prewarm_delay(Some("soon")), Duration::ZERO);
        assert_eq!(prewarm_delay(Some(" 8000 ")), Duration::from_secs(8));
    }
}
