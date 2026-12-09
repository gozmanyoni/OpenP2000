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

use crate::format::{Geometry, Planes, Window, centre};
use crate::hold::HoldQueue;
use std::io;
use std::os::fd::RawFd;

/// Vsyncs to wait for `done_seq` after hiding (the C tool's bound).
pub const HIDE_POLL_VSYNCS: usize = 10;

pub trait Device {
    /// `ARKFB_INIT_VIDEO_DISPLAY` with NV12, the window's size and position.
    fn init(&mut self, window: &Window) -> io::Result<()>;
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
    phase: Phase,
    hold: HoldQueue<T>,
    log: Log,
    stats: Stats,
    warned_no_caps: bool,
}

impl<D: Device, T> Presenter<D, T> {
    /// `device: None` (open failed, or the layer belongs to another player)
    /// gives a presenter that drops every frame.
    pub fn new(device: Option<D>, screen: Option<(u32, u32)>, log: Log) -> Self {
        Self {
            device,
            screen,
            geometry: None,
            phase: Phase::Idle,
            hold: HoldQueue::new(),
            log,
            stats: Stats::default(),
            warned_no_caps: false,
        }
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

    /// Counts a frame the caller refused before it reached the layer.
    pub fn drop_frame(&mut self, item: T) {
        drop(item);
        self.stats.dropped += 1;
    }

    /// Shows one picture. `item` keeps its buffer alive until the layer is
    /// done with it. Returns whether the picture went to the layer.
    pub fn present(&mut self, fd: RawFd, planes: Planes, item: T) -> bool {
        if self.device.is_none() || self.phase == Phase::Failed {
            self.drop_frame(item);
            return false;
        }
        let Some(g) = self.geometry else {
            if !std::mem::replace(&mut self.warned_no_caps, true) {
                (self.log)("[arkfb] picture before caps; dropping");
            }
            self.drop_frame(item);
            return false;
        };
        if self.phase == Phase::Idle {
            let window = match centre(&g, self.screen) {
                Ok(w) => w,
                Err(e) => {
                    self.fail(&e.to_string());
                    self.drop_frame(item);
                    return false;
                }
            };
            let result = self.device.as_mut().map(|d| d.init(&window));
            if let Some(Err(e)) = result {
                self.fail(&format!("ARKFB_INIT_VIDEO_DISPLAY: {e}"));
                self.drop_frame(item);
                return false;
            }
            (self.log)(&format!(
                "[arkfb] layer {}x{} at ({}, {})",
                window.width, window.height, window.x, window.y
            ));
            self.phase = Phase::Ready;
        }
        let Some(dev) = self.device.as_mut() else {
            self.drop_frame(item);
            return false;
        };
        match dev.set(fd, planes) {
            Ok((seq, done)) => {
                self.hold.push(seq, item);
                self.hold.release(done);
                self.stats.shown += 1;
                self.stats.max_held = self.stats.max_held.max(self.hold.len());
            }
            Err(e) => {
                self.fail(&format!("ARKFB_SET_FB_DMABUF: {e}"));
                self.drop_frame(item);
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
        }
        true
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
    fn a_stream_larger_than_the_screen_fails_without_touching_the_layer() {
        let (fake, mut p, dropped, _) = setup();
        p.set_geometry(Geometry {
            width: 1920,
            height: 720,
            dma_drm: false,
        });
        assert!(!p.present(1, P, Pic(dropped.clone())));
        assert!(p.is_failed());
        assert!(
            !fake
                .calls()
                .iter()
                .any(|c| matches!(c, Call::Init(_) | Call::Set(..)))
        );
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
}
