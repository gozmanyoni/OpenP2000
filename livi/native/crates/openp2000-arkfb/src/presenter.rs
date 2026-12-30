// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The display state machine, generic over the device so it can be tested
//! without the hardware. Sequence per stream, as `h264sl-test --show` does:
//! `INIT_VIDEO_DISPLAY` (size, position, NV12), first `SET`, two vsyncs,
//! `SHOW`; then one `SET` per picture. Stop / caps change: `SET fd=-1`
//! (hides, drops the kernel's references), poll `done_seq` for up to ten
//! vsyncs, then drop every held picture. Any device error: logged once, the
//! layer is hidden, and frames are dropped until the stream changes.

use crate::format::{Crop, Geometry, Placement, Planes, Window, centre, fit, panel_at_left, phone_window};
use crate::hold::HoldQueue;
use crate::vstats::{self, Clocks, Report, VideoStats};
use std::io;
use std::os::fd::RawFd;

/// Vsyncs to wait for `done_seq` after hiding (the C tool's bound).
pub const HIDE_POLL_VSYNCS: usize = 10;

pub trait Device {
    /// `ARKFB_INIT_VIDEO_DISPLAY` with NV12, the window's size and position.
    fn init(&mut self, window: &Window) -> io::Result<()>;
    /// The same for a picture the layer crops or scales.
    fn init_placed(&mut self, placement: &Placement) -> io::Result<()>;
    /// `ARKFB_SET_FB_DMABUF` -> `(seq, done_seq)`.
    fn set(&mut self, fd: RawFd, planes: Planes) -> io::Result<(u32, u32)>;
    /// `ARKFB_SET_FB_DMABUF` with fd -1 -> `done_seq`.
    fn hide_drop(&mut self) -> io::Result<u32>;
    /// `ARKFB_GET_FB_DMABUF` -> `done_seq`.
    fn done_seq(&mut self) -> io::Result<u32>;
    fn show(&mut self) -> io::Result<()>;
    fn wait_vsync(&mut self) -> io::Result<()>;
}

pub type Log = Box<dyn Fn(&str) + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Nothing programmed for the current geometry.
    Idle,
    /// Initialised, first buffer not yet shown.
    Ready,
    Showing,
    /// A device call failed; drop frames until the geometry changes.
    Failed,
}

/// How a stream that is fitted to the screen lies in memory (files and AirPlay). The phone's own
/// screen has none: it is shown 1:1, or scaled down where the panel is smaller than its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    /// Row length in memory.
    pub stride: u32,
    /// Pixel aspect ratio.
    pub par: (u32, u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub shown: u64,
    pub dropped: u64,
    pub max_held: usize,
}

pub struct Presenter<D: Device, T> {
    device: Option<D>,
    screen: Option<(u32, u32)>,
    geometry: Option<Geometry>,
    /// Set: the picture is fitted to the screen.
    source: Option<Source>,
    /// The part of a phone's picture that is shown, and its row length; set with the layer.
    crop: Option<(Crop, u32)>,
    phase: Phase,
    hold: HoldQueue<T>,
    log: Log,
    stats: Stats,
    warned_no_caps: bool,
    clocks: Clocks,
    video: VideoStats,
    /// Arrival time of the picture being handled (see `frame_arrived`).
    arrival: Option<u64>,
    /// OpenP2000: when it went into the pipeline (see `frame_input`).
    input: Option<u64>,
    /// Pictures that reached the layer after a (re)start: the nth is logged.
    starts: u32,
    /// Reports go to `pending` for the caller to write after it released its
    /// lock, instead of straight to the log.
    deferred: bool,
    pending: [Option<Report>; 2],
}

impl<D: Device, T> Presenter<D, T> {
    /// `device: None` (open failed, or the layer belongs to another player)
    /// gives a presenter that drops every frame.
    pub fn new(device: Option<D>, screen: Option<(u32, u32)>, log: Log) -> Self {
        Self::with_clocks(device, screen, log, Clocks::system())
    }

    /// Like `new`, with the clocks given (tests).
    pub fn with_clocks(
        device: Option<D>,
        screen: Option<(u32, u32)>,
        log: Log,
        clocks: Clocks,
    ) -> Self {
        Self {
            device,
            screen,
            geometry: None,
            source: None,
            crop: None,
            phase: Phase::Idle,
            hold: HoldQueue::new(),
            log,
            stats: Stats::default(),
            warned_no_caps: false,
            clocks,
            video: VideoStats::new(vstats::process_budget()),
            arrival: None,
            input: None,
            starts: 0,
            deferred: false,
            pending: [None; 2],
        }
    }

    /// The caller takes the first-picture and summary lines with
    /// `take_reports` (after releasing its own locks) and writes them.
    pub fn defer_reports(&mut self) {
        self.deferred = true;
    }

    pub fn take_reports(&mut self) -> [Option<Report>; 2] {
        std::mem::take(&mut self.pending)
    }

    /// A picture reached the sink at `at_us` (`vstats::mono_now()`); call
    /// before `present`/`drop_frame` for it, ideally before taking any lock.
    pub fn frame_arrived(&mut self, at_us: u64) {
        self.arrival = Some(at_us);
        self.input = None;
        self.video.arrived(at_us);
    }

    /// OpenP2000: the picture of `frame_arrived` went into the pipeline at
    /// `in_us` (same clock, before parsing and decoding). Optional.
    pub fn frame_input(&mut self, in_us: u64) {
        if let Some(at) = self.arrival {
            self.input = Some(in_us);
            self.video.input(in_us, at);
        }
    }

    fn begin_frame(&mut self) -> u64 {
        match self.arrival.take() {
            Some(t) => t,
            None => {
                let t = (self.clocks.mono)();
                self.input = None;
                self.video.arrived(t);
                t
            }
        }
    }

    fn report(&mut self, r: Report) {
        if self.deferred
            && let Some(slot) = self.pending.iter_mut().find(|s| s.is_none())
        {
            *slot = Some(r);
            return;
        }
        (self.log)(&r.line());
    }

    fn flush_video(&mut self) {
        let now = (self.clocks.mono)();
        let boot = (self.clocks.boot)();
        if let Some(r) = self.video.flush(now, self.hold.len(), boot) {
            // Stream end: written at once (rare, and the caller holds nothing it needs).
            (self.log)(&r.line());
        }
        self.video.stream_break();
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn held(&self) -> usize {
        self.hold.len()
    }

    pub fn is_failed(&self) -> bool {
        self.phase == Phase::Failed
    }

    pub fn has_device(&self) -> bool {
        self.device.is_some()
    }

    /// New negotiated stream. A different size (or leaving the failed state)
    /// takes the layer down and sets it up again on the next frame.
    pub fn set_geometry(&mut self, g: Geometry) {
        if self.geometry == Some(g) && self.phase != Phase::Failed {
            return;
        }
        if matches!(self.phase, Phase::Ready | Phase::Showing) {
            self.retire_display();
        }
        (self.log)(&format!(
            "[arkfb] stream {}x{} NV12 ({})",
            g.width,
            g.height,
            if g.dma_drm {
                "DMA_DRM caps"
            } else {
                "plain caps"
            }
        ));
        self.geometry = Some(g);
        self.phase = Phase::Idle;
    }

    /// Fit the stream to the screen; call before `present`. A change sets the layer up again.
    pub fn set_source(&mut self, source: Source) {
        if self.source == Some(source) {
            return;
        }
        if matches!(self.phase, Phase::Ready | Phase::Showing) {
            self.retire_display();
            self.phase = Phase::Idle;
        }
        self.source = Some(source);
    }

    /// Hands the layer over to another presenter: hides it and gives every picture back but
    /// the newest, which the caller may present again when the layer returns.
    pub fn yield_device(&mut self) -> (Option<D>, Option<T>) {
        self.flush_video();
        let newest = if matches!(self.phase, Phase::Ready | Phase::Showing) {
            let newest = self.hold.take_newest();
            self.retire_display();
            if let Some(d) = self.device.as_mut() {
                let _ = d.wait_vsync();
            }
            newest
        } else {
            None
        };
        if self.phase != Phase::Failed {
            self.phase = Phase::Idle;
        }
        (self.device.take(), newest)
    }

    /// The layer comes (back) to this presenter; the next picture sets it up.
    pub fn give_device(&mut self, device: D, screen: Option<(u32, u32)>) {
        self.device = Some(device);
        self.screen = screen;
        self.phase = Phase::Idle;
    }

    pub fn screen(&self) -> Option<(u32, u32)> {
        self.screen
    }

    /// Counts a frame the caller refused before it reached the layer.
    pub fn drop_frame(&mut self, item: T) {
        self.begin_frame();
        self.refuse(item);
    }

    fn refuse(&mut self, item: T) {
        drop(item);
        self.stats.dropped += 1;
        self.video.dropped();
        let now = (self.clocks.mono)();
        self.tick(now);
    }

    fn tick(&mut self, now: u64) {
        let held = self.hold.len();
        if let Some(r) = self.video.tick(now, held, &*self.clocks.boot) {
            self.report(r);
        }
    }

    /// Shows one picture. `item` keeps its buffer alive until the layer is
    /// done with it. Returns whether the picture went to the layer.
    pub fn present(&mut self, fd: RawFd, planes: Planes, item: T) -> bool {
        let arrived = self.begin_frame();
        let input = self.input.take();
        if self.device.is_none() || self.phase == Phase::Failed {
            self.refuse(item);
            return false;
        }
        let Some(g) = self.geometry else {
            if !std::mem::replace(&mut self.warned_no_caps, true) {
                (self.log)("[arkfb] picture before caps; dropping");
            }
            self.refuse(item);
            return false;
        };
        if self.phase == Phase::Idle {
            if let Err(e) = self.set_up(&g) {
                self.fail(&e);
                self.refuse(item);
                return false;
            }
            self.phase = Phase::Ready;
        }
        let Some(dev) = self.device.as_mut() else {
            self.refuse(item);
            return false;
        };
        let planes = match self.crop {
            Some((crop, stride)) => crop.planes(planes, stride),
            None => planes,
        };
        match dev.set(fd, planes) {
            Ok((seq, done)) => {
                let shown_at = (self.clocks.mono)();
                self.hold.push(seq, item);
                self.hold.release(done);
                self.stats.shown += 1;
                self.stats.max_held = self.stats.max_held.max(self.hold.len());
                self.video.shown(arrived, shown_at, self.hold.len());
            }
            Err(e) => {
                self.fail(&format!("ARKFB_SET_FB_DMABUF: {e}"));
                self.refuse(item);
                return false;
            }
        }
        if self.phase == Phase::Ready {
            // Let the first address latch before the layer is enabled.
            let _ = dev.wait_vsync();
            let _ = dev.wait_vsync();
            if let Err(e) = dev.show() {
                self.fail(&format!("ARKFB_SHOW_WINDOW: {e}"));
                return false;
            }
            self.phase = Phase::Showing;
            // The layer is enabled: this is the first picture of the start.
            self.starts += 1;
            let done = (self.clocks.mono)();
            self.report(Report::First {
                up_us: (self.clocks.boot)(),
                n: self.starts,
                show_us: done.saturating_sub(arrived),
                width: g.width,
                height: g.height,
                input_to_show_us: input.map(|i| done.saturating_sub(i)),
            });
        }
        let now = (self.clocks.mono)();
        self.tick(now);
        true
    }

    fn set_up(&mut self, g: &Geometry) -> Result<(), String> {
        let init = |e: io::Error| format!("ARKFB_INIT_VIDEO_DISPLAY: {e}");
        self.crop = None;
        // Without a source (a phone), only a picture larger than the panel is fitted: Android
        // Auto's 800x480 on 400x240, the middle of its 1280x720 on 1280x480.
        let larger = |&(w, h): &(u32, u32)| g.width > w || g.height > h;
        let placement = match (self.source, self.screen.filter(larger)) {
            (Some(src), _) => {
                Some(fit(g, src.stride, src.par, self.screen)).filter(|p| p.scaled() || p.cropped())
            }
            (None, Some(screen)) => {
                let crop = Crop::to_shape(g, screen);
                self.crop = Some((crop, g.width));
                let middle = Geometry {
                    width: crop.width,
                    height: crop.height,
                    ..*g
                };
                Some(fit(&middle, g.width, (1, 1), Some(screen)))
            }
            (None, None) => None,
        };
        if let Some(p) = placement {
            if let Some(d) = self.device.as_mut() {
                d.init_placed(&p).map_err(init)?;
            }
            (self.log)(&format!(
                "[arkfb] layer {}x{} (rows of {}) shown {}x{} at ({}, {})",
                p.width, p.height, p.stride, p.out.width, p.out.height, p.out.x, p.out.y
            ));
            return Ok(());
        }
        let window = match self.source {
            Some(_) => centre(g, self.screen),
            None => phone_window(g, self.screen, panel_at_left()),
        }
        .map_err(|e| e.to_string())?;
        if let Some(d) = self.device.as_mut() {
            d.init(&window).map_err(init)?;
        }
        (self.log)(&format!(
            "[arkfb] layer {}x{} at ({}, {})",
            window.width, window.height, window.x, window.y
        ));
        Ok(())
    }

    /// Gives back pictures the layer has finished with (between frames, e.g.
    /// while the stream is paused). Errors are ignored here.
    pub fn reap(&mut self) {
        if self.hold.is_empty() || !matches!(self.phase, Phase::Ready | Phase::Showing) {
            return;
        }
        if let Some(Ok(done)) = self.device.as_mut().map(|d| d.done_seq()) {
            self.hold.release(done);
        }
    }

    /// EOS / pipeline stop: hide, wait for the layer, give everything back.
    /// The geometry is kept so a restarted stream sets the layer up again.
    pub fn stop(&mut self) {
        self.flush_video();
        self.retire_display();
        if self.phase != Phase::Failed {
            self.phase = Phase::Idle;
        }
    }

    /// Like `stop`, and closes the device (last close also hides the layer).
    pub fn close(&mut self) {
        self.stop();
        if self.device.take().is_some() {
            let s = self.stats;
            (self.log)(&format!(
                "[arkfb] closed: {} shown, {} dropped, at most {} held by the layer",
                s.shown, s.dropped, s.max_held
            ));
        }
    }

    fn fail(&mut self, msg: &str) {
        if self.phase != Phase::Failed {
            (self.log)(&format!(
                "[arkfb] {msg}; hiding the layer and dropping frames until the stream changes"
            ));
        }
        self.retire_display();
        self.phase = Phase::Failed;
    }

    fn retire_display(&mut self) {
        self.video.stream_break();
        if let Some(dev) = self.device.as_mut() {
            match dev.hide_drop() {
                Ok(done) => {
                    self.hold.release(done);
                    for _ in 0..HIDE_POLL_VSYNCS {
                        if self.hold.is_empty() {
                            break;
                        }
                        let _ = dev.wait_vsync();
                        match dev.done_seq() {
                            Ok(done) => {
                                self.hold.release(done);
                            }
                            Err(_) => break,
                        }
                    }
                }
                Err(e) => (self.log)(&format!("[arkfb] hiding the layer failed: {e}")),
            }
        }
        if let (Some(a), Some(b)) = (self.hold.oldest_seq(), self.hold.newest_seq()) {
            (self.log)(&format!(
                "[arkfb] the layer still holds seq {a}..{b} after hiding; releasing anyway"
            ));
        }
        self.hold.drain();
    }
}

impl<D: Device, T> Drop for Presenter<D, T> {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::Geometry;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        Init(Window),
        Placed(Placement),
        Set(RawFd, Planes),
        HideDrop,
        Get,
        Show,
        Vsync,
    }

    /// Mimics the kernel's seq bookkeeping: the newest buffer is pending,
    /// the one before it is on screen; everything older is done. A vsync
    /// after a hide retires everything.
    #[derive(Default)]
    struct Kernel {
        calls: Vec<Call>,
        seq: u32,
        done: u32,
        hidden: bool,
        fail_set_at: Option<usize>,
        sets: usize,
        fail_init: bool,
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Kernel>>);

    impl Fake {
        fn calls(&self) -> Vec<Call> {
            self.0.lock().unwrap().calls.clone()
        }
        fn clear(&self) {
            self.0.lock().unwrap().calls.clear();
        }
    }

    impl Device for Fake {
        fn init(&mut self, w: &Window) -> io::Result<()> {
            let mut k = self.0.lock().unwrap();
            k.calls.push(Call::Init(*w));
            if k.fail_init {
                return Err(io::Error::from_raw_os_error(22));
            }
            Ok(())
        }
        fn init_placed(&mut self, p: &Placement) -> io::Result<()> {
            self.0.lock().unwrap().calls.push(Call::Placed(*p));
            Ok(())
        }
        fn set(&mut self, fd: RawFd, p: Planes) -> io::Result<(u32, u32)> {
            let mut k = self.0.lock().unwrap();
            k.calls.push(Call::Set(fd, p));
            k.sets += 1;
            if k.fail_set_at == Some(k.sets) {
                return Err(io::Error::from_raw_os_error(22));
            }
            k.hidden = false;
            k.seq += 1;
            k.done = k.seq.saturating_sub(2);
            Ok((k.seq, k.done))
        }
        fn hide_drop(&mut self) -> io::Result<u32> {
            let mut k = self.0.lock().unwrap();
            k.calls.push(Call::HideDrop);
            k.hidden = true;
            // The queued buffer is released at once, the shown one later.
            k.done = k.seq.saturating_sub(1);
            Ok(k.done)
        }
        fn done_seq(&mut self) -> io::Result<u32> {
            let mut k = self.0.lock().unwrap();
            k.calls.push(Call::Get);
            Ok(k.done)
        }
        fn show(&mut self) -> io::Result<()> {
            self.0.lock().unwrap().calls.push(Call::Show);
            Ok(())
        }
        fn wait_vsync(&mut self) -> io::Result<()> {
            let mut k = self.0.lock().unwrap();
            k.calls.push(Call::Vsync);
            if k.hidden {
                k.done = k.seq;
            }
            Ok(())
        }
    }

    struct Pic(Arc<AtomicUsize>);
    impl Drop for Pic {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    const G: Geometry = Geometry {
        width: 1280,
        height: 480,
        dma_drm: true,
    };
    const P: Planes = Planes {
        y_offset: 0,
        cb_offset: 614_400,
    };

    type Setup = (
        Fake,
        Presenter<Fake, Pic>,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<String>>>,
    );

    fn setup() -> Setup {
        let fake = Fake::default();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let l = lines.clone();
        let p = Presenter::new(
            Some(fake.clone()),
            Some((1280, 480)),
            Box::new(move |s| l.lock().unwrap().push(s.to_owned())),
        );
        (fake, p, Arc::new(AtomicUsize::new(0)), lines)
    }

    #[test]
    fn first_picture_follows_the_c_tool_sequence() {
        let (fake, mut p, dropped, _) = setup();
        p.set_geometry(G);
        assert!(p.present(9, P, Pic(dropped.clone())));
        let w = Window {
            x: 0,
            y: 0,
            width: 1280,
            height: 480,
        };
        assert_eq!(
            fake.calls(),
            [
                Call::Init(w),
                Call::Set(9, P),
                Call::Vsync,
                Call::Vsync,
                Call::Show
            ]
        );
        fake.clear();
        assert!(p.present(10, P, Pic(dropped.clone())));
        assert_eq!(fake.calls(), [Call::Set(10, P)]);
    }

    #[test]
    fn pictures_are_held_until_done_seq_passes_them() {
        let (_fake, mut p, dropped, _) = setup();
        p.set_geometry(G);
        for fd in 0..5 {
            p.present(fd, P, Pic(dropped.clone()));
            // Fake: seq n pending, n-1 on screen, done = n-2.
            assert!(p.held() <= 2);
        }
        assert_eq!(dropped.load(Ordering::SeqCst), 3);
        assert_eq!(p.stats().shown, 5);
        assert_eq!(p.stats().max_held, 2);
    }

    #[test]
    fn stop_hides_waits_and_gives_everything_back() {
        let (fake, mut p, dropped, lines) = setup();
        p.set_geometry(G);
        for fd in 0..3 {
            p.present(fd, P, Pic(dropped.clone()));
        }
        fake.clear();
        p.stop();
        assert_eq!(fake.calls(), [Call::HideDrop, Call::Vsync, Call::Get]);
        assert_eq!(dropped.load(Ordering::SeqCst), 3);
        assert_eq!(p.held(), 0);
        assert!(
            !lines
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.contains("still holds"))
        );
        // A restart sets the layer up again.
        fake.clear();
        p.present(4, P, Pic(dropped.clone()));
        assert!(matches!(fake.calls()[0], Call::Init(_)));
        assert!(fake.calls().contains(&Call::Show));
    }

    #[test]
    fn a_resolution_change_retires_the_layer_and_initialises_again() {
        let (fake, mut p, dropped, _) = setup();
        p.set_geometry(G);
        p.present(1, P, Pic(dropped.clone()));
        p.present(2, P, Pic(dropped.clone()));
        fake.clear();
        p.set_geometry(G);
        assert!(fake.calls().is_empty(), "same caps again changes nothing");
        let small = Geometry {
            width: 800,
            height: 480,
            dma_drm: true,
        };
        p.set_geometry(small);
        assert_eq!(fake.calls()[0], Call::HideDrop);
        assert_eq!(p.held(), 0);
        fake.clear();
        p.present(3, P, Pic(dropped.clone()));
        assert_eq!(
            fake.calls()[0],
            Call::Init(Window {
                x: 240,
                y: 0,
                width: 800,
                height: 480
            })
        );
        assert_eq!(fake.calls().last(), Some(&Call::Show));
    }

    #[test]
    fn a_set_error_is_logged_once_hides_and_drops_until_the_stream_changes() {
        let (fake, mut p, dropped, lines) = setup();
        fake.0.lock().unwrap().fail_set_at = Some(2);
        p.set_geometry(G);
        assert!(p.present(1, P, Pic(dropped.clone())));
        assert!(!p.present(2, P, Pic(dropped.clone())));
        assert!(p.is_failed());
        assert_eq!(p.held(), 0);
        fake.clear();
        for fd in 3..10 {
            assert!(!p.present(fd, P, Pic(dropped.clone())));
        }
        assert!(fake.calls().is_empty(), "no device calls while failed");
        assert_eq!(dropped.load(Ordering::SeqCst), 9);
        let failures = lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("ARKFB_SET_FB_DMABUF"))
            .count();
        assert_eq!(failures, 1);
        // New caps: try again.
        p.set_geometry(G);
        assert!(p.present(11, P, Pic(dropped.clone())));
    }

    #[test]
    fn an_init_error_never_reaches_set() {
        let (fake, mut p, dropped, _) = setup();
        fake.0.lock().unwrap().fail_init = true;
        p.set_geometry(G);
        assert!(!p.present(1, P, Pic(dropped.clone())));
        assert!(!fake.calls().iter().any(|c| matches!(c, Call::Set(..))));
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn without_a_device_or_caps_every_frame_is_dropped() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut none: Presenter<Fake, Pic> = Presenter::new(None, None, Box::new(|_| {}));
        none.set_geometry(G);
        assert!(!none.present(1, P, Pic(dropped.clone())));
        let (fake, mut p, _, _) = setup();
        assert!(!p.present(1, P, Pic(dropped.clone())));
        assert!(fake.calls().is_empty());
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_phones_picture_larger_than_the_screen_is_scaled_down() {
        let fake = Fake::default();
        let mut p = Presenter::new(Some(fake.clone()), Some((400, 240)), Box::new(|_| {}));
        p.set_geometry(Geometry {
            width: 800,
            height: 480,
            dma_drm: true,
        });
        assert!(p.present(3, P, Pic(Arc::new(AtomicUsize::new(0)))));
        assert_eq!(
            fake.calls()[0],
            Call::Placed(Placement {
                stride: 800,
                width: 800,
                height: 480,
                out: Window {
                    x: 0,
                    y: 0,
                    width: 400,
                    height: 240,
                },
            })
        );
        assert_eq!(fake.calls().last(), Some(&Call::Show));
    }

    #[test]
    fn the_empty_bands_of_a_phones_picture_are_cut_off() {
        let fake = Fake::default();
        let mut p = Presenter::new(Some(fake.clone()), Some((1280, 480)), Box::new(|_| {}));
        p.set_geometry(Geometry {
            width: 1280,
            height: 720,
            dma_drm: true,
        });
        let planes = Planes {
            y_offset: 0,
            cb_offset: 1280 * 720,
        };
        assert!(p.present(3, planes, Pic(Arc::new(AtomicUsize::new(0)))));
        let calls = fake.calls();
        assert_eq!(
            calls[0],
            Call::Placed(Placement {
                stride: 1280,
                width: 1280,
                height: 480,
                out: Window {
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 480,
                },
            })
        );
        let cut = Planes {
            y_offset: 120 * 1280,
            cb_offset: 1280 * 720 + 60 * 1280,
        };
        assert!(calls.contains(&Call::Set(3, cut)), "{calls:?}");
        // CarPlay's picture has the panel's size and is not touched.
        p.set_geometry(Geometry {
            width: 1280,
            height: 480,
            dma_drm: true,
        });
        assert!(p.present(4, planes, Pic(Arc::new(AtomicUsize::new(0)))));
        assert!(fake.calls().contains(&Call::Set(4, planes)));
    }

    #[test]
    fn a_layer_that_cannot_be_set_up_gets_no_picture() {
        let (fake, mut p, dropped, _) = setup();
        fake.0.lock().unwrap().fail_init = true;
        p.set_geometry(G);
        assert!(!p.present(1, P, Pic(dropped.clone())));
        assert!(p.is_failed());
        assert!(
            !fake
                .calls()
                .iter()
                .any(|c| matches!(c, Call::Set(..) | Call::Show))
        );
    }

    const HD: Geometry = Geometry {
        width: 1280,
        height: 720,
        dma_drm: true,
    };
    const SQUARE: Source = Source {
        stride: 1280,
        par: (1, 1),
    };

    #[test]
    fn a_stream_with_a_source_is_fitted_instead_of_refused() {
        let (fake, mut p, dropped, _) = setup();
        p.set_geometry(HD);
        p.set_source(SQUARE);
        assert!(p.present(1, P, Pic(dropped.clone())));
        let Call::Placed(at) = fake.calls()[0].clone() else {
            panic!("{:?}", fake.calls());
        };
        assert_eq!((at.width, at.height), (1280, 720));
        assert_eq!((at.out.width, at.out.height), (852, 480));
        assert_eq!(fake.calls().last(), Some(&Call::Show));
    }

    #[test]
    fn a_source_of_the_screens_size_takes_the_plain_init() {
        let (fake, mut p, dropped, _) = setup();
        p.set_geometry(G);
        p.set_source(SQUARE);
        assert!(p.present(1, P, Pic(dropped)));
        assert!(matches!(fake.calls()[0], Call::Init(_)));
    }

    #[test]
    fn a_layer_handed_over_keeps_the_newest_picture_for_its_return() {
        let (fake, mut p, dropped, _) = setup();
        p.set_geometry(G);
        for fd in 0..3 {
            p.present(fd, P, Pic(dropped.clone()));
        }
        fake.clear();
        let (device, newest) = p.yield_device();
        assert_eq!(dropped.load(Ordering::SeqCst), 2, "all but the newest");
        assert_eq!(fake.calls()[0], Call::HideDrop);
        assert!(!p.present(3, P, Pic(dropped.clone())), "no layer");
        fake.clear();
        p.give_device(device.unwrap(), Some((1280, 480)));
        assert!(p.present(2, P, newest.unwrap()));
        assert!(matches!(fake.calls()[0], Call::Init(_)));
        assert_eq!(fake.calls().last(), Some(&Call::Show));
    }

    #[test]
    fn a_layer_that_showed_nothing_is_handed_over_untouched() {
        let (fake, mut p, _, _) = setup();
        let (device, newest) = p.yield_device();
        assert!(device.is_some() && newest.is_none());
        assert!(fake.calls().is_empty());
        p.close();
        assert!(fake.calls().is_empty(), "the layer is another player's");
    }

    #[test]
    fn reap_releases_between_frames() {
        let (fake, mut p, dropped, _) = setup();
        p.set_geometry(G);
        p.present(1, P, Pic(dropped.clone()));
        p.present(2, P, Pic(dropped.clone()));
        assert_eq!(p.held(), 2);
        // The kernel retires seq 1 on the next frame interrupt.
        fake.0.lock().unwrap().done = 1;
        p.reap();
        assert_eq!(p.held(), 1);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn drop_closes_and_gives_everything_back() {
        let (fake, mut p, dropped, lines) = setup();
        p.set_geometry(G);
        p.present(1, P, Pic(dropped.clone()));
        p.present(2, P, Pic(dropped.clone()));
        drop(p);
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
        assert!(fake.calls().contains(&Call::HideDrop));
        assert!(
            lines
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.contains("closed: 2 shown"))
        );
    }

    // ---- video statistics -------------------------------------------------

    type Timed = (
        Fake,
        Presenter<Fake, Pic>,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<String>>>,
        Arc<std::sync::atomic::AtomicU64>,
    );

    /// A presenter on a fake clock; boot time is the clock plus five seconds.
    fn timed() -> Timed {
        let fake = Fake::default();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let l = lines.clone();
        let t = Arc::new(std::sync::atomic::AtomicU64::new(1_000_000));
        let (m, b) = (t.clone(), t.clone());
        let p = Presenter::with_clocks(
            Some(fake.clone()),
            Some((1280, 480)),
            Box::new(move |s| l.lock().unwrap().push(s.to_owned())),
            Clocks {
                mono: Box::new(move || m.load(Ordering::SeqCst)),
                boot: Box::new(move || b.load(Ordering::SeqCst) + 5_000_000),
            },
        );
        (fake, p, Arc::new(AtomicUsize::new(0)), lines, t)
    }

    fn video_lines(lines: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("[vstats]"))
            .cloned()
            .collect()
    }

    /// One picture: arrives at the clock's time, is shown `lat` us later.
    fn frame(
        p: &mut Presenter<Fake, Pic>,
        t: &Arc<std::sync::atomic::AtomicU64>,
        d: &Arc<AtomicUsize>,
        lat: u64,
    ) {
        p.frame_arrived(t.load(Ordering::SeqCst));
        t.fetch_add(lat, Ordering::SeqCst);
        p.present(3, P, Pic(d.clone()));
    }

    #[test]
    fn the_first_picture_is_logged_once_per_start_with_the_uptime() {
        let (_fake, mut p, d, lines, t) = timed();
        p.set_geometry(G);
        assert!(video_lines(&lines).is_empty(), "nothing before a picture");
        p.frame_arrived(t.load(Ordering::SeqCst));
        t.fetch_add(40_000, Ordering::SeqCst); // init, two vsyncs, show
        p.present(3, P, Pic(d.clone()));
        assert_eq!(
            video_lines(&lines),
            ["[vstats] first picture on the layer up=6.040 n=1 arrival_to_show=40ms 1280x480"]
        );
        for _ in 0..5 {
            t.fetch_add(33_000, Ordering::SeqCst);
            frame(&mut p, &t, &d, 1_000);
        }
        assert_eq!(
            video_lines(&lines).len(),
            1,
            "later pictures add no such line"
        );
        // A new start (stop, then a picture) is the second.
        p.stop();
        t.fetch_add(2_000_000, Ordering::SeqCst);
        frame(&mut p, &t, &d, 30_000);
        let v = video_lines(&lines);
        assert!(v.last().unwrap().contains("first picture on the layer"));
        assert!(v.last().unwrap().contains(" n=2 "), "{v:?}");
    }

    #[test]
    fn the_first_picture_line_has_the_input_to_show_time_when_stamped() {
        let (_fake, mut p, d, lines, t) = timed();
        p.set_geometry(G);
        let at = t.load(Ordering::SeqCst);
        p.frame_arrived(at);
        p.frame_input(at - 700_000);
        t.fetch_add(40_000, Ordering::SeqCst);
        p.present(3, P, Pic(d.clone()));
        assert_eq!(
            video_lines(&lines),
            [
                "[vstats] first picture on the layer up=6.040 n=1 arrival_to_show=40ms 1280x480 input_to_show=740ms"
            ]
        );
    }

    #[test]
    fn an_input_without_an_arrival_is_ignored() {
        let (_fake, mut p, d, lines, t) = timed();
        p.set_geometry(G);
        p.frame_input(1);
        t.fetch_add(40_000, Ordering::SeqCst);
        p.present(3, P, Pic(d.clone()));
        assert!(!video_lines(&lines)[0].contains("input_to_show"));
    }

    #[test]
    fn no_picture_no_line() {
        let (_fake, mut p, _d, lines, t) = timed();
        p.set_geometry(G);
        t.fetch_add(60_000_000, Ordering::SeqCst);
        p.reap();
        p.stop();
        drop(p);
        assert!(video_lines(&lines).is_empty());
    }

    #[test]
    fn a_summary_every_ten_seconds_of_pictures_and_none_while_idle() {
        let (_fake, mut p, d, lines, t) = timed();
        p.set_geometry(G);
        frame(&mut p, &t, &d, 30_000);
        for _ in 0..400 {
            t.fetch_add(31_333, Ordering::SeqCst); // plus 2 ms in frame(): 33.3 ms apart
            frame(&mut p, &t, &d, 2_000);
        }
        let v = video_lines(&lines);
        assert_eq!(v.len(), 2, "first picture + one summary: {v:?}");
        let s = &v[1];
        assert!(
            s.contains(" rx=") && s.contains(" fps=30.") && s.contains(" drop=0 "),
            "{s}"
        );
        assert!(s.contains("pauses=0"), "{s}");
        // A still screen: no pictures, no lines, however long.
        t.fetch_add(3_600_000_000, Ordering::SeqCst);
        p.reap();
        assert_eq!(video_lines(&lines).len(), 2);
    }

    #[test]
    fn refused_pictures_count_as_received_and_dropped() {
        let (_fake, mut p, d, lines, t) = timed();
        p.set_geometry(G);
        frame(&mut p, &t, &d, 1_000);
        for _ in 0..3 {
            p.frame_arrived(t.load(Ordering::SeqCst));
            p.drop_frame(Pic(d.clone()));
            t.fetch_add(33_333, Ordering::SeqCst);
        }
        p.stop(); // flushes the partial window
        let v = video_lines(&lines);
        let s = v.last().unwrap();
        assert!(s.contains(" rx=4 shown=1 drop=3 "), "{s}");
    }

    #[test]
    fn deferred_reports_wait_for_the_caller() {
        let (_fake, mut p, d, lines, t) = timed();
        p.defer_reports();
        p.set_geometry(G);
        frame(&mut p, &t, &d, 30_000);
        assert!(
            video_lines(&lines).is_empty(),
            "nothing written under the lock"
        );
        let got = p.take_reports();
        assert!(matches!(got[0], Some(Report::First { n: 1, .. })));
        assert!(got[1].is_none());
        assert!(p.take_reports().iter().all(Option::is_none));
    }

    #[test]
    fn present_without_frame_arrived_still_counts_the_picture() {
        let (_fake, mut p, d, lines, _t) = timed();
        p.set_geometry(G);
        p.present(1, P, Pic(d.clone()));
        p.present(2, P, Pic(d.clone()));
        p.stop();
        assert!(
            video_lines(&lines)
                .last()
                .unwrap()
                .contains(" rx=2 shown=2 ")
        );
    }
}
