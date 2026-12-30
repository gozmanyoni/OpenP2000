// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Native OpenP2000 software framebuffer, using the existing Slint screens.
//! No phone, vehicle, network, or audio services are started by this binary.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use livi_ui_model::i18n::Strings;
use livi_ui_model::keys::{Context, Focused, Outcome, Zone, decide};
use livi_ui_model::settings::profile::{self, Profile};
use livi_core_proto::car::{self, Car};
use livi_core_proto::input::{Input, Phase, Point};
use livi_core_proto::message::{Action, MediaControl};
use livi_core_proto::state::Screen as CoreScreen;
use livi_ui_model::settings::{
    camera_format, camera_view, car_picture, car_picture::Picture, drives as drives_setting, dsp_eq, faults as faults_setting, first_setup, mic_boost, overall_volume, picture, raw_schema, reverse_volume, schema, ssh_access, telemetry as telemetry_setting, touch_panel, tyres, web_setting, wifi_country,
};
use livi_ui_model::settings::buttons::{self, Act, Holds};
use livi_ui_model::settings::view::{
    Change, Local, Presence, Row, RowKind as ModelRowKind, Screen, Settings,
};
use serde_json::{Value, json};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Key, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, VecModel};

slint::include_modules!();

// `--core`: this UI as a client of a running livi-core (P2000).
#[path = "openp2000/core_link.rs"]
mod core_link;
// `--core`: the "Connecting to <phone>" overlay's timing.
#[path = "openp2000/connecting.rs"]
mod connecting;
// The spinner's pictures (one for each step).
#[path = "openp2000/spinner.rs"]
mod spinner;
// `--core`: album artwork from core's state, decoded once and scaled down.
#[path = "openp2000/artwork.rs"]
mod artwork;
// `--core`: the settings pages and the status from core's state.
#[path = "openp2000/core_state.rs"]
mod core_state;
// `--core`: the listener's headlight signal as core's nightMode. The request
// itself is the one `openp2000-keys` makes, from that crate's source.
#[path = "openp2000/night.rs"]
mod night;
#[path = "../../openp2000-keys/src/night.rs"]
mod night_wire;
// The listener's reverse, steering and radar signals as the reverse view.
#[path = "openp2000/reverse.rs"]
mod reverse;
// The listener's touch lines as pointer events.
#[path = "openp2000/camera_bar.rs"]
mod camera_bar;
#[path = "openp2000/touch.rs"]
mod touch;
// The touch panel's calibration.
#[path = "openp2000/calibrate.rs"]
mod calibrate;
// The first-start setup (welcome, Wi-Fi country, clock) over the UI.
#[path = "openp2000/setup.rs"]
mod setup;

#[path = "openp2000/pairing.rs"]
mod pairing;
// Settings > Phones: forget a phone, or all of them.
#[path = "openp2000/phones.rs"]
mod phones;
// Media: the sources (phone, USB drives, radio, AirPlay), their lists, now
// playing and the video page: the model, and what puts it on the screen.
#[path = "openp2000/media.rs"]
mod media;
#[path = "openp2000/media_ui.rs"]
mod media_ui;
#[path = "openp2000/media_checks.rs"]
mod media_checks;
#[path = "openp2000/media_demo.rs"]
mod media_demo;
// `--core`: the top bar's clock, from the phone's time and offset.
#[path = "openp2000/clock.rs"]
mod clock;
// `--core`: the demo gauges on a display layer of their own.
#[path = "openp2000/telemetry.rs"]
mod telemetry;
// `--core`: the car's own messages, and its warnings over the phone's picture.
#[path = "openp2000/engine.rs"]
mod engine;
#[path = "openp2000/timers.rs"]
mod timers;
#[path = "openp2000/laps.rs"]
mod laps;
#[path = "openp2000/drives.rs"]
mod drives;
#[path = "openp2000/drives_ui.rs"]
mod drives_ui;
#[path = "openp2000/cardata.rs"]
mod cardata;
#[path = "openp2000/wheel.rs"]
mod wheel;
#[path = "openp2000/faults.rs"]
mod faults;
#[path = "openp2000/bmw.rs"]
mod bmw;
#[path = "openp2000/porsche.rs"]
mod porsche;
#[path = "openp2000/notice.rs"]
mod notice;
// OpenP2000: the media host's first-picture mark
#[path = "openp2000/picture_mark.rs"]
mod picture_mark;

mod embedded_icons {
    include!(concat!(env!("OUT_DIR"), "/icons.rs"));
}

thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static FRAMEBUFFER: RefCell<Option<LinuxFramebuffer>> = const { RefCell::new(None) };
    static DUMP_FRAMES: Cell<bool> = const { Cell::new(true) };
    static LAST_FRAME_FINGERPRINT: Cell<u64> = const { Cell::new(0) };
    static LAST_STATE_BYTES: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    // The frame Slint renders into, kept between frames so that only changed
    // regions are repainted and copied to the display (FAST mode).
    static SHADOW: RefCell<Vec<PremultipliedRgbaColor>> = const { RefCell::new(Vec::new()) };
    // Interactive framebuffer mode: partial repaint, no frame dumps, and a
    // fingerprint folded over changed regions only.
    static FAST: Cell<bool> = const { Cell::new(false) };
    static LAST_FRAME_TIMING: Cell<(u32, u32, u32, u32)> = const { Cell::new((0, 0, 0, 0)) };
    // `--core`, while the page that shows the phone is up: pixels the UI leaves
    // fully transparent are written as zeros, so the video layer under the UI
    // layer shows through them (`show_video_through`).
    static HOLES: Cell<bool> = const { Cell::new(false) };
    // `--core`: the UI layer lies over live video and has a black colour key;
    // opaque pixels are kept off the key (`off_the_key`).
    static OVER_VIDEO: Cell<bool> = const { Cell::new(false) };
    // `--core` start-up: while set, frames are rendered but nothing is written
    // to the display, so that the first frame written is the right one once
    // core has said which side is in front (`core_link::Hold`).
    static HOLD: Cell<bool> = const { Cell::new(false) };
    /// The car's warning on the screen, over every page (`write_around`).
    static BANNER: RefCell<Option<(notice::Place, Vec<PremultipliedRgbaColor>)>> = const { RefCell::new(None) };
    // A frame was rendered while held: the next write is the whole frame.
    static UNWRITTEN: Cell<bool> = const { Cell::new(false) };
    // The `--core` loop wants the frame and nothing about it: `snapshot`
    // builds no status and writes no `state.json` (nobody reads them there;
    // they were a JSON build and two file operations after every frame).
    static LEAN: Cell<bool> = const { Cell::new(false) };
    // `--core`: the display holds the all-hole frame of the phone's page, written
    // without rendering it (`flip_blank`). The renderer has not seen that page
    // yet; its next frame is the whole screen again.
    static BLANK: Cell<bool> = const { Cell::new(false) };
}

/// Start-up phase trace. Off unless `--startup-trace` or the environment
/// variable `OPENP2000_STARTUP_TRACE` is set; then every `mark` prints a
/// monotonic timestamp to stderr. Disabled cost: one relaxed atomic load.
mod trace {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Instant;

    static ENABLED: AtomicBool = AtomicBool::new(false);
    static LAST_US: AtomicU64 = AtomicU64::new(0);
    static START: OnceLock<Instant> = OnceLock::new();

    pub fn enabled() -> bool {
        ENABLED.load(Ordering::Relaxed)
    }

    /// Turn the trace on and print how long the process had already been
    /// running (kernel exec, loading the binary, runtime start) when `main`
    /// was entered. That figure comes from /proc/self/stat (start time in
    /// 10 ms clock ticks) against /proc/uptime, so it is only good to ~10 ms.
    pub fn init(on: bool) {
        let _ = START.set(Instant::now());
        if !on {
            return;
        }
        ENABLED.store(true, Ordering::Relaxed);
        let pre_main = (|| -> Option<f64> {
            let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
            let rest = stat.rsplit_once(')')?.1;
            let start_ticks: f64 = rest.split_whitespace().nth(19)?.parse().ok()?;
            let uptime: f64 = std::fs::read_to_string("/proc/uptime")
                .ok()?
                .split_whitespace()
                .next()?
                .parse()
                .ok()?;
            Some((uptime - start_ticks / 100.0) * 1000.0)
        })();
        match pre_main {
            Some(ms) => eprintln!("startup-trace pre_main_ms={ms:.0} (since exec, 10 ms resolution)"),
            None => eprintln!("startup-trace pre_main_ms=unknown"),
        }
        mark("main-entry");
    }

    /// Print `name` with the time since `main` (t) and since the previous mark (d),
    /// and the process's CPU time and major page faults so far: a phase whose
    /// d is much longer than its CPU time waited (for the CPU or for the
    /// flash), and its major faults count the reads of code and data from the
    /// file system (on the P2000, 64 KiB squashfs blocks from NAND).
    pub fn mark(name: &str) {
        if !enabled() {
            return;
        }
        let now = START.get().map_or(0, |s| s.elapsed().as_micros() as u64);
        let last = LAST_US.swap(now, Ordering::Relaxed);
        let (cpu_us, majflt) = super::frame_log::process_usage();
        eprintln!(
            "startup-trace t={:.1}ms d={:.1}ms cpu={:.1}ms majflt={majflt} {name}",
            now as f64 / 1000.0,
            (now - last) as f64 / 1000.0,
            cpu_us as f64 / 1000.0
        );
    }

    /// Like `mark`, with a second string; callers format `name` only when enabled.
    pub fn mark_detail(name: &str, detail: &str) {
        if enabled() {
            mark(&format!("{name} [{detail}]"));
        }
    }

    /// Resident set now and the peak so far, from /proc/self/status.
    pub fn memory(name: &str) {
        if !enabled() {
            return;
        }
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let field = |key: &str| {
            status
                .lines()
                .find_map(|l| l.strip_prefix(key))
                .map(|v| v.trim().to_string())
                .unwrap_or_else(|| "?".into())
        };
        eprintln!(
            "startup-trace memory {name} VmRSS={} VmHWM={}",
            field("VmRSS:"),
            field("VmHWM:")
        );
    }
}

/// Per-frame log. Off unless the environment variable `OPENP2000_FRAME_LOG`
/// is set; then every frame that is drawn or written prints one line to
/// stderr:
///
/// `frame up=12.345 reason=core-state render_us=1234 cpu_us=1100 majflt=2 write_us=210 px=60180 rects=3`
///
/// `up` is the uptime (CLOCK_BOOTTIME, the clock of the boot and core logs)
/// when the frame was done; `reason` what made the loop draw; `render_us`
/// the wall time of the render, `cpu_us` and `majflt` this thread's CPU time
/// and major page faults during it (wall much above CPU: the CPU was busy
/// elsewhere or the code waited for the flash); `write_us` the framebuffer
/// write; `px` and `rects` what was written (`held`: rendered while the
/// display is held at start-up, nothing written yet; the first write after
/// the hold is the whole frame). Disabled cost: one relaxed atomic load per
/// frame.
mod frame_log {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ENABLED: AtomicBool = AtomicBool::new(false);

    thread_local! {
        static REASON: Cell<&'static str> = const { Cell::new("frame") };
        static LAST_FRAME: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    }

    pub fn init(on: bool) {
        ENABLED.store(on, Ordering::Relaxed);
    }

    pub fn enabled() -> bool {
        ENABLED.load(Ordering::Relaxed)
    }

    /// What the next frame is drawn for (kept until set again).
    pub fn reason(why: &'static str) {
        REASON.with(|r| r.set(why));
    }

    /// What the last `reason` said.
    pub fn reason_now() -> &'static str {
        REASON.with(Cell::get)
    }

    /// This thread's CPU time (µs) and major page faults so far.
    #[cfg(target_os = "linux")]
    pub fn thread_usage() -> (u64, i64) {
        // SAFETY: plain syscalls writing into the zeroed structs passed.
        unsafe {
            let mut ts: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts);
            let mut ru: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_THREAD, &mut ru);
            (ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1000, ru.ru_majflt as i64)
        }
    }
    #[cfg(not(target_os = "linux"))]
    pub fn thread_usage() -> (u64, i64) {
        (0, 0)
    }

    /// The whole process's CPU time (µs, user and system) and major page faults.
    #[cfg(target_os = "linux")]
    pub fn process_usage() -> (u64, i64) {
        // SAFETY: a plain syscall writing into the zeroed struct passed.
        unsafe {
            let mut ru: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_SELF, &mut ru);
            let us = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
            (us(ru.ru_utime) + us(ru.ru_stime), ru.ru_majflt as i64)
        }
    }
    #[cfg(not(target_os = "linux"))]
    pub fn process_usage() -> (u64, i64) {
        (0, 0)
    }

    /// Seconds since boot, as in the boot and core logs.
    #[cfg(target_os = "linux")]
    fn uptime() -> f64 {
        // SAFETY: a plain syscall writing into the zeroed struct passed.
        unsafe {
            let mut ts: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts);
            ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
        }
    }
    #[cfg(not(target_os = "linux"))]
    fn uptime() -> f64 {
        0.0
    }

    /// The text of one frame's line (`usage` from `thread_usage` before and
    /// after the render).
    pub fn format(
        up: f64,
        why: &str,
        render_us: u32,
        usage: ((u64, i64), (u64, i64)),
        write_us: u32,
        px: usize,
        rects: usize,
        held: bool,
    ) -> String {
        let ((cpu0, flt0), (cpu1, flt1)) = usage;
        format!(
            "frame up={up:.3} reason={why} render_us={render_us} cpu_us={} majflt={} write_us={write_us} px={px} rects={rects}{}",
            cpu1.saturating_sub(cpu0),
            (flt1 - flt0).max(0),
            if held { " held" } else { "" }
        )
    }

    pub fn line(
        render_us: u32,
        usage: ((u64, i64), (u64, i64)),
        write_us: u32,
        px: usize,
        rects: usize,
        held: bool,
    ) {
        let why = REASON.with(Cell::get);
        let now = std::time::Instant::now();
        // A rendered frame after a long quiet: say how long (the connecting
        // card's first spinner step came 2.8 s after the card in run20).
        if let Some(gap) = LAST_FRAME.with(|l| l.replace(Some(now))).map(|t| now.duration_since(t))
            && let Some(text) = gap_line(uptime(), gap)
        {
            eprintln!("{text}");
        }
        eprintln!("{}", format(uptime(), why, render_us, usage, write_us, px, rects, held));
    }

    /// Frames further apart than this get a `frame-gap` line.
    const GAP_MS: u128 = 400;

    /// `frame-gap up=22.778 ms=2774` for a quiet of `gap` before the frame.
    pub fn gap_line(up: f64, gap: std::time::Duration) -> Option<String> {
        (gap.as_millis() >= GAP_MS).then(|| format!("frame-gap up={up:.3} ms={}", gap.as_millis()))
    }

    /// One pass of the `--core` loop, as the UI thread spent it: what woke it
    /// (`kind`), how long it waited (`waited_ms`) against how long the loop
    /// meant to (`due_ms`, only while the connecting overlay steps), the wall
    /// time of the work after the wake apart from the frame (`work_ms`), of it
    /// the time in calls to core (`core_ms`), and this thread's CPU time and
    /// major faults over the pass. A late wake with little CPU is a thread
    /// that was not scheduled; long work with little CPU is a call that
    /// blocked (`core_ms` says whether it was core's socket); CPU and faults
    /// say the thread itself was busy. Printed only for a pass that is
    /// late or slow, so a quiet loop prints nothing.
    /// What a pass spent its time on besides the frame, from the loop's own
    /// clocks: `state_us` reading core's state (`Status::of`, the settings
    /// part, the cover's key), `cover_us` the cover on this thread (handing
    /// it to the cover thread, or putting a decoded one on the screen),
    /// `cover_worker_ms` what the cover thread's last decode took (it ran
    /// beside the loop, not in it), `settings_us` the settings page's rows
    /// drawn again, `tail_us` the steps after the message (reverse view,
    /// clock, connecting overlay, side asked of core). The frame's own
    /// render time is on the frame line.
    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
    pub struct Detail {
        pub state_us: u64,
        pub cover_us: u64,
        pub cover_worker_ms: Option<u64>,
        pub settings_us: u64,
        pub tail_us: u64,
    }

    impl Detail {
        /// ` state_ms=1 cover_ms=0 ...`, as the pass line ends.
        pub fn text(&self) -> String {
            let ms = |us: u64| us / 1000;
            let worker = self.cover_worker_ms.map_or_else(|| "-".to_string(), |m| m.to_string());
            format!(
                " state_ms={} cover_ms={} cover_worker_ms={} settings_ms={} tail_ms={}",
                ms(self.state_us),
                ms(self.cover_us),
                worker,
                ms(self.settings_us),
                ms(self.tail_us)
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn pass_line(
        up: f64,
        kind: &str,
        waited_ms: u64,
        due_ms: Option<u64>,
        work_ms: u64,
        core_ms: u64,
        cpu_us: u64,
        majflt: i64,
        detail: &Detail,
    ) -> Option<String> {
        let late = due_ms.map(|due| waited_ms.saturating_sub(due));
        let slow = late.is_some_and(|l| l >= 50) || work_ms >= 50 || core_ms >= 20;
        slow.then(|| {
            let due = due_ms.map_or_else(|| "-".to_string(), |d| d.to_string());
            let late = late.map_or_else(|| "-".to_string(), |l| l.to_string());
            format!(
                "pass up={up:.3} msg={kind} waited_ms={waited_ms} due_ms={due} late_ms={late} work_ms={work_ms} core_ms={core_ms} cpu_us={cpu_us} majflt={majflt}{}",
                detail.text()
            )
        })
    }

    pub fn pass(
        kind: &str,
        waited: std::time::Duration,
        due: Option<std::time::Duration>,
        work: std::time::Duration,
        core: std::time::Duration,
        usage: ((u64, i64), (u64, i64)),
        detail: &Detail,
    ) {
        let ((cpu0, flt0), (cpu1, flt1)) = usage;
        if let Some(line) = pass_line(
            uptime(),
            kind,
            waited.as_millis() as u64,
            due.map(|d| d.as_millis() as u64),
            work.as_millis() as u64,
            core.as_millis() as u64,
            cpu1.saturating_sub(cpu0),
            (flt1 - flt0).max(0),
            detail,
        ) {
            eprintln!("{line}");
        }
    }
}

/// `--demo`: the phone's song is paused, or another source plays.
static DEMO_PHONE_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The sample data's pairing request (0: none); a new number is a new request.
static DEMO_PAIRING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Where a helper thread wakes the `--core` loop (`Msg::Redraw`).
static WAKE: std::sync::Mutex<Option<std::sync::mpsc::Sender<core_link::Msg>>> =
    std::sync::Mutex::new(None);

struct FramebufferPlatform(Rc<MinimalSoftwareWindow>);
impl Platform for FramebufferPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

fn advance(ms: u64) {
    CLOCK.with(|clock| clock.set(clock.get() + Duration::from_millis(ms)));
    slint::platform::update_timers_and_animations();
}

/// One frame's time for timers and animations before a frame is drawn (the
/// home screen has no paging animation to wait for any more).
fn settle(_ui: &AppWindow) {
    advance(16);
}

fn icon_bytes(name: &str) -> Option<&'static [u8]> {
    embedded_icons::ICONS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, bytes)| *bytes)
}

fn icon(name: &str) -> slint::Image {
    icon_bytes(name)
        .and_then(|bytes| slint::Image::load_from_svg_data(bytes).ok())
        .unwrap_or_default()
}

/// Rasterise an SVG once, at the size it is drawn, with Slint's own path
/// (`ImageInner::render_to_buffer`, resvg underneath).
fn rasterise_svg(bytes: &[u8], width: u32, height: u32) -> Option<i_slint_core::graphics::SharedImageBuffer> {
    use i_slint_core::graphics::{ImageInner, euclid};
    if width == 0 || height == 0 {
        return None;
    }
    let image = slint::Image::load_from_svg_data(bytes).ok()?;
    let inner: &ImageInner = (&image).into();
    inner.render_to_buffer(Some(euclid::size2(width, height)))
}

/// Rasterise an SVG once at the size it is drawn. Slint's software renderer
/// re-renders an SVG source with resvg on every draw call that touches it, and
/// the full-page home backdrop is under every changed region: that was ~98% of
/// the render time of a focus move or page scroll (measured in emulation). A
/// bitmap of the same size is drawn from memory instead. The pixels are those
/// the renderer would produce itself: same rasteriser, same target size.
fn prerendered_svg(bytes: &[u8], width: u32, height: u32) -> Option<slint::Image> {
    use i_slint_core::graphics::SharedImageBuffer;
    Some(match rasterise_svg(bytes, width, height)? {
        // Fully opaque artwork is stored as RGB: the renderer copies opaque RGB
        // texels directly, while every RGBA texel goes through a blend.
        SharedImageBuffer::RGBA8Premultiplied(b) if b.as_slice().iter().all(|p| p.a == 255) => {
            let mut rgb = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(b.width(), b.height());
            for (out, p) in rgb.make_mut_slice().iter_mut().zip(b.as_slice()) {
                *out = slint::Rgb8Pixel::new(p.r, p.g, p.b);
            }
            slint::Image::from_rgb8(rgb)
        }
        SharedImageBuffer::RGBA8Premultiplied(b) => slint::Image::from_rgba8_premultiplied(b),
        SharedImageBuffer::RGBA8(b) => slint::Image::from_rgba8(b),
        SharedImageBuffer::RGB8(b) => slint::Image::from_rgb8(b),
        _ => return None,
    })
}

/// Ready-made pixels, produced at build time (`sh platform/p2000/build.sh art`,
/// and `p2000-art/prescale.py` for the raster artwork), so that the unit does no
/// SVG rasterisation and no PNG inflate before its first frame.
///
/// File layout (`*.omart`, little endian): b"OMA1", width u32, height u32,
/// format u32 (0 = RGB8 opaque, 1 = RGBA8 premultiplied), box width u32, box
/// height u32 (the size asked for, which differs from the pixel size when the
/// SVG's aspect ratio is kept inside a larger box), zero padding up to 64
/// bytes (so the pixels start on a cache line when the file does), then
/// width*height pixels, rows top to bottom. Opaque artwork is stored as RGB because the renderer
/// copies opaque RGB texels instead of blending them.
const OMART_HEADER: usize = 64;

/// Embed a `.omart` file in the executable's read-only data, aligned to a page.
macro_rules! omart {
    ($path:literal) => {{
        #[repr(C, align(4096))]
        struct Aligned<T: ?Sized>(T);
        static BYTES: &Aligned<[u8]> = &Aligned(*include_bytes!($path));
        &BYTES.0
    }};
}

/// Wrap baked pixels in a `slint::Image` without copying or converting them:
/// the image is a Slint static texture that points into the executable's
/// read-only data (the same representation `SLINT_EMBED_TEXTURES` produces),
/// so memory is only touched when the renderer draws it. Returns `None` if the
/// file is malformed or was baked for a different box size, in which case the
/// caller renders or decodes at run time instead.
fn baked_image(bytes: &'static [u8], box_width: u32, box_height: u32) -> Option<slint::Image> {
    use i_slint_core::graphics::{
        ImageInner, StaticTexture, StaticTextures, TexturePixelFormat, euclid,
    };
    use i_slint_core::slice::Slice;
    if bytes.len() < OMART_HEADER || &bytes[..4] != b"OMA1" {
        return None;
    }
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let (width, height) = (word(4), word(8));
    let format = match word(12) {
        0 => TexturePixelFormat::Rgb,
        1 => TexturePixelFormat::RgbaPremultiplied,
        _ => return None,
    };
    if word(16) != box_width || word(20) != box_height || width == 0 || height == 0 {
        return None;
    }
    if bytes.len() != OMART_HEADER + width as usize * height as usize * format.bpp() {
        return None;
    }
    // One texture covering the whole image; these few bytes of bookkeeping
    // live for the life of the process, like the image itself.
    let textures: &'static [StaticTexture] = Box::leak(Box::new([StaticTexture {
        rect: euclid::rect(0, 0, width as i32, height as i32),
        format,
        color: 0,
        index: OMART_HEADER,
    }]));
    let image: &'static StaticTextures = Box::leak(Box::new(StaticTextures {
        size: euclid::size2(width, height),
        original_size: euclid::size2(width, height),
        data: Slice::from_slice(bytes),
        textures: Slice::from_slice(textures),
    }));
    Some(slint::Image::from(ImageInner::StaticTextures(image)))
}

/// Serialise a rendered buffer in the `*.omart` layout.
fn omart_bytes(
    buffer: i_slint_core::graphics::SharedImageBuffer,
    box_size: (u32, u32),
) -> Option<Vec<u8>> {
    use i_slint_core::graphics::SharedImageBuffer;
    let (width, height, format, pixels): (u32, u32, u32, Vec<u8>) = match buffer {
        SharedImageBuffer::RGBA8Premultiplied(b) if b.as_slice().iter().all(|p| p.a == 255) => (
            b.width(),
            b.height(),
            0,
            b.as_slice().iter().flat_map(|p| [p.r, p.g, p.b]).collect(),
        ),
        SharedImageBuffer::RGBA8Premultiplied(b) => (
            b.width(),
            b.height(),
            1,
            b.as_slice().iter().flat_map(|p| [p.r, p.g, p.b, p.a]).collect(),
        ),
        _ => return None,
    };
    let mut out = Vec::with_capacity(OMART_HEADER + pixels.len());
    out.extend_from_slice(b"OMA1");
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&format.to_le_bytes());
    out.extend_from_slice(&box_size.0.to_le_bytes());
    out.extend_from_slice(&box_size.1.to_le_bytes());
    out.resize(OMART_HEADER, 0);
    out.extend_from_slice(&pixels);
    Some(out)
}

/// The home screen's vector artwork and the size this window draws each at.
struct ArtJob {
    /// Name of the baked file, `p2000-art/svg-<name>.omart`.
    name: &'static str,
    svg: &'static [u8],
    width: u32,
    height: u32,
}

/// Baked SVG renderings, matching `art_jobs` by name. Regenerate them with
/// `sh platform/p2000/build.sh art` after changing the SVGs or the geometry.
static BAKED_SVG: &[(&str, &[u8])] = &[
    ("emblem", omart!("p2000-art/svg-emblem.omart")),
    ("preview-emblem", omart!("p2000-art/svg-preview-emblem.omart")),
];

/// Baked art that is not on the home page, left out of the start-up readahead.
const LATE_ART: &[&str] = &["preview-emblem"];

/// The large emblem is the Settings preview of pages without an illustration,
/// which the renderer's SVG cache does not keep (too many pixels), so as an
/// SVG it would be rasterised again on every frame that shows it.
fn art_jobs(ui: &AppWindow) -> Vec<ArtJob> {
    let scale = ui.window().scale_factor();
    // The renderer rasterises at the drawn rectangle's rounded edges and keeps
    // the SVG's aspect ratio inside it; for these sizes at the supported
    // positions that is the whole-pixel part of the logical size.
    let px = |length: f32| (length * scale + 0.001).floor() as u32;
    let art = ui.global::<Art>();
    let emblem = px(art.get_emblem_size());
    let preview = px(ui.get_settings_preview_size());
    vec![
        ArtJob {
            name: "emblem",
            svg: include_bytes!("../ui/assets/emblem.svg"),
            width: emblem,
            height: emblem,
        },
        ArtJob {
            name: "preview-emblem",
            svg: include_bytes!("../ui/assets/emblem.svg"),
            width: preview,
            height: preview,
        },
    ]
}

/// The image for one job: the baked pixels if they were made for this size,
/// otherwise rasterised now (any other window size than 1280x480).
fn art_image(job: &ArtJob) -> Option<slint::Image> {
    let baked = BAKED_SVG
        .iter()
        .find(|(name, _)| *name == job.name)
        .and_then(|(_, bytes)| baked_image(bytes, job.width, job.height));
    let how = if baked.is_some() { "baked" } else { "rasterised at run time" };
    let image = baked.or_else(|| prerendered_svg(job.svg, job.width, job.height));
    if trace::enabled() {
        trace::mark_detail(&format!("art {}", job.name), how);
    }
    image
}

/// Replace the home screen's vector artwork (the `Art` global) with bitmaps at
/// the size this window draws them: baked at build time when the window is the
/// P2000's 1280x480, rendered now otherwise. The window size is fixed for the
/// life of this binary; a resize would need this called again.
fn prerender_art(ui: &AppWindow) {
    let art = ui.global::<Art>();
    let jobs = art_jobs(ui);
    let image = |name: &str| jobs.iter().find(|j| j.name == name).and_then(art_image);
    if let Some(image) = image("emblem") {
        art.set_emblem(image);
    }
    if let Some(image) = image("preview-emblem") {
        art.set_preview_emblem(image);
    }
}

/// The phone logos, Home's picture and the font this machine had at build time (`build.rs`).
mod logos {
    include!(concat!(env!("OUT_DIR"), "/logos.rs"));
}

/// The phones with their logos, and Home's picture, where the build has them;
/// otherwise the plain icons of the `Art` global and the emblem stay.
/// One of the local pictures, decoded.
fn load(bytes: Option<&[u8]>) -> Option<image::RgbaImage> {
    image::load_from_memory(bytes?)
        .inspect_err(|e| eprintln!("openp2000-ui: a local picture does not decode: {e}"))
        .ok()
        .map(|image| image.into_rgba8())
}

/// Home's picture: the car chosen in Settings > Car, the sports car on the tyres chosen there.
/// Made once at the size it is drawn, as the renderer scales without smoothing.
fn set_home_picture(ui: &AppWindow) {
    let sports = car_picture::current() == Picture::Sports;
    tyres::set_available(sports && logos::HOME_SUMMER.is_some() && logos::HOME_WINTER.is_some());
    let bytes = match (car_picture::current(), tyres::current()) {
        (Picture::Sedan, _) => logos::HOME_SEDAN,
        (Picture::Sports, tyres::Tyres::Summer) => logos::HOME_SUMMER,
        (Picture::Sports, tyres::Tyres::Winter) => logos::HOME_WINTER,
        (Picture::None, _) => None,
    };
    let art = ui.global::<Art>();
    let image = load(bytes).filter(|i| i.width() > 0);
    let opaque = image.as_ref().is_some_and(|i| i.pixels().all(|p| p.0[3] == 255));
    art.set_home_opaque(opaque);
    let width = (art.get_home_width() * ui.window().scale_factor()).round() as u32;
    let image = image.map(|image| {
        let height = (image.height() * width + image.width() / 2) / image.width();
        if image.dimensions() == (width, height) {
            return picture(&image, None);
        }
        // (a studio's dark ground ends at the screen's edges only on the screen it is made for)
        picture(&if opaque { faded(image) } else { image }, Some((width, height)))
    });
    art.set_home(image.unwrap_or_default());
}

/// A picture whose edges go over into what is behind it.
fn faded(mut image: image::RgbaImage) -> image::RgbaImage {
    let (width, height) = image.dimensions();
    let share = |at: u32, size: u32| (at.min(size - 1 - at) as f32 / (size as f32 * 0.12)).min(1.0);
    for (x, y, p) in image.enumerate_pixels_mut() {
        let part = share(x, width) * share(y, height);
        p.0[3] = (255.0 * part * part * (3.0 - 2.0 * part)) as u8;
    }
    image
}

fn set_logos(ui: &AppWindow) {
    let art = ui.global::<Art>();
    let bar = (art.get_bar_icon() * ui.window().scale_factor()).round() as u32;
    let none = slint::Color::default();
    if let Some(image) = load(logos::CARPLAY) {
        art.set_carplay_bar(picture(&image, Some((bar, bar))));
        art.set_bar_lines(false);
        art.set_carplay(picture(&image, None));
        art.set_carplay_tint(none);
    }
    if let Some(image) = load(logos::ANDROID_AUTO) {
        art.set_android_auto_bar(picture(&image, Some((bar, bar))));
        art.set_bar_lines(false);
        art.set_android_auto(picture(&image, None));
        art.set_android_auto_tint(none);
    }
    set_home_picture(ui);
}

/// A decoded picture for Slint; `size`: made that width and height first, with
/// the colours weighted by their alpha, so transparent edges get no dark rim.
fn picture(image: &image::RgbaImage, size: Option<(u32, u32)>) -> slint::Image {
    let mut image = image.clone();
    for p in image.pixels_mut() {
        let a = u16::from(p.0[3]);
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    if let Some((width, height)) = size {
        image = image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle);
    }
    let (width, height) = image.dimensions();
    slint::Image::from_rgba8_premultiplied(slint::SharedPixelBuffer::clone_from_slice(image.as_raw(), width, height))
}

/// The flat look's weights (`ui/assets/theme.conf`), and the local font in place
/// of Roboto, where the build has one.
/// Characters it lacks come from the other fonts, as Roboto's do.
fn set_font(ui: &AppWindow) {
    use slint::fontique_012::fontique::Blob;
    let theme = ui.global::<Theme>();
    let [text, strong, bold] = logos::FONT_WEIGHTS;
    theme.set_weight_text(text);
    theme.set_weight_strong(strong);
    theme.set_weight_bold(bold);
    let mut collection = slint::fontique_012::shared_collection();
    let mut family = None;
    for &bytes in logos::FONTS {
        let fonts = collection.register_fonts(Blob::new(std::sync::Arc::new(bytes)), None);
        family = fonts.first().map(|(id, _)| *id).or(family);
    }
    if let Some(name) = family.and_then(|id| collection.family_name(id).map(slint::SharedString::from)) {
        theme.set_font(name);
    }
}

/// `--bake-art DIR`: rasterise the home artwork for this window size and write
/// it as `DIR/svg-<name>.omart` (see `baked_image`). Run by
/// `sh platform/p2000/build.sh art`, never on the unit.
fn bake_art(ui: &AppWindow, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    for job in art_jobs(ui) {
        let buffer = rasterise_svg(job.svg, job.width, job.height)
            .ok_or_else(|| format!("cannot rasterise {}", job.name))?;
        let bytes = omart_bytes(buffer, (job.width, job.height)).ok_or_else(|| format!("unsupported buffer for {}", job.name))?;
        std::fs::write(dir.join(format!("svg-{}.omart", job.name)), bytes)?;
        println!("baked svg-{}.omart for a {}x{} box", job.name, job.width, job.height);
    }
    Ok(())
}

/// Ask the kernel to start reading the baked pixels from the executable now.
/// They are drawn straight from the file mapping, so otherwise the first
/// render takes a page fault per few pages, in a random order, on flash. This
/// is a hint (asynchronous readahead): it never waits and never fails the
/// start-up.
fn prefetch_baked_art() {
    #[cfg(target_os = "linux")]
    for bytes in BAKED_SVG.iter().filter(|(name, _)| !LATE_ART.contains(name)).map(|(_, b)| *b) {
        // The pixels are page aligned (see `omart!`); round the length up.
        let len = bytes.len().div_ceil(4096) * 4096;
        // SAFETY: a hint on memory this process owns; MADV_WILLNEED changes no contents.
        unsafe {
            libc::madvise(bytes.as_ptr() as *mut libc::c_void, len, libc::MADV_WILLNEED);
        }
    }
    trace::mark("madvise(WILLNEED) on baked art");
}

/// Home's first entry: what the active session (core's name for it) runs.
fn phone_name(session: &str) -> &'static str {
    match session {
        "carplay" => "CarPlay",
        "androidauto" => "Android Auto",
        _ => "Phone",
    }
}

/// The projection page's icon. It is SVG, parsed when loaded, and is not
/// drawn on the home page, so the first frame does not wait for it: it is set
/// after that frame is on screen (or before the checks run).
fn set_late_icons(ui: &AppWindow) {
    ui.set_projection_icon(icon("CropPortraitOutlined"));
    {
        let icons = ui.global::<Icons>();
        icons.set_back(icon("ArrowBackIosOutlined"));
        // As thin as the arrows of the top row.
        icons.set_forward(icon("ChevronRight"));
        icons.set_up(icon("ExpandLess"));
        icons.set_down(icon("ExpandMore"));
        icons.set_home(icon("HomeOutlined"));
        icons.set_check(icon("Check"));
        icons.set_folder(icon("FolderOutlined"));
        icons.set_radio(icon("RadioOutlined"));
        icons.set_airplay(icon("TvOutlined"));
        if icon_bytes("film").is_some() {
            icons.set_film(icon("film"));
        }
        icons.set_previous(icon("SkipPrevious"));
        icons.set_play(icon("PlayArrow"));
        icons.set_pause(icon("Pause"));
        icons.set_next(icon("SkipNext"));
    }
    trace::mark("projection icon (svg parse)");
}

/// The page a home tile opens. The tiles are routed by what they are, not by
/// where they are: the order on screen is `AppWindow.home-tiles`.
fn tile_page(tile: HomeTile) -> Page {
    match tile {
        HomeTile::Phone => Page::Projection,
        HomeTile::Media => Page::Media,
        HomeTile::Settings | HomeTile::Vehicle => Page::Settings,
    }
}

/// The home tile at a knob focus position, if there is one.
fn home_tile(ui: &AppWindow, index: i32) -> Option<HomeTile> {
    usize::try_from(index).ok().and_then(|i| ui.get_home_tiles().row_data(i))
}

fn merge(into: &mut Value, patch: Value) {
    match patch {
        Value::Object(fields) => {
            if !into.is_object() {
                *into = json!({});
            }
            for (key, value) in fields {
                merge(&mut into[&key], value);
            }
        }
        value => *into = value,
    }
}

/// "Automatic on reverse gear" (core's `autoSwitchOnReverse`, as the
/// settings pages show it: core's configuration, or what was changed here
/// without a core). On when nothing says otherwise, as core's default.
/// Music down in reverse gear (Settings > Car > Music in reverse), whether the
/// reverse view is shown or not. `told` is what this core was last told: a new
/// one hears it again, also that the car is not in reverse.
fn tell_reverse_volume(core: Option<&livi_core_client::Client>, gear: bool, told: &mut Option<f64>) {
    let Some(core) = core else { return };
    let level = reverse_volume::level(gear);
    if *told != Some(level) {
        core.act(Action::ReverseVolume { level });
        *told = Some(level);
    }
}

/// Writes the colours of all layers: the menus, the gauges, the phone and the camera. Only on the real
/// display; one that refuses them keeps the picture it has.
fn show_picture(picture: picture::Picture) {
    FRAMEBUFFER.with(|fb| {
        if let Some(fb) = fb.borrow().as_ref()
            && let Err(e) = fb.set_registers(&picture.registers())
        {
            println!("[ui] picture: the display refused it: {e}");
        }
    });
}

fn reverse_auto(c: &Controller) -> bool {
    c.state["config"]["autoSwitchOnReverse"].as_bool().unwrap_or(true)
}

/// The Media page's knob stops: the back chevron, previous, play/pause, next.
const MEDIA_STOPS: i32 = 4;

struct Controller {
    // Built on first use: the schema is only needed once Settings is opened.
    settings: std::cell::OnceCell<Settings>,
    route: Vec<usize>,
    /// The small panel: the focus and the scroll position of each page above the open one.
    trail: Vec<(i32, f32)>,
    /// `--check` only: the small panel's pages start on Back, without the Home stop, as the
    /// wide one's do, so that the same checks go through both. `small_order_checks` is without.
    from_back: bool,
    /// The route's length on the page a Home tile opened: Back there leads Home,
    /// not to the settings page above it.
    entry: usize,
    rows: Vec<Row>,
    state: Value,
    held: HashSet<String>,
    pressed: u64,
    released: u64,
    activations: u64,
    unavailable_actions: u64,
    /// `--core`, while connected: the settings pages show core's state and
    /// what the user changes goes to core (`core_state`).
    core: Option<livi_core_client::Client>,
    status: core_state::Status,
    artwork: artwork::Loader,
    /// A new session waits for its picture: the cover is not decoded for a
    /// page that is about to be covered (set by the `--core` loop).
    art_hold: bool,
    /// What the pass in progress spent its time on (frame log).
    detail: frame_log::Detail,
    /// The Media page's commands in order (`--check`), whether core got them or not.
    media_sent: Vec<MediaControl>,
    /// Restarts the whole unit (`/bin/p2000-restart`, `OPENP2000_RESTART`); none: core restarts.
    restart_tool: Option<PathBuf>,
    /// The first-start setup while it is open (`setup`), and what it shows
    /// about the Wi-Fi once a country has been chosen.
    setup: Option<setup::Flow>,
    setup_table: Vec<wifi_country::Country>,
    /// The step and list whose rows are drawn, and the rows.
    setup_rows: Option<(setup::Step, usize)>,
    /// What the MCU has said it can do, whether the driver accepted it or not.
    mcu: telemetry_setting::Mcu,
    /// Which one it is (`cardata::build`), empty until it speaks.
    mcu_build: String,
    /// It can also ask the car for its fault codes (`faults::fitted`).
    mcu_asks: bool,
    /// The build of the fault codes' rows that `settings` has, and what the driver asked for there.
    faults_built: (u32, &'static str),
    faults_ask: Option<faults_setting::Ask>,
    /// The drive recorder and its pages.
    drives: drives::Recorder,
    /// The small panel: the car's values, once the MCU has said that it passes them on.
    porsche: Option<porsche::Porsche>,
    porsche_page: porsche::Page,
    drive_pages: drives_ui::Pages,
    /// The setup was put off: it does not open again in this start.
    setup_later: bool,
    /// Settings > System > Setup's "Run again" was pushed (`first_setup::take`).
    setup_again: bool,
    /// A country chosen in this run of the setup, not yet applied.
    setup_chosen: Option<String>,
    /// The Wi-Fi switch's answer (`p2000-wifi-country apply`), from its thread.
    wifi_apply: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// The band the chosen country gets ("5 GHz"), for the Done step.
    setup_band: String,
    /// The clock as the top bar shows it, and the phone's last offset.
    clock: (String, Option<i32>),
    /// A phone's pairing request while it is shown (`pairing`), the page it
    /// covers, and the last request answered here (not shown again while
    /// core still has it open).
    pairing: Option<pairing::Prompt>,
    pairing_over: Option<Page>,
    pairing_answered: Option<u32>,
    /// Settings > Phones: the phone page open, the "Forget …?" shown, the
    /// focus to return to when it is cancelled, and the actions sent from
    /// the page (`--check` and tests read them; core gets them).
    phones: phones::Phones,
    forget: Option<phones::Confirm>,
    forget_focus: i32,
    phone_actions: Vec<Action>,
    /// The Media page's sources (`media`, `media_ui`).
    media: media_ui::Shown,
    /// The latest touch on the phone's picture, until the `--core` loop (or
    /// a check) takes it.
    phone_touch: Option<Input>,
    /// The touch panel's calibration while it is open, what a button on
    /// Settings > System > Touchscreen asked for, and a matrix the loop is to give
    /// its `Touch` (`Some(None)`: the default).
    calibration: Option<calibrate::Calibration>,
    touch_ask: Option<touch_panel::Ask>,
    /// Another car or other tyres were chosen; Home's picture is not changed yet.
    picture_new: bool,
    /// When the gauges' page was drawn last.
    gauges_drawn: Option<std::time::Instant>,
    /// Since when a wheel button's row waits for its press.
    learn_since: Option<std::time::Instant>,
    touch_matrix: Option<Option<[f64; 6]>>,
}

impl Controller {
    /// The state the settings pages show without a core (with core's
    /// defaults for what this UI itself acts on: `autoSwitchOnReverse`).
    /// `OPENP2000_DEMO=1` (`openp2000_window --demo`): without a core, a phone
    /// with a track and a USB stick, to see the pages with something on them.
    fn demo_state() -> Option<Value> {
        if std::env::var("OPENP2000_DEMO").as_deref() != Ok("1") {
            return None;
        }
        let mut state = Self::stand_alone_state();
        let ask = DEMO_PAIRING.load(std::sync::atomic::Ordering::Relaxed);
        let playing = !DEMO_PHONE_PAUSED.load(std::sync::atomic::Ordering::Relaxed);
        if ask > 0 {
            state["interaction"] = json!({"kind":"pairing","id":ask,"name":"Demo phone","mac":"AA:00:00:00:00:01","passkey":123456});
        }
        merge(&mut state, json!({
            "devices": [
                {"id":"aa:00:00:00:00:01","name":"Demo phone","protocol":"androidauto","status":"active","session":1,"bluetooth":true},
                {"id":"aa:00:00:00:00:02","name":"Second phone","protocol":"carplay","status":"offline"},
            ],
            "nowPlaying": {"title":"A Rather Long Title of a Song","artist":"The Artist","album":"The Album","playing":playing},
            "library": {"volumes":[{"kind":"removable","path":"/media/usb/MUSIC"}]},
            "system": {"utcOffsetMinutes":60},
        }));
        Some(state)
    }

    fn stand_alone_state() -> Value {
        json!({"config":{"bindings":{},"darkMode":true,"autoSwitchOnReverse":true,"carPlayName":"OpenP2000","androidAutoName":"OpenP2000","wirelessAaEnabled":true,"wirelessCpEnabled":true},"system":{},"devices":[]})
    }

    fn new() -> Self {
        Self {
            settings: std::cell::OnceCell::new(),
            route: vec![],
            trail: vec![],
            from_back: false,
            entry: 0,
            rows: vec![],
            state: Self::stand_alone_state(),
            core: None,
            status: core_state::Status::default(),
            artwork: artwork::Loader::default(),
            art_hold: false,
            detail: frame_log::Detail::default(),
            media_sent: Vec::new(),
            restart_tool: restart_tool(),
            setup: None,
            setup_table: Vec::new(),
            setup_rows: None,
            mcu: telemetry_setting::Mcu::Silent,
            mcu_build: String::new(),
            mcu_asks: false,
            faults_built: (0, ""),
            faults_ask: None,
            drives: drives::Recorder::default(),
            porsche: None,
            porsche_page: porsche::Page::default(),
            drive_pages: drives_ui::Pages::default(),
            setup_later: false,
            setup_again: false,
            setup_chosen: None,
            wifi_apply: std::sync::Arc::default(),
            setup_band: String::new(),
            clock: (String::new(), None),
            pairing: None,
            pairing_over: None,
            pairing_answered: None,
            phones: phones::Phones,
            forget: None,
            forget_focus: 0,
            phone_actions: Vec::new(),
            media: media_ui::Shown::default(),
            phone_touch: None,
            calibration: None,
            touch_ask: None,
            picture_new: false,
            gauges_drawn: None,
            learn_since: None,
            touch_matrix: None,
            held: HashSet::new(),
            pressed: 0,
            released: 0,
            activations: 0,
            unavailable_actions: 0,
        }
    }

    fn settings(&self) -> &Settings {
        self.settings.get_or_init(|| Settings::new(schema()).with_facts(about_facts()))
    }

    /// The MCU has said what it can do: the pages are built with the gauges' row.
    fn telemetry_fitted(&mut self, ui: &AppWindow) {
        // Home's Vehicle comes and goes with the car's fault codes and the drive recorder; the focus
        // stays on its entry.
        let (had, has) = (ui.get_home_vehicle(), faults_setting::has_vehicle());
        ui.set_home_recording(drives_setting::recording());
        if had != has {
            let f = ui.global::<Focus>();
            let on = home_tile(ui, f.get_main_index()).filter(|_| ui.get_page() == Page::Home);
            ui.set_home_vehicle(has);
            if let Some(tile) = on {
                let at = ui.get_home_tiles().iter().position(|t| t == tile);
                f.set_main_index(at.unwrap_or(0) as i32);
            }
        }
        self.settings = std::cell::OnceCell::new();
        self.redraw_settings(ui);
    }

    /// The gauges' room beside CarPlay, as the switch, the MCU and the driving
    /// side want it. `sure`: an MCU that has not spoken by now has no car data.
    fn arrange_telemetry(&mut self, sure: bool) {
        if self.core.is_some() && (sure || telemetry_setting::on() || !telemetry_setting::wished()) {
            let changes = telemetry_setting::arrange(&self.state["config"]);
            if !changes.is_empty() {
                self.change(changes);
            }
        }
    }

    fn change(&mut self, changes: impl IntoIterator<Item = Change>) {
        // The Car Setting page (vehicle settings file + MCU), not core's configuration.
        let changes = livi_ui_model::settings::car_setting::take(changes.into_iter().collect(), || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // The Equalizer page (the MCU's DSP): saved here, sent only when sending is enabled.
        let changes = livi_ui_model::settings::dsp_eq::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // Settings > Audio > Overall volume (the same chip), likewise.
        let changes = overall_volume::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // Settings > Car > Camera format: a file for the next start.
        let changes = camera_format::take(changes);
        // Its size and shape: the same file, and the running driver.
        let changes = camera_view::take(changes);
        // The microphone boost: a file the next call reads.
        let changes = mic_boost::take(changes);
        // Settings > Car > Music in reverse: a file; core hears of it in `tell_reverse_volume`.
        let changes = reverse_volume::take(changes);
        // Settings > Screen, brightness, contrast and saturation: a file and the display's registers.
        let (changes, colours) = picture::take(changes);
        if let Some(colours) = colours {
            show_picture(colours);
        }
        // Settings > Car > Telemetry: a file; core hears of it in `arrange_telemetry`.
        let changes = telemetry_setting::take(changes);
        if drives_setting::delete_asked() {
            self.drives.forget();
        }
        // Vehicle > Fault codes: the `--core` loop asks the car (`faults::Asker`).
        let (changes, ask) = faults_setting::take(changes);
        self.faults_ask = ask.or(self.faults_ask);
        // The Web interface switch (the unit's own file and service), likewise.
        let changes = livi_ui_model::settings::web_setting::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // OpenP2000 SSH access (p2000-ssh, or a fake one through OPENP2000_SSH_HELPER).
        let changes = livi_ui_model::settings::ssh_access::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // Settings > System > Setup's "Run again": this UI's, never core's.
        let (changes, again) = first_setup::take(changes);
        self.setup_again |= again;
        // Settings > Car > Home picture and Tyres: likewise; `settings_screen` shows it.
        let before = (car_picture::current(), tyres::current());
        let changes = tyres::take(car_picture::take(changes));
        if (car_picture::current(), tyres::current()) != before {
            self.picture_new = true;
        }
        // Settings > System > Touchscreen: likewise.
        let (changes, ask) = touch_panel::take(changes);
        self.touch_ask = ask.or(self.touch_ask);
        // What the P2000 keeps across a power-off (a file of its own; core still gets the change).
        livi_ui_model::settings::kept::observe(&changes);
        for change in changes {
            // Shown at once; with a core its answer follows as a state patch.
            if let Change::Config(patch) = &change {
                merge(&mut self.state["config"], patch.clone());
            }
            match (&self.core, change) {
                (Some(core), change) => core.act(core_state::action_for(change)),
                (None, Change::Config(_)) => {}
                (None, Change::Act(_) | Change::DongleOn(_)) => self.unavailable_actions += 1,
            }
        }
    }

    /// Takes core's state for the settings pages (or the stand-alone state
    /// when core is gone) and its status for the home page. Returns whether
    /// what the settings pages read has changed.
    fn follow_core_state(&mut self, ui: &AppWindow) -> bool {
        // The state is read where it lies (it carries the cover as a long
        // text), so the client is lent out of `self` while it is followed.
        let core = self.core.take();
        let t = std::time::Instant::now();
        let changed = match &core {
            Some(core) => self.follow(ui, Some(&core.mirror().json)),
            None => self.follow(ui, Self::demo_state().as_ref()),
        };
        self.core = core;
        self.detail.state_us += t.elapsed().as_micros() as u64;
        changed
    }

    /// `follow_core_state` for a given state (`None`: no core); the
    /// artwork check feeds it a state of its own.
    fn follow(&mut self, ui: &AppWindow, core_state: Option<&Value>) -> bool {
        let (state, status) = match core_state {
            Some(state) => (core_state::settings_state(state), core_state::Status::of(state)),
            None => (Self::stand_alone_state(), core_state::Status::default()),
        };
        if status != self.status {
            let title = Some(status.title.as_str()).filter(|t| !t.is_empty());
            ui.set_track_title(title.unwrap_or("No media playing").into());
            ui.set_artist(status.artist.as_str().into());
            ui.set_album(status.album.as_str().into());
            ui.set_playing(status.playing);
            ui.set_phone_name(phone_name(&status.session).into());
            let links = ui.global::<Links>();
            links.set_phone(!status.phone.is_empty());
            links.set_bluetooth(status.bluetooth);
            links.set_usb(status.usb);
            let old = &self.status;
            let album_changed = status.album != old.album || (status.album.is_empty() && status.artist != old.artist);
            // Decoded only when the cover itself changed (`artwork::Tracker`).
            let none = Value::Null;
            // With the cover thread (`--core`) a new cover is only asked for here.
            let t = std::time::Instant::now();
            let update = self.artwork.update(core_state.unwrap_or(&none), status.artwork, album_changed);
            Self::apply_cover(ui, update);
            self.detail.cover_us += t.elapsed().as_micros() as u64;
            self.status = status;
        }
        if let Some(state) = core_state {
            self.carplay_before_airplay(state);
        }
        self.follow_pairing(ui, core_state);
        let changed = state != self.state;
        if changed {
            self.state = state;
        }
        changed
    }

    fn apply_cover(ui: &AppWindow, update: artwork::Update) {
        match update {
            artwork::Update::Keep => {}
            artwork::Update::Clear => {
                ui.set_has_artwork(false);
                ui.set_artwork(slint::Image::default());
            }
            artwork::Update::Show(cover) => {
                ui.set_artwork(cover.image());
                ui.set_has_artwork(true);
            }
        }
    }

    /// The cover thread's part, once a pass: a cover waiting for a page that
    /// shows it is handed over, and a decoded one is put on the screen. The
    /// cover is on every page but the phone's; not decoded while a new
    /// session waits for its picture either (`art_hold`).
    fn art_step(&mut self, ui: &AppWindow) {
        if !self.artwork.busy() {
            return;
        }
        let t = std::time::Instant::now();
        let visible = ui.get_page() != Page::Projection && !self.art_hold;
        if let Some((update, ms)) = self.artwork.step(visible) {
            Self::apply_cover(ui, update);
            self.detail.cover_worker_ms = Some(ms);
        }
        self.detail.cover_us += t.elapsed().as_micros() as u64;
    }

    /// Core's pairing request (`pairing`): shown over the page in front and
    /// closed when core closes it. Not over a phone's picture: CarPlay has the
    /// screen and the keys then, and the request is declined when the agent's
    /// wait runs out, as before. The setup, if open, waits behind it.
    fn follow_pairing(&mut self, ui: &AppWindow, core_state: Option<&Value>) {
        let Some(ask) = core_state.and_then(pairing::asked) else {
            self.pairing_answered = None;
            if self.pairing.is_some() {
                self.close_pairing(ui);
            }
            return;
        };
        let prompt = pairing::Prompt::new(&ask);
        let shown = self.pairing.as_ref().map(|p| p.id);
        if shown == Some(prompt.id) || self.pairing_answered == Some(prompt.id) {
            return;
        }
        if ui.get_page() == Page::Projection && ui.get_phone() == PhoneState::Streaming {
            return;
        }
        println!("[ui] pairing: a phone asks to pair, shown");
        self.media_drop_question(ui);
        self.media_covered(ui);
        // A "Forget …?" open is dropped (nothing forgotten); the request
        // covers the Phones page under it.
        if self.forget.take().is_some() && ui.get_page() == Page::Interaction {
            ui.set_page(Page::Settings);
        }
        if shown.is_none() {
            self.pairing_over = Some(ui.get_page());
        }
        self.pairing = Some(prompt);
        ui.global::<SetupState>().set_shown(false);
        ui.set_page(Page::Interaction);
        self.show_pairing(ui);
    }

    fn show_pairing(&self, ui: &AppWindow) {
        let Some(p) = &self.pairing else { return };
        show_interaction(ui, &p.view, p.focus);
    }

    /// The "Forget …?" of Settings > Phones, on the page a pairing request uses.
    fn show_forget(&self, ui: &AppWindow) {
        let Some(c) = &self.forget else { return };
        show_interaction(ui, &c.view, c.focus);
    }

    fn forget_outcome(&mut self, ui: &AppWindow, outcome: phones::Outcome) {
        match outcome {
            phones::Outcome::Nothing => {}
            phones::Outcome::Moved => self.show_forget(ui),
            phones::Outcome::Cancel => self.close_forget(ui, false),
            phones::Outcome::Forget(action) => {
                println!(
                    "[ui] {}",
                    match action {
                        Action::Restart => "restart asked for",
                        Action::ForgetAllDevices => "phones: forget all",
                        _ => "phones: forget one",
                    }
                );
                if action == Action::Restart && self.restart_unit() {
                    self.forget = Some(phones::Confirm::restarting());
                    return self.show_forget(ui);
                }
                self.phone_act(action);
                self.close_forget(ui, true);
            }
        }
    }

    /// Starts the restart tool; false without one. It does not come back: the unit goes down.
    /// If it ends all the same, that is said in the log and the screen can be left with Back.
    fn restart_unit(&mut self) -> bool {
        let Some(tool) = self.restart_tool.clone() else {
            return false;
        };
        std::thread::Builder::new()
            .name("restart".into())
            .spawn(move || {
                let out = std::process::Command::new(&tool)
                    .stdin(std::process::Stdio::null())
                    .status();
                eprintln!("[ui] the unit did not restart: {out:?}");
            })
            .is_ok()
    }

    /// Back to Settings > Phones: after a Forget on the list (core's next
    /// state shows the change), after a Cancel where it was.
    fn close_forget(&mut self, ui: &AppWindow, forgotten: bool) {
        self.forget = None;
        if ui.get_page() != Page::Interaction {
            return;
        }
        ui.set_page(Page::Settings);
        self.settings_screen(ui);
        self.enter_main(ui);
        if !forgotten {
            ui.global::<Focus>().set_main_index(self.forget_focus);
        }
    }

    /// A touch on the "Forget …?" buttons.
    fn forget_touch(&mut self, ui: &AppWindow, choice: usize) {
        let outcome = self.forget.as_ref().map_or(phones::Outcome::Nothing, |c| c.touch(choice));
        self.forget_outcome(ui, outcome);
    }

    /// An action of Settings > Phones: to core (kept for the checks).
    fn phone_act(&mut self, action: Action) {
        self.phone_actions.push(action.clone());
        match &self.core {
            Some(core) => core.act(action),
            None => self.unavailable_actions += 1,
        }
    }

    /// A touch on the phone's picture (x and y from 0 to 1): to core, which
    /// gives it to the phone in front.
    fn touch_phone(&mut self, phase: TouchPhase, x: f32, y: f32) {
        let place = |v: f32| f64::from(v.clamp(0.0, 1.0));
        let input = Input::Pointer {
            screen: CoreScreen::Main,
            points: vec![Point {
                id: 0,
                x: place(x),
                y: place(y),
                phase: match phase {
                    TouchPhase::Down => Phase::Down,
                    TouchPhase::Move => Phase::Move,
                    TouchPhase::Up => Phase::Up,
                    TouchPhase::Cancel => Phase::Cancel,
                },
            }],
        };
        if let Some(core) = &self.core {
            core.input(input.clone());
        }
        self.phone_touch = Some(input);
    }

    /// Whether the open settings page is Settings > Phones.
    fn on_phones(&self) -> bool {
        self.settings()
            .node(&self.route)
            .and_then(livi_ui_model::settings::node::Node::route_key)
            == Some(phones::ROUTE)
    }

    /// A question over the open settings page; Cancel returns to the row.
    fn ask(&mut self, ui: &AppWindow, confirm: phones::Confirm) {
        self.forget_focus = ui.global::<Focus>().get_main_index();
        self.forget = Some(confirm);
        ui.set_page(Page::Interaction);
        self.show_forget(ui);
    }

    /// Whether child `node` of the open page is LIVI's Restart System. Its page has no rows:
    /// the desktop UI restarts on opening it. Here the row asks first.
    fn is_restart(&self, node: usize) -> bool {
        let at: Vec<usize> = self.route.iter().copied().chain([node]).collect();
        self.settings()
            .node(&at)
            .and_then(livi_ui_model::settings::node::Node::route_key)
            == Some("restart")
    }

    /// A push or touch on row `index` of Settings > Phones.
    fn phones_step(&mut self, ui: &AppWindow, index: usize) {
        match self.phones.step(index, &self.state) {
            phones::Step::Nothing => {}
            phones::Step::Ask(confirm) => self.ask(ui, confirm),
            phones::Step::Show(id) => {
                self.phone_act(Action::SelectDevice { id });
                self.open_page(ui, Page::Projection);
            }
        }
    }
}

/// The unit's restart tool: `OPENP2000_RESTART`, else the initramfs's own if it is there.
fn restart_tool() -> Option<PathBuf> {
    match std::env::var_os("OPENP2000_RESTART") {
        Some(tool) => Some(PathBuf::from(tool)).filter(|t| !t.as_os_str().is_empty()),
        None => Some(PathBuf::from("/bin/p2000-restart")).filter(|t| t.exists()),
    }
}

/// A pairing request or a "Forget …?" on LIVI's interaction page.
fn show_interaction(ui: &AppWindow, v: &livi_ui_model::interaction::InteractionView, focus: usize) {
    let s = ui.global::<InteractionState>();
    s.set_title(v.title.as_str().into());
    s.set_message(v.message.as_str().into());
    s.set_code(v.code.as_str().into());
    s.set_has_progress(false);
    s.set_progress(0.0);
    s.set_detail(v.detail.as_str().into());
    s.set_hint(v.hint.as_str().into());
    s.set_alert(v.alert);
    let mut at = 0;
    let choices: Vec<InteractionChoice> = v
        .choices
        .iter()
        .map(|c| InteractionChoice {
            label: c.label.as_str().into(),
            outlined: c.outlined,
            enabled: c.enabled,
            focus_at: if c.enabled {
                at += 1;
                at - 1
            } else {
                -1
            },
        })
        .collect();
    s.set_choices(ModelRc::from(Rc::new(VecModel::from(choices))));
    let f = ui.global::<Focus>();
    f.set_editing(false);
    f.set_zone(FocusZone::Main);
    f.set_main_index(focus as i32);
}

impl Controller {
    /// The request is gone (answered, or closed by core): back to the page it covered.
    fn close_pairing(&mut self, ui: &AppWindow) {
        self.pairing = None;
        let back = self.pairing_over.take().unwrap_or(Page::Home);
        if ui.get_page() == Page::Interaction {
            if back == Page::Settings {
                ui.set_page(Page::Settings);
                self.settings_screen(ui);
                self.enter_main(ui);
            } else {
                self.open_page(ui, back);
            }
        }
        if let Some(flow) = &self.setup {
            ui.global::<SetupState>().set_shown(!flow.hidden);
        }
    }

    fn pairing_outcome(&mut self, ui: &AppWindow, outcome: pairing::Outcome) {
        match outcome {
            pairing::Outcome::Nothing => {}
            pairing::Outcome::Moved => self.show_pairing(ui),
            pairing::Outcome::Answer(action) => {
                if let Action::AnswerPairing { id, accept } = &action {
                    println!("[ui] pairing: {}", if *accept { "accepted" } else { "declined" });
                    self.pairing_answered = Some(*id);
                }
                match &self.core {
                    Some(core) => core.act(action),
                    None => eprintln!("openp2000-ui: no core to answer the pairing request"),
                }
                self.close_pairing(ui);
            }
        }
    }

    /// A touch on the pairing request's buttons.
    fn pairing_touch(&mut self, ui: &AppWindow, choice: usize) {
        if ui.global::<ReverseState>().get_shown() {
            return;
        }
        if self.pairing.is_none() && self.media.asking {
            return self.media_question_touch(ui, choice);
        }
        if self.pairing.is_none() {
            return self.forget_touch(ui, choice);
        }
        let outcome = self
            .pairing
            .as_ref()
            .map_or(pairing::Outcome::Nothing, |p| p.touch(choice));
        self.pairing_outcome(ui, outcome);
    }

    /// A settings helper thread is done (Car Setting, Equalizer, Web
    /// interface, SSH access): draw the open list or Equalizer graph again.
    fn redraw_settings(&mut self, ui: &AppWindow) {
        if self.setup.is_some() {
            self.show_setup(ui);
        }
        let kind = ui.global::<SettingsState>().get_kind();
        if ui.get_page() == Page::Settings && matches!(kind, ScreenKind::List | ScreenKind::Equalizer | ScreenKind::Slider) {
            self.settings_screen(ui);
            let f = ui.global::<Focus>();
            let last = (self.target_count(ui) - 1).max(0);
            if f.get_main_index() > last {
                f.set_main_index(last);
            }
        }
    }

    /// The wheel button that was pressed for the row that waits: without an action
    /// yet, the choice of one opens.
    fn button_learned(&mut self, ui: &AppWindow, button: buttons::Button) {
        telemetry_setting::learned(button);
        let next = self.settings().node(&self.route).and_then(|n| buttons::next(n, &telemetry_setting::wheel_buttons()));
        let Some(next) = next.filter(|_| ui.get_page() == Page::Settings) else {
            return self.redraw_settings(ui);
        };
        self.enter_child(ui, next);
    }

    /// Settings > Car > Wheel buttons or a page of it is on the screen.
    fn on_buttons(&self, ui: &AppWindow) -> bool {
        ui.get_page() == Page::Settings && self.settings().node(&self.route).is_some_and(buttons::is_own_page)
    }

    /// A row waits for its press only so long: then it says that none came, and the
    /// buttons are the radio's again.
    fn follow_learning(&mut self, ui: &AppWindow, now: std::time::Instant) {
        if !telemetry_setting::wheel_buttons().learning() {
            self.learn_since = None;
            return;
        }
        let Some(since) = self.learn_since else {
            self.learn_since = Some(now);
            let wake = redraw_later();
            let _ = std::thread::Builder::new().name("learn-wait".into()).spawn(move || {
                for wait in [SETTLE_FOR, LEARN_FOR - SETTLE_FOR + Duration::from_millis(100)] {
                    std::thread::sleep(wait);
                    wake();
                }
            });
            return;
        };
        if now.saturating_duration_since(since) >= LEARN_FOR {
            println!("[ui] wheel buttons: no press was heard");
            self.learn_since = None;
            telemetry_setting::unheard();
            self.redraw_settings(ui);
        }
    }

    /// Core's state has changed: draw the open settings page again if it
    /// shows any of it, keeping the focus on a row that still exists.
    fn core_state_changed(&mut self, ui: &AppWindow) {
        let changed = self.follow_core_state(ui);
        self.redraw_for_state(ui, changed);
    }

    /// The second half of `core_state_changed`, apart so that the loop can
    /// look for the host's picture between the two.
    fn redraw_for_state(&mut self, ui: &AppWindow, changed: bool) {
        if changed && ui.get_page() == Page::Settings {
            let t = std::time::Instant::now();
            self.settings_screen(ui);
            let f = ui.global::<Focus>();
            let last = (self.target_count(ui) - 1).max(0);
            if f.get_main_index() > last {
                f.set_main_index(last);
            }
            self.detail.settings_us += t.elapsed().as_micros() as u64;
        }
    }

    fn settings_screen(&mut self, ui: &AppWindow) {
        // Fault codes: the rows are what was read.
        let build = faults_setting::version();
        if std::mem::replace(&mut self.faults_built, build) != build {
            self.settings = std::cell::OnceCell::new();
        }
        if std::mem::take(&mut self.picture_new) {
            set_home_picture(ui);
            // (the Tyres row comes and goes with the sports car)
            self.settings = std::cell::OnceCell::new();
        }
        // SSH access: its status is read in the background while its page
        // is open (first, so that the first draw says "Checking…"); a
        // password made there is forgotten as soon as the page is left.
        if self.settings().node(&self.route).is_some_and(ssh_access::is_page) {
            ssh_access::refresh_if_stale(redraw_later());
        } else {
            ssh_access::forget();
        }
        // Web interface: the Wi-Fi password shown there is hidden again once the page is left.
        if !self.settings().node(&self.route).is_some_and(web_setting::is_page) {
            web_setting::forget_wifi();
        }
        // Wheel buttons: a row waits for its press only while its page is open.
        if !self.settings().node(&self.route).is_some_and(livi_ui_model::settings::buttons::of_one) {
            telemetry_setting::stop_learning();
        }
        let on_phones = self.on_phones();
        let on_media = self.settings().node(&self.route).and_then(livi_ui_model::settings::node::Node::route_key)
            == Some(media_ui::SETTINGS_ROUTE);
        let s = ui.global::<SettingsState>();
        // Every settings page has the back chevron as its first focus stop:
        // on a child page it goes one page up, on the main page to Home.
        s.set_can_back(true);
        s.set_show_apply(false);
        s.set_capture_open(false);
        // The drive recorder's pages have no rows of Settings.
        let key = self.settings().node(&self.route).and_then(livi_ui_model::settings::node::Node::route_key);
        let ours = [drives_setting::GAUGES, drives_setting::RECORD, drives_setting::DRIVES, drives_setting::TIMERS];
        if let Some(key) = ours.into_iter().find(|k| Some(*k) == key) {
            // (a page that is up and drawn again stays where it is)
            if s.get_kind() == ScreenKind::Drives && self.drive_pages.is(key) {
                return;
            }
            self.rows.clear();
            s.set_kind(ScreenKind::Drives);
            let now = std::time::Instant::now();
            self.drive_pages.open(ui, key, &mut self.drives, now);
            return self.drive_pages.show(ui, 0, &mut self.drives, now);
        }
        let Some(screen) = self
            .settings()
            .screen(&self.route, &self.state, &Strings::new("en"))
        else {
            self.route.clear();
            self.trail.clear();
            return self.settings_screen(ui);
        };
        match screen {
            Screen::List { title, mut rows, .. } => {
                if self.route.is_empty() {
                    // (it is Home's)
                    let list = self.settings();
                    rows.retain(|r| !list.node(&[r.node]).is_some_and(faults_setting::is_vehicle));
                }
                let (title, rows) = if on_phones {
                    self.phones.screen(title, rows, &self.state)
                } else if on_media {
                    (title, self.media_settings_rows(rows))
                } else {
                    (title, rows)
                };
                // The small panel says it in a card, as CarPlay's page does.
                let compact = ui.global::<Ui>().get_compact();
                let empty = on_phones
                    && compact
                    && rows.first().is_some_and(|r| r.label == phones::EMPTY);
                let (head, text) = phones::EMPTY.split_once(". ").filter(|_| empty).unwrap_or_default();
                s.set_empty_title(head.into());
                s.set_empty_text(text.into());
                s.set_title(title.into());
                s.set_kind(ScreenKind::List);
                s.set_icons(rows.iter().any(|r| r.icon.is_some()));
                self.rows = rows;
                // Read the saved curve on entry, never on each knob detent.
                if self.route.is_empty() && self.rows.iter().any(|row| row.label == "Audio") {
                    show_graph(&s, &dsp_eq::graph(&dsp_eq::load()));
                }
                // One knob stop per row, in order: the list scrolls to the row that has the
                // focus (SettingsView reveals the row a stop holds), so every row of a long
                // page (About) can be reached.
                s.set_focus_rows(ModelRc::from(Rc::new(VecModel::from(
                    (0..self.rows.len() as i32).collect::<Vec<_>>(),
                ))));
                s.set_rows(ModelRc::from(Rc::new(VecModel::from(
                    self.rows
                        .iter()
                        .enumerate()
                        .map(|(i, row)| {
                            let mut data = row_data(row, i as i32);
                            // Connections: not the phone of the row below it.
                            if compact && row.icon == Some("SmartphoneOutlined") {
                                data.icon = icon("LinkOutlined");
                            }
                            // Phones' rows are drawn as buttons, "Forget" on each phone
                            // (`phones_step` acts).
                            if on_phones && row.kind == ModelRowKind::Button {
                                data.kind = RowKind::Button;
                                if compact {
                                    match row.button.as_str() {
                                        phones::FORGET => data.button_icon = icon("DeleteOutlined"),
                                        phones::SHOW => data.button_icon = icon("OpenInFull"),
                                        _ => data.wide_button = true,
                                    }
                                    data.has_button_icon = !data.wide_button;
                                }
                            }
                            data
                        })
                        .collect::<Vec<_>>(),
                ))));
            }
            Screen::Select { title, options } => {
                // Preview only. Selection still goes through the existing DSP model.
                if title == "Preset" {
                    let curves: Vec<slint::SharedString> = options.iter().map(|choice| {
                        dsp_eq::PRESETS.iter()
                            .find(|(_, label, _)| *label == choice.label.as_str())
                            .and_then(|(id, _, _)| dsp_eq::preset_gains(id))
                            .map(|g| dsp_eq::curve(&g).into())
                            .unwrap_or_else(|| s.get_eq_curve())
                    }).collect();
                    s.set_preset_curves(ModelRc::from(Rc::new(VecModel::from(curves))));
                }
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Select);
                s.set_picks(ModelRc::from(Rc::new(VecModel::from(
                    options
                        .into_iter()
                        .map(|p| PickData {
                            label: p.label.into(),
                            selected: p.selected,
                        })
                        .collect::<Vec<_>>(),
                ))));
            }
            Screen::Number {
                title,
                value,
                min,
                max,
                step,
                text,
            } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Number);
                s.set_number_value(value as f32);
                s.set_number_step(step as f32);
                s.set_number_text(text.into());
                s.set_number_has_min(min.is_some());
                s.set_number_has_max(max.is_some());
                s.set_number_min(min.unwrap_or(0.0) as f32);
                s.set_number_max(max.unwrap_or(0.0) as f32);
            }
            Screen::Slider { title, level, text } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Slider);
                s.set_level(level);
                s.set_level_text(text.into());
            }
            Screen::Text {
                title,
                value,
                max_len,
                ..
            } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Text);
                s.set_text_value(value.into());
                s.set_text_max(max_len.unwrap_or(64) as i32);
            }
            Screen::Color { title, .. }
            | Screen::Custom { title, .. }
            | Screen::Calibration { title, .. }
            | Screen::Wheels { title, .. } => {
                self.rows.clear();
                s.set_title(title.into());
                s.set_kind(ScreenKind::Pending);
                s.set_pending_name("No hardware service connected".into());
            }
            Screen::Equalizer { title, graph } => {
                self.rows.clear();
                s.set_title(title.into());
                show_graph(&s, &graph);
                s.set_kind(ScreenKind::Equalizer);
            }
        }
    }

    /// The knob on the Equalizer graph (`dsp_eq::knob`): turning moves
    /// between Preset, Reset and the bands, or sets the band being adjusted.
    fn equalizer_knob(&mut self, ui: &AppWindow, input: dsp_eq::Knob) {
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        let nav = dsp_eq::Nav {
            index: f.get_main_index().max(0) as usize,
            adjusting: f.get_editing(),
        };
        let (nav, step) = dsp_eq::knob(nav, input);
        f.set_main_index(nav.index as i32);
        f.set_editing(nav.adjusting);
        match step {
            dsp_eq::Step::Nothing => {}
            dsp_eq::Step::Gain(band, steps) => {
                if let Some(change) = dsp_eq::step_gain(&dsp_eq::load().gains(), band, steps) {
                    self.change([change]);
                    self.settings_screen(ui);
                }
            }
            dsp_eq::Step::Open(child) => self.open_child(ui, child),
            dsp_eq::Step::Leave => self.back(ui),
        }
    }

    /// Touch on the Equalizer graph: a band touched (selected), dragged to a
    /// height (0 top, 1 bottom: set to the value drawn there).
    fn equalizer_touch(&mut self, ui: &AppWindow, band: usize, y: Option<f32>) {
        if ui.global::<SettingsState>().get_kind() != ScreenKind::Equalizer || band >= dsp_eq::BANDS {
            return;
        }
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_editing(false);
        f.set_main_index(dsp_eq::stop_index(dsp_eq::Stop::Band(band)) as i32);
        if let Some(y) = y
            && let Some(change) = dsp_eq::set_gain(
                &dsp_eq::load().gains(),
                band,
                dsp_eq::gain_at(f64::from(y)).into(),
            )
        {
            self.change([change]);
            self.settings_screen(ui);
        }
    }

    /// A finger on the slider of the open page.
    fn slider_touch(&mut self, ui: &AppWindow, level: f32) {
        if ui.global::<SettingsState>().get_kind() == ScreenKind::Slider {
            self.change(self.settings().level(&self.route, None, level));
            self.settings_screen(ui);
        }
    }

    /// Opens a child page of the open page (the Equalizer's Preset and Reset).
    fn open_child(&mut self, ui: &AppWindow, child: usize) {
        if self.settings().opens(&self.route, child) {
            self.enter_child(ui, child);
        }
    }

    /// The small panel's order: a page starts on its first item, before it are Home and Back,
    /// and the way back leads to where the page was left.
    fn small_order(&self, ui: &AppWindow) -> bool {
        ui.global::<Ui>().get_compact() && !self.from_back
    }

    /// The open page's child `node`, from its top.
    fn enter_child(&mut self, ui: &AppWindow, node: usize) {
        let s = ui.global::<SettingsState>();
        self.trail.push((ui.global::<Focus>().get_main_index(), s.get_scroll()));
        self.route.push(node);
        // An empty wheel button's page waits for its press at once.
        let waits = self.settings().node(&self.route).and_then(|n| buttons::opened(n, &telemetry_setting::wheel_buttons()));
        self.change(waits);
        self.settings_screen(ui);
        s.set_scroll(0.0);
        self.enter_main(ui);
    }

    /// The page above the open one; on the small panel as it was left.
    fn leave_child(&mut self, ui: &AppWindow) {
        let popped = self.route.pop();
        let left = self.trail.pop();
        self.settings_screen(ui);
        self.enter_main(ui);
        if let Some((focus, scroll)) = left.filter(|_| self.small_order(ui)) {
            let last = (self.target_count(ui) - 1).max(0);
            ui.global::<Focus>().set_main_index(focus.clamp(0, last));
            ui.global::<SettingsState>().set_scroll(scroll);
        }
        self.refocus(ui, popped);
    }

    /// Back on the Equalizer graph from its Preset or Reset page: the focus
    /// returns to the stop that opened it (other pages start on Back).
    fn refocus(&self, ui: &AppWindow, popped: Option<usize>) {
        if ui.global::<SettingsState>().get_kind() != ScreenKind::Equalizer {
            return;
        }
        let stop = match popped {
            Some(dsp_eq::PRESET_CHILD) => dsp_eq::Stop::Preset,
            Some(dsp_eq::RESET_CHILD) => dsp_eq::Stop::Reset,
            _ => return,
        };
        ui.global::<Focus>().set_main_index(dsp_eq::stop_index(stop) as i32);
    }

    /// A row with a change of its own (a button, e.g. SSH access's Generate
    /// and Show/Hide) was pushed or touched: the change is made in place,
    /// the page drawn again and the focus kept.
    fn press(&mut self, ui: &AppWindow, index: usize) {
        if ui.get_page() == Page::Settings
            && ui.global::<SettingsState>().get_kind() == ScreenKind::List
            && self.on_phones()
        {
            return self.phones_step(ui, index);
        }
        let Some(change) = self
            .rows
            .get(index)
            .filter(|row| row.enabled && row.kind != ModelRowKind::Switch)
            .and_then(|row| row.change.clone())
        else {
            return;
        };
        if self.restart_tool.is_some() && matches!(change, Change::Act(Action::Restart)) {
            // Settings > Media, "Restart now": the unit's restart, not core's.
            return self.ask(ui, phones::Confirm::restart());
        }
        self.change([change]);
        if std::mem::take(&mut self.setup_again) {
            return self.start_setup(ui, setup::Kind::Again);
        }
        match self.touch_ask.take() {
            Some(touch_panel::Ask::Calibrate) => return self.start_calibration(ui, std::time::Instant::now()),
            Some(touch_panel::Ask::Reset) => self.keep_calibration(touch_panel::Saved::Default),
            None => {}
        }
        self.settings_screen(ui);
        let f = ui.global::<Focus>();
        let last = (self.target_count(ui) - 1).max(0);
        if f.get_main_index() > last {
            f.set_main_index(last);
        }
    }

    /// A touch on a row that opens a page (SettingsRow's `open`, with the
    /// row's node): the same as the knob's push on it.
    fn open_touch(&mut self, ui: &AppWindow, node: usize) {
        if ui.get_page() != Page::Settings || ui.global::<SettingsState>().get_kind() != ScreenKind::List {
            return;
        }
        let Some(at) = self.rows.iter().position(|r| r.node == node && r.kind != ModelRowKind::Device) else {
            return;
        };
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_main_index(at as i32 + i32::from(ui.global::<SettingsState>().get_can_back()));
        self.activate(ui);
    }

    /// A touch on an option of a choice (SelectBody's `pick`): the same as the
    /// knob's push on it, chosen and back on the page before.
    fn pick_touch(&mut self, ui: &AppWindow, option: usize) {
        let s = ui.global::<SettingsState>();
        if ui.get_page() != Page::Settings || s.get_kind() != ScreenKind::Select || option >= s.get_picks().row_count() {
            return;
        }
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_main_index(option as i32 + i32::from(s.get_can_back()));
        self.activate(ui);
    }

    /// A touch on a number's minus or plus: the value it came to.
    fn number_touch(&mut self, ui: &AppWindow, value: f32) {
        if ui.get_page() != Page::Settings || ui.global::<SettingsState>().get_kind() != ScreenKind::Number {
            return;
        }
        self.change(self.settings().number(&self.route, value as f64, &self.state));
        self.settings_screen(ui);
    }

    fn enter_main(&mut self, ui: &AppWindow) {
        let f = ui.global::<Focus>();
        f.set_zone(FocusZone::Main);
        f.set_editing(false);
        f.set_top_home(false);
        // (the recorder's pages begin with their first row, as there is something to see of it)
        let drives = self.on_drives(ui) && self.drive_pages.stops() > 0;
        let gauge = self.drive_pages.gauge_stop().filter(|_| drives);
        // The small panel's pages begin with their first item too, if they have one; Back and
        // Home are before it.
        let first = self.small_order(ui) && ui.get_page() != Page::Home && self.target_count(ui) > 1;
        f.set_main_index(gauge.map_or(i32::from(drives || first), |stop| stop as i32));
        self.drives_moved(ui);
    }

    fn on_drives(&self, ui: &AppWindow) -> bool {
        ui.get_page() == Page::Settings && ui.global::<SettingsState>().get_kind() == ScreenKind::Drives
    }

    /// The knob is at another stop of the drive recorder's pages.
    fn drives_moved(&mut self, ui: &AppWindow) {
        if self.on_drives(ui) {
            let stop = ui.global::<Focus>().get_main_index().max(0) as usize;
            self.drive_pages.show(ui, stop, &mut self.drives, std::time::Instant::now());
        }
    }

    /// A push or a touch on one of their stops.
    fn drives_push(&mut self, ui: &AppWindow, stop: usize) {
        if self.on_drives(ui) {
            // (the gauges have nothing to push: on to the phone)
            if stop > 0 && self.drive_pages.gauge_stop().is_some() {
                return self.to_phone(ui);
            }
            let f = ui.global::<Focus>();
            f.set_zone(FocusZone::Main);
            let to = self.drive_pages.push(stop, &mut self.drives, std::time::Instant::now());
            f.set_main_index(to.unwrap_or(stop) as i32);
            self.drives_moved(ui);
            self.drives_follow(ui);
        }
    }

    /// The live view turned: to its second half where it has one, then away.
    fn drives_away(&mut self, ui: &AppWindow) -> bool {
        if !self.on_drives(ui) {
            return false;
        }
        if self.drive_pages.turns_over(&self.drives) {
            self.drives_moved(ui);
            return true;
        }
        let away = self.drive_pages.turns_away(&self.drives);
        if away {
            self.to_phone(ui);
        }
        away
    }

    /// To the phone, or without one Home, where the gauges may be.
    fn to_phone(&mut self, ui: &AppWindow) {
        match self.status.session.as_str() {
            "carplay" | "androidauto" => self.open_tile(ui, HomeTile::Phone),
            _ => self.home(ui),
        }
    }

    /// The live view touched: New lap or Stop, or (neither) its other half.
    fn live_touch(&mut self, ui: &AppWindow, what: Option<drives_ui::Offer>) {
        if !self.on_drives(ui) {
            return;
        }
        let now = std::time::Instant::now();
        match what {
            None => self.drive_pages.turn_over(),
            Some(drives_ui::Offer::Stop) => {
                if let Some(stop) = self.drive_pages.touch_stop(&mut self.drives, now) {
                    ui.global::<Focus>().set_main_index(stop as i32);
                }
            }
            Some(_) => self.drive_pages.touch_lap(&mut self.drives, now),
        }
        self.drives_moved(ui);
        self.drives_follow(ui);
    }

    /// The gauges where they are a page: opened from wherever the driver is, the next one or the
    /// one before, and past the last of them the phone.
    fn turn_gauges(&mut self, ui: &AppWindow, on: bool) {
        if !self.on_drives(ui) || self.drive_pages.gauge_stop().is_none() {
            // (without the car's data there are none)
            if faults_setting::has_vehicle() && self.open_vehicle(ui, Some(drives_setting::GAUGES)) {
                self.drive_pages.gauges_from(on);
                self.enter_main(ui);
            }
            return;
        }
        match self.drive_pages.turn_gauges(on) {
            Some(stop) => {
                ui.global::<Focus>().set_main_index(stop as i32);
                self.drives_moved(ui);
            }
            None => self.to_phone(ui),
        }
    }

    /// The gauges' page, if it is up, as the car has it now: ten times a second at most.
    /// Whether there is something to draw.
    fn gauges_live(&mut self, ui: &AppWindow, now: std::time::Instant) -> bool {
        let up = self.on_drives(ui) && self.drive_pages.gauge_stop().is_some();
        let due = up && self.gauges_drawn.is_none_or(|at| now.saturating_duration_since(at) >= GAUGES_STEP);
        if due {
            self.gauges_drawn = Some(now);
            self.drive_pages.live(ui, &mut self.drives, now);
        }
        due
    }

    /// A step of the live view, if that is up: true for something to draw.
    fn drives_live(&mut self, ui: &AppWindow, now: std::time::Instant) -> bool {
        self.drives.look(now);
        let up = self.on_drives(ui) && self.drive_pages.listens() == drives::Open::Live;
        if up && let Some(stop) = self.drive_pages.live(ui, &mut self.drives, now) {
            ui.global::<Focus>().set_main_index(stop as i32);
            self.drives_moved(ui);
        }
        self.drives_follow(ui);
        up
    }

    /// The recorder knows which page is up, and Home and the gauges whether it records.
    fn drives_follow(&mut self, ui: &AppWindow) {
        let open = if self.on_drives(ui) { self.drive_pages.listens() } else { drives::Open::None };
        self.drives.attend(open);
        if drives_setting::set_recording(self.drives.recording()) {
            self.telemetry_fitted(ui);
        }
    }

    /// The live view is drawn again after so long without a word from the car.
    fn drives_wait(&self, ui: &AppWindow) -> Option<Duration> {
        if self.on_drives(ui) && self.drive_pages.gauge_stop().is_some() {
            return Some(if telemetry_setting::demo() { GAUGES_STEP } else { Duration::from_secs(1) });
        }
        let up = self.on_drives(ui) && self.drive_pages.listens() == drives::Open::Live;
        (up || self.drives.recording()).then_some(Duration::from_secs(1))
    }

    fn open_page(&mut self, ui: &AppWindow, page: Page) {
        self.forget = None;
        self.media_leave(ui);
        // The setup waits behind CarPlay, where it was, and is back with Home.
        if let Some(flow) = &mut self.setup {
            flow.hidden = page == Page::Projection;
            ui.global::<SetupState>().set_shown(!flow.hidden);
        }
        self.route.clear();
        self.trail.clear();
        self.entry = 0;
        ui.set_simulator_replay_active(false);
        ui.set_page(page);
        if page == Page::Settings {
            // Also the parts whose changes do not redraw the pages (signals).
            self.follow_core_state(ui);
            self.settings_screen(ui);
            ui.global::<SettingsState>().set_scroll(0.0);
        } else {
            // Settings left: a password shown on SSH access, or the Wi-Fi password on
            // Web interface, is forgotten.
            ssh_access::forget();
            web_setting::forget_wifi();
            telemetry_setting::stop_learning();
        }
        self.enter_main(ui);
        if page == Page::Media {
            self.media_enter(ui);
        }
        self.porsche_shows(ui, std::time::Instant::now());
    }

    /// A Home tile, pushed or touched.
    fn open_tile(&mut self, ui: &AppWindow, tile: HomeTile) {
        self.open_page(ui, tile_page(tile));
        if tile == HomeTile::Vehicle {
            // While it records, the live view at once.
            self.open_vehicle(ui, self.drives.recording().then_some(drives_setting::RECORD));
        }
    }

    /// Home > Vehicle, or one of its pages at once. False without it.
    fn open_vehicle(&mut self, ui: &AppWindow, page: Option<&str>) -> bool {
        if ui.get_page() != Page::Settings {
            self.open_page(ui, Page::Settings);
        }
        let Some(at) = self.settings().node(&[]).and_then(|root| root.children().iter().position(faults_setting::is_vehicle)) else {
            return false;
        };
        // (Back there leads Home, not to Settings)
        self.route = vec![at];
        self.trail.clear();
        self.entry = 1;
        let is = |n: &livi_ui_model::settings::node::Node| page.is_some() && n.route_key() == page;
        if let Some(row) = self.settings().node(&self.route).and_then(|v| v.children().iter().position(is)) {
            self.route.push(row);
        }
        self.settings_screen(ui);
        self.enter_main(ui);
        true
    }

    /// The MCU passes on the messages of a Porsche: Home has the Car page's button.
    /// Whether that is news.
    fn porsche_fitted(&mut self, ui: &AppWindow) -> bool {
        let new = self.porsche.is_none();
        self.porsche.get_or_insert_default();
        ui.global::<CarState>().set_fitted(true);
        new
    }

    /// A message of the car; whether something on the screen follows it.
    fn porsche_hears(&mut self, ui: &AppWindow, message: &cardata::Message, now: std::time::Instant) -> bool {
        if let Some(car) = &mut self.porsche {
            car.hear(message);
        }
        let clock = self.tick_clock(ui);
        self.porsche_shows(ui, now) || clock
    }

    /// The Car page's values, if it is up; whether one is another than before.
    fn porsche_shows(&mut self, ui: &AppWindow, now: std::time::Instant) -> bool {
        let Some(car) = self.porsche.as_ref().filter(|_| ui.get_page() == Page::Car) else {
            return false;
        };
        let page = car.page(now);
        if page == self.porsche_page {
            return false;
        }
        let state = ui.global::<CarState>();
        let bars = page.bars.iter().map(|b| CarBar { label: b.label.into(), note: b.note.into(), value: b.value.as_str().into(), level: b.level, hot: b.hot });
        state.set_bars(ModelRc::new(VecModel::from_iter(bars)));
        let values = page.values.iter().map(|(label, value)| CarValue { label: (*label).into(), value: value.as_str().into() });
        state.set_values(ModelRc::new(VecModel::from_iter(values)));
        self.porsche_page = page;
        true
    }

    /// When to look again without a message: a value grows old, the car's next minute.
    fn porsche_wait(&self, ui: &AppWindow) -> Option<Duration> {
        let minute = self.porsche.as_ref().and_then(|car| car.next_minute(std::time::Instant::now()));
        let page = (ui.get_page() == Page::Car).then_some(Duration::from_secs(2));
        minute.into_iter().chain(page).min()
    }

    fn home(&mut self, ui: &AppWindow) {
        self.open_page(ui, Page::Home);
    }

    fn target_count(&self, ui: &AppWindow) -> i32 {
        match ui.get_page() {
            // (the Car page's button after the tiles)
            Page::Home => ui.get_home_tiles().row_count() as i32 + i32::from(ui.global::<CarState>().get_fitted()),
            // Back, previous, play/pause, next (the cover is not a stop: `media-art-stop`).
            Page::Media if self.media_own(ui) => self.media.menu.count() as i32,
            Page::Media => MEDIA_STOPS,
            // The back chevron while no phone streams (the phone has the keys then).
            Page::Projection if ui.get_phone() != PhoneState::Streaming => 1,
            Page::Car => 1,
            Page::Settings => {
                let s = ui.global::<SettingsState>();
                let base = i32::from(s.get_can_back());
                base + match s.get_kind() {
                    // The empty Phones page's card is not a stop.
                    ScreenKind::List if !s.get_empty_title().is_empty() => 0,
                    ScreenKind::List => self.rows.len() as i32,
                    ScreenKind::Select => s.get_picks().row_count() as i32,
                    ScreenKind::Number => 3,
                    ScreenKind::Text | ScreenKind::Color | ScreenKind::Slider => 1,
                    // Preset, Reset and the bands (Back is the base).
                    ScreenKind::Equalizer => dsp_eq::STOPS as i32 - 1,
                    ScreenKind::Drives => self.drive_pages.stops() as i32,
                    _ => 0,
                }
            }
            _ => 0,
        }
    }

    fn back(&mut self, ui: &AppWindow) {
        if self.on_drives(ui)
            && let Some(stop) = self.drive_pages.back()
        {
            ui.global::<Focus>().set_main_index(stop as i32);
            return self.drives_moved(ui);
        }
        if ui.get_page() == Page::Settings && self.route.len() > self.entry {
            self.leave_child(ui);
        } else if ui.get_page() == Page::Media {
            // One step up; Home from the sources, or from the phone when it is the only one.
            self.media_back(ui);
        } else if ui.get_page() != Page::Home {
            self.home(ui);
        }
        // Back on Home does nothing: there is no menu to open.
    }

    fn activate(&mut self, ui: &AppWindow) {
        self.activations += 1;
        let index = ui.global::<Focus>().get_main_index().max(0) as usize;
        match ui.get_page() {
            Page::Home => {
                if let Some(tile) = home_tile(ui, index as i32) {
                    self.open_tile(ui, tile);
                } else if ui.global::<CarState>().get_fitted() && index == ui.get_home_tiles().row_count() {
                    self.open_page(ui, Page::Car);
                }
            }
            Page::Settings => {
                let s = ui.global::<SettingsState>();
                if s.get_can_back() && index == 0 {
                    return self.back(ui);
                }
                let index = index.saturating_sub(usize::from(s.get_can_back()));
                match s.get_kind() {
                    ScreenKind::List if self.on_phones() => self.phones_step(ui, index),
                    ScreenKind::List => {
                        if let Some(row) = self.rows.get(index).cloned().filter(|row| row.enabled) {
                            if row.kind == ModelRowKind::Device {
                                // A paired phone: ask core for its session
                                // and show it, as the desktop UI does.
                                if let (Some(core), Some(action)) = (&self.core, row.action) {
                                    core.act(action);
                                }
                                if row.local == Some(Local::ToProjection) {
                                    return self.open_page(ui, Page::Projection);
                                }
                            } else if row.kind == ModelRowKind::Switch {
                                // In place: the page and the focus stay.
                                return self.toggle(ui, index);
                            } else if row.change.is_some() {
                                // A button with its own change: in place too.
                                return self.press(ui, index);
                            } else if self.is_restart(row.node) {
                                return self.ask(ui, phones::Confirm::restart());
                            } else if self.settings().opens(&self.route, row.node) {
                                return self.enter_child(ui, row.node);
                            }
                            self.settings_screen(ui);
                            // (the small panel: it stays on the row)
                            if !self.small_order(ui) {
                                self.enter_main(ui);
                            }
                        }
                    }
                    ScreenKind::Select => {
                        self.change(self.settings().pick(
                            &self.route,
                            index,
                            &self.state,
                            &Strings::new("en"),
                        ));
                        self.leave_child(ui);
                    }
                    ScreenKind::Drives => self.drives_push(ui, index + 1),
                    ScreenKind::Number if index == 0 || index == 2 => {
                        self.adjust(ui, if index == 0 { -1 } else { 1 });
                    }
                    _ => {}
                }
            }
            Page::Media if self.media_own(ui) => self.media_activate(ui, index),
            Page::Media => match index {
                0 => self.back(ui),
                1 => self.media(MediaControl::Prev),
                2 => self.media(MediaControl::PlayPause),
                3 => self.media(MediaControl::Next),
                _ => {}
            },
            Page::Projection if index == 0 && ui.get_phone() != PhoneState::Streaming => self.back(ui),
            Page::Car => self.back(ui),
            _ => {
                self.unavailable_actions += 1;
            }
        }
    }

    /// A Media page button (knob push or touch): the phone's media command,
    /// sent to core as LIVI's own media page sends it on a unit without a
    /// radio (`media_ui::act`: `Action::PhoneMedia`), which core passes to the
    /// active CarPlay session. Without a core it is counted as not available.
    fn media(&mut self, control: MediaControl) {
        self.media_sent.push(control);
        let local = match (&self.core, control) {
            (Some(core), MediaControl::Next) => media::wheel(&core.mirror().json, true),
            (Some(core), MediaControl::Prev) => media::wheel(&core.mirror().json, false),
            _ => None,
        };
        if let (Some(core), Some(action)) = (&self.core, local) {
            return core.act(action);
        }
        let action = Action::PhoneMedia { control };
        if let Some(core) = &self.core {
            core.act(action);
        } else if !self.media_demo_phone(&action) {
            self.unavailable_actions += 1;
        }
    }

    /// A checkbox row was pushed (controller) or its box touched. The value
    /// changes in place, as on the desktop UI: the page is drawn again and
    /// the focus stays on the row, so the next push turns it back. Going
    /// through `enter_main` here put the focus on Back, and the next push
    /// then left the page instead of toggling again.
    fn toggle(&mut self, ui: &AppWindow, index: usize) {
        let Some(row) = self
            .rows
            .get(index)
            .filter(|row| row.enabled && row.kind == ModelRowKind::Switch)
            .cloned()
        else {
            return;
        };
        let changes: Vec<Change> = match row.change {
            Some(change) => std::iter::once(change)
                .chain(row.action.map(Change::Act))
                .collect(),
            None => self
                .settings()
                .toggle(&self.route, row.node, &self.state)
                .into_iter()
                .collect(),
        };
        self.change(changes);
        self.settings_screen(ui);
        let f = ui.global::<Focus>();
        let last = (self.target_count(ui) - 1).max(0);
        if f.get_main_index() > last {
            f.set_main_index(last);
        }
    }

    fn adjust(&mut self, ui: &AppWindow, delta: i32) {
        if ui.get_page() == Page::Media {
            return self.media_seek(ui, delta);
        }
        let s = ui.global::<SettingsState>();
        match s.get_kind() {
            ScreenKind::Number => {
                let mut value = s.get_number_value() + delta as f32 * s.get_number_step();
                if s.get_number_has_min() {
                    value = value.max(s.get_number_min());
                }
                if s.get_number_has_max() {
                    value = value.min(s.get_number_max());
                }
                self.change(self.settings().number(&self.route, value as f64, &self.state));
            }
            ScreenKind::Slider => {
                let step = self.settings().level_step(&self.route);
                let value = (s.get_level() + delta as f32 * step).clamp(0.0, 1.0);
                self.change(self.settings().level(&self.route, None, value));
            }
            _ => {}
        }
        self.settings_screen(ui);
    }

    /// The setup is open and not behind CarPlay.
    fn setup_shown(&self) -> bool {
        self.setup.as_ref().is_some_and(|f| !f.hidden)
    }

    /// A start of the UI: the setup opens where this system has it
    /// (`first_setup::available`) and it has not been finished on this unit.
    fn setup_at_start(&mut self, ui: &AppWindow) {
        if first_setup::available() && !first_setup::done() {
            self.start_setup(ui, setup::Kind::First);
        }
    }

    /// What the setup needs to know of the vehicle now.
    fn vehicle(&self) -> setup::Vehicle {
        let record = first_setup::record();
        let engine = telemetry_setting::engine();
        let (blower, boost) = telemetry_setting::blower_keys();
        setup::Vehicle {
            car: livi_core_proto::car::current(),
            mcu: self.mcu,
            accepted: record.mcu_accepted(&self.mcu_build),
            engine_asked: record.engine || engine.is_some(),
            engine,
            blower,
            boost,
        }
    }

    /// The MCU has said what it can do: used once the driver has accepted that
    /// it is a modified one. Whether something of it changed.
    /// `build`: which one it is (`cardata::build`); accepted is one of them.
    fn mcu_heard(&mut self, ui: &AppWindow, mcu: telemetry_setting::Mcu, build: &str) -> bool {
        self.mcu = mcu;
        let accepted = (self.mcu_build != build).then(|| first_setup::record().mcu_accepted(build));
        self.mcu_build = build.to_string();
        if let Some(flow) = &mut self.setup {
            flow.heard(mcu, accepted);
            self.show_setup(ui);
        }
        self.use_mcu(ui)
    }

    /// Settings and gauges follow the MCU's word and the driver's.
    fn use_mcu(&mut self, ui: &AppWindow) -> bool {
        use telemetry_setting::Mcu;
        let mcu = if self.mcu == Mcu::Ready && !first_setup::mcu_accepted(&self.mcu_build) { Mcu::NotAccepted } else { self.mcu };
        let asks = faults_setting::set_fitted(self.mcu_asks && mcu == Mcu::Ready);
        let new = telemetry_setting::set_mcu(mcu);
        if new {
            println!("[ui] telemetry: the MCU and the car's messages: {mcu:?}");
        }
        if new || asks {
            self.telemetry_fitted(ui);
        }
        new
    }

    /// A finished unit whose vehicle has steps it has not been through (a
    /// modified MCU flashed since): only those. With `--core` once core is
    /// there: before, what the unit keeps may not be in place.
    fn setup_vehicle(&mut self, ui: &AppWindow) {
        if first_setup::available() && self.setup.is_none() && !self.setup_later && first_setup::done() && self.vehicle().open_steps() {
            self.start_setup(ui, setup::Kind::Vehicle);
        }
    }

    /// Opens the setup over the page shown.
    fn start_setup(&mut self, ui: &AppWindow, kind: setup::Kind) {
        self.setup_table = wifi_country::load_table();
        self.setup_chosen = None;
        let mut flow = setup::Flow::new(&self.setup_table, &wifi_country::saved(), kind, self.vehicle());
        self.setup_rows = None;
        // Behind CarPlay if it has the screen now (a start with a session on).
        flow.hidden = ui.get_page() == Page::Projection;
        self.setup = Some(flow);
        self.show_setup(ui);
    }

    /// The setup's knob or touch outcome.
    fn setup_outcome(&mut self, ui: &AppWindow, outcome: setup::Outcome) {
        match outcome {
            setup::Outcome::Nothing => return,
            setup::Outcome::Moved => {}
            setup::Outcome::Chosen(code) => {
                // Saved at once; the Wi-Fi changes at the latest at the next start.
                match wifi_country::write(&code, &self.setup_table) {
                    Ok(()) => self.setup_chosen = Some(code),
                    Err(e) => {
                        eprintln!("openp2000-ui: the Wi-Fi country was not saved: {e}");
                        if let Some(flow) = &mut self.setup {
                            flow.country = wifi_country::saved();
                        }
                    }
                }
            }
            setup::Outcome::Accepted | setup::Outcome::Declined => {
                let accepted = outcome == setup::Outcome::Accepted;
                println!("[ui] setup: the modified MCU: {outcome:?}");
                let said = if accepted { first_setup::MCU_NOTICE } else { 0 };
                let build = if accepted { self.mcu_build.clone() } else { String::new() };
                if let Err(e) = first_setup::update(|r| (r.mcu, r.mcu_build) = (said, build)) {
                    eprintln!("openp2000-ui: the answer about the MCU was not recorded: {e}");
                }
                self.use_mcu(ui);
                self.arrange_telemetry(!accepted);
                if !accepted && self.setup.as_ref().is_some_and(|f| f.kind() == setup::Kind::Vehicle) {
                    return self.setup_outcome(ui, setup::Outcome::Later);
                }
                self.setup_finished(ui);
            }
            setup::Outcome::Picked(row, key) => {
                telemetry_setting::choose(row, key);
                self.setup_finished(ui);
            }
            setup::Outcome::Finished => self.setup_finished(ui),
            setup::Outcome::Close | setup::Outcome::Later => {
                self.setup_later |= outcome == setup::Outcome::Later;
                self.setup = None;
                ui.global::<SetupState>().set_shown(false);
                if ui.get_page() == Page::Settings {
                    self.settings_screen(ui);
                }
                // (the MCU may have spoken on the last step only)
                self.setup_vehicle(ui);
                return;
            }
        }
        self.show_setup(ui);
    }

    /// The last step was reached: recorded, and the Wi-Fi follows the country.
    fn setup_finished(&mut self, ui: &AppWindow) {
        let Some(flow) = self.setup.as_ref().filter(|f| f.step() == setup::Step::Done) else {
            return;
        };
        let engine = flow.engine_done();
        if let Err(e) = first_setup::update(|r| {
            r.done = true;
            r.engine |= engine;
        }) {
            eprintln!("openp2000-ui: the setup was not recorded as done: {e}");
        }
        self.apply_wifi(ui);
    }

    /// Opens the touch panel's calibration over the page shown. The phone's
    /// picture is left first: its keys would go to the phone.
    fn start_calibration(&mut self, ui: &AppWindow, now: std::time::Instant) {
        if ui.get_page() == Page::Projection {
            self.home(ui);
        }
        println!("[ui] touch: calibration open");
        self.calibration = Some(calibrate::Calibration::new(now));
        self.show_calibration(ui);
    }

    fn show_calibration(&self, ui: &AppWindow) {
        let s = ui.global::<TouchCalibrationState>();
        if let Some(c) = &self.calibration {
            let view = c.view();
            s.set_target_x(view.target.0 as f32);
            s.set_target_y(view.target.1 as f32);
            s.set_title(view.title.into());
            s.set_hint(view.hint.as_str().into());
        }
        s.set_active(self.calibration.is_some());
    }

    /// Closed; without a new matrix the one in use stays.
    fn close_calibration(&mut self, ui: &AppWindow) {
        self.calibration = None;
        self.show_calibration(ui);
        self.redraw_settings(ui);
    }

    /// Used from now on (`touch_matrix`), and from the file at the next start.
    fn keep_calibration(&mut self, saved: touch_panel::Saved) {
        self.touch_matrix = Some(saved.matrix());
        match touch_panel::save(saved) {
            Ok(()) => println!("[ui] touch: {saved:?} saved"),
            Err(e) => eprintln!("openp2000-ui: the touch calibration was not saved: {e}"),
        }
    }

    /// The panel's raw finger for the calibration; whether the screen changed.
    fn calibration_heard(&mut self, ui: &AppWindow, finger: Option<(f64, f64)>, now: std::time::Instant) -> bool {
        let Some(c) = &mut self.calibration else {
            return false;
        };
        match c.heard(finger, now) {
            calibrate::Step::Nothing => return false,
            calibrate::Step::Changed => self.show_calibration(ui),
            calibrate::Step::Done(m) => {
                self.keep_calibration(touch_panel::Saved::Matrix(m));
                self.close_calibration(ui);
            }
        }
        true
    }

    /// Its time has run out: closed, nothing changed.
    fn calibration_tick(&mut self, ui: &AppWindow, now: std::time::Instant) {
        if self.calibration.as_ref().is_some_and(|c| c.left(now).is_zero()) {
            println!("[ui] touch: calibration given up, nothing changed");
            self.close_calibration(ui);
        }
    }

    fn setup_key(&mut self, ui: &AppWindow, key: setup::Key) {
        if let Some(flow) = &mut self.setup {
            let outcome = flow.key(key);
            self.setup_outcome(ui, outcome);
        }
    }

    /// A touch on the setup (`which`: a button or row, a letter, the back chevron).
    fn setup_touch(&mut self, ui: &AppWindow, which: SetupTouch) {
        if !self.setup_shown() || ui.global::<ReverseState>().get_shown() {
            return;
        }
        let Some(flow) = &mut self.setup else { return };
        let outcome = match which {
            SetupTouch::Stop(i) => flow.touch(i),
            SetupTouch::Letter(i) => flow.touch_letter(i),
            SetupTouch::Back => flow.key(setup::Key::Back),
        };
        self.setup_outcome(ui, outcome);
    }

    /// The band the country chosen in this run of the setup gets, now if
    /// that is safe: never while a phone session exists (the switch is
    /// `p2000-wifi-country apply`, which refuses too while a phone is on
    /// the Wi-Fi). Otherwise at the next start. The answer comes from a
    /// thread; the Done step says it.
    fn apply_wifi(&mut self, ui: &AppWindow) {
        let Some(code) = self.setup_chosen.take() else {
            if let Some(flow) = &mut self.setup {
                flow.wifi.clear();
            }
            return;
        };
        let band = setup::band_of(&self.setup_table, &code).map_or("", |(b, _)| b.text());
        let session = ui.get_phone() != PhoneState::None || !self.status.phone.is_empty();
        let text = if session {
            format!("Wi-Fi changes to {band} at the next start: CarPlay is running.")
        } else {
            let answer = self.wifi_apply.clone();
            *answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let wake = redraw_later();
            let tool = std::env::var_os("OPENP2000_WIFI_APPLY")
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "/bin/p2000-wifi-country".into());
            let spawned = std::thread::Builder::new().name("wifi-country".into()).spawn(move || {
                let out = std::process::Command::new(&tool)
                    .arg("apply")
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .output();
                let line = match out {
                    Ok(o) => String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string(),
                    Err(_) => String::new(),
                };
                *answer.lock().unwrap_or_else(|e| e.into_inner()) = Some(line);
                wake();
            });
            if spawned.is_ok() {
                format!("Switching the Wi-Fi to {band}…")
            } else {
                format!("Wi-Fi changes to {band} at the next start.")
            }
        };
        self.setup_band = band.to_string();
        if let Some(flow) = &mut self.setup {
            flow.wifi = text;
        }
    }

    /// The setup on screen as it is now.
    fn show_setup(&mut self, ui: &AppWindow) {
        let s = ui.global::<SetupState>();
        // The Wi-Fi switch's answer, once its thread has one.
        let answer = self.wifi_apply.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(flow) = &mut self.setup else {
            s.set_shown(false);
            return;
        };
        if let Some(line) = answer {
            flow.wifi = wifi_text(&line, &self.setup_band);
        }
        let shown_clock = Some(self.clock.0.as_str()).filter(|c| !c.is_empty());
        let view = flow.view(shown_clock);
        s.set_step(match view.step {
            setup::Step::Welcome => SetupStep::Welcome,
            setup::Step::Country => SetupStep::Country,
            setup::Step::Time => SetupStep::Time,
            setup::Step::Notice => SetupStep::Mcu,
            setup::Step::Engines => SetupStep::Engines,
            setup::Step::Engine => SetupStep::Engine,
            setup::Step::Supercharger => SetupStep::Supercharger,
            setup::Step::Boost => SetupStep::Boost,
            setup::Step::Done => SetupStep::Done,
        });
        s.set_step_text(view.step_text.into());
        s.set_title(view.title.into());
        let strings = |v: Vec<String>| {
            ModelRc::from(Rc::new(VecModel::from(
                v.into_iter().map(slint::SharedString::from).collect::<Vec<_>>(),
            )))
        };
        s.set_lines(strings(view.lines));
        s.set_note(view.note.into());
        s.set_buttons(strings(view.buttons));
        s.set_can_back(view.can_back);
        s.set_letters(strings(view.letters.into_iter().map(|(l, _)| l).collect()));
        s.set_list(view.step.list());
        // Drawn once per visit of the step; the focus moves over it.
        let rows = view.step.list().then_some((view.step, flow.group));
        if self.setup_rows != rows {
            self.setup_rows = rows;
            s.set_rows(ModelRc::from(Rc::new(VecModel::from(
                flow.rows()
                    .into_iter()
                    .map(|r| SetupRow { name: r.name.into(), detail: r.detail.into() })
                    .collect::<Vec<_>>(),
            ))));
        }
        s.set_focus(flow.focus as i32);
        s.set_shown(!flow.hidden);
    }

    /// The setup's state for the snapshot JSON.
    fn setup_state(&self) -> Value {
        self.setup.as_ref().map_or(Value::Null, |f| {
            json!({"step":format!("{:?}",f.step()),"focus":f.focus,"hidden":f.hidden,
                "country":f.country,"kind":format!("{:?}",f.kind()),"wifi":f.wifi,
                "steps":f.steps().iter().map(|s|format!("{s:?}")).collect::<Vec<_>>()})
        })
    }

    /// The top bar's clock (`--core`): the phone's local time, or nothing
    /// before the phone has set it. Returns whether the text changed.
    fn tick_clock(&mut self, ui: &AppWindow) -> bool {
        if let Some(offset) = clock::offset_of(&self.state) {
            self.clock.1 = Some(offset);
            self.drives.offset = Some(offset);
        }
        // The car's own time first: it is there without a phone.
        let of_car = self.porsche.as_ref().and_then(|car| car.clock(std::time::Instant::now()));
        let text = of_car.or_else(|| clock::text(clock::now_ms() / 1000, self.clock.1)).unwrap_or_default();
        if text == self.clock.0 {
            return false;
        }
        ui.set_clock(text.as_str().into());
        self.clock.0 = text;
        if self.setup.as_ref().is_some_and(|f| f.step() == setup::Step::Time) {
            self.show_setup(ui);
        }
        true
    }

    /// The small panel's Home button, at the right of the top row. The knob's order is
    /// the screen's: Back, Home, then the page's own stops. Whether the key was for it.
    fn top_home_key(&mut self, ui: &AppWindow, code: &str) -> bool {
        let f = ui.global::<Focus>();
        let on = f.get_top_home();
        f.set_top_home(false);
        // (the Car page's only stop is Home already)
        let there = self.small_order(ui)
            && !ui.get_nav_hidden()
            && !matches!(ui.get_page(), Page::Home | Page::Interaction | Page::Car)
            && !self.on_drives(ui)
            && f.get_zone() == FocusZone::Main
            && !f.get_editing();
        if !there {
            return false;
        }
        let back = matches!(code, "ArrowLeft" | "ArrowUp");
        let on_way = matches!(code, "ArrowRight" | "ArrowDown");
        match f.get_main_index() {
            0 if on && code == "Enter" => {
                self.activations += 1;
                self.home(ui);
                true
            }
            // To Back, which is the stop it already has.
            0 if on && back => true,
            // On to the page's first stop, if it has one.
            0 if on && on_way => {
                let last = self.target_count(ui) <= 1;
                f.set_top_home(last);
                last
            }
            0 if on_way => {
                f.set_top_home(true);
                true
            }
            // From the first stop: the page's own step takes the knob off it.
            1 if back => {
                f.set_top_home(true);
                false
            }
            _ => false,
        }
    }

    fn key(&mut self, ui: &AppWindow, text: &str, down: bool) -> bool {
        let Some(code) = key_code(text) else {
            return false;
        };
        if !down {
            self.released += 1;
            self.held.remove(code);
            return true;
        }
        self.pressed += 1;
        let repeat = !self.held.insert(code.into());
        if self.calibration.is_some() {
            // The crosses take the keys: Back and Home close them.
            if !repeat && matches!(code, "Escape" | "Home") {
                self.close_calibration(ui);
            }
            return true;
        }
        if self.pairing.is_some() && ui.get_page() == Page::Interaction {
            // A pairing request takes the knob until it is answered or gone.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if let (Some(key), Some(prompt)) = (setup::Key::of(code), self.pairing.as_mut()) {
                let outcome = prompt.key(key);
                self.pairing_outcome(ui, outcome);
            }
            return true;
        }
        if self.forget.is_some() && ui.get_page() == Page::Interaction {
            // A "Forget …?" takes the knob until it is answered; Home cancels it.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if code == "Home" {
                self.home(ui);
            } else if let (Some(key), Some(confirm)) = (setup::Key::of(code), self.forget.as_mut()) {
                let outcome = confirm.key(key);
                self.forget_outcome(ui, outcome);
            }
            return true;
        }
        if self.media.asking && ui.get_page() == Page::Interaction {
            // "Parked?" before the first video: likewise.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if code == "Home" {
                self.home(ui);
            } else if let Some(key) = setup::Key::of(code) {
                self.media_question_key(ui, key);
            }
            return true;
        }
        if self.setup_shown() {
            // The reverse view covers the setup: its keys wait (the `--core`
            // loop drops them before they come here). Home stays on the setup.
            if ui.global::<ReverseState>().get_shown() || (repeat && code == "Enter") {
                return true;
            }
            if let Some(key) = setup::Key::of(code) {
                self.setup_key(ui, key);
            }
            return true;
        }
        if code == "Home" {
            self.home(ui);
            return true;
        }
        if repeat && code == "Enter" {
            return true;
        }
        // Over a film the first turn or push only brings the controls up.
        if self.media_own(ui) && code != "Escape" && self.media_wake(ui) {
            return true;
        }
        if self.top_home_key(ui, code) {
            return true;
        }
        // The Equalizer graph has its own knob handling (`dsp_eq::knob`):
        // turning (Left/Right on the P2000) or tilting moves or adjusts.
        if ui.get_page() == Page::Settings
            && ui.global::<SettingsState>().get_kind() == ScreenKind::Equalizer
        {
            let input = match code {
                "ArrowLeft" => dsp_eq::Knob::Prev,
                "ArrowRight" => dsp_eq::Knob::Next,
                "ArrowUp" => dsp_eq::Knob::Up,
                "ArrowDown" => dsp_eq::Knob::Down,
                "Enter" => dsp_eq::Knob::Press,
                "Escape" => dsp_eq::Knob::Back,
                _ => return true,
            };
            self.equalizer_knob(ui, input);
            return true;
        }
        let f = ui.global::<Focus>();
        let zone = match f.get_zone() {
            FocusZone::None => Zone::None,
            FocusZone::Nav => Zone::Nav,
            FocusZone::Main => Zone::Main,
        };
        let s = ui.global::<SettingsState>();
        let focused = if ui.get_page() == Page::Settings {
            match s.get_kind() {
                ScreenKind::Number if f.get_main_index() - i32::from(s.get_can_back()) == 1 => {
                    Focused::Number
                }
                // Not on Back: a push there leaves the page.
                ScreenKind::Slider if f.get_main_index() >= i32::from(s.get_can_back()) => {
                    Focused::Slider
                }
                ScreenKind::Text => Focused::Text,
                _ => Focused::Plain,
            }
        } else if self.media_own(ui) && self.media.menu.seeks(f.get_main_index().max(0) as usize) {
            Focused::Slider
        } else {
            Focused::Plain
        };
        let ctx = Context {
            zone,
            focused,
            editing: f.get_editing(),
            projection: ui.get_page() == Page::Projection,
            streaming: false,
            dashboard: false,
            settings_depth: self.route.len(),
            // Upstream leaves a page when the knob turns back past its first row;
            // the P2000 keeps its stops (Back is the way out).
            first: false,
            repeat,
            keyboard: false,
        };
        let outcome = decide(code, ctx, &self.state["config"]);
        match outcome {
            Outcome::EnterMain => self.enter_main(ui),
            Outcome::ToNav => self.back(ui),
            Outcome::MainStep(_) | Outcome::RowStep(_) if self.drives_away(ui) => {}
            Outcome::MainStep(d) | Outcome::RowStep(d) => {
                let count = self.target_count(ui);
                if count > 0 {
                    let at = f.get_main_index();
                    let to = if ui.get_page() == Page::Home && ui.global::<CarState>().get_fitted() {
                        // The Car page's button, the last one, is at the top left: before the first tile.
                        let car = count - 1;
                        let to = (if at == car { -1 } else { at } + d).clamp(-1, car - 1);
                        if to < 0 { car } else { to }
                    } else {
                        (at + d).clamp(0, count - 1)
                    };
                    f.set_main_index(to);
                    self.drives_moved(ui);
                    if self.media_own(ui) {
                        f.set_editing(false);
                        self.media_moved(ui, to as usize);
                        self.media_picture(ui);
                    }
                }
            }
            Outcome::Activate => self.activate(ui),
            Outcome::SettingsBack => self.back(ui),
            Outcome::StartEditing => f.set_editing(true),
            Outcome::StopEditing => f.set_editing(false),
            Outcome::Adjust(d) => self.adjust(ui, d),
            _ => {}
        }
        true
    }
}

/// What the setup's touch hit.
#[derive(Clone, Copy)]
enum SetupTouch {
    Stop(usize),
    Letter(usize),
    Back,
}

/// The Done step's Wi-Fi line from `p2000-wifi-country apply`'s answer
/// (`applied`, `unchanged`, `later <why>`, `failed <what>`).
fn wifi_text(answer: &str, band: &str) -> String {
    let (word, why) = answer.split_once(' ').unwrap_or((answer, ""));
    match word {
        "applied" => format!("Wi-Fi now runs on {band}. A phone may need a moment to find it again."),
        "unchanged" => format!("Wi-Fi already runs on {band}."),
        "later" if !why.is_empty() => format!("Wi-Fi changes to {band} at the next start: {why}."),
        "failed" => format!("Wi-Fi could not switch to {band} now. The next start tries again."),
        _ => format!("Wi-Fi changes to {band} at the next start."),
    }
}

/// How long a wheel button's row waits for its press.
const LEARN_FOR: Duration = Duration::from_secs(15);

/// How long it waits at most for the MCU to hold the buttons back.
const SETTLE_FOR: Duration = Duration::from_secs(3);
/// The gauges' page is drawn at most this often.
const GAUGES_STEP: Duration = Duration::from_millis(100);

/// For a settings helper thread: wakes the `--core` loop to draw the open
/// page again (`Msg::Redraw`); without `--core` nothing (the checks redraw).
fn redraw_later() -> impl Fn() + Send + Clone + 'static {
    || {
        if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
            let _ = tx.send(core_link::Msg::Redraw);
        }
    }
}

/// For the cover thread: wakes the `--core` loop when a picture is decoded
/// (`Msg::Cover`).
fn cover_ready() -> impl Fn() + Send + 'static {
    || {
        if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
            let _ = tx.send(core_link::Msg::Cover);
        }
    }
}

/// The Equalizer graph's values for the Slint view (settings/equalizer.slint).
fn show_graph(s: &SettingsState, g: &dsp_eq::Graph) {
    let strings = |v: &[String]| {
        ModelRc::from(Rc::new(VecModel::from(
            v.iter().map(|t| slint::SharedString::from(t.as_str())).collect::<Vec<_>>(),
        )))
    };
    // The labels never change: set once.
    if s.get_eq_labels().row_count() != g.labels.len() {
        s.set_eq_labels(strings(&g.labels));
        s.set_eq_names(strings(&g.names));
    }
    s.set_eq_gains(ModelRc::from(Rc::new(VecModel::from(
        g.gains.iter().map(|v| i32::from(*v)).collect::<Vec<_>>(),
    ))));
    s.set_eq_texts(strings(&g.texts));
    s.set_eq_curve(g.curve.as_str().into());
    s.set_eq_preset(g.preset.as_str().into());
}

/// One row of a settings list for the Slint view. A paired phone is drawn
/// as the desktop UI draws it (`livi-ui/src/settings_ui/render.rs`), without
/// its "delete" tool: the phone's own page (Settings > Phones) forgets it.
fn row_data(row: &Row, focus_at: i32) -> RowData {
    let device = row.device.as_ref();
    let image = device.map_or(row.icon, |d| Some(d.protocol_icon));
    let transport = device.and_then(|d| d.transport_icon);
    let battery = device.and_then(|d| d.battery);
    RowData {
        label: row.label.clone().into(),
        value: row.value.clone().into(),
        icon: image.map(icon).unwrap_or_default(),
        has_icon: image.is_some(),
        node: row.node as i32,
        focus_at,
        tool_offset: -1,
        enabled: row.enabled,
        checked: row.checked,
        level: row.level,
        dimmed: row.dimmed,
        icon_active: device.is_some_and(|d| d.presence == Presence::Active),
        has_transport: transport.is_some(),
        transport: transport.map(icon).unwrap_or_default(),
        has_battery: battery.is_some(),
        battery: battery.map_or(0, |b| i32::from(b.0)),
        charging: battery.is_some_and(|b| b.1),
        has_signal: device.is_some_and(|d| d.signal.is_some()),
        signal: device.and_then(|d| d.signal).map_or(0, i32::from),
        presence: match device.map(|d| d.presence) {
            Some(Presence::Active) => 0,
            Some(Presence::Available) => 1,
            _ => 2,
        },
        // A button with a change of its own (SSH access's Generate and
        // Show/Hide; `Controller::press`) is drawn as one; other button rows
        // (core actions this UI does not make) stay as before.
        button: row.button.as_str().into(),
        outlined: row.outlined,
        kind: match row.kind {
            ModelRowKind::Button if row.change.is_some() => RowKind::Button,
            ModelRowKind::Switch => RowKind::Toggle,
            ModelRowKind::Slider => RowKind::Slider,
            ModelRowKind::Info | ModelRowKind::Progress => RowKind::Info,
            ModelRowKind::Device => RowKind::Device,
            _ => RowKind::Route,
        },
        ..Default::default()
    }
}

fn key_code(text: &str) -> Option<&'static str> {
    if text == slint::SharedString::from(Key::LeftArrow).as_str() {
        Some("ArrowLeft")
    } else if text == slint::SharedString::from(Key::RightArrow).as_str() {
        Some("ArrowRight")
    } else if text == slint::SharedString::from(Key::UpArrow).as_str() {
        Some("ArrowUp")
    } else if text == slint::SharedString::from(Key::DownArrow).as_str() {
        Some("ArrowDown")
    } else if text == slint::SharedString::from(Key::Return).as_str() || text == "\n" {
        Some("Enter")
    } else if text == slint::SharedString::from(Key::Escape).as_str()
        || text == slint::SharedString::from(Key::Backspace).as_str()
    {
        Some("Escape")
    } else if text == slint::SharedString::from(Key::Home).as_str() {
        Some("Home")
    } else {
        None
    }
}

fn key_text(name: &str) -> Result<slint::SharedString, String> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "left" | "arrowleft" => Key::LeftArrow.into(),
        "right" | "arrowright" => Key::RightArrow.into(),
        "up" | "arrowup" => Key::UpArrow.into(),
        "down" | "arrowdown" => Key::DownArrow.into(),
        "enter" | "return" | "select" => Key::Return.into(),
        "escape" | "back" => Key::Escape.into(),
        "home" => Key::Home.into(),
        _ => return Err(format!("unknown key: {name}")),
    })
}

/// A computed path box as the view's struct.
fn reverse_path(b: &reverse::PathBox) -> ReversePath {
    ReversePath {
        x: b.x,
        y: b.y,
        w: b.w,
        h: b.h,
        commands: b.commands.as_str().into(),
    }
}

/// Tells the reverse view what changed (`reverse::Reverse::changes`).
/// Returns whether anything did, i.e. whether a frame is to be drawn. The
/// zones and obstacles are rows of models made once
/// (`setup_reverse`); only rows that differ are set, so only their items
/// are redrawn.
fn apply_reverse(ui: &AppWindow, reverse: &mut reverse::Reverse) -> bool {
    let state = ui.global::<ReverseState>();
    if reverse.on() && !state.get_shown() {
        // As Settings > Car has them now; its pages are out of reach while the view is up.
        let (guides, radar) = livi_ui_model::settings::car_setting::reverse_drawn();
        reverse.set_drawn(guides, radar);
        state.set_radar(radar);
    }
    let changes = reverse.changes();
    if let Some(guides) = &changes.guides {
        state.set_red(reverse_path(&guides.red));
        state.set_yellow(reverse_path(&guides.yellow));
        state.set_green(reverse_path(&guides.green));
    }
    let set_rows = |model: ModelRc<ReverseShape>, shapes: &[reverse::Shape]| {
        for (row, s) in shapes.iter().enumerate() {
            let new = ReverseShape {
                path: reverse_path(&s.path),
                level: i32::from(s.level),
            };
            if model.row_data(row).as_ref() != Some(&new) {
                model.set_row_data(row, new);
            }
        }
    };
    if let Some(zones) = &changes.zones {
        set_rows(state.get_zones(), zones);
    }
    if let Some(obstacles) = &changes.obstacles {
        set_rows(state.get_obstacles(), obstacles);
    }
    if let Some(shown) = changes.shown {
        if shown {
            // As the settings (or a stick's file) have it now.
            let view = camera_view::current();
            state.set_wide(view.wide());
            state.set_panel(view.panel);
        }
        state.set_shown(shown);
    }
    !changes.is_empty()
}

/// Where the driver has the camera's picture (panel pixels), for the guide lines.
fn place_picture(ui: &AppWindow, picture: Option<[i32; 4]>) {
    let state = ui.global::<ReverseState>();
    let scale = ui.window().scale_factor();
    let [x, y, w, h] = picture.unwrap_or_default().map(|n| n as f32 / scale);
    state.set_picture_x(x);
    state.set_picture_y(y);
    state.set_picture_width(w);
    state.set_picture_height(h);
}

/// Draws the bar with which the knob sets the camera's picture, or takes it away.
fn show_camera_bar(ui: &AppWindow, bar: &camera_bar::Bar) {
    let state = ui.global::<ReverseState>();
    if let Some((name, percent)) = bar.shown() {
        state.set_bar_name(name.into());
        state.set_bar_percent(percent.into());
    }
    state.set_bar_shown(bar.shown().is_some());
}

/// The reverse view's fixed settings and geometry, once at start-up.
fn setup_reverse(ui: &AppWindow, cfg: &reverse::Config) {
    let state = ui.global::<ReverseState>();
    state.set_see_through(cfg.see_through);
    state.set_sensors(cfg.sensors);
    state.set_view_width(reverse::VIEW_W as f32);
    state.set_view_height(reverse::VIEW_H as f32);
    state.set_panel_view_width(reverse::PANEL_W as f32);
    state.set_panel_view_height(reverse::PANEL_H as f32);
    state.set_px_per_m(reverse::PX_PER_M as f32);
    let unlit: Vec<ReversePath> = reverse::unlit().iter().map(reverse_path).collect();
    state.set_unlit(ModelRc::from(Rc::new(VecModel::from(unlit))));
    let empty = |n| ModelRc::from(Rc::new(VecModel::from(vec![ReverseShape::default(); n])));
    state.set_zones(empty(8));
    state.set_obstacles(empty(4));
}

fn dispatch(ui: &AppWindow, name: &str, down: bool) -> Result<(), String> {
    let text = key_text(name)?;
    ui.global::<Focus>().set_touched(false);
    ui.window().dispatch_event(if down {
        WindowEvent::KeyPressed { text }
    } else {
        WindowEvent::KeyReleased { text }
    });
    advance(16);
    Ok(())
}

/// Hands the window what a touch line came to; whether there was anything.
fn dispatch_touch(ui: &AppWindow, events: Vec<WindowEvent>) -> bool {
    let any = !events.is_empty();
    if any {
        let f = ui.global::<Focus>();
        f.set_touched(true);
        f.set_top_home(false);
    }
    for event in events {
        ui.window().dispatch_event(event);
        advance(16);
    }
    any
}

/// A touch line: for the calibration while it is open, else for the page.
/// Whether the screen may have changed.
fn hear_touch(
    ui: &AppWindow,
    c: &RefCell<Controller>,
    touch: &mut touch::Touch,
    signal: touch::Signal,
    covered: bool,
    now: std::time::Instant,
) -> bool {
    // A car without a touch panel (CIC): whatever the MCU sends is no finger.
    if !car::current().touch() {
        return false;
    }
    touch.watch(signal, now);
    if c.borrow().calibration.is_none() {
        return dispatch_touch(ui, touch.heard(signal, covered));
    }
    let taken = dispatch_touch(ui, touch.cancel());
    let finger = touch.raw(signal, covered);
    finger.is_some_and(|f| c.borrow_mut().calibration_heard(ui, f, now)) || taken
}

/// After every message: a finger that has rested long enough opens the
/// calibration, an open one runs out, and a new matrix goes into use.
fn follow_calibration(
    ui: &AppWindow,
    c: &RefCell<Controller>,
    touch: &mut touch::Touch,
    covered: bool,
    now: std::time::Instant,
) {
    if touch.held(now) && !covered && touch_panel::available() && c.borrow().calibration.is_none() {
        dispatch_touch(ui, touch.cancel());
        c.borrow_mut().start_calibration(ui, now);
    }
    let mut c = c.borrow_mut();
    c.calibration_tick(ui, now);
    if let Some(matrix) = c.touch_matrix.take() {
        touch.set_matrix(matrix);
    }
}

/// When `follow_calibration` has something to do next, if at all.
fn calibration_wait(c: &Controller, touch: &touch::Touch, now: std::time::Instant) -> Option<Duration> {
    let open = c.calibration.as_ref().map(|c| c.left(now));
    let hold = touch.hold_left(now).filter(|_| touch_panel::available());
    open.into_iter().chain(hold).min()
}

fn tap(ui: &AppWindow, name: &str) -> Result<(), String> {
    dispatch(ui, name, true)?;
    dispatch(ui, name, false)?;
    settle(ui);
    Ok(())
}

fn state(ui: &AppWindow, c: &Controller, width: u32, height: u32) -> Value {
    json!({"product":"OpenP2000","width":width,"height":height,"page":format!("{:?}",ui.get_page()),
        "home_tiles":ui.get_home_tiles().iter().map(|t|format!("{t:?}")).collect::<Vec<_>>(),"focus_zone":format!("{:?}",ui.global::<Focus>().get_zone()),
        "focus_index":ui.global::<Focus>().get_main_index(),
        "editing":ui.global::<Focus>().get_editing(),"settings_title":ui.global::<SettingsState>().get_title().as_str(),
        "settings_depth":c.route.len(),"pressed_events":c.pressed,"released_events":c.released,"held_keys":c.held.len(),
        "activations":c.activations,"unavailable_actions":c.unavailable_actions,
        "phone":if ui.get_phone()==PhoneState::Streaming{"streaming"}else{"disconnected"},
        "device_connected":c.status.connected>0,"paired_devices":c.status.paired,"active_phone":c.status.phone,
        "track":ui.get_track_title().as_str(),"artist":ui.get_artist().as_str(),"playing":ui.get_playing(),
        "settings_rows":if ui.get_page()==Page::Settings{c.rows.iter().map(|r|json!({"label":r.label,"value":r.value,"kind":format!("{:?}",r.kind),"enabled":r.enabled,"checked":r.checked})).collect()}else{Vec::new()},
        "projection":if ui.get_simulator_replay_active(){"simulator_replay"}else{"not_connected"},
        "replay_label":ui.get_simulator_replay_label().as_str(),
        "reverse":ui.global::<ReverseState>().get_shown(),
        "setup":c.setup_state(),"setup_shown":ui.global::<SetupState>().get_shown(),
        "touch_calibration":ui.global::<TouchCalibrationState>().get_active(),"clock":ui.get_clock().as_str(),
        "renderer":"Slint software","hardware_decode_qualified":false})
}

/// The "Connecting to <phone>" overlay as it is now.
fn show_connecting(ui: &AppWindow, alpha: f32, phone: &str, frame: i32) {
    let o = ui.global::<OverlayState>();
    if o.get_connect_alpha() != alpha {
        o.set_connect_alpha(alpha);
    }
    if alpha > 0.0 {
        make_rings(&o);
        o.set_connect_text(connecting::text(phone).into());
        o.set_connect_frame(frame);
    }
}

/// The spinner's pictures for the card as it is now, made when the overlay is
/// first shown and again only if the card changes size.
fn make_rings(o: &OverlayState<'_>) {
    let ring = spinner::Ring::of(o.get_ring_diameter(), o.get_ring_dot());
    if o.get_connect_ring_side() == ring.side as i32 && o.get_connect_rings().row_count() > 0 {
        return;
    }
    let pictures: Vec<slint::Image> = (0..spinner::PICTURES)
        .map(|frame| {
            let bytes = spinner::picture(ring, frame);
            let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &bytes, ring.side, ring.side,
            );
            slint::Image::from_rgba8_premultiplied(pixels)
        })
        .collect();
    o.set_connect_ring_side(ring.side as i32);
    o.set_connect_rings(ModelRc::from(Rc::new(VecModel::from(pictures))));
}

fn atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, data)?;
    std::fs::rename(temp, path)
}
fn snapshot(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    c: &Controller,
    out: &Path,
    width: u32,
    height: u32,
    name: Option<&str>,
) -> Result<Value, Box<dyn std::error::Error>> {
    settle(ui);
    let dump = DUMP_FRAMES.with(Cell::get) || name.is_some();
    if dump {
        window.request_redraw();
    }
    let fast = FAST.with(Cell::get);
    let pixel_count = width as usize * height as usize;
    let mut shadow = SHADOW.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if shadow.len() != pixel_count {
        shadow = vec![PremultipliedRgbaColor::default(); pixel_count];
        window.request_redraw();
    } else if !fast {
        // Full-repaint mode starts every frame from a cleared buffer, as before.
        shadow.fill(PremultipliedRgbaColor::default());
    }
    trace::mark("snapshot: settle and buffer alloc");
    let usage_before = frame_log::enabled().then(frame_log::thread_usage);
    let started = std::time::Instant::now();
    let mut region = None;
    window.draw_if_needed(|r| {
        region = Some(r.render(&mut shadow, width as usize));
    });
    let render_us = started.elapsed().as_micros() as u32;
    trace::mark("snapshot: draw_if_needed (render)");
    let rendered = region.is_some();
    // Held (start-up of `--core`): render, keep the frame, write nothing. The
    // first write after the hold is the whole frame as it then is.
    let held = HOLD.with(Cell::get);
    if rendered && held {
        UNWRITTEN.with(|u| u.set(true));
    }
    let flush = !held && UNWRITTEN.with(|u| u.replace(false));
    // Changed rectangles, clipped to the frame; the whole frame outside FAST mode.
    let rects: Vec<(usize, usize, usize, usize)> = match &region {
        _ if flush => vec![(0, 0, width as usize, height as usize)],
        Some(region) if fast => region
            .iter()
            .filter_map(|(pos, size)| {
                let x = (pos.x.max(0) as usize).min(width as usize);
                let y = (pos.y.max(0) as usize).min(height as usize);
                let w = (size.width as usize).min(width as usize - x);
                let h = (size.height as usize).min(height as usize - y);
                (w > 0 && h > 0).then_some((x, y, w, h))
            })
            .collect(),
        Some(_) => vec![(0, 0, width as usize, height as usize)],
        None => Vec::new(),
    };
    // Partial repaint leaves a pixel row or column cleared but not redrawn
    // where an item ends between two pixels (`seams`): draw those again as
    // whole pixels and write them with this frame.
    let mut rects = rects;
    if fast && rendered && !HOLES.with(Cell::get) && rects.iter().any(|&rect| unpainted_edge(&shadow, width as usize, rect)) {
        let strips = seams(&shadow, width as usize, height as usize, &rects);
        if !strips.is_empty() {
            use i_slint_core::lengths::{LogicalPoint, LogicalRect, LogicalSize};
            use i_slint_core::renderer::RendererSealed;
            let scale = window.scale_factor();
            window.request_redraw();
            window.draw_if_needed(|r| {
                for &(x, y, w, h) in &strips {
                    let rect = LogicalRect::new(
                        LogicalPoint::new(x as f32 / scale, y as f32 / scale),
                        LogicalSize::new(w as f32 / scale, h as f32 / scale),
                    );
                    r.mark_dirty_region(rect.into());
                }
                r.render(&mut shadow, width as usize);
            });
            rects.extend(strips);
            trace::mark("snapshot: seams redrawn");
        }
    }
    let pixels = &shadow;
    let usage = usage_before.map(|before| (before, frame_log::thread_usage()));
    let mut result: Result<(), Box<dyn std::error::Error>> = Ok(());
    if rendered || flush {
        let write_started = std::time::Instant::now();
        result = FRAMEBUFFER.with(|fb| -> Result<(), Box<dyn std::error::Error>> {
            if let Some(fb) = fb.borrow().as_ref()
                && !held
            {
                for &(x, y, w, h) in &rects {
                    write_around(fb, pixels, (x, y, w, h))?;
                }
            }
            Ok(())
        });
        let write_us = write_started.elapsed().as_micros() as u32;
        let write_ms = write_us / 1000;
        trace::mark("snapshot: framebuffer write");
        let dirty: usize = rects.iter().map(|r| r.2 * r.3).sum();
        if let Some(usage) = usage {
            frame_log::line(render_us, usage, write_us, dirty, rects.len(), held);
        }
        LAST_FRAME_TIMING.with(|t| t.set((render_us, write_ms, dirty as u32, rects.len() as u32)));
        let fold = |h: u64, p: &PremultipliedRgbaColor| {
            [p.red, p.green, p.blue]
                .into_iter()
                .fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
        };
        // (the core loop has no use for it, and it reads all that was drawn again)
        let fingerprint = if LEAN.with(Cell::get) {
            0
        } else if fast {
            // Changes whenever a changed region differs; not a whole-frame hash.
            // Each region's place and every eighth pixel of it: folding every
            // pixel took longer than writing them (a scrolled list is about
            // 500,000 px on each knob step) and only says that a frame changed.
            let mut h = LAST_FRAME_FINGERPRINT.with(Cell::get) | 1;
            for &(x, y, w, hgt) in &rects {
                h = [x, y, w, hgt]
                    .into_iter()
                    .fold(h, |h, v| (h ^ v as u64).wrapping_mul(0x100000001b3));
                for row in y..y + hgt {
                    let start = row * width as usize + x;
                    h = pixels[start..start + w].iter().step_by(8).fold(h, fold);
                }
            }
            h
        } else {
            pixels.iter().fold(0xcbf29ce484222325_u64, fold)
        };
        LAST_FRAME_FINGERPRINT.with(|value| value.set(fingerprint));
    }
    if rendered && result.is_ok() {
        result = (|| -> Result<(), Box<dyn std::error::Error>> {
        if dump {
            let rgba: Vec<u8> = pixels
                .iter()
                .flat_map(|p| [p.red, p.green, p.blue, 255])
                .collect();
            let rgb: Vec<u8> = pixels
                .iter()
                .flat_map(|p| [p.red, p.green, p.blue])
                .collect();
            let bgra: Vec<u8> = pixels
                .iter()
                .flat_map(|p| [p.blue, p.green, p.red, 255])
                .collect();
            let rgb565: Vec<u8> = pixels
                .iter()
                .flat_map(|p| {
                    (((u16::from(p.red) >> 3) << 11)
                        | ((u16::from(p.green) >> 2) << 5)
                        | (u16::from(p.blue) >> 3))
                        .to_le_bytes()
                })
                .collect();
            let image =
                image::RgbaImage::from_raw(width, height, rgba).ok_or("invalid frame size")?;
            let temporary = out.join("frame.tmp.png");
            image.save(&temporary)?;
            std::fs::rename(temporary, out.join("frame.png"))?;
            atomic(&out.join("frame.rgb"), &rgb)?;
            atomic(&out.join("frame.bgra"), &bgra)?;
            atomic(&out.join("frame.rgb565"), &rgb565)?;
        }
        Ok(())
        })();
    }
    SHADOW.with(|s| *s.borrow_mut() = shadow);
    result?;
    if LEAN.with(Cell::get) {
        return Ok(Value::Null);
    }
    let mut status = state(ui, c, width, height);
    let (render_us, write_ms, dirty, rect_count) = LAST_FRAME_TIMING.with(Cell::get);
    status["display_held"] = held.into();
    status["frame_timing"] = json!({"rendered": rendered, "render_ms": render_us / 1000, "render_us": render_us, "write_ms": write_ms, "changed_pixels": dirty, "rectangles": rect_count});
    status["frame_fingerprint"] = LAST_FRAME_FINGERPRINT
        .with(|value| format!("{:016x}", value.get()))
        .into();
    status["framebuffer"]=FRAMEBUFFER.with(|fb|fb.borrow().as_ref().map_or(Value::Null,|fb|json!({"width":fb.var.xres,"height":fb.var.yres,"bits_per_pixel":fb.var.bits_per_pixel,"line_length":fb.fix.line_length,"xoffset":fb.var.xoffset,"yoffset":fb.var.yoffset})));
    let bytes = serde_json::to_vec_pretty(&status)?;
    LAST_STATE_BYTES.with(|previous| -> std::io::Result<()> {
        if *previous.borrow() != bytes {
            atomic(&out.join("state.json"), &bytes)?;
            *previous.borrow_mut() = bytes;
        }
        Ok(())
    })?;
    if let Some(name) = name {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err("snapshot name must contain letters, digits, - or _".into());
        }
        std::fs::copy(out.join("frame.png"), out.join(format!("{name}.png")))?;
        atomic(
            &out.join(format!("{name}.json")),
            &serde_json::to_vec_pretty(&status)?,
        )?;
    }
    Ok(status)
}

/// From the settings root: open Appearance, push Dark Mode twice with the
/// controller and touch its box once (the P2000 tree has no such row: CarPlay,
/// Auto Connect there, and the file of kept settings is read back after). Each push flips the value, keeps the
/// page and the focus, and changes the drawn box; back on the root after.
fn toggle_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let (page, label) = if Profile::detect().p2000 { ("Android Auto & Apple CarPlay", "Auto Connect") } else { ("Appearance", "Dark Mode") };
    let appearance = index_of(page).ok_or("no page with a checkbox")?;
    // Back is focus stop 0 on every page: row i is focus stop i + 1.
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    for _ in 0..=appearance {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), page);
    let row = index_of(label).ok_or("no checkbox row")?;
    let checked = || c.borrow().rows[row].checked;
    let focus = row as i32 + 1; // Back is focus stop 0
    for _ in 0..focus {
        tap(ui, "Down")?;
    }
    assert_eq!(ui.global::<Focus>().get_main_index(), focus);
    let before = checked();
    let off = capture("toggle-before")?;
    tap(ui, "Enter")?;
    assert_eq!(checked(), !before, "a push on a checkbox flips it");
    assert_eq!(ui.global::<Focus>().get_main_index(), focus, "the focus stays on the row");
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), page);
    let on = capture("toggle-after")?;
    assert_ne!(
        off["frame_fingerprint"], on["frame_fingerprint"],
        "the box is drawn differently"
    );
    tap(ui, "Enter")?;
    assert_eq!(checked(), before, "a second push flips it back");
    let back = capture("toggle-again")?;
    assert_eq!(off["frame_fingerprint"], back["frame_fingerprint"]);
    ui.global::<SettingsState>().invoke_toggle(row as i32);
    assert_eq!(checked(), !before, "touching the box flips it");
    ui.global::<SettingsState>().invoke_toggle(row as i32);
    assert_eq!(checked(), before);
    if Profile::detect().p2000 {
        kept_checks(ui, c, row, capture)?;
    }
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// The back chevron of the main settings page, as on its child pages: the
/// first focus stop, where the page opens; a push on it, a touch on it and
/// the Back key all lead to Home. A child page's chevron, pushed or touched,
/// leads one page up. From and back to the settings root.
fn settings_back_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let s = ui.global::<SettingsState>();
    let f = ui.global::<Focus>();
    let open = |ui: &AppWindow| -> Result<(), String> {
        tap(ui, "Home")?;
        turn_to(ui, HomeTile::Settings)?;
        tap(ui, "Enter")
    };
    let at_root = || {
        assert_eq!(ui.get_page(), Page::Settings);
        assert!(c.borrow().route.is_empty());
        assert!(s.get_can_back(), "the main page has the chevron");
        assert_eq!(s.get_focus_base(), 1, "and it is a focus stop");
        assert_eq!(
            (f.get_zone(), f.get_main_index()),
            (FocusZone::Main, 0),
            "on Back, as every page starts"
        );
    };
    let at_home = |name: &str, capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>| -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!((ui.get_page(), f.get_main_index()), (Page::Home, 0));
        assert_eq!(capture(name)?["frame_fingerprint"], home["frame_fingerprint"]);
        Ok(())
    };
    // The knob: the chevron is where the page opens, the rows follow it,
    // and turning back stops on it. A push on it: Home.
    open(ui)?;
    at_root();
    let on_back = capture("settings-back-focused")?;
    tap(ui, "Down")?;
    assert_eq!(f.get_main_index(), 1, "the first row");
    let on_row = capture("settings-back-row")?;
    assert_ne!(on_back["frame_fingerprint"], on_row["frame_fingerprint"], "the chevron shows its focus");
    tap(ui, "Up")?;
    tap(ui, "Up")?;
    assert_eq!(f.get_main_index(), 0);
    tap(ui, "Enter")?;
    at_home("settings-back-push", capture)?;
    // A touch on it: Home, wherever the focus is.
    open(ui)?;
    tap(ui, "Down")?;
    tap(ui, "Down")?;
    s.invoke_back();
    at_home("settings-back-touch", capture)?;
    // The Back key: Home, as before.
    open(ui)?;
    tap(ui, "Down")?;
    tap(ui, "Escape")?;
    at_home("settings-back-key", capture)?;
    // A child page: its chevron, pushed or touched, leads one page up.
    open(ui)?;
    down_enter(ui, 1)?;
    assert!(!c.borrow().route.is_empty());
    assert_eq!(f.get_main_index(), 0);
    tap(ui, "Enter")?;
    at_root();
    down_enter(ui, 1)?;
    tap(ui, "Down")?;
    s.invoke_back();
    at_root();
    Ok(())
}

/// `--check`: the file of settings kept across a power-off, in the output directory.
fn kept_test_files(output: &Path) -> std::io::Result<()> {
    use livi_ui_model::settings::kept;
    let dir = output.join("kept-settings-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var(kept::FILE_ENV, dir.join("state/ui-settings.conf"));
        std::env::set_var(kept::DEBOUNCE_ENV, "200");
    }
    Ok(())
}

/// On the P2000's CarPlay page, focus on Auto Connect (row `auto`), after its
/// four pushes: the file of kept settings holds the switch as it is now, in
/// one write. Then the music volume, turned down ten steps on its own page:
/// one more write, with the last level. Back on the CarPlay page after.
fn kept_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    auto: usize,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::kept;
    let file = kept::file().ok_or("no kept settings test file")?;
    let lines = || -> Vec<String> {
        std::fs::read_to_string(&file).unwrap_or_default().lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect()
    };
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let labels: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    assert_eq!(labels, ["Wireless Android Auto", "Wireless CarPlay", "Auto Connect", "Phone Appearance", "Music volume", "Navigation volume", "Voice assistant volume", "Call volume", "Driving side"]);
    assert!(kept::wait_idle(Duration::from_secs(5)));
    let on = c.borrow().rows[auto].checked;
    assert_eq!(lines(), [format!("autoConn={on}")], "the four pushes, one line");
    let written = kept::writes();
    assert!((1..=4).contains(&written), "{written}");
    // Music volume: its own page, ten steps down.
    let music = index_of("Music volume").ok_or("no Music volume row")?;
    for _ in 0..(music - auto) {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Music volume");
    capture("settings-carplay-volume")?;
    let before = c.borrow().state["config"]["audioVolume"].as_f64();
    for _ in 0..10 {
        c.borrow_mut().adjust(ui, -1);
    }
    let level = c.borrow().state["config"]["audioVolume"].as_f64().ok_or("the knob does not change the level")?;
    assert_ne!(Some(level), before);
    assert!(kept::wait_idle(Duration::from_secs(5)));
    assert_eq!(lines(), [format!("autoConn={on}"), format!("audioVolume={level:.2}")]);
    assert_eq!(kept::writes(), written + 1, "ten steps, one write");
    assert!(!file.with_extension("conf.tmp").exists());
    tap(ui, "Escape")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Android Auto & Apple CarPlay");
    Ok(())
}

/// From the first tile of Home, the knob turned to `tile`.
fn turn_to(ui: &AppWindow, tile: HomeTile) -> Result<(), String> {
    let at = ui.get_home_tiles().iter().position(|t| t == tile).ok_or("no such tile")?;
    for _ in 0..at {
        tap(ui, "Right")?;
    }
    Ok(())
}

/// A finger on the panel at a pixel, down and up.
fn touch_at(ui: &AppWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    ui.window().dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    ui.window().dispatch_event(WindowEvent::PointerExited);
    settle(ui);
}

/// The Car page: its button on Home is there once the MCU has said that it passes on
/// the car's messages; the knob and a finger open it, and it shows what the car says.
fn car_page_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let state = ui.global::<CarState>();
    let tiles = ui.get_home_tiles().row_count() as i32;
    let (button, home) = ((20.0, 18.0), (ui.global::<Ui>().get_width() - 20.0, 18.0));
    let turn_past = || -> Result<(), String> {
        tap(ui, "Home")?;
        (0..tiles + 2).try_for_each(|_| tap(ui, "Right"))
    };
    turn_past()?;
    assert_eq!(f.get_main_index(), tiles - 1, "no button without such an MCU");
    touch_at(ui, button.0, button.1);
    assert_eq!(ui.get_page(), Page::Home);
    assert!(c.borrow_mut().porsche_fitted(ui) && !c.borrow_mut().porsche_fitted(ui), "a frame for the first word only");
    turn_past()?;
    assert_eq!(f.get_main_index(), tiles - 1, "not after the last tile");
    tap(ui, "Home")?;
    assert_eq!(f.get_main_index(), 0, "Home starts on its first tile");
    tap(ui, "Left")?;
    tap(ui, "Left")?;
    assert_eq!(f.get_main_index(), tiles, "before the first tile, as on the screen");
    tap(ui, "Right")?;
    assert_eq!(f.get_main_index(), 0);
    tap(ui, "Left")?;
    capture("compact-home-car")?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), f.get_main_index()), (Page::Car, 0));
    assert!(state.get_bars().iter().all(|b| b.value == "–") && state.get_values().iter().all(|v| v.value == "–"));
    let now = std::time::Instant::now();
    let hear = |id: u32, d: [u8; 8]| {
        let line = json!({"signal": "can", "bus": 0, "id": id, "age": 0, "d": d});
        let message = cardata::Message::read(&line, now).flatten().expect("a message");
        c.borrow_mut().porsche_hears(ui, &message, now)
    };
    let engine = [0, 0x80, 113, 128, 0, 155, 85, 40];
    assert!(hear(0x311, engine) && !hear(0x311, engine), "a frame for news only");
    assert!(hear(0x211, [0xbc, 0x10, 0x80, 0, 0x58, 0xd0, 0x70, 0]));
    let shown: Vec<_> = state.get_bars().iter().map(|b| b.value).chain(state.get_values().iter().map(|v| v.value)).collect();
    assert_eq!(shown, ["95 °C", "3.4 bar", "–", "P", "–", "14.2 V"]);
    let clock = ui.get_clock();
    assert!(hear(0x301, [0x96, 3, 0, 0, 13, 58, 4, 0]) && ui.get_clock() == "13:58", "the car's time");
    capture("compact-car")?;
    assert!(hear(0x311, [0, 0x80, 113, 128, 0, 185, 85, 40]) && state.get_bars().iter().next().is_some_and(|b| b.hot));
    capture("compact-car-hot")?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home, "a push leads Home");
    assert!(!hear(0x311, engine), "nothing to draw on Home");
    touch_at(ui, button.0, button.1);
    assert_eq!(ui.get_page(), Page::Car, "touched");
    assert_eq!(state.get_bars().iter().next().map(|b| b.value), Some("95 °C".into()), "what came meanwhile");
    touch_at(ui, 30.0, 18.0);
    assert_eq!(ui.get_page(), Page::Car, "the title is no way back");
    touch_at(ui, home.0, home.1);
    assert_eq!(ui.get_page(), Page::Home, "the top row's Home");
    // As before for the checks after this one.
    c.borrow_mut().porsche = None;
    state.set_fitted(false);
    ui.set_clock(clock);
    tap(ui, "Home")?;
    Ok(())
}

/// The knob's order on the small panel (`Controller::small_order`): a page starts on its first
/// item, before that are Home and Back; the way back leads to the row and the scroll position the
/// page was left with; a finger takes the light off the top row. From and back to Home.
fn small_order_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let s = ui.global::<SettingsState>();
    let at = || (f.get_main_index(), f.get_top_home());
    let depth = || c.borrow().route.len();
    let print = |v: &Value| v["frame_fingerprint"].clone();
    c.borrow_mut().from_back = false;
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Settings, (1, false)), "on the first row");
    let first = capture("compact-order-first")?;
    tap(ui, "Left")?;
    assert_eq!(at(), (0, true), "then Home");
    let home = capture("compact-order-home")?;
    tap(ui, "Left")?;
    assert_eq!(at(), (0, false), "then Back");
    let back = capture("compact-order-back")?;
    assert!(print(&first) != print(&home) && print(&home) != print(&back) && print(&first) != print(&back), "each is lit");
    tap(ui, "Left")?;
    assert_eq!(at(), (0, false), "and no further");
    tap(ui, "Right")?;
    assert_eq!(at(), (0, true));
    tap(ui, "Right")?;
    assert_eq!(at(), (1, false));
    // The last row of a list that scrolls, and back: the same picture. By the key, then by Back.
    let rows = c.borrow().rows.len() as i32;
    for _ in 0..rows {
        tap(ui, "Right")?;
    }
    assert_eq!(at(), (rows, false));
    let left = capture("compact-order-last-row")?;
    assert!(s.get_scroll() < 0.0, "the list scrolls");
    for by_key in [true, false] {
        tap(ui, "Enter")?;
        assert_eq!((depth(), at(), s.get_scroll()), (1, (1, false), 0.0), "a child page from its top");
        if by_key {
            tap(ui, "Escape")?;
        } else {
            tap(ui, "Left")?;
            tap(ui, "Left")?;
            tap(ui, "Enter")?;
        }
        assert_eq!((depth(), at()), (0, (rows, false)), "the row it was left on");
        assert_eq!(print(&capture("compact-order-returned")?), print(&left), "scrolled as before");
    }
    // Settings opened anew starts at the top; Home by a push on it.
    for _ in 0..rows {
        tap(ui, "Left")?;
    }
    assert_eq!(at(), (0, true));
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Home, (0, false)), "a push on Home");
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    assert_eq!((at(), s.get_scroll()), ((1, false), 0.0));
    // A finger: neither Home nor Back stays lit.
    tap(ui, "Left")?;
    dispatch_touch(ui, vec![WindowEvent::PointerExited]);
    assert!(!f.get_top_home() && f.get_touched());
    tap(ui, "Home")?;
    assert!(!f.get_touched());
    // The phone's page starts on play, and has the same way out.
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Media, (2, false)), "on play");
    tap(ui, "Left")?;
    tap(ui, "Left")?;
    assert_eq!(at(), (0, true));
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home);
    // A page with nothing but Back and Home.
    turn_to(ui, HomeTile::Phone)?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), at()), (Page::Projection, (0, false)));
    tap(ui, "Right")?;
    tap(ui, "Right")?;
    assert_eq!(at(), (0, true));
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home);
    c.borrow_mut().from_back = true;
    Ok(())
}

/// The small panel's Home and top row (`Ui.compact`): every tile opens
/// its own page, pushed and touched where it is drawn; Back leads Home from
/// there and up one page from a page below it; the top row's Home and
/// scroll buttons work. From and back to Home.
fn compact_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let s = ui.global::<SettingsState>();
    let tiles = ui.get_home_tiles().row_count();
    let opened = |i: usize| {
        let tile = home_tile(ui, i as i32);
        assert_eq!(Some(ui.get_page()), tile.map(tile_page), "tile {i}");
        if ui.get_page() == Page::Settings {
            assert_eq!(s.get_title(), "Settings", "tile {i}");
        }
        // (the phone's page: on play)
        let start = if tile == Some(HomeTile::Media) { 2 } else { 0 };
        assert_eq!(f.get_main_index(), start, "tile {i}: on Back, as every page starts here");
        f.set_main_index(0);
    };
    let (width, height) = (ui.global::<Ui>().get_width(), ui.global::<Ui>().get_height());
    let home_button = (width - 20.0, 18.0);
    for i in 0..tiles {
        tap(ui, "Home")?;
        for _ in 0..i {
            tap(ui, "Right")?;
        }
        tap(ui, "Enter")?;
        opened(i);
        capture(&format!("compact-tile-{i}"))?;
        tap(ui, "Escape")?;
        assert_eq!((ui.get_page(), f.get_main_index()), (Page::Home, 0), "Back from tile {i}");
        // The tile's outer corner and its middle, then the top row's Home button.
        for (dx, dy) in [(0.5, 0.5), (0.06, 0.04)] {
            touch_at(ui, (i as f32 + dx) * width / tiles as f32, height - 54.0 * (1.0 - dy));
            opened(i);
            touch_at(ui, home_button.0, home_button.1);
            assert_eq!(ui.get_page(), Page::Home, "the Home button from tile {i}");
            assert_eq!((f.get_zone(), f.get_main_index()), (FocusZone::Main, 0), "the knob goes on from there");
        }
    }
    // The picture over the bar opens nothing.
    tap(ui, "Home")?;
    touch_at(ui, width / 2.0, height / 3.0);
    assert_eq!(ui.get_page(), Page::Home);
    car_page_checks(ui, c, capture)?;
    small_order_checks(ui, c, capture)?;
    // From Settings itself Back on Connections leads to Settings.
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    down_enter(ui, 1)?;
    assert_eq!(s.get_title(), "Connections");
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), s.get_title().as_str()), (Page::Settings, "Settings"));
    // The title's last letters lead back too, the room behind them does not.
    down_enter(ui, 1)?;
    touch_at(ui, 170.0, 18.0);
    assert_eq!(s.get_title(), "Connections", "beside the title");
    touch_at(ui, 110.0, 18.0);
    assert_eq!((ui.get_page(), s.get_title().as_str()), (Page::Settings, "Settings"));
    // A list longer than the page: down to its end and up again by touch, the
    // focus left where it was. (Only the flat look has buttons for that.)
    if !car::current().flat() {
        tap(ui, "Home")?;
        return Ok(());
    }
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    let car = c.borrow().rows.iter().position(|r| r.label == "Car").ok_or("Car")?;
    down_enter(ui, 1 + car)?;
    let print = |v: Value| v["frame_fingerprint"].clone();
    let top = print(capture("compact-scroll-top")?);
    let (up, down) = ((width - 40.0 - 54.0, 18.0), (width - 40.0 - 18.0, 18.0));
    touch_at(ui, up.0, up.1);
    assert_eq!(print(capture("compact-scroll-top")?), top, "nothing above the first row");
    let (mut end, mut pages) = (top.clone(), 0);
    loop {
        touch_at(ui, down.0, down.1);
        let next = print(capture("compact-scroll-end")?);
        if next == end {
            break; // nothing below the last row
        }
        (end, pages) = (next, pages + 1);
        assert!(pages < 6, "the list has an end");
    }
    assert!(pages > 0, "longer than the page");
    for _ in 0..pages {
        touch_at(ui, up.0, up.1);
    }
    assert_eq!(print(capture("compact-scroll-top")?), top);
    assert_eq!((c.borrow().route.len(), f.get_main_index()), (1, 0));
    tap(ui, "Home")?;
    Ok(())
}

/// Touches on the phone's picture reach core at their place on it, and only
/// while the picture shows: not under the reverse view, not while the
/// calibration is open, not on the page without a phone. From and back to Home.
fn phone_touch_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use touch::Signal::{Down, Up};
    let now = std::time::Instant::now();
    let size = (ui.global::<Ui>().get_width() as u32, ui.global::<Ui>().get_height() as u32);
    let mut touch = touch::Touch::new(None, size);
    let step = |v: f64| (v * 255.0).round() as u16 * 255;
    let hear = |touch: &mut touch::Touch, signal, covered| {
        hear_touch(ui, c, touch, signal, covered, now);
        match c.borrow_mut().phone_touch.take() {
            Some(Input::Pointer { points, .. }) => Some((points[0].phase, points[0].x, points[0].y)),
            _ => None,
        }
    };
    let near = |sent: Option<(Phase, f64, f64)>, phase, (x, y): (f64, f64)| {
        let ok = sent.is_some_and(|s| s.0 == phase && (s.1 - x).abs() < 0.01 && (s.2 - y).abs() < 0.01);
        assert!(ok, "{phase:?} at ({x}, {y}): {sent:?}");
    };
    let at = |x: f64, y: f64| Down { x: step(x), y: step(y) };
    let phone = ui.get_phone();
    c.borrow_mut().open_page(ui, Page::Projection);
    settle(ui);

    ui.set_phone(PhoneState::Connected);
    settle(ui);
    assert_eq!(hear(&mut touch, at(0.5, 0.5), false), None, "no picture yet");
    assert_eq!(hear(&mut touch, Up, false), None);

    ui.set_phone(PhoneState::Streaming);
    settle(ui);
    for (x, y) in [(0.0, 0.0), (0.02, 0.98), (0.98, 0.02), (0.5, 0.5), (0.98, 0.98)] {
        near(hear(&mut touch, at(x, y), false), Phase::Down, (x, y));
        near(hear(&mut touch, Up, false), Phase::Up, (x, y));
    }
    near(hear(&mut touch, at(0.8, 0.5), false), Phase::Down, (0.8, 0.5));
    near(hear(&mut touch, at(0.2, 0.4), false), Phase::Move, (0.2, 0.4));
    near(hear(&mut touch, Up, false), Phase::Up, (0.2, 0.4));
    assert_eq!(ui.get_page(), Page::Projection);

    assert_eq!(hear(&mut touch, at(0.5, 0.5), true), None, "under the reverse view");
    assert_eq!(hear(&mut touch, Up, true), None);

    // The calibration takes the finger away from the phone.
    near(hear(&mut touch, at(0.5, 0.5), false), Phase::Down, (0.5, 0.5));
    follow_calibration(ui, c, &mut touch, false, now + touch::HOLD);
    assert!(c.borrow().calibration.is_some());
    let taken = c.borrow_mut().phone_touch.take();
    assert!(
        matches!(&taken, Some(Input::Pointer { points, .. }) if points[0].phase == Phase::Cancel),
        "{taken:?}"
    );
    assert_eq!(hear(&mut touch, Up, false), None);
    assert_eq!(hear(&mut touch, at(0.5, 0.5), false), None);
    assert_eq!(hear(&mut touch, Up, false), None);
    // Left alone, it closes.
    follow_calibration(ui, c, &mut touch, false, now + touch::HOLD * 8);
    assert!(c.borrow().calibration.is_none());

    ui.set_phone(phone);
    tap(ui, "Home")?;
    assert_eq!(ui.get_page(), Page::Home);
    Ok(())
}

/// Home's first entry and its page say what the connected phone runs, and "Phone"
/// before and after.
fn phone_name_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    tap(ui, "Home")?;
    let phone = ui.get_phone();
    assert_eq!(ui.get_phone_name(), "Phone");
    let idle = capture("home-phone-none")?;
    for (session, name) in [("carplay", "CarPlay"), ("androidauto", "Android Auto")] {
        let state = json!({"sessions": {"active": session}, "devices": [
            {"id": "aa", "name": "Test phone", "protocol": session, "status": "active", "session": 1}
        ]});
        c.borrow_mut().follow(ui, Some(&state));
        assert_eq!(ui.get_phone_name(), name);
        assert_eq!(c.borrow().status.phone, "Test phone");
        ui.set_phone(PhoneState::Streaming);
        let on = capture(&format!("home-phone-{session}"))?;
        assert_ne!(on["frame_fingerprint"], idle["frame_fingerprint"], "{name} is on the tile");
        ui.set_phone(PhoneState::Connected);
        tap(ui, "Enter")?;
        assert_eq!(ui.get_page(), Page::Projection);
        capture(&format!("projection-connecting-{session}"))?;
        tap(ui, "Escape")?;
    }
    c.borrow_mut().follow(ui, None);
    ui.set_phone(phone);
    assert_eq!(ui.get_phone_name(), "Phone", "the phone is gone");
    assert_eq!(capture("home-phone-gone")?["frame_fingerprint"], idle["frame_fingerprint"]);
    Ok(())
}

/// A car without a touch panel (CIC): touch lines do nothing, a resting finger opens no
/// calibration and Settings > System has no page for it.
/// The drive recorder (drives_ui.rs): Home's entry, the live view, the three other pages with the
/// knob and a finger, by day too, and the deletion. From Home and back there.
fn drives_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("openp2000-drives-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let state = || ui.global::<DrivesState>();
    let stop = || ui.global::<Focus>().get_main_index();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let turn = |key: &str, count: usize| (0..count).try_for_each(|_| tap(ui, key));
    let to = |label: &str| -> Result<(), Box<dyn std::error::Error>> {
        let row = index_of(label).ok_or_else(|| format!("no row {label}"))? as i32 + 1;
        turn("Down", (row - stop()).max(0) as usize)?;
        turn("Up", (stop() - row).max(0) as usize)?;
        Ok(())
    };
    let open = |label: &str| -> Result<(), Box<dyn std::error::Error>> { to(label).and_then(|()| Ok(tap(ui, "Enter")?)) };
    let was_ready = telemetry_setting::mcu_ready();
    telemetry_setting::set_mcu(telemetry_setting::Mcu::Ready);
    c.borrow_mut().telemetry_fitted(ui);
    let live = || ui.global::<LiveState>();
    let (compact, wide) = (ui.global::<Ui>().get_compact(), ui.global::<Ui>().get_wide());
    let l = ui.global::<DrivesLayout>();
    let (left, across, seen) = (ui.global::<Ui>().get_margin(), l.get_plot_w(), l.get_seen());
    let dark = ui.global::<Theme>().get_dark();
    ui.global::<Theme>().set_dark(true);
    // Record: the live view, and nothing is recorded by that.
    c.borrow_mut().drives = drives::sample(&dir.join("live"))?;
    c.borrow_mut().drives.forget();
    turn_to(ui, HomeTile::Vehicle)?;
    capture("home-vehicle-drives")?;
    if ui.global::<Ui>().get_gauges_beside() {
        // The gauges' room: the car and the bar keep out of it.
        ui.set_home_gauges(telemetry_setting::WIDTH as f32);
        capture("home-gauges-room")?;
        ui.set_home_gauges(0.0);
    }
    tap(ui, "Enter")?;
    capture("vehicle-drives")?;
    let rows: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).filter(|l| l != "Fault codes").collect();
    let gauges = drives_setting::gauges_page();
    assert_eq!(gauges, !ui.global::<Ui>().get_gauges_beside());
    assert_eq!(rows[usize::from(gauges)..][..4], ["Record", "Timers", "Drives", "Delete all drives"]);
    if gauges {
        // A page of each, the knob's stops; a push leads on, here to Home, and the page is kept.
        let g = || ui.global::<GaugesState>();
        let pages = telemetry::sheets(wide);
        open("Gauges")?;
        assert_eq!((state().get_page(), stop(), g().get_pages(), g().get_note().as_str()), (DrivesPage::Gauges, 1, pages as i32, "No car data"));
        telemetry::pretend(&drives::pretended(std::time::Instant::now()));
        for page in 0..pages {
            assert_eq!((stop(), g().get_page()), (page as i32 + 1, page as i32));
            assert!(c.borrow_mut().gauges_live(ui, std::time::Instant::now() + GAUGES_STEP * (page as u32 + 1)));
            assert_eq!(g().get_note(), "");
            capture(&format!("gauges-{page}"))?;
            turn("Down", 1)?;
        }
        assert_eq!(stop(), pages as i32, "the last one");
        ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
        capture("gauges-day")?;
        ui.global::<Theme>().set_dark(true);
        tap(ui, "Enter")?;
        assert_eq!(ui.get_page(), Page::Home);
        // The wheel's buttons, from anywhere: through all of them and on.
        for page in 0..pages {
            c.borrow_mut().turn_gauges(ui, true);
            assert_eq!((state().get_page(), stop()), (DrivesPage::Gauges, page as i32 + 1));
        }
        c.borrow_mut().turn_gauges(ui, true);
        assert_eq!(ui.get_page(), Page::Home);
        c.borrow_mut().turn_gauges(ui, false);
        assert_eq!(stop(), pages as i32, "backwards begins with the last");
        touch_at(ui, left + 30.0, ui.global::<Ui>().get_height() * 0.5);
        assert_eq!(stop(), 1, "a tap goes round");
        tap(ui, "Escape")?;
        assert_eq!(title(), "Vehicle");
    }
    open("Record")?;
    assert_eq!((state().get_page(), stop(), live().get_recording(), live().get_talks()), (DrivesPage::Live, 1, false, false));
    capture("live-no-data")?;
    let step = || {
        let now = std::time::Instant::now();
        (0..10).for_each(|_| assert!(c.borrow_mut().drives_live(ui, now)));
    };
    let rehearse = |seconds| drives::rehearse(&mut c.borrow_mut().drives, seconds, std::time::Instant::now());
    c.borrow_mut().drives_follow(ui);
    rehearse(5);
    step();
    assert_eq!((live().get_talks(), live().get_places().as_str(), c.borrow_mut().drives.drives().len()), (true, if compact { "GPS: 2/s" } else { "GPS: 2 per second" }, 0));
    capture("live-ready")?;
    turn("Up", 1)?;
    assert_eq!((stop(), state().get_at()), (0, -1), "the way back");
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert!(live().get_recording() && drives_setting::recording());
    rehearse(125);
    step();
    assert_eq!((live().get_speed().as_str(), live().get_laps().row_count(), live().get_offers().row_count()), ("144", 3, 0));
    capture("live-recording")?;
    ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
    capture("live-recording-day")?;
    ui.global::<Theme>().set_dark(true);
    // A push asks; the way back from that is to go on.
    tap(ui, "Enter")?;
    assert_eq!((live().get_offers().row_count(), stop(), c.borrow().target_count(ui)), (3, 1, 4));
    capture("live-offers")?;
    tap(ui, "Escape")?;
    assert_eq!((live().get_offers().row_count(), state().get_page()), (0, DrivesPage::Live));
    // A turn leaves, and it goes on; Vehicle leads straight back.
    turn("Down", 1)?;
    if compact && !wide {
        assert!(live().get_second() && ui.get_page() == Page::Settings, "the other half first");
        capture("live-second")?;
        turn("Down", 1)?;
    }
    assert_eq!((ui.get_page(), ui.get_home_recording()), (Page::Home, true));
    capture("home-recording")?;
    turn_to(ui, HomeTile::Vehicle)?;
    tap(ui, "Enter")?;
    assert_eq!((state().get_page(), live().get_recording()), (DrivesPage::Live, true));
    tap(ui, "Escape")?;
    assert_eq!((title().as_str(), drives_setting::recording()), ("Vehicle", true));
    open("Record")?;
    tap(ui, "Enter")?;
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert_eq!((state().get_page(), drives_setting::recording(), stop()), (DrivesPage::Drive, false, 1));
    assert!(state().get_note().contains("2 laps, best 0:5"), "{}", state().get_note());
    capture("live-saved")?;
    tap(ui, "Escape")?;
    assert_eq!((title().as_str(), ui.get_home_recording()), ("Vehicle", false));
    // A finger has a button each for a lap and the end, where the car has a touch panel.
    open("Record")?;
    tap(ui, "Enter")?;
    rehearse(125);
    step();
    assert_eq!(live().get_touch(), car::current().touch());
    c.borrow_mut().live_touch(ui, Some(drives_ui::Offer::Lap));
    assert!(drives_setting::recording() && live().get_offers().row_count() == 0);
    c.borrow_mut().live_touch(ui, Some(drives_ui::Offer::Stop));
    assert_eq!((state().get_page(), drives_setting::recording(), stop()), (DrivesPage::Drive, false, 1));
    tap(ui, "Escape")?;
    tap(ui, "Home")?;
    ui.global::<Theme>().set_dark(dark);
    // None at all.
    c.borrow_mut().drives = drives::sample(&dir.join("none"))?;
    c.borrow_mut().drives.forget();
    turn_to(ui, HomeTile::Vehicle)?;
    tap(ui, "Enter")?;
    open("Drives")?;
    assert_eq!((state().get_empty(), stop(), c.borrow().target_count(ui)), (true, 0, 1));
    ui.global::<Theme>().set_dark(true);
    capture("drives-empty")?;
    tap(ui, "Enter")?;
    assert_eq!(title(), "Vehicle", "the chevron leads back");
    open("Timers")?;
    assert_eq!((state().get_empty(), stop()), (true, 1));
    tap(ui, "Escape")?;
    // Eight, the newest first; two of them with their logs.
    c.borrow_mut().drives = drives::sample(&dir.join("some"))?;
    let name = || state().get_name().to_string();
    open("Drives")?;
    assert_eq!((stop(), state().get_rows().row_count() as i32), (1, seen));
    assert!(!wide || (name() == "Today, 17:58" && state().get_plotted()));
    capture("drives")?;
    turn("Down", 5)?;
    assert_eq!(state().get_at(), seen - 1);
    assert!(!wide || (name() == "Fri 25 Dec, 11:40" && !state().get_plotted()));
    turn("Down", 4)?;
    assert_eq!((stop(), state().get_at()), (8, seen - 1), "the list ends, and scrolls by a row");
    assert!(!wide || name() == "Drive 9");
    capture("drives-last")?;
    turn("Up", 4)?;
    assert_eq!((stop(), state().get_at()), (4, seen - 5));
    turn("Up", 4)?;
    assert_eq!((stop(), state().get_at()), (0, -1), "the way back");
    capture("drives-back")?;
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert_eq!((state().get_page(), state().get_title().as_str(), stop()), (DrivesPage::Drive, "Today, 17:58", 1));
    turn("Down", 55)?;
    assert!((state().get_cursor_x() - (left + across * 55.0 / 99.0)).abs() < 1.0);
    capture("one-drive")?;
    turn("Down", 2)?;
    assert_eq!(state().get_reading(), "--", "the hole in this drive");
    turn("Down", 60)?;
    assert!((state().get_cursor_x() - left - across).abs() < 0.1 && state().get_reading_left(), "the end");
    capture("one-drive-end")?;
    touch_at(ui, 200.0, l.get_plot_y() + 20.0);
    assert!((state().get_cursor_x() - 200.0).abs() <= 7.0);
    ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
    capture("one-drive-day")?;
    tap(ui, "Escape")?;
    assert_eq!((state().get_page(), stop()), (DrivesPage::Drives, 1));
    capture("drives-day")?;
    ui.global::<Theme>().set_dark(true);
    // A finger, on one with nothing but its summary.
    touch_at(ui, 200.0, l.get_list_y() + l.get_row_h() * 3.5);
    assert_eq!((state().get_page(), state().get_plotted(), stop(), c.borrow().target_count(ui)), (DrivesPage::Drive, false, 0, 1));
    capture("one-drive-summary")?;
    touch_at(ui, 60.0, 18.0);
    assert_eq!((state().get_page(), stop()), (DrivesPage::Drives, 4));
    capture("drives-summary")?;
    tap(ui, "Escape")?;
    open("Timers")?;
    assert_eq!((state().get_page(), stop(), state().get_best().as_str(), state().get_runs().row_count()), (DrivesPage::Timers, 1, "4.5", 5));
    capture("timers")?;
    tap(ui, "Enter")?;
    if wide {
        assert_eq!((state().get_page(), stop()), (DrivesPage::Timers, 1), "nothing to open");
    } else {
        assert_eq!((state().get_page(), stop()), (DrivesPage::Timer, 0));
        capture("one-timer")?;
        tap(ui, "Escape")?;
        assert_eq!((state().get_page(), stop()), (DrivesPage::Timers, 1));
    }
    ui.global::<Theme>().set_dark(ui.global::<Theme>().get_flat()); // (which has no day)
    capture("timers-day")?;
    ui.global::<Theme>().set_dark(true);
    turn("Down", 1)?;
    assert_eq!(state().get_best(), "11.8");
    capture("timers-two-digits")?;
    turn("Down", 1)?;
    assert!(state().get_empty());
    capture("timers-empty")?;
    ui.global::<Theme>().set_dark(dark);
    // Deleting: a page that asks, Cancel first.
    tap(ui, "Escape")?;
    open("Delete all drives")?;
    assert_eq!(title(), "Delete all drives?");
    capture("drives-delete")?;
    turn("Down", 1)?;
    tap(ui, "Enter")?;
    assert_eq!((title().as_str(), c.borrow_mut().drives.drives().len()), ("Vehicle", 8), "Cancel");
    open("Delete all drives")?;
    turn("Down", 2)?;
    tap(ui, "Enter")?;
    assert_eq!((title().as_str(), c.borrow_mut().drives.drives().len()), ("Vehicle", 0));
    assert!(!dir.join("some/drives.dat").exists() && std::fs::read_dir(dir.join("some/drives"))?.next().is_none());
    if !was_ready {
        telemetry_setting::set_mcu(telemetry_setting::Mcu::Silent);
    }
    c.borrow_mut().telemetry_fitted(ui);
    tap(ui, "Home")?;
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

fn no_touch_checks(ui: &AppWindow, c: &Rc<RefCell<Controller>>) {
    use touch::Signal::{Down, Up};
    let now = std::time::Instant::now();
    let size = (ui.global::<Ui>().get_width() as u32, ui.global::<Ui>().get_height() as u32);
    let mut touch = touch::Touch::new(None, size);
    let page = ui.get_page();
    for part in 0..=8u16 {
        let at = Down { x: part * 8128, y: 32512 };
        assert!(!hear_touch(ui, c, &mut touch, at, false, now), "a touch was heard");
        assert!(!hear_touch(ui, c, &mut touch, Up, false, now));
    }
    hear_touch(ui, c, &mut touch, Down { x: 32512, y: 32512 }, false, now);
    follow_calibration(ui, c, &mut touch, false, now + touch::HOLD * 2);
    assert!(c.borrow().calibration.is_none(), "a calibration without a touch panel");
    assert!(c.borrow().phone_touch.is_none());
    assert_eq!(ui.get_page(), page);
    assert!(!touch_panel::available());
    assert!(c.borrow().settings().find(&["system", touch_panel::ROUTE]).is_none());
}

/// The calibration's file in the output directory, none yet.
fn calibration_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("touch-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe { std::env::set_var(touch_panel::FILE_ENV, dir.join("touch.conf")) };
    Ok(())
}

/// The calibration on a panel that is mirrored and shifted: opened by a
/// resting finger where nothing can be hit; left alone, cancelled or not
/// proven it changes nothing; done, a touch opens the tile it is on, also
/// after a restart; Reset. From and back to Home.
fn calibration_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::custom::touch::TARGETS;
    let start = std::time::Instant::now();
    let at = |s: u64| start + Duration::from_secs(s);
    let size = (ui.global::<Ui>().get_width() as u32, ui.global::<Ui>().get_height() as u32);
    let mut touch = touch::Touch::new(None, size);
    let panel = |(x, y): (f64, f64)| {
        let step = |v: f64| (v * 255.0).round() as u16 * 255;
        touch::Signal::Down { x: step(0.95 - x * 0.85), y: step(y * 0.8 + 0.12) }
    };
    let press = |touch: &mut touch::Touch, target: (f64, f64), s: u64| {
        hear_touch(ui, c, touch, panel(target), false, at(s));
        hear_touch(ui, c, touch, touch::Signal::Up, false, at(s));
        follow_calibration(ui, c, touch, false, at(s));
        settle(ui);
    };
    let open = || ui.global::<TouchCalibrationState>().get_active();
    let settings_tile = (0.875, 0.875);
    assert_eq!(home_tile(ui, 2), Some(HomeTile::Settings));

    tap(ui, "Home")?;
    let home = capture("touch-home")?["frame_fingerprint"].clone();
    assert_eq!(touch_panel::load(), touch_panel::Saved::Nothing);
    press(&mut touch, (0.125, 0.875), 0);
    assert_eq!(ui.get_page(), Page::Settings, "the phone touched, the entry on the other side opens");
    tap(ui, "Home")?;

    // A finger rests on a tile: the calibration, and no click on the tile.
    let hold = |touch: &mut touch::Touch, s: u64| {
        hear_touch(ui, c, touch, panel(settings_tile), false, at(s));
        assert_eq!(calibration_wait(&c.borrow(), touch, at(s)), Some(touch::HOLD));
        follow_calibration(ui, c, touch, false, at(s + 9));
        assert!(!open());
        follow_calibration(ui, c, touch, false, at(s + 10));
        assert!(open());
        hear_touch(ui, c, touch, touch::Signal::Up, false, at(s + 11));
        settle(ui);
        assert_eq!(ui.get_page(), Page::Home, "no click from the resting finger");
    };
    hold(&mut touch, 0);
    capture("touch-cross-1")?;
    // Left alone.
    follow_calibration(ui, c, &mut touch, false, at(10 + 29));
    assert!(open());
    follow_calibration(ui, c, &mut touch, false, at(10 + 30));
    assert!(!open());
    assert_eq!(capture("touch-home")?["frame_fingerprint"], home);

    // Back closes it, other keys do nothing.
    hold(&mut touch, 100);
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert!(open() && ui.get_page() == Page::Home);
    tap(ui, "Escape")?;
    assert!(!open());

    // A cross missed: refused, from the first cross again. Then right, but
    // not proven in time.
    hold(&mut touch, 200);
    for target in [TARGETS[0], TARGETS[1], (0.5, 0.5), TARGETS[3]] {
        press(&mut touch, target, 211);
    }
    capture("touch-refused")?;
    for target in TARGETS {
        press(&mut touch, target, 212);
    }
    capture("touch-prove")?;
    press(&mut touch, (0.2, 0.8), 213);
    capture("touch-missed")?;
    follow_calibration(ui, c, &mut touch, false, at(212 + 15));
    assert!(!open());
    assert_eq!(touch_panel::load(), touch_panel::Saved::Nothing, "nothing saved by any of these");

    // Done: from now on a touch is where the finger is.
    hold(&mut touch, 300);
    for target in TARGETS.into_iter().chain([calibrate::CHECK]) {
        press(&mut touch, target, 311);
    }
    assert!(!open());
    assert_eq!(capture("touch-home")?["frame_fingerprint"], home);
    let lands = |touch: &mut touch::Touch| -> Result<(), String> {
        for (at, tile) in [((0.125, 0.875), HomeTile::Phone), ((0.5, 0.875), HomeTile::Media), (settings_tile, HomeTile::Settings)] {
            press(touch, at, 320);
            assert_eq!(ui.get_page(), tile_page(tile));
            tap(ui, "Home")?;
        }
        Ok(())
    };
    lands(&mut touch)?;
    // The next start.
    let mut again = touch::Touch::new(None, size);
    again.set_matrix(touch_panel::load().matrix());
    lands(&mut again)?;

    // Settings > System > Touchscreen, where this system has the page.
    let at_page = c.borrow().settings().find(&["system", touch_panel::ROUTE]).ok_or("no Touch page")?;
    let mut page = |name: &str| -> Result<(), Box<dyn std::error::Error>> {
        c.borrow_mut().open_page(ui, Page::Settings);
        c.borrow_mut().route.clone_from(&at_page);
        c.borrow_mut().settings_screen(ui);
        capture(name).map(|_| ())
    };
    page("settings-touch")?;
    c.borrow_mut().press(ui, 1);
    assert!(open(), "Calibrate");
    tap(ui, "Escape")?;
    assert!(!open() && ui.get_page() == Page::Settings, "back on the page");
    c.borrow_mut().press(ui, 2);
    assert_eq!(touch_panel::load(), touch_panel::Saved::Default);
    assert!(!touch_panel::due_at_start(), "a Reset does not ask at every start");
    assert_eq!(c.borrow().touch_matrix, Some(None));
    c.borrow_mut().touch_matrix = None;
    page("settings-touch-reset")?;
    tap(ui, "Home")?;
    Ok(())
}

/// Down `n` times then Enter.
fn down_enter(ui: &AppWindow, n: usize) -> Result<(), String> {
    for _ in 0..n {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")
}

/// The settings trees: LIVI's (`OPENP2000_PROFILE=full`), the P2000's and the
/// P2000's with the Developer page, from the model; then, on the screen, the
/// tree this system has (`Profile::detect`), each section drawn
/// (`settings-*.png`), and the Developer page with its flag. From and back
/// to the settings root, focus on its first stop (Back).
fn profile_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let root_labels = |settings: &Settings| -> Vec<String> {
        match settings.screen(&[], &Controller::stand_alone_state(), &Strings::new("en")) {
            Some(Screen::List { rows, .. }) => rows.into_iter().map(|r| r.label).collect(),
            _ => Vec::new(),
        }
    };
    let tree = |p: Profile| Settings::new(profile::apply_as(raw_schema(), p));
    let full = tree(Profile::FULL);
    let p2000 = tree(Profile { p2000: true, developer: false });
    let developer = tree(Profile { p2000: true, developer: true });
    let sections = ["Connections", "Android Auto & Apple CarPlay", "Car", "Media", "Audio", "Screen", "System"];
    assert_eq!(root_labels(&full), ["Devices", "General", "Car", "Audio", "Video", "Appearance", "System"]);
    assert!(full.find(&["general", "screenSettings"]).is_some());
    assert!(full.find(&["video", "clusterVideo"]).is_some());
    assert_eq!(root_labels(&p2000), sections);
    assert!(p2000.find(&["general"]).is_none() && p2000.find(&["appearance"]).is_none());
    for key in ["autoConn", "appearanceMode", "audioVolume", "navVolume", "voiceAssistantVolume", "callVolume", "hand"] {
        assert!(p2000.find(&["carplay", key]).is_some(), "{key} is on the CarPlay page");
    }
    assert!(p2000.find(&["car", "autoSwitchOnReverse"]).is_some());
    for at in [["screen", "openp2000Picture.screenBrightness"], ["screen", picture::CAMERA], ["car", "openp2000ReverseVolume.music"]] {
        assert!(p2000.find(&at).is_some(), "{at:?}");
    }
    assert!(p2000.find(&["car", "carType"]).is_none() && p2000.find(&["car", "speedUnit"]).is_none());
    let system = match p2000.find(&["system"]).and_then(|at| p2000.screen(&at, &Controller::stand_alone_state(), &Strings::new("en"))) {
        Some(Screen::List { rows, .. }) => rows.into_iter().map(|r| r.label).collect(),
        _ => Vec::new(),
    };
    assert_eq!(system.first().map(String::as_str), Some("About"), "{system:?}");
    assert_eq!(system.last().map(String::as_str), Some("Restart System"), "Restart is last: {system:?}");
    assert!(p2000.find(&["audio", "callAudio"]).is_none() && p2000.find(&["callAudio"]).is_none(), "no Call quality page");
    assert_eq!(p2000.find(&["audio", dsp_eq::ROUTE]).map(|_| ()), Some(()), "Audio holds the Equalizer");
    assert!(p2000.find(&["audio", "openp2000Volume.overall"]).is_some(), "and the overall volume");
    assert!(p2000.find(&[profile::DEVELOPER_ROUTE]).is_none());
    assert_eq!(root_labels(&developer), [&sections[..], &["Developer"][..]].concat());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "general", "keyBindings"]).is_some());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "video", "mainVideo"]).is_some());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "car", "hand"]).is_none(), "the driving side is on the CarPlay page");
    assert!(developer.find(&["carplay", "hand"]).is_some());
    assert!(developer.find(&[profile::DEVELOPER_ROUTE, "general", "connections", "carName"]).is_some());

    // On the screen: the tree this system has.
    let detected = Profile::detect();
    let shown: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    assert_eq!(shown, root_labels(if detected.p2000 { if detected.developer { &developer } else { &p2000 } } else { &full }));
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    if !detected.p2000 {
        return Ok(());
    }
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    for (label, name) in [
        ("Connections", "settings-devices"),
        ("Android Auto & Apple CarPlay", "settings-carplay"),
        ("Car", "settings-car"),
        ("Audio", "settings-audio"),
        ("Screen", "settings-screen"),
        ("System", "settings-system"),
    ] {
        down_enter(ui, 1 + index_of(label).ok_or(label)?)?;
        assert_eq!(ui.global::<SettingsState>().get_title().as_str(), label);
        capture(name)?;
        if label == "Screen" {
            picture_page_checks(ui, c, "Screen", "SCREEN", capture)?;
            let node = c.borrow().rows.iter().find(|r| r.label == "Camera").ok_or("no Camera row")?.node;
            c.borrow_mut().open_touch(ui, node);
            picture_page_checks(ui, c, "Camera", "CAMERA", capture)?;
            c.borrow_mut().back(ui);
            assert_eq!(ui.global::<SettingsState>().get_title().as_str(), label);
        }
        // Visit read-only choice and level pages without activating any option.
        if matches!(label, "Car" | "Android Auto & Apple CarPlay") {
            let children: Vec<_> = c.borrow().rows.iter().enumerate()
                .filter(|(_, row)| row.enabled && matches!(row.label.as_str(),
                    "Phone Appearance" | "Music volume" | "Navigation volume" |
                    "Voice assistant volume" | "Call volume" | "Driving side" |
                    "Reverse camera" | "Reverse condition" | "Front camera time out" |
                    "Dedicated right view" | "Reverse Guidelines" | "Reverse radar"))
                .map(|(i, row)| (i, row.label.to_ascii_lowercase().replace(' ', "-")))
                .collect();
            for (index, slug) in children {
                ui.global::<Focus>().set_main_index((index + 1) as i32);
                tap(ui, "Enter")?;
                assert!(matches!(ui.global::<SettingsState>().get_kind(), ScreenKind::Select | ScreenKind::Slider));
                ui.global::<Focus>().set_main_index(1);
                capture(&format!("amber-{slug}"))?;
                c.borrow_mut().back(ui);
                assert_eq!(ui.global::<SettingsState>().get_title().as_str(), label);
            }
        }
        tap(ui, "Escape")?;
        assert!(c.borrow().route.is_empty());
        for _ in 0..12 {
            tap(ui, "Up")?;
        }
    }
    // The Developer page, as with its flag: the tree swapped for this part.
    let live = c.borrow_mut().settings.take();
    c.borrow_mut().settings = std::cell::OnceCell::from(developer);
    c.borrow_mut().settings_screen(ui);
    down_enter(ui, 1 + index_of("Developer").ok_or("no Developer row")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Developer");
    capture("settings-developer")?;
    // Developer > Car: what is set once for the car; no MCU rows (they are on Car).
    down_enter(ui, 1 + index_of("Car").ok_or("no Developer > Car row")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Car");
    let car: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    for label in ["Fuel Type", "CarPlay Dock"] {
        assert!(car.iter().any(|l| l == label), "{label} is on Developer > Car: {car:?}");
    }
    for label in ["Car Setting", "Reverse camera", "Reverse condition", "Steering Wheel Position", "Driving side"] {
        assert!(car.iter().all(|l| l != label), "{label} is not on Developer > Car: {car:?}");
    }
    capture("settings-developer-car")?;
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    c.borrow_mut().settings = live.map_or_else(std::cell::OnceCell::new, std::cell::OnceCell::from);
    c.borrow_mut().settings_screen(ui);
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    assert_eq!(index_of("Developer").is_some(), detected.developer, "the tree this system has again");
    Ok(())
}

/// After `reverse_checks`, from the home page: "Automatic on reverse gear"
/// turned off on its settings page (knob) keeps the view down in reverse;
/// turned on again while in reverse (as core's configuration would say), the
/// view comes up. Back Home after. (Without a core, opening Settings again
/// starts from the stand-alone state, so the second change is not made
/// through the page.)
fn reverse_auto_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let keys: &[&str] = if Profile::detect().p2000 {
        &["car", "autoSwitchOnReverse"]
    } else {
        &["general", "tabSettings", "camera", "autoSwitchOnReverse"]
    };
    // Home -> Settings -> ... -> the row, with the knob.
    let flip = |ui: &AppWindow| -> Result<(), Box<dyn std::error::Error>> {
        tap(ui, "Home")?;
        turn_to(ui, HomeTile::Settings)?;
        tap(ui, "Enter")?;
        let stack = c.borrow().settings().find(keys).ok_or("no automatic reverse row")?;
        for &at in &stack {
            // Back is focus stop 0.
            down_enter(ui, at + 1)?;
        }
        // On the P2000 the Car page's title also says how the last MCU setting went.
        let title = ui.global::<SettingsState>().get_title();
        assert!(if keys.len() == 2 { title.starts_with("Car") } else { title == "Reverse Camera" }, "{title}");
        tap(ui, "Home")?;
        Ok(())
    };
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    let state = || ui.global::<ReverseState>();
    assert!(reverse_auto(&c.borrow()), "on by default");
    flip(ui)?;
    assert!(!reverse_auto(&c.borrow()), "the push turned it off");
    assert_eq!(c.borrow().state["config"]["autoSwitchOnReverse"], false);
    rev.set_auto(reverse_auto(&c.borrow()));
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":true})).ok_or("signal")?);
    assert!(!apply_reverse(ui, &mut rev), "nothing to draw");
    assert!(!state().get_shown() && !rev.on());
    let off = capture("reverse-auto-off")?;
    assert_eq!(off["frame_fingerprint"], home["frame_fingerprint"], "the home page stays");
    c.borrow_mut().change([Change::Config(json!({"autoSwitchOnReverse": true}))]);
    assert!(reverse_auto(&c.borrow()));
    rev.set_auto(reverse_auto(&c.borrow()));
    assert!(apply_reverse(ui, &mut rev), "on again in reverse: the view comes up");
    assert!(state().get_shown());
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":false})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    assert!(!state().get_shown());
    assert_eq!(capture("reverse-auto-back")?["frame_fingerprint"], home["frame_fingerprint"]);
    Ok(())
}

/// Without parking sensors (PCM 3.0): in reverse, radar lines
/// draw nothing, whatever they carry; the guidelines still follow the wheel.
fn no_sensor_checks(
    ui: &AppWindow,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    let mut hear = |line: Value| -> bool {
        rev.heard(reverse::signal(&line).expect("a reversing signal"));
        apply_reverse(ui, &mut rev)
    };
    let state = || ui.global::<ReverseState>();
    assert_eq!(state().get_sensors(), car::current().parking_sensors(), "the car's sensors");
    setup_reverse(ui, &reverse::Config::default());
    assert!(!state().get_sensors());
    assert!(hear(json!({"signal":"reverse","on":true})));
    let on = capture("reverse-no-sensors")?;
    assert_ne!(on["frame_fingerprint"], home["frame_fingerprint"], "the view covers the page");
    for d in [[0; 8], [0, 0, 0, 0, 6, 6, 0, 255], [2; 8]] {
        assert!(!hear(json!({"signal":"radar","d":d})), "a radar line draws nothing");
    }
    assert!(state().get_zones().iter().chain(state().get_obstacles().iter()).all(|s| s.path.commands.is_empty()));
    assert_eq!(capture("reverse-no-sensors-radar")?["frame_fingerprint"], on["frame_fingerprint"]);
    assert!(hear(json!({"signal":"steering","side":0,"step":10})));
    assert_ne!(capture("reverse-no-sensors-left")?["frame_fingerprint"], on["frame_fingerprint"]);
    assert!(hear(json!({"signal":"steering","side":0,"step":0})));
    assert!(hear(json!({"signal":"reverse","on":false})));
    assert_eq!(capture("reverse-no-sensors-off")?["frame_fingerprint"], home["frame_fingerprint"]);
    Ok(())
}

/// From the home page: listener lines for reverse, steering and radar. While
/// reverse is off they change nothing; on, the view covers the page, the
/// guidelines follow the steering step, the sensor levels light the zone
/// bands (bytes 0..3 front, 4..7 rear) and rear obstacles are drawn in the
/// camera area only while a rear zone sees one; off again, the page is drawn
/// exactly as before.
fn reverse_checks(
    ui: &AppWindow,
    cfg: reverse::Config,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut rev = reverse::Reverse::new(cfg);
    let mut hear = |line: Value| -> bool {
        let signal = reverse::signal(&line).expect("a reversing signal");
        rev.heard(signal);
        apply_reverse(ui, &mut rev)
    };
    let state = || ui.global::<ReverseState>();
    let levels = || state().get_zones().iter().map(|z| z.level).collect::<Vec<_>>();
    let drawn = || {
        state()
            .get_obstacles()
            .iter()
            .map(|o| !o.path.commands.is_empty())
            .collect::<Vec<_>>()
    };
    assert_eq!(state().get_unlit().row_count(), 2, "front and rear bands");
    assert!(!hear(json!({"signal":"steering","side":0,"step":10})), "off: nothing to draw");
    assert!(!hear(json!({"signal":"radar","d":[0,0,0,0,0,0,0,0]})));
    assert!(!hear(json!({"signal":"steering","side":0,"step":0})));
    assert!(!state().get_shown());

    assert!(hear(json!({"signal":"reverse","on":true})));
    assert!(state().get_shown());
    let straight = capture("reverse-straight")?;
    assert_eq!(straight["reverse"], true);
    assert_ne!(straight["frame_fingerprint"], home["frame_fingerprint"], "the view covers the page");
    assert_eq!(levels(), [0; 8]);
    assert_eq!(drawn(), [false; 4], "no obstacle: nothing over the camera area");
    let red_straight = state().get_red();

    // Rear obstacle close in the middle (bytes 5 and 7: the inner zones).
    assert!(hear(json!({"signal":"radar","d":[0,0,0,0,0,2,0,2]})));
    assert_eq!(levels(), [0, 0, 0, 0, 0, 4, 4, 0]);
    assert_eq!(drawn(), [false, true, true, false]);
    let rear = capture("reverse-rear-close")?;
    assert_ne!(rear["frame_fingerprint"], straight["frame_fingerprint"]);
    assert!(hear(json!({"signal":"steering","side":0,"step":10})));
    assert_ne!(state().get_red(), red_straight, "the step changes the path");
    let left = capture("reverse-left-10-rear-close")?;
    assert_ne!(left["frame_fingerprint"], rear["frame_fingerprint"]);
    assert!(!hear(json!({"signal":"steering","side":0,"step":10})), "a repeat draws nothing");

    // Front values only: the front bands, nothing in the camera area.
    assert!(hear(json!({"signal":"radar","d":[4,3,3,0,0,0,0,0]})));
    assert_eq!(drawn(), [false; 4], "front values draw no obstacle");
    assert_eq!(levels(), [2, 3, 0, 3, 0, 0, 0, 0]);
    assert!(hear(json!({"signal":"steering","side":1,"step":20})));
    assert!(hear(json!({"signal":"radar","d":[4,3,3,0,6,4,0,3]})));
    assert_eq!(levels(), [2, 3, 0, 3, 1, 2, 3, 0]);
    assert_eq!(drawn(), [true, true, true, false]);
    let right = capture("reverse-right-20-front-rear")?;
    assert_ne!(right["frame_fingerprint"], left["frame_fingerprint"]);

    // The patterns seen on the unit.
    assert!(hear(json!({"signal":"steering","side":0,"step":0})));
    assert_eq!(state().get_red(), red_straight);
    assert!(hear(json!({"signal":"radar","d":[0,0,0,0,3,2,3,2]})));
    assert_eq!(levels(), [0, 0, 0, 0, 3, 4, 4, 3]);
    capture("reverse-seen-wall")?;
    assert!(hear(json!({"signal":"radar","d":[5,0,0,0,0,6,0,6]})));
    assert_eq!(levels(), [2, 0, 0, 0, 0, 1, 1, 0]);
    assert_eq!(drawn(), [false, true, true, false]);
    capture("reverse-seen-interleaved")?;

    assert!(hear(json!({"signal":"radar","d":[0,0,0,0,0,0,0,0]})));
    assert_eq!(drawn(), [false; 4]);
    let again = capture("reverse-straight-again")?;
    assert_eq!(again["frame_fingerprint"], straight["frame_fingerprint"], "obstacles and bands gone");

    assert!(hear(json!({"signal":"reverse","on":false})));
    assert!(!state().get_shown());
    let off = capture("reverse-off")?;
    assert_eq!(off["reverse"], false);
    assert_eq!(off["frame_fingerprint"], home["frame_fingerprint"], "the page is back as it was");
    assert!(!hear(json!({"signal":"steering","side":0,"step":3})), "off: nothing to draw");
    Ok(())
}

/// The camera's sizes (Settings > Car > Camera size) with a picture under the
/// UI: beside the parking display, full, and full with the car and its bands on
/// top, where everything else stays a hole for the picture. The guide lines
/// follow the picture's place.
fn camera_view_checks(
    ui: &AppWindow,
    cfg: reverse::Config,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = camera_format::file_path();
    let state = ui.global::<ReverseState>();
    let mut seen = Vec::new();
    for (name, conf, picture) in [
        ("beside", "", [0, 0, 848, 480]),
        ("full", "REVCAM_OUT=1280,480,0,0\nREVCAM_PANEL=0\n", [0, 0, 1280, 480]),
        ("over", "REVCAM_OUT=1280,480,0,0\nREVCAM_PANEL=1\n", [0, 0, 1280, 480]),
        ("over-original", "REVCAM_OUT=1280,480,0,0\nREVCAM_FIT=shape\n", [320, 0, 640, 480]),
        ("over-cropped", "REVCAM_OUT=1280,480,0,0\nREVCAM_FIT=crop\n", [0, -240, 1280, 960]),
    ] {
        std::fs::write(&file, conf)?;
        let mut rev = reverse::Reverse::new(cfg);
        state.set_see_through(true);
        place_picture(ui, Some(picture));
        for line in [json!({"signal":"radar","d":[4,3,3,0,6,4,0,3]}), json!({"signal":"reverse","on":true})] {
            rev.heard(reverse::signal(&line).ok_or("signal")?);
        }
        apply_reverse(ui, &mut rev);
        assert_eq!((state.get_wide(), state.get_panel()), (name != "beside", name != "full"));
        seen.push(capture(&format!("camera-view-{name}"))?["frame_fingerprint"].clone());
        rev.heard(reverse::Signal::Reverse(false));
        apply_reverse(ui, &mut rev);
    }
    for (i, a) in seen.iter().enumerate() {
        assert!(!seen[..i].contains(a), "every view is drawn differently");
    }
    // The knob sets the picture: the bar over it, and the file only once it closes.
    let mut rev = reverse::Reverse::new(cfg);
    place_picture(ui, Some([0, 0, 848, 480]));
    rev.heard(reverse::Signal::Reverse(true));
    std::fs::write(&file, "")?;
    apply_reverse(ui, &mut rev);
    let before = capture("camera-bar-none")?["frame_fingerprint"].clone();
    let (now, kept) = (std::time::Instant::now(), picture::current());
    let mut bar = camera_bar::Bar::default();
    for (key, name) in [("Enter", "brightness"), ("Right", "brighter"), ("Enter", "contrast"), ("Left", "less-contrast")] {
        assert_ne!(bar.key(key, Some(key), true, true, true, now), camera_bar::Heard::Nothing);
        show_camera_bar(ui, &bar);
        assert_ne!(capture(&format!("camera-bar-{name}"))?["frame_fingerprint"], before);
    }
    assert_eq!(picture::current(), kept, "not saved while it is turned");
    bar.close();
    show_camera_bar(ui, &bar);
    assert_eq!(capture("camera-bar-closed")?["frame_fingerprint"], before);
    let saved = std::fs::read_to_string(picture::file_path())?;
    assert!(saved.contains("CAMERA_BRIGHTNESS=5\n") && saved.contains("CAMERA_CONTRAST=-5\n"), "{saved}");
    std::fs::remove_file(picture::file_path())?;
    rev.heard(reverse::Signal::Reverse(false));
    apply_reverse(ui, &mut rev);
    std::fs::remove_file(&file)?;
    state.set_see_through(false);
    place_picture(ui, None);
    Ok(())
}

/// What Settings > System > About says about this build: LIVI's credits and
/// version from the crate, OpenP2000's own version (`OPENP2000_VERSION`, default
/// 0.2.0), our commit and its date from `platform/p2000/build.sh`
/// (`OPENP2000_BUILD_SHA`, `OPENP2000_BUILD_DATE`; "dev" and a dash without), and
/// the placeholder source address (`OPENP2000_SOURCE_URL`, see `view.rs`).
fn about_facts() -> livi_ui_model::settings::view::Facts {
    let year = option_env!("OPENP2000_BUILD_DATE").and_then(|d| d.get(..4)).filter(|y| *y > "2025");
    livi_ui_model::settings::view::Facts {
        name: env!("CARGO_PKG_DESCRIPTION").into(),
        homepage: livi_ui_model::settings::view::OPENP2000_SOURCE_URL.into(),
        source: livi_ui_model::settings::view::OPENP2000_SOURCE_URL.into(),
        copyright: year.map_or("© 2025 Lasse Heitgres".into(), |y| format!("© 2025–{y} Lasse Heitgres")),
        license: env!("CARGO_PKG_LICENSE").into(),
        version: env!("CARGO_PKG_VERSION").into(),
        sha: option_env!("OPENP2000_BUILD_SHA").unwrap_or("dev").into(),
        build_date: option_env!("OPENP2000_BUILD_DATE").unwrap_or_default().into(),
        openp2000_version: option_env!("OPENP2000_VERSION").unwrap_or("0.2.0").into(),
        openp2000_copyright: match year.filter(|y| *y > "2026") {
            Some(y) => format!("© 2026–{y} Yoni Gozman (OpenP2000)"),
            None => "© 2026 Yoni Gozman (OpenP2000)".into(),
        },
        ..Default::default()
    }
}

/// `--check`: a mock of the files About reads (`OPENP2000_INFO_ROOT`), written
/// into the output directory the way the unit has them.
fn info_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("info-test");
    let _ = std::fs::remove_dir_all(&dir);
    let put = |path: &str, content: &str| -> std::io::Result<()> {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, content)
    };
    put("proc/sys/kernel/osrelease", "6.12.118-p2000\n")?;
    put("proc/device-tree/p2000,kernel-id", "eb99c8a1e4f992db7a3e6540bec54a2b97f8f3b7b58b5e003957c2a0028acde9\0")?;
    put(
        "newroot/etc/p2000-root-nand",
        "variant=nand\nsource_sha256=896c25c4037999390826ca361bd2c739576ef5b53611d3981985ca53d91fc161\nmodules_sha256=8f1ced09\nkernel_ids=ae9ee292 eb99c8a1 \nmcu_ready=1\nstate_flash=1\n",
    )?;
    put(
        "var/log/mcu.log",
        "listening on /dev/ttyS2 (receive only), GPIO 5 reverse input off\n   2.047 rx 13/32 seq 00: fa 00 13 32 10 62 6d 77 43 af  version \"bmwCIC_250707B000..\"\n   2.100 rx 13/30 seq 01: fa 01 13 30 00 af  end of announcements\n",
    )?;
    put(
        "dev/kmsg",
        "6,120,5000000,-;Bluetooth: hci0: RTL: examining hci_ver=0a hci_rev=000b lmp_ver=0a lmp_subver=8761\n6,122,5200000,-;Bluetooth: hci0: RTL: loading rtl_bt/rtl8761b_fw.bin\n6,124,5400000,-;Bluetooth: hci0: RTL: fw version 0xdfc6d922\n6,200,9000000,-;rtw_8821cu 2-1:1.0: Firmware version 24.11.0, H2C version 12\n",
    )?;
    put("newroot/var/lib/dpkg/status", "Package: bluez\nStatus: install ok installed\nVersion: 5.82-1\n\n")?;
    // a fake passphrase: shown only on Web interface after "Show Wi-Fi password"
    put("carry/hostapd.conf", "interface=wlan0\nssid=OpenP2000-CIC\nwpa_passphrase=FAKE-not-shown-1234\n")?;
    put("proc/uptime", "7512.31 14000.00\n")?;
    std::fs::create_dir_all(dir.join("sys/class/net/wlan0/device"))?;
    std::os::unix::fs::symlink(
        "../../../../../bus/usb/drivers/rtw_8821cu",
        dir.join("sys/class/net/wlan0/device/driver"),
    )?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe { std::env::set_var("OPENP2000_INFO_ROOT", &dir) };
    Ok(())
}

/// Settings > System > About on the mock tree: every value shown, the credits
/// kept, then scrolled with the knob to the end.
fn about_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("About").ok_or("About")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "About");
    let value = |label: &str| {
        c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone())
    };
    assert_eq!(value("Kernel").as_deref(), Some("6.12.118-p2000"));
    assert_eq!(value("Kernel image").as_deref(), Some("eb99c8a1"));
    assert_eq!(value("Root image").as_deref(), Some("nand · 896c25c4"));
    assert_eq!(value("MCU firmware").as_deref(), Some("bmwCIC_250707B000"));
    assert_eq!(value("Bluetooth chip").as_deref(), Some("RTL8761B"));
    assert_eq!(value("Bluetooth firmware").as_deref(), Some("0xdfc6d922"));
    assert_eq!(value("BlueZ").as_deref(), Some("5.82"));
    assert_eq!(value("Wi-Fi driver").as_deref(), Some("rtw_8821cu"));
    assert_eq!(value("Wi-Fi firmware").as_deref(), Some("24.11.0"));
    assert_eq!(value("Wi-Fi network").as_deref(), Some("OpenP2000-CIC"));
    assert_eq!(value("Uptime").as_deref(), Some("2 h 5 min"));
    assert!(c.borrow().rows.iter().any(|r| r.value.contains("Lasse Heitgres")), "the LIVI credit stays");
    assert_eq!(value("OpenP2000").map(|v| v.starts_with("0.2.0")), Some(true), "OpenP2000's own version");
    assert_eq!(value("LIVI").as_deref(), Some(env!("CARGO_PKG_VERSION")), "LIVI's version beside it");
    assert_eq!(value("Copyright").as_deref(), Some("© 2026 Yoni Gozman (OpenP2000)"));
    assert!(value("LIVI copyright").is_some_and(|v| v.contains("Lasse Heitgres")));
    assert_eq!(value("URL").as_deref(), Some("https://github.com/gozmanyoni/OpenP2000"), "OpenP2000's own (placeholder) address");
    assert_eq!(value("Source code").as_deref(), Some("https://github.com/gozmanyoni/OpenP2000"));
    assert_eq!(value("Based on").as_deref(), Some("LIVI by Lasse Heitgres (https://github.com/f-io/LIVI)"));
    assert_eq!(value("License").as_deref(), Some(env!("CARGO_PKG_LICENSE")));
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "no passphrase");
    let top = capture("about-1")?;
    let n = c.borrow().rows.len();
    for _ in 0..n / 2 {
        tap(ui, "Down")?;
    }
    let middle = capture("about-2")?;
    for _ in 0..n {
        tap(ui, "Down")?;
    }
    // Every row is a knob stop (Back is 0) and the list scrolls with the focus: the
    // last row is reached and drawn (`focus-rows`), not left below the screen.
    assert_eq!(ui.global::<Focus>().get_main_index(), n as i32, "the focus is on the last row");
    assert_eq!(ui.global::<SettingsState>().get_focus_rows().row_count(), n, "one stop per row");
    let end = capture("about-3")?;
    assert_ne!(top["frame_fingerprint"], middle["frame_fingerprint"], "scrolled half way");
    assert_ne!(middle["frame_fingerprint"], end["frame_fingerprint"], "scrolled to the end");
    tap(ui, "Escape")?;
    for _ in 0..n + 2 {
        tap(ui, "Up")?;
    }
    tap(ui, "Escape")?;
    Ok(())
}

/// `--check`: a fake `openp2000-services` (it writes the pairing code like the server) and a fake
/// server file in the output directory, so that Settings > System > Web interface exists and its
/// effects can be read back. The page is hidden where the server is not installed.
fn web_setting_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("web-setting-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let ctl = dir.join("openp2000-services");
    std::fs::write(
        &ctl,
        "echo \"$@\" >> \"$0.calls\"\nif [ \"$1\" = start ]; then mkdir -p \"$0.run\"; echo 482913 > \"$0.run/pair-code\"; else rm -rf \"$0.run\"; fi\n",
    )?;
    std::fs::write(dir.join("openp2000-webui"), "")?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_WEBUI_CTL", &ctl);
        std::env::set_var("OPENP2000_WEBUI_BIN", dir.join("openp2000-webui"));
        std::env::set_var("OPENP2000_WEBUI_FILE", dir.join("state/webui.conf"));
        std::env::set_var("OPENP2000_WEBUI_PAIR", dir.join("openp2000-services.run/pair-code"));
    }
    Ok(())
}

/// Settings > System > Web interface: off by default with "-" for address and code, the switch
/// writes the file and starts the server (the code and the addresses then show), off again, and
/// a start that fails (the reason shows in the Status row).
fn web_setting_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::web_setting;
    let dir = std::env::var_os("OPENP2000_WEBUI_CTL")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("no web setting test files")?;
    let file = dir.join("state/webui.conf");
    let calls = || std::fs::read_to_string(dir.join("openp2000-services.calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    let title = || ui.global::<SettingsState>().get_title().to_string();
    // root -> System -> Web interface
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("Web interface").ok_or("no Web interface row (the server is there)")?)?;
    assert_eq!(title(), "Web interface");
    let labels: Vec<String> = c.borrow().rows.iter().filter(|r| r.kind != ModelRowKind::Info).map(|r| r.label.clone()).collect();
    assert_eq!(labels, ["Web interface", "Show Wi-Fi password", "Status", "Address", "Or by number", "Pairing code"]);
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "no passphrase before the push");
    assert_eq!(value_of("Status").as_deref(), Some("Off"));
    assert_eq!(value_of("Address").as_deref(), Some("-"), "off by default: nothing to show");
    assert_eq!(value_of("Pairing code").as_deref(), Some("-"));
    assert!(!file.exists() && calls().is_empty(), "nothing written or started before a change");
    capture("web-interface-off")?;
    // the switch is the first row (Back is focus stop 0)
    down_enter(ui, 1)?;
    assert!(web_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(std::fs::read_to_string(&file)?, web_setting::render(true));
    assert!(!file.with_extension("conf.tmp").exists(), "temporary file renamed away");
    assert_eq!(calls(), "start web\n");
    assert_eq!(value_of("Status").as_deref(), Some("On"));
    assert_eq!(value_of("Address").as_deref(), Some("http://openp2000.local  (not https)"));
    assert_eq!(value_of("Or by number").as_deref(), Some("http://192.168.43.1"));
    assert_eq!(value_of("Pairing code").as_deref(), Some("482913"));
    assert_eq!(title(), "Web interface", "no status text after a good start");
    capture("web-interface-on")?;
    tap(ui, "Enter")?;
    assert!(web_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(std::fs::read_to_string(&file)?, web_setting::render(false));
    assert_eq!(calls(), "start web\nstop web\n");
    assert_eq!(value_of("Pairing code").as_deref(), Some("-"), "the code goes with the server");
    assert_eq!(value_of("Status").as_deref(), Some("Off"));
    // a start that fails is shown with the script's reason (here the unit's of 2026-12-09)
    std::fs::write(
        dir.join("openp2000-services"),
        "mkdir -p \"$0.run\"; echo 'nice: not found' > \"$0.run/error\"\necho \"openp2000-services: web: could not start: nice: not found (log /run/openp2000-webui.log)\" >&2; exit 1\n",
    )?;
    tap(ui, "Enter")?;
    assert!(web_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Web interface - could not start");
    assert_eq!(value_of("Status").as_deref(), Some("Failed: nice: not found"));
    assert_eq!(value_of("Pairing code").as_deref(), Some("-"));
    capture("web-interface-error")?;
    // Show Wi-Fi password: a knob stop; the push shows the network and its passphrase
    // (the fixture's fake one) until the page is left.
    let show = index_of("Show Wi-Fi password").ok_or("no Show Wi-Fi password row")?;
    ui.global::<Focus>().set_main_index(1 + show as i32);
    capture("web-interface-wifi-hidden")?;
    tap(ui, "Enter")?;
    assert!(web_setting::wifi_shown());
    assert_eq!(value_of("Wi-Fi network").as_deref(), Some("OpenP2000-CIC"));
    assert_eq!(value_of("Wi-Fi password").as_deref(), Some("FAKE-not-shown-1234"));
    assert_eq!(index_of("Hide Wi-Fi password"), Some(show), "the focus stays on the button, now Hide");
    assert_eq!(ui.global::<Focus>().get_main_index(), 1 + show as i32);
    capture("web-interface-wifi-shown")?;
    // leaving the page hides it again; back in, the button is there again
    tap(ui, "Escape")?;
    assert!(!web_setting::wifi_shown(), "hidden once the page is left");
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "not on System");
    down_enter(ui, 1 + index_of("Web interface").ok_or("Web interface")?)?;
    assert_eq!(title(), "Web interface - could not start");
    assert!(index_of("Show Wi-Fi password").is_some() && index_of("Wi-Fi password").is_none());
    assert!(c.borrow().rows.iter().all(|r| !r.value.contains("not-shown")), "hidden on re-entry");
    // leave: Back twice to the root
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// `--check`: a fake `p2000-mcu-ready` and the car settings files in the
/// output directory, so that the Car Setting page exists and its effects can
/// be read back. The page is hidden where the tool is not installed.
fn car_setting_test_files(output: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = output.join("car-setting-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let tool = dir.join("p2000-mcu-ready");
    std::fs::write(
        &tool,
        "#!/bin/sh\necho \"$@\" >> \"$0.calls\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --settings-file ] && f=$2; shift; done\ngrep '^0x' \"$f\" | tr '\\n' ' ' >> \"$0.calls\"; echo >> \"$0.calls\"\n",
    )?;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(
        dir.join("etc-car-settings.conf"),
        "0x83=1\n0x8A=2\n0x84=0\n0x87=0\n0x93=1\n0x94=1\n",
    )?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_MCU_READY", &tool);
        std::env::set_var("OPENP2000_CAR_SETTINGS_FILE", dir.join("state/car-settings.conf"));
        std::env::set_var("OPENP2000_CAR_SETTINGS_DEFAULT", dir.join("etc-car-settings.conf"));
        std::env::set_var(tyres::FILE_ENV, dir.join("state/tyres.conf"));
        std::env::set_var(car_picture::FILE_ENV, dir.join("state/car-picture.conf"));
        std::env::set_var(telemetry_setting::FILE_ENV, dir.join("state/telemetry.conf"));
        std::env::set_var(camera_format::FILE_ENV, dir.join("state/revcam.conf"));
        std::env::set_var(camera_view::DRIVER_ENV, dir.join("revcam-view"));
        std::env::set_var(camera_view::DRIVER_SHARPNESS_ENV, dir.join("revcam-sharpness"));
        std::env::set_var(picture::FILE_ENV, dir.join("state/picture.conf"));
        std::env::set_var(reverse_volume::FILE_ENV, dir.join("state/reverse-volume.conf"));
        std::env::set_var(faults_setting::TEXTS_ENV, dir.join("fault-texts.txt"));
    }
    Ok(())
}

/// Settings > Car > Car Setting: the six stock rows with the image's values,
/// choose Gear Position -> Reverse State with the controller and Front camera
/// time out -> 15S, then read back the file written (atomically, all six
/// lines) and the tool's one call each (`--settings-only --send`).
/// The P2000 tree has no such page: `car_rows_checks`.
fn car_setting_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::car_setting;
    let dir = std::env::var_os("OPENP2000_MCU_READY")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("no car setting test files")?;
    let file = dir.join("state/car-settings.conf");
    let calls = || std::fs::read_to_string(dir.join("p2000-mcu-ready.calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| {
        c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone())
    };
    let down = |ui: &AppWindow, n: usize| -> Result<(), String> {
        for _ in 0..n {
            tap(ui, "Down")?;
        }
        Ok(())
    };
    // root -> Car -> Car Setting
    let car = index_of("Car").ok_or("no Car row")?;
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    down(ui, car + 1)?; // Back is focus stop 0
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Car");
    if Profile::detect().p2000 {
        return car_rows_checks(ui, c, capture);
    }
    let page = index_of("Car Setting").ok_or("no Car Setting row (the tool is there)")?;
    down(ui, page + 1)?; // Back is focus stop 0
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Car Setting");
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let labels: Vec<String> = c.borrow().rows.iter().filter(|r| r.kind != ModelRowKind::Info).map(|r| r.label.clone()).collect();
    assert_eq!(
        labels,
        ["Reverse camera", "Reverse condition", "Front camera time out", "Dedicated right view", "Reverse Guidelines", "Reverse radar"]
    );
    let shown: Vec<_> = labels.iter().map(|l| value_of(l).unwrap_or_default()).collect();
    assert_eq!(
        shown,
        ["After loading Track", "Gear Position", "0s", "Off", "On", "On"],
        "the image's default file is shown"
    );
    assert!(!file.exists() && calls().is_empty(), "nothing written or sent before a change");
    capture("car-setting")?;
    // Reverse condition: open the list, Down to Reverse State (option 1), push
    let cond = index_of("Reverse condition").ok_or("no Reverse condition row")?;
    let focus = cond as i32 + 1;
    down(ui, focus as usize)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.global::<SettingsState>().get_title().as_str(), "Reverse condition");
    capture("car-setting-choice")?;
    tap(ui, "Down")?; // option 0 is the first stop after Back
    tap(ui, "Down")?; // Reverse State
    tap(ui, "Enter")?;
    assert!(title().starts_with("Car Setting"), "back on the list");
    assert!(car_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(value_of("Reverse condition").as_deref(), Some("Reverse State"));
    assert_eq!(std::fs::read_to_string(&file)?.lines().filter(|l| l.starts_with("0x")).collect::<Vec<_>>(),
        ["0x83=1", "0x8A=1", "0x84=0", "0x87=0", "0x93=1", "0x94=1"]);
    assert!(!file.with_extension("conf.tmp").exists(), "temporary file renamed away");
    assert_eq!(calls().lines().count(), 2, "one call: argument line and its settings line");
    assert!(calls().starts_with(&format!("--settings-only --send --settings-file {}\n", file.display())), "{}", calls());
    assert_eq!(title(), "Car Setting - sent", "status in the title");
    // Front camera time out: 15S is option 3 of 7
    let t = index_of("Front camera time out").ok_or("no timeout row")?;
    let to_row = (t as i32 + 1) - ui.global::<Focus>().get_main_index();
    for _ in 0..(to_row.max(0)) {
        tap(ui, "Down")?;
    }
    for _ in 0..(-to_row).max(0) {
        tap(ui, "Up")?;
    }
    tap(ui, "Enter")?;
    for _ in 0..4 {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert!(car_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(value_of("Front camera time out").as_deref(), Some("15s"));
    let text = std::fs::read_to_string(&file)?;
    assert!(text.contains("0x84=3\n") && text.contains("0x8A=1\n") && text.ends_with("0x94=1\n"), "{text}");
    assert_eq!(calls().lines().count(), 4, "a second call");
    capture("car-setting-changed")?;
    // a failing tool is shown, the choice stays saved
    std::fs::write(dir.join("p2000-mcu-ready"), "#!/bin/sh\nexit 3\n")?;
    let radar = index_of("Reverse radar").ok_or("no radar row")?;
    let from = ui.global::<Focus>().get_main_index();
    for _ in 0..((radar as i32 + 1) - from).max(0) {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    tap(ui, "Down")?; // Off
    tap(ui, "Enter")?;
    assert!(car_setting::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(value_of("Reverse radar").as_deref(), Some("Off"));
    assert_eq!(title(), "Car Setting - not sent: the port cannot transmit");
    capture("car-setting-error")?;
    // leave: Back twice to the root
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// The page Screen and its page Camera: three rows at 0 %, 5 % a detent, clamped at
/// 50 % either way, written to the file. Begins and ends on the page.
fn picture_page_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    page: &str,
    keys: &str,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let s = ui.global::<SettingsState>();
    let slug = keys.to_ascii_lowercase();
    let text = || ui.global::<SettingsState>().get_level_text().to_string();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let shown = || -> Vec<(String, String)> { c.borrow().rows.iter().map(|r| (r.label.clone(), r.value.clone())).collect() };
    let row = |label: &str, value: &str| (label.to_string(), value.to_string());
    assert_eq!(title(), page);
    let mut rows = vec![row("Brightness", "0 %"), row("Contrast", "0 %"), row("Saturation", "0 %")];
    if keys == "SCREEN" {
        rows.push(row("Camera", ""));
    } else {
        rows.push(row("Sharpness", "0 %"));
    }
    assert_eq!(shown(), rows);
    capture(&format!("picture-{slug}"))?;
    ui.global::<Focus>().set_main_index(2);
    tap(ui, "Enter")?;
    assert_eq!((s.get_kind(), title(), text()), (ScreenKind::Slider, "Contrast".into(), "0 %".into()));
    tap(ui, "Down")?;
    tap(ui, "Enter")?;
    assert!(ui.global::<Focus>().get_editing());
    for want in ["+5 %", "+10 %"] {
        tap(ui, "Right")?;
        assert_eq!(text(), want, "one detent");
    }
    capture(&format!("picture-{slug}-contrast"))?;
    assert!(std::fs::read_to_string(picture::file_path())?.contains(&format!("{keys}_CONTRAST=10\n")));
    for _ in 0..25 {
        tap(ui, "Left")?;
    }
    assert_eq!(text(), "-50 %", "clamped");
    for _ in 0..10 {
        tap(ui, "Right")?;
    }
    assert_eq!(text(), "0 %");
    assert_eq!(picture::current(), picture::Picture::default());
    let leave = || {
        c.borrow_mut().back(ui);
        if title() != page {
            c.borrow_mut().back(ui);
        }
        assert_eq!(title(), page);
    };
    leave();
    if keys == "CAMERA" {
        // The decoder's sharpening: kept with the camera's settings, and at once the driver's.
        let driver = std::path::PathBuf::from(std::env::var_os(camera_view::DRIVER_SHARPNESS_ENV).ok_or("env")?);
        std::fs::write(&driver, "0\n")?;
        ui.global::<Focus>().set_main_index(4);
        tap(ui, "Enter")?;
        assert_eq!((s.get_kind(), title(), text()), (ScreenKind::Slider, "Sharpness".into(), "0 %".into()));
        tap(ui, "Down")?;
        tap(ui, "Enter")?;
        for want in ["5 %", "10 %"] {
            tap(ui, "Right")?;
            assert_eq!(text(), want, "one detent");
        }
        capture("picture-camera-sharpness")?;
        assert_eq!(std::fs::read_to_string(&driver)?, "10\n");
        assert!(std::fs::read_to_string(camera_format::file_path())?.contains("REVCAM_SHARPNESS=10\n"));
        assert_eq!(picture::current(), picture::Picture::default(), "not the display's");
        for _ in 0..3 {
            tap(ui, "Left")?;
        }
        assert_eq!((text().as_str(), std::fs::read_to_string(&driver)?.as_str()), ("0 %", "0\n"), "clamped");
        leave();
        std::fs::remove_file(&driver)?;
        std::fs::remove_file(camera_format::file_path())?;
    }
    Ok(())
}

/// The P2000 tree, on Settings > Car: the camera's automatic switch and all
/// six MCU rows with the image's values, no Car Setting page. The knob goes
/// through the seven rows in order and stops on the last. Reverse condition,
/// then Guidelines changed with the controller: the file holds all six lines
/// and the tool is called once each; then a failing tool. Back on the root
/// after.
fn car_rows_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_ui_model::settings::car_setting;
    let dir = std::env::var_os("OPENP2000_MCU_READY")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or("no car setting test files")?;
    let file = dir.join("state/car-settings.conf");
    let calls = || std::fs::read_to_string(dir.join("p2000-mcu-ready.calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    let title = || ui.global::<SettingsState>().get_title().to_string();
    // Move to a row of the list (focus stop 0 is Back), open it, push choice `at`
    // (the focus on the choice page starts on Back).
    let choose = |label: &str, at: usize| -> Result<(), Box<dyn std::error::Error>> {
        let row = index_of(label).ok_or("no such row")? as i32 + 1;
        let from = ui.global::<Focus>().get_main_index();
        for _ in 0..(row - from).max(0) {
            tap(ui, "Down")?;
        }
        for _ in 0..(from - row).max(0) {
            tap(ui, "Up")?;
        }
        tap(ui, "Enter")?;
        assert!(title().starts_with(label), "{}", title());
        for _ in 0..=at {
            tap(ui, "Down")?; // choice 0 is the first stop after Back
        }
        tap(ui, "Enter")?;
        assert!(car_setting::wait_idle(Duration::from_secs(10)));
        c.borrow_mut().redraw_settings(ui);
        Ok(())
    };
    // The gauges' row: only once the MCU has said that it has car data.
    assert!(c.borrow().rows.iter().all(|r| !r.label.starts_with("Telemetry")), "no row for any other MCU");
    // One that speaks another format: a line that says what to do about it, and no more.
    for (mcu, note) in [
        (telemetry_setting::Mcu::OtherCar, "Not for this car yet"),
        (telemetry_setting::Mcu::TooNew, "Update OpenP2000"),
        (telemetry_setting::Mcu::TooOld, "Update the MCU"),
    ] {
        assert!(telemetry_setting::set_mcu(mcu));
        c.borrow_mut().telemetry_fitted(ui);
        assert_eq!(c.borrow().rows.last().map(|r| r.label.to_string()).as_deref(), Some("Telemetry"));
        assert_eq!(value_of("Telemetry").as_deref(), Some(note));
        assert!(!telemetry_setting::on() && value_of("Engine").is_none());
    }
    capture("telemetry-old-mcu")?;
    assert!(telemetry_setting::set_mcu(telemetry_setting::Mcu::Ready));
    c.borrow_mut().telemetry_fitted(ui);
    let mut labels: Vec<String> = c.borrow().rows.iter().map(|r| r.label.clone()).collect();
    let stops = labels.len() as i32;
    assert_eq!(labels.pop().as_deref(), Some("Car warnings"));
    assert_eq!(labels.pop().as_deref(), Some("Wheel buttons"));
    for (row, value) in [("Maximum boost", "6 psi"), ("Supercharger", "None"), ("Engine", "Not chosen")] {
        assert_eq!(labels.pop().as_deref(), Some(row));
        assert_eq!(value_of(row).as_deref(), Some(value), "the choice without a file");
    }
    if !drives_setting::gauges_page() {
        assert_eq!(labels.pop().as_deref(), Some("Telemetry"));
    }
    if tyres::available() {
        assert_eq!(labels.pop().as_deref(), Some("Tyres"));
        assert_eq!(value_of("Tyres").as_deref(), Some("Winter"), "the choice without a file");
    }
    assert_eq!(labels.pop().as_deref(), Some("Home picture"));
    assert_eq!(value_of("Home picture").as_deref(), Some(Picture::of(car::current()).name()), "the car's own without a file");
    assert_eq!(labels.pop().as_deref(), Some("Music in reverse"));
    assert_eq!(value_of("Music in reverse").as_deref(), Some("Not changed"), "the choice without a file");
    assert_eq!(labels.pop().as_deref(), Some("Camera shape"));
    assert_eq!(value_of("Camera shape").as_deref(), Some("Stretched"), "the choice without a file");
    if car::current().parking_sensors() {
        assert_eq!(labels.pop().as_deref(), Some("Camera size"));
        assert_eq!(value_of("Camera size").as_deref(), Some("Beside parking display"), "the choice without a file");
    }
    assert_eq!(labels.pop().as_deref(), Some("Camera format"));
    assert_eq!(value_of("Camera format").as_deref(), Some("Auto"), "the choice without a file");
    assert_eq!(
        labels,
        ["Automatic on reverse gear", "Reverse camera", "Reverse condition", "Front camera time out", "Dedicated right view", "Reverse Guidelines", "Reverse radar"]
    );
    let shown: Vec<_> = labels[1..].iter().map(|l| value_of(l).unwrap_or_default()).collect();
    assert_eq!(shown, ["After loading Track", "Gear Position", "0s", "Off", "On", "On"], "the image's default file is shown");
    assert!(!file.exists() && calls().is_empty(), "nothing written or sent before a change");
    capture("car-setting")?;
    // The knob: one stop a row after Back, in order, the last one the end.
    for stop in 1..=stops {
        tap(ui, "Down")?;
        assert_eq!(ui.global::<Focus>().get_main_index(), stop);
        if stop == 1 {
            capture("car-setting-first-row")?;
        }
    }
    tap(ui, "Down")?;
    assert_eq!(ui.global::<Focus>().get_main_index(), stops);
    capture("car-setting-last-row")?;
    // The demo gauges: a switch and its file.
    assert!(!telemetry_setting::on(), "off without a file");
    let beside = !drives_setting::gauges_page();
    for _ in 0..if beside { 5 } else { 0 } {
        tap(ui, "Up")?; // Car warnings, Wheel buttons, Maximum boost, Supercharger, Engine
    }
    let switch = || c.borrow().rows.iter().find(|r| r.label == "Telemetry").map(|r| r.checked);
    for on in [true, false].into_iter().filter(|_| beside) {
        tap(ui, "Enter")?;
        assert_eq!(telemetry_setting::on(), on);
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        assert!(text.ends_with(if on { "telemetry=on\n" } else { "telemetry=off\n" }), "{text}");
        assert_eq!(switch(), Some(on), "the switch is drawn as it is");
        if on {
            capture("car-setting-telemetry-on")?;
        }
    }
    for (row, at, name, line) in [
        ("Supercharger", 2, "Rising with revs (ESS VT, Vortech)", "blower=rising\n"),
        ("Supercharger", 1, "Even boost (Harrop, twin screw)", "blower=flat\n"),
        ("Maximum boost", 3, "8 psi", "boost=8\n"),
        ("Supercharger", 0, "None", "blower=off\n"),
    ] {
        choose(row, at)?;
        assert_eq!(value_of(row).as_deref(), Some(name));
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        assert!(text.contains(line) && text.contains("panel=glass\n"), "{text}");
    }
    // Music in reverse: a file, and what core is to be told.
    for (at, name, percent) in [(1, "Lower", 50u8), (2, "Much lower", 25), (3, "Off", 0), (0, "Not changed", 100)] {
        choose("Music in reverse", at)?;
        assert_eq!(value_of("Music in reverse").as_deref(), Some(name));
        assert!(std::fs::read_to_string(reverse_volume::file_path())?.ends_with(&format!("\nvolume={percent}\n")));
        assert_eq!((reverse_volume::level(true), reverse_volume::level(false)), (f64::from(percent) / 100.0, 1.0));
    }
    // The wheel's buttons: pressed for the row, then what it does.
    let open = |label: &str| -> Result<(), Box<dyn std::error::Error>> {
        let node = c.borrow().rows.iter().find(|r| r.label == label).ok_or_else(|| label.to_string())?.node;
        c.borrow_mut().open_touch(ui, node);
        Ok(())
    };
    let press = livi_ui_model::settings::buttons::Button { id: 0x1d6, byte: 1, bit: 0x10 };
    for (fits, radio) in [(Holds::None, Some("Gets it too (needs a newer MCU)")), (Holds::Wheel, None)] {
        let holds = fits != Holds::None;
        telemetry_setting::set_holds(fits);
        c.borrow_mut().telemetry_fitted(ui);
        assert!(!c.borrow().on_buttons(ui), "Car's page is not one of them");
        open("Wheel buttons")?;
        assert!(c.borrow().on_buttons(ui));
        assert_eq!(value_of("Button 1").as_deref(), Some(if holds { "Next telemetry page" } else { "Not set" }));
        capture(if holds { "wheel-buttons-set" } else { "wheel-buttons" })?;
        // An empty one waits at once, and goes on with the action; one that is set waits for a push.
        open("Button 1")?;
        assert_eq!(telemetry_setting::wheel_buttons().learning(), !holds);
        if holds {
            open("Button")?;
        }
        assert_eq!(value_of("Button").as_deref(), Some("Press the button now..."));
        capture("wheel-button-waits")?;
        if !holds {
            // No press: it says so after its time, not before, and a push tries again.
            let (start, wait) = (std::time::Instant::now(), |s| Duration::from_secs(s));
            c.borrow_mut().follow_learning(ui, start);
            c.borrow_mut().follow_learning(ui, start + wait(14));
            assert!(telemetry_setting::wheel_buttons().learning());
            c.borrow_mut().follow_learning(ui, start + wait(15));
            assert!(!telemetry_setting::wheel_buttons().learning());
            assert_eq!(value_of("Button").as_deref(), Some("None heard, push to retry"));
            assert!(value_of("What to check").is_some());
            capture("wheel-button-unheard")?;
            open("Button")?;
            assert!(telemetry_setting::wheel_buttons().learning() && value_of("What to check").is_none());
        }
        c.borrow_mut().button_learned(ui, press);
        assert_eq!(title(), if holds { "Button 1" } else { "Action" });
        if !holds {
            capture("wheel-button-action")?;
            assert!(c.borrow().on_buttons(ui), "held while the action is chosen");
            tap(ui, "Down")?;
            tap(ui, "Down")?;
            tap(ui, "Enter")?;
        }
        assert_eq!(value_of("Button").as_deref(), Some("Button 1D6-1-10"));
        assert_eq!(value_of("Action").as_deref(), Some("Next telemetry page"));
        assert_eq!(value_of("Original radio").as_deref(), radio);
        capture(if holds { "wheel-button-held" } else { "wheel-button-passed" })?;
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        assert!(text.contains("button1=1d6:1:10:next-page\n"), "{text}");
        // Left while it waits: the button it had stays.
        open("Button")?;
        assert!(telemetry_setting::wheel_buttons().learning());
        tap(ui, "Escape")?;
        assert!(!telemetry_setting::wheel_buttons().learning() && title() == "Wheel buttons");
        assert_eq!(telemetry_setting::wheel_buttons().slots[0].button, Some(press));
        tap(ui, "Escape")?;
    }
    // One is cleared at once, all of them on a page that asks. The rows are there only with something to clear.
    open("Wheel buttons")?;
    open("Button 1")?;
    open("Clear this button")?;
    assert_eq!((title().as_str(), value_of("Button").as_deref(), value_of("Action").as_deref()), ("Button 1", Some("Not set"), Some("Nothing")));
    assert!(value_of("Clear this button").is_none() && ui.global::<Focus>().get_main_index() <= 3);
    capture("wheel-button-cleared")?;
    let saved = || std::fs::read_to_string(telemetry_setting::file_path());
    assert!(!saved()?.contains("button1="));
    open("Button")?;
    telemetry_setting::learned(press);
    c.borrow_mut().redraw_settings(ui);
    tap(ui, "Escape")?;
    open("Clear all buttons")?;
    capture("wheel-buttons-clear-all")?;
    tap(ui, "Escape")?;
    assert!(saved()?.contains("button1="), "only looked at");
    choose("Clear all buttons", 0)?;
    assert_eq!((title().as_str(), value_of("Button 1").as_deref()), ("Wheel buttons", Some("Not set")));
    assert!(value_of("Clear all buttons").is_none() && !saved()?.contains("button1="));
    tap(ui, "Escape")?;
    // One of the controller's, with an MCU that knows them: it ends a call.
    telemetry_setting::set_holds(Holds::Controller);
    c.borrow_mut().telemetry_fitted(ui);
    open("Wheel and controller buttons")?;
    open("Button 2")?;
    telemetry_setting::learned(livi_ui_model::settings::buttons::Button { id: 0x267, byte: 5, bit: 8 });
    c.borrow_mut().redraw_settings(ui);
    choose("Action", 7)?;
    assert_eq!((value_of("Button").as_deref(), value_of("Action").as_deref()), (Some("Controller button 08"), Some("Answer or end call")));
    capture("controller-button-call")?;
    assert!(saved()?.contains("button2=267:5:08:call\n"));
    tap(ui, "Escape")?;
    capture("controller-buttons")?;
    choose("Clear all buttons", 0)?;
    tap(ui, "Escape")?;
    telemetry_setting::set_holds(Holds::None);
    c.borrow_mut().telemetry_fitted(ui);
    // The fault codes: only with an MCU that can ask the car, and only when pushed.
    {
        let car_page = c.borrow().route.clone();
        let three = ui.get_home_tiles().row_count() - 1;
        assert!(ui.get_home_vehicle(), "the drive recorder is there");
        telemetry_setting::set_mcu(telemetry_setting::Mcu::Silent);
        c.borrow_mut().telemetry_fitted(ui);
        assert!(ui.get_home_tiles().iter().all(|t| t != HomeTile::Vehicle), "nor does it say anything of the car");
        c.borrow_mut().home(ui);
        turn_to(ui, HomeTile::Settings)?;
        telemetry_setting::set_mcu(telemetry_setting::Mcu::Ready);
        faults_setting::set_fitted(true);
        c.borrow_mut().telemetry_fitted(ui);
        assert_eq!(home_tile(ui, ui.global::<Focus>().get_main_index()), Some(HomeTile::Settings), "the focus is where it was");
        assert_eq!(ui.get_home_tiles().row_count(), three + 1);
        tap(ui, "Enter")?;
        assert!(title() == "Settings" && index_of("Vehicle").is_none(), "not in the list of Settings");
        c.borrow_mut().home(ui);
        turn_to(ui, HomeTile::Vehicle)?;
        capture("home-vehicle")?;
        tap(ui, "Enter")?;
        assert_eq!(title(), "Vehicle");
        assert_eq!(value_of("Fault codes").as_deref(), Some("Not read yet"));
        open("Fault codes")?;
        let there = || c.borrow().rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
        let asked = || c.borrow_mut().faults_ask.take();
        assert_eq!((title().as_str(), there().len(), asked()), ("Fault codes", 3, None));
        capture("fault-codes-new")?;
        open("Read fault codes")?;
        assert_eq!((title().as_str(), asked()), ("Fault codes", Some(faults_setting::Ask::Read)));
        // (a list of the owner's own has a text for one of them)
        let texts = std::env::var_os(faults_setting::TEXTS_ENV).ok_or("no test files")?;
        std::fs::write(&texts, "60:2A87 A text from the owner's own list, long enough to see where it ends on the row\n")?;
        assert!(faults_setting::begin("Reading 1 of 8: Airbags") && !faults_setting::begin("twice"));
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(value_of("Result").as_deref(), Some("Reading 1 of 8: Airbags"));
        use faults_setting::{Fault, Found, UNITS};
        let fault = |code, status| Fault { code, status };
        for at in 0..UNITS.len() {
            faults_setting::found(at, match UNITS[at].address {
                0x60 => Found::Codes(vec![fault(0x29f4, 0x24), fault(0x2a87, 0x20)]),
                0x01 => Found::Codes(vec![fault(0x93f0, 0x24)]),
                0x20 => Found::NoAnswer,
                0x78 => Found::Unreadable,
                _ => Found::Codes(Vec::new()),
            });
            c.borrow_mut().redraw_settings(ui);
            assert_eq!(title(), "Fault codes");
        }
        faults_setting::end(None);
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(value_of("Result").as_deref(), Some("3 faults, 6 units answered"));
        for (unit, value) in [("Instrument cluster", "2 faults"), ("Tyre pressure", "No answer"), ("Airbags", "1 fault"), ("Climate control", "Cannot be read"), ("Car access", "No faults")] {
            assert_eq!(value_of(unit).as_deref(), Some(value), "{unit}");
        }
        capture("fault-codes")?;
        open("Instrument cluster")?;
        assert_eq!((title().as_str(), there()), ("Instrument cluster", vec!["Code 29F4".into(), "2A87 A text from the owner's own list, long enough to see where it ends on the row".into(), "Clear this unit".to_string()]));
        assert_eq!(value_of("Code 29F4").as_deref(), Some(""));
        capture("fault-codes-unit")?;
        // Looked at and left: nothing is cleared. Then chosen on the page that asks.
        open("Clear this unit")?;
        capture("fault-codes-clear")?;
        tap(ui, "Escape")?;
        assert_eq!((title().as_str(), asked()), ("Instrument cluster", None));
        choose("Clear this unit", 0)?;
        assert_eq!((title().as_str(), asked()), ("Instrument cluster", Some(faults_setting::Ask::Clear(3))));
        // (read again afterwards, with this page open)
        use faults_setting::Cleared;
        faults_setting::found(3, Found::Codes(vec![fault(0x29f4, 0x64)]));
        faults_setting::cleared(3, Cleared::Done(vec![0x29f4]));
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(value_of("Last clearing").as_deref(), Some("Cleared, 1 still there"));
        capture("fault-codes-still-there")?;
        tap(ui, "Escape")?;
        assert_eq!(value_of("Instrument cluster").as_deref(), Some("1 fault, still there"));
        capture("fault-codes-after")?;
        open("Instrument cluster")?;
        faults_setting::found(3, Found::Codes(Vec::new()));
        faults_setting::cleared(3, Cleared::Done(Vec::new()));
        c.borrow_mut().redraw_settings(ui);
        assert_eq!((title().as_str(), value_of("Result").as_deref(), value_of("Last clearing").as_deref(), there().len()), ("Instrument cluster", Some("No faults"), Some("Cleared"), 2));
        tap(ui, "Escape")?;
        open("Airbags")?;
        assert_eq!((value_of("Clearing").as_deref(), there().len()), (Some("Not from here"), 2));
        capture("fault-codes-airbags")?;
        tap(ui, "Escape")?;
        assert_eq!(there().iter().rev().nth(1).map(String::as_str), Some("Tyre pressure"), "only the airbags' are left: nothing to clear from here");
        faults_setting::found(1, Found::Codes(vec![fault(0xa0b2, 0x64)]));
        c.borrow_mut().redraw_settings(ui);
        // What a code means: on its row, and whole on a page of its own.
        open("Car access")?;
        capture("fault-codes-access")?;
        let row = there()[0].clone();
        assert!(row.starts_with("A0B2 CAS reports"), "{row}");
        open(&row)?;
        assert_eq!((title().as_str(), there().last().map(String::as_str), value_of("Status").as_deref()), ("Code A0B2", Some("Status"), Some("Present now (64)")));
        capture("fault-code")?;
        // (only Back can be pushed there)
        tap(ui, "Enter")?;
        assert_eq!((title().as_str(), asked()), ("Car access", None));
        tap(ui, "Escape")?;
        // (the longest there is, turned to its end; then the code is gone while it is open)
        let was = faults_setting::get(2);
        faults_setting::found(2, Found::Codes(vec![fault(0xa731, 0x24)]));
        c.borrow_mut().redraw_settings(ui);
        open("Junction box")?;
        let row = there()[0].clone();
        open(&row)?;
        capture("fault-code-long")?;
        for _ in 0..there().len() {
            tap(ui, "Down")?;
        }
        capture("fault-code-long-end")?;
        faults_setting::found(2, was);
        c.borrow_mut().redraw_settings(ui);
        assert_ne!(title(), "Code A731");
        while title() != "Fault codes" {
            tap(ui, "Escape")?;
        }
        choose("Clear all units", 0)?;
        assert_eq!((title().as_str(), asked()), ("Fault codes", Some(faults_setting::Ask::ClearAll)));
        tap(ui, "Escape")?;
        assert_eq!(value_of("Fault codes").as_deref(), Some("3 faults, 6 units answered"), "as it was said last");
        capture("vehicle")?;
        tap(ui, "Escape")?;
        assert_eq!(ui.get_page(), Page::Home, "Back leads Home");
        faults_setting::set_fitted(false);
        c.borrow_mut().telemetry_fitted(ui);
        assert_eq!(ui.get_home_tiles().row_count(), three + 1, "the recorder is still there");
        // (and on where the checks were)
        c.borrow_mut().open_page(ui, Page::Settings);
        c.borrow_mut().route = car_page;
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(title(), "Car");
    }
    // The engine: a list for each kind, all of them one choice.
    let node = c.borrow().rows.iter().find(|r| r.label == "Engine").ok_or("Engine")?.node;
    c.borrow_mut().open_touch(ui, node);
    assert_eq!(title(), "Engine");
    capture("telemetry-engine")?;
    let lists: Vec<(String, String)> = c.borrow().rows.iter().map(|r| (r.label.clone(), r.value.clone())).collect();
    assert!(lists.len() > 2 && lists.iter().all(|(_, value)| value == "Not chosen"), "{lists:?}");
    for (list, _) in lists.iter().rev() {
        choose(list, 1)?;
        let text = std::fs::read_to_string(telemetry_setting::file_path())?;
        let key = telemetry_setting::engine().ok_or("no engine")?;
        assert!(text.contains(&format!("engine={}\n", key.key)), "{text}");
        let shown: Vec<String> = c.borrow().rows.iter().filter(|r| !r.value.is_empty()).map(|r| format!("{}: {}", r.label, r.value)).collect();
        assert_eq!(shown, [format!("{list}: {}", key.name)], "only the list that has it says so");
    }
    capture("telemetry-engine-chosen")?;
    // The last list is the diesels: no supercharger rows with one of them.
    let there = || [value_of("Supercharger").is_some(), value_of("Maximum boost").is_some()];
    let engines_page = || -> Result<(), Box<dyn std::error::Error>> {
        let node = c.borrow().rows.iter().find(|r| r.label == "Engine").ok_or("Engine")?.node;
        c.borrow_mut().open_touch(ui, node);
        Ok(())
    };
    tap(ui, "Escape")?;
    assert_eq!(there(), [true, true]);
    engines_page()?;
    choose(&lists.last().ok_or("lists")?.0, 1)?;
    assert!(telemetry_setting::engine().is_some_and(|e| e.forced()));
    tap(ui, "Escape")?;
    assert_eq!((title().as_str(), there()), ("Car", [false, false]), "no supercharger for an engine with a turbo");
    capture("telemetry-rows-turbo")?;
    engines_page()?;
    choose(&lists[0].0, 0)?;
    assert!(telemetry_setting::engine().is_none());
    tap(ui, "Escape")?;
    assert_eq!(value_of("Engine").as_deref(), Some("Not chosen"));
    assert_eq!(there(), [true, true]);
    {
        let home = || ui.global::<Art>().get_home().to_rgba8().map(|p| p.as_bytes().to_vec());
        // The car on Home; the tyres are the sports car's.
        let own = Picture::ALL.iter().position(|p| *p == Picture::of(car::current())).ok_or("own")?;
        let (before, route) = (home(), c.borrow().route.clone());
        let mut seen = Vec::new();
        for (at, picture) in (0..).zip(Picture::ALL) {
            choose("Home picture", at)?;
            assert_eq!(value_of("Home picture").as_deref(), Some(picture.name()));
            assert_eq!(car_picture::parse(&std::fs::read_to_string(car_picture::file_path())?), Some(picture));
            assert_eq!(value_of("Tyres").is_some(), picture == Picture::Sports, "{picture:?}");
            seen.push(home());
            c.borrow_mut().open_page(ui, Page::Home);
            settle(ui);
            capture(&format!("home-picture-{}", picture.key()))?;
            c.borrow_mut().open_page(ui, Page::Settings);
            c.borrow_mut().route.clone_from(&route);
            c.borrow_mut().settings_screen(ui);
            c.borrow_mut().enter_main(ui);
        }
        assert!(seen[0].is_some() && seen[1].is_some() && seen[0] != seen[1] && seen[2] != seen[0]);
        choose("Home picture", 1)?;
        let winter = home();
        assert!(winter.is_some());
        choose("Tyres", 0)?;
        assert_eq!(value_of("Tyres").as_deref(), Some("Summer"));
        assert_ne!(home(), winter, "Home has the other picture");
        assert_eq!(tyres::parse(&std::fs::read_to_string(tyres::file_path())?), tyres::Tyres::Summer);
        choose("Tyres", 1)?;
        assert_eq!(home(), winter);
        // The same by touch: the row, then the option where it is drawn.
        for (at, name) in [(0, "Summer"), (1, "Winter")].into_iter().filter(|_| ui.global::<Ui>().get_compact()) {
            let node = c.borrow().rows.iter().find(|r| r.label == "Tyres").ok_or("Tyres")?.node;
            c.borrow_mut().open_touch(ui, node);
            assert_eq!(title(), "Tyres");
            touch_at(ui, 200.0, 60.0 + 40.0 * at as f32);
            assert_eq!(value_of("Tyres").as_deref(), Some(name), "touched, and back on the page before");
            assert_eq!(home() == winter, name == "Winter");
        }
        assert!(!file.exists() && calls().is_empty(), "the tyres are not the car's");
        choose("Home picture", own)?;
        assert_eq!(home(), before);
    }
    // The warnings.
    {
        let last = c.borrow().rows.len() as i32;
        while ui.global::<Focus>().get_main_index() < last {
            tap(ui, "Down")?;
        }
        assert_eq!(c.borrow().rows.last().map(|r| (r.label.to_string(), r.checked)), Some(("Car warnings".into(), true)), "on without a choice");
        for on in [false, true] {
            tap(ui, "Enter")?;
            assert_eq!((telemetry_setting::warnings(), c.borrow().rows.last().map(|r| r.checked)), (on, Some(on)));
            assert!(std::fs::read_to_string(telemetry_setting::file_path())?.contains(if on { "warnings=on\n" } else { "warnings=off\n" }));
        }
    }
    assert!(!file.exists() && calls().is_empty(), "the warnings are not the car's");
    capture("telemetry-rows")?;
    // The camera's format: a stick's own setting stays, nothing goes to the car.
    let camera = camera_format::file_path();
    if let Some(dir) = camera.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&camera, "REVCAM_PRIO=0\n")?;
    for (at, name) in ["Auto", "NTSC", "PAL", "AHD 720p", "Off"].into_iter().enumerate().rev() {
        choose("Camera format", at)?;
        assert_eq!(value_of("Camera format").as_deref(), Some(name));
        let text = std::fs::read_to_string(&camera)?;
        assert!(text.starts_with("REVCAM_PRIO=0\n") && text.lines().count() == 6, "{text}");
    }
    assert!(!file.exists() && calls().is_empty(), "the camera's format is not the car's");
    capture("camera-format")?;
    // Its size and shape: the same file, and at once the driver's when one is loaded.
    let driver = dir.join("revcam-view");
    choose("Camera shape", 2)?;
    assert_eq!(value_of("Camera shape").as_deref(), Some("Cropped"));
    assert!(!driver.exists(), "no driver: only the file");
    std::fs::write(&driver, "")?;
    if car::current().parking_sensors() {
        for (at, name, line) in [
            (2, "Full screen, parking on top", "1280 480 0 0 2\n"),
            (1, "Full screen", "1280 480 0 0 2\n"),
            (0, "Beside parking display", "848 480 0 0 2\n"),
        ] {
            choose("Camera size", at)?;
            assert_eq!(value_of("Camera size").as_deref(), Some(name));
            assert_eq!(std::fs::read_to_string(&driver)?, line);
        }
    }
    choose("Camera shape", 0)?;
    let line = if car::current().parking_sensors() { "848 480 0 0 0\n" } else { "400 240 0 0 0\n" };
    assert_eq!(std::fs::read_to_string(&driver)?, line);
    assert_eq!(value_of("Camera format").as_deref(), Some("Auto"), "the format stays");
    assert!(!file.exists() && calls().is_empty(), "the camera's picture is not the car's");
    capture("camera-view")?;
    std::fs::remove_file(&driver)?;
    std::fs::remove_file(&camera)?;
    choose("Reverse condition", 1)?;
    assert_eq!(value_of("Reverse condition").as_deref(), Some("Reverse State"));
    assert_eq!(std::fs::read_to_string(&file)?.lines().filter(|l| l.starts_with("0x")).collect::<Vec<_>>(),
        ["0x83=1", "0x8A=1", "0x84=0", "0x87=0", "0x93=1", "0x94=1"]);
    assert_eq!(calls().lines().count(), 2, "one call: argument line and its settings line");
    choose("Reverse Guidelines", 0)?;
    assert_eq!(value_of("Reverse Guidelines").as_deref(), Some("Off"));
    assert_eq!(std::fs::read_to_string(&file)?.lines().filter(|l| l.starts_with("0x")).collect::<Vec<_>>(),
        ["0x83=1", "0x8A=1", "0x84=0", "0x87=0", "0x93=0", "0x94=1"], "all six lines");
    assert!(!file.with_extension("conf.tmp").exists(), "temporary file renamed away");
    assert_eq!(calls().lines().count(), 4, "a second call");
    assert!(calls().starts_with(&format!("--settings-only --send --settings-file {}\n", file.display())), "{}", calls());
    assert_eq!(title(), "Car - sent", "status in the title");
    capture("car-setting-changed")?;
    // The reverse view follows it the next time it comes up.
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    let mut lines = |on: bool| {
        rev.heard(reverse::signal(&json!({"signal":"reverse","on":on})).expect("a signal"));
        apply_reverse(ui, &mut rev);
        !ui.global::<ReverseState>().get_red().commands.is_empty()
    };
    assert!(!lines(true), "off: no guide lines");
    capture("reverse-no-guidelines")?;
    lines(false);
    let text = std::fs::read_to_string(&file)?;
    std::fs::write(&file, text.replace("0x93=0", "0x93=1"))?;
    assert!(lines(true), "on again: lines");
    lines(false);
    std::fs::write(&file, text)?;
    // a failing tool is shown, the choice stays saved
    std::fs::write(dir.join("p2000-mcu-ready"), "#!/bin/sh\nexit 3\n")?;
    choose("Reverse radar", 0)?;
    assert_eq!(value_of("Reverse radar").as_deref(), Some("Off"));
    assert!(std::fs::read_to_string(&file)?.ends_with("0x93=0\n0x94=0\n"));
    assert_eq!(title(), "Car - not sent: the port cannot transmit");
    capture("car-setting-error")?;
    // Both off: with the car's sensors the view has neither lines nor zones, and the
    // sensor panel's place is empty.
    let cfg = reverse::Config { sensors: true, ..reverse::Config::default() };
    setup_reverse(ui, &cfg);
    let mut rev = reverse::Reverse::new(cfg);
    let mut say = |line: Value| {
        rev.heard(reverse::signal(&line).expect("a signal"));
        apply_reverse(ui, &mut rev);
    };
    say(json!({"signal":"reverse","on":true}));
    say(json!({"signal":"radar","d":[0,0,0,0,0,2,0,2]}));
    let state = ui.global::<ReverseState>();
    assert!(!state.get_radar() && state.get_red().commands.is_empty());
    assert!(state.get_zones().iter().chain(state.get_obstacles().iter()).all(|s| s.path.commands.is_empty()));
    capture("reverse-radar-off")?;
    say(json!({"signal":"reverse","on":false}));
    setup_reverse(ui, &reverse::Config { sensors: car::current().parking_sensors(), ..reverse::Config::default() });
    // (the checks of the reverse view want both: the image's own choices again)
    std::fs::remove_file(&file)?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}


/// The Media page with the knob: the back chevron, previous, play/pause and next are the
/// stops in that order, each push sends the phone's media command (`Controller::media`;
/// without a core counted as not available), the turn stops at both ends, and the
/// chevron goes Home. Touching a button sends the same command.
fn media_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let index = || ui.global::<Focus>().get_main_index();
    assert_eq!(ui.get_page(), Page::Media);
    assert_eq!(c.borrow().target_count(ui), MEDIA_STOPS);
    let start = if ui.global::<Ui>().get_compact() { 2 } else { 0 };
    assert_eq!(index(), start, "the page opens on the back chevron, the small panel's on play");
    for _ in 0..start {
        tap(ui, "Left")?;
    }
    c.borrow_mut().media_sent.clear();
    let mut prints = Vec::new();
    for (i, name) in ["back", "prev", "play", "next"].into_iter().enumerate() {
        assert_eq!(index(), i as i32);
        prints.push(capture(&format!("media-focus-{name}"))?["frame_fingerprint"].clone());
        tap(ui, "Right")?;
    }
    assert_eq!(index(), MEDIA_STOPS - 1, "the turn stops at Next");
    prints.dedup();
    assert_eq!(prints.len(), 4, "each stop is drawn focused: {prints:?}");
    let missed = c.borrow().unavailable_actions;
    for (at, want) in [(1, MediaControl::Prev), (2, MediaControl::PlayPause), (3, MediaControl::Next)] {
        ui.global::<Focus>().set_main_index(at);
        tap(ui, "Enter")?;
        assert_eq!(c.borrow().media_sent.last(), Some(&want), "push on stop {at}");
        assert_eq!(ui.get_page(), Page::Media, "a media button keeps the page");
    }
    assert_eq!(c.borrow().unavailable_actions, missed + 3, "no core here: counted, not lost silently");
    ui.invoke_play_pause();
    ui.invoke_next();
    ui.invoke_prev();
    assert_eq!(
        c.borrow().media_sent,
        [MediaControl::Prev, MediaControl::PlayPause, MediaControl::Next, MediaControl::PlayPause, MediaControl::Next, MediaControl::Prev],
        "knob pushes, then touches"
    );
    for _ in 0..6 {
        tap(ui, "Left")?;
    }
    assert_eq!(index(), 0, "the turn stops at Back");
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home, "the chevron leads Home");
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Media);
    ui.invoke_media_back();
    assert_eq!(ui.get_page(), Page::Home, "touching the chevron as well");
    ui.global::<Focus>().set_main_index(1);
    tap(ui, "Enter")?;
    tap(ui, "Escape")?;
    assert_eq!(ui.get_page(), Page::Home, "and the Back key");
    Ok(())
}

/// `--check`: a fake `openp2000-dsp` and the equalizer files in the output
/// directory, so that the Equalizer page exists and its effects can be read
/// back. Sending starts switched off (no enable file), as in the image.
fn dsp_eq_test_files(output: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = output.join("dsp-eq-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let tool = dir.join("openp2000-dsp");
    std::fs::write(
        &tool,
        "#!/bin/sh\nf=; echo \"$@\" >> \"$0.calls\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --file ] && f=$2; shift; done\n[ -z \"$f\" ] || grep '^EQ ' \"$f\" >> \"$0.calls\"\n",
    )?;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755))?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_DSP_TOOL", &tool);
        std::env::set_var("OPENP2000_DSP_FILE", dir.join("state/dsp-eq.conf"));
        std::env::set_var("OPENP2000_DSP_ENABLE", dir.join("dsp-eq.enable"));
        std::env::set_var(overall_volume::FILE_ENV, dir.join("state/volume.conf"));
        std::env::set_var(mic_boost::FILE_ENV, dir.join("state/mic-boost.conf"));
        std::env::set_var("OPENP2000_DSP_DEBOUNCE_MS", "100");
    }
    Ok(())
}

/// Settings > Audio > Overall volume, from the Audio page and back to its Back:
/// 30 without a file; one step a detent and by touch; saved; sent once, and
/// only with sending enabled.
fn volume_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    dir: &Path,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let s = ui.global::<SettingsState>();
    let calls = dir.join("openp2000-dsp.calls");
    let enable = dir.join("dsp-eq.enable");
    let text = || ui.global::<SettingsState>().get_level_text().to_string();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let row = c.borrow().rows.iter().position(|r| r.label == "Overall volume").ok_or("no Overall volume row")?;
    assert_eq!(c.borrow().rows[row].value, "30", "the MCU's factory value without a file");
    down_enter(ui, 1 + row)?;
    assert_eq!((s.get_kind(), title(), text()), (ScreenKind::Slider, "Overall volume".into(), "30".into()));
    assert!(!overall_volume::file_path().exists() && !calls.exists(), "nothing written or sent before a change");
    // The knob: one step a detent, over the whole range, clamped at both ends.
    tap(ui, "Down")?;
    tap(ui, "Enter")?;
    assert!(ui.global::<Focus>().get_editing(), "a push on the slider starts adjusting it");
    for want in [31, 32, 32] {
        tap(ui, "Right")?;
        assert_eq!(text(), want.to_string());
    }
    for want in (0..32).rev().chain([0]) {
        tap(ui, "Left")?;
        assert_eq!(text(), want.to_string());
    }
    assert_eq!(title(), "Overall volume - not sent: sending is off");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!calls.exists(), "the tool is not run while sending is off");
    // Sending enabled, a finger: only the last of the levels it passes is sent.
    std::fs::write(&enable, "")?;
    for level in [0.2, 0.4, 0.5] {
        s.invoke_level_moved(level);
    }
    s.invoke_level_done(0.625);
    assert_eq!(text(), "20");
    assert_eq!(overall_volume::current(), 20);
    assert!(overall_volume::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Overall volume");
    assert_eq!(std::fs::read_to_string(&calls)?.lines().next(), Some("--volume 20 --send"));
    assert_eq!(std::fs::read_to_string(&calls)?.matches("--volume").count(), 1, "exactly one call");
    capture("overall-volume")?;
    // As it was, for the Equalizer's checks.
    std::fs::remove_file(&enable)?;
    std::fs::remove_file(&calls)?;
    // The knob alone leaves the page: a push ends adjusting, a push on Back goes back.
    let f = ui.global::<Focus>();
    if f.get_editing() {
        tap(ui, "Enter")?;
    }
    assert!(!f.get_editing(), "a second push ends adjusting");
    tap(ui, "Up")?;
    assert_eq!((f.get_main_index(), f.get_editing(), text()), (0, false, "20".into()), "on Back, the level untouched");
    tap(ui, "Enter")?;
    assert_eq!((title(), f.get_editing()), ("Audio".into(), false), "a push on Back leaves the page");
    assert_eq!(c.borrow().rows[row].value, "20");
    for _ in 0..=row + 1 {
        tap(ui, "Up")?;
    }
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    mic_boost_checks(ui, c, capture)
}

/// Settings > Audio > Call microphone boost, from the Audio page and back to its
/// Back: Normal without a file; a choice is written for the next call.
fn mic_boost_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let file = mic_boost::file_path();
    let row = c.borrow().rows.iter().position(|r| r.label == "Call microphone boost").ok_or("no Call microphone boost row")?;
    assert_eq!(c.borrow().rows[row].value, "Normal (+12 dB)", "the image's gain without a file");
    capture("audio-microphone-boost")?;
    for (at, label, db) in [(2, "High (+18 dB)", 18), (3, "Maximum (+24 dB)", 24), (0, "Low (+6 dB)", 6), (1, "Normal (+12 dB)", 12)] {
        down_enter(ui, 1 + row)?;
        assert_eq!(title(), "Call microphone boost (next call)");
        if db == 18 {
            assert!(!file.exists(), "nothing written before a choice");
        }
        if db == 24 {
            capture("microphone-boost")?;
        }
        down_enter(ui, 1 + at)?; // choice 0 is the first stop after Back
        assert!(std::fs::read_to_string(&file)?.ends_with(&format!("\nMIC_BOOST_DB={db}\n")), "{label}");
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(title(), "Audio", "a choice goes back");
        assert_eq!(c.borrow().rows[row].value, label);
        for _ in 0..=row + 1 {
            tap(ui, "Up")?;
        }
        assert_eq!(f.get_main_index(), 0);
    }
    Ok(())
}

/// Settings > Audio > Equalizer, the graph: flat; a preset (Bass) with sending
/// off (saved, nothing sent, the title says so); a band adjusted with the knob
/// (push, turn, push) and clamped at +12 dB; a band set by touch; then with
/// sending enabled the reset sends once, gains only; then a failing tool is
/// shown. Screens: dsp-eq*.png.
fn dsp_eq_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let tool = std::env::var_os("OPENP2000_DSP_TOOL").map(PathBuf::from).ok_or("no equalizer test files")?;
    let dir = tool.parent().map(Path::to_path_buf).ok_or("no equalizer test dir")?;
    let file = dir.join("state/dsp-eq.conf");
    let calls = || std::fs::read_to_string(dir.join("openp2000-dsp.calls")).unwrap_or_default();
    let saved = || std::fs::read_to_string(&file).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let s = ui.global::<SettingsState>();
    let f = ui.global::<Focus>();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let gains = || ui.global::<SettingsState>().get_eq_gains().iter().collect::<Vec<i32>>();
    let text = |band: usize| ui.global::<SettingsState>().get_eq_texts().row_data(band).unwrap_or_default().to_string();
    let preset = || ui.global::<SettingsState>().get_eq_preset().to_string();
    let keys = |ui: &AppWindow, key: &str, n: usize| -> Result<(), String> {
        for _ in 0..n {
            tap(ui, key)?;
        }
        Ok(())
    };
    let band_stop = |b: usize| dsp_eq::stop_index(dsp_eq::Stop::Band(b)) as i32;
    // root -> Audio -> Equalizer
    for _ in 0..=index_of("Audio").ok_or("no Audio row")? {
        tap(ui, "Down")?;
    }
    assert_eq!(gains(), vec![18; 16], "preview reads all saved bands");
    assert_eq!(preset(), "Flat");
    capture("settings-audio-preview")?;
    tap(ui, "Enter")?;
    assert_eq!(title(), "Audio");
    volume_checks(ui, c, &dir, capture)?;
    down_enter(ui, 1 + index_of("Equalizer").ok_or("no Equalizer row (the tool is there)")?)?;
    assert_eq!(title(), "Equalizer");
    assert_eq!(s.get_kind(), ScreenKind::Equalizer, "drawn as the graph");
    assert_eq!(gains(), vec![18; 16]);
    assert_eq!(preset(), "Flat");
    assert_eq!(s.get_eq_labels().row_count(), 16);
    assert_eq!(s.get_eq_curve().as_str(), dsp_eq::curve(&[dsp_eq::FLAT_GAIN; dsp_eq::BANDS]));
    assert_eq!(c.borrow().target_count(ui), dsp_eq::STOPS as i32, "Back, Preset, Reset, 16 bands");
    assert!(!file.exists() && calls().is_empty(), "nothing written or sent before a change");
    assert_eq!(f.get_main_index(), 0, "on Back, as every page starts");
    capture("dsp-eq-flat")?;
    // Preset > Bass, with sending off: saved, not sent; back on the Preset stop
    tap(ui, "Right")?;
    assert_eq!(f.get_main_index(), 1);
    tap(ui, "Enter")?;
    assert_eq!(title(), "Preset");
    let curves = s.get_preset_curves();
    assert_eq!(curves.row_count(), dsp_eq::PRESETS.len() + 1);
    assert_eq!(curves.row_data(dsp_eq::PRESETS.len()).unwrap(), s.get_eq_curve());
    for (i, (id, _, _)) in dsp_eq::PRESETS.iter().enumerate() {
        assert_eq!(curves.row_data(i).unwrap().as_str(), dsp_eq::curve(&dsp_eq::preset_gains(id).unwrap()));
    }
    capture("dsp-eq-presets")?;
    down_enter(ui, 2)?; // Back, Flat, Bass
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(s.get_kind(), ScreenKind::Equalizer);
    assert_eq!(title(), "Equalizer - preview, sending is off");
    assert_eq!(f.get_main_index(), 1, "the focus returns to Preset");
    assert_eq!(preset(), "Bass");
    assert_eq!(gains()[..6], [25, 25, 23, 21, 19, 18]);
    assert_eq!(text(1), "+4.7 dB");
    assert!(saved().contains("preset=bass\nEQ 31,81,25 63,81,25 80,81,23 "));
    std::thread::sleep(Duration::from_millis(400));
    assert!(calls().is_empty(), "the tool is not run while sending is off");
    capture("dsp-eq-bass-preview")?;
    // 63 Hz with the knob: turn to it, push, turn clockwise twice and back once, push
    keys(ui, "Right", 3)?;
    assert_eq!((f.get_main_index(), f.get_editing()), (band_stop(1), false));
    capture("dsp-eq-band-selected")?;
    tap(ui, "Enter")?;
    assert!(f.get_editing(), "a push on a band starts adjusting it");
    keys(ui, "Right", 2)?;
    tap(ui, "Left")?;
    assert_eq!(f.get_main_index(), band_stop(1), "turning adjusts, it does not move");
    assert_eq!(gains()[1], 26);
    assert_eq!(text(1), "+5.3 dB");
    assert_eq!(preset(), "Custom");
    assert!(saved().contains("preset=custom\nEQ 31,81,25 63,81,26 "), "one step more");
    capture("dsp-eq-adjust")?;
    tap(ui, "Enter")?;
    assert!(!f.get_editing(), "a second push ends adjusting");
    // 31 Hz: up to the clamp at +12 dB; Back ends adjusting, not the page
    tap(ui, "Left")?;
    tap(ui, "Enter")?;
    keys(ui, "Up", 15)?;
    assert_eq!(gains()[0], 36, "clamped at +12 dB");
    assert!(saved().contains("EQ 31,81,36 63,81,26 "));
    assert_eq!(text(0), "+12 dB");
    tap(ui, "Escape")?;
    assert_eq!((f.get_editing(), title().starts_with("Equalizer")), (false, true));
    tap(ui, "Enter")?;
    keys(ui, "Down", 27)?;
    tap(ui, "Enter")?;
    assert_eq!(gains()[0], 9, "-6 dB");
    // touch: a band touched is selected; dragged, it takes the value drawn there
    s.invoke_eq_band(5);
    assert_eq!((f.get_main_index(), f.get_editing()), (band_stop(5), false));
    s.invoke_eq_drag(5, dsp_eq::gain_y(30) as f32);
    assert_eq!(gains()[5], 30);
    assert!(saved().contains(" 600,81,30 "));
    let before = std::fs::metadata(&file)?.modified()?;
    s.invoke_eq_drag(5, dsp_eq::gain_y(30) as f32 + 0.001);
    assert_eq!(std::fs::metadata(&file)?.modified()?, before, "the same value is not written again");
    assert_eq!(title(), "Equalizer - preview, sending is off");
    capture("dsp-eq-touch")?;
    // Sending enabled: Reset to flat (by touch) is sent once, gains only
    std::fs::write(dir.join("dsp-eq.enable"), "")?;
    s.invoke_eq_open(dsp_eq::RESET_CHILD as i32);
    assert_eq!(title(), "Reset to flat");
    down_enter(ui, 1)?;
    assert_eq!(f.get_main_index(), 2, "the focus returns to Reset");
    assert!(dsp_eq::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Equalizer - sent");
    assert_eq!(preset(), "Flat");
    assert_eq!(gains(), vec![18; 16]);
    assert!(saved().contains("preset=flat\nEQ 31,81,18 63,81,18 "));
    let sent = calls();
    assert!(sent.starts_with(&format!("--send --only gains --file {}\nEQ 31,81,18 ", file.display())), "{sent}");
    assert_eq!(sent.lines().count(), 2, "exactly one call");
    capture("dsp-eq-sent")?;
    // a refusing tool is shown, the choice stays saved (Preset > Treble by knob)
    std::fs::write(&tool, "#!/bin/sh\nexit 8\n")?;
    tap(ui, "Left")?;
    tap(ui, "Enter")?;
    assert_eq!(title(), "Preset");
    down_enter(ui, 3)?; // Back, Flat, Bass, Treble
    assert!(dsp_eq::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Equalizer - not sent: sending is off");
    assert_eq!(preset(), "Treble");
    capture("dsp-eq-error")?;
    // leave: Back to Audio, then to the root
    tap(ui, "Escape")?;
    assert_eq!(title(), "Audio");
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    keys(ui, "Up", 12)?;
    Ok(())
}

/// `--check`: a fake `/bin/p2000-ssh` answering like the real one (state in
/// files next to it), so that Settings > System > SSH access exists.
fn ssh_access_test_files(output: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = output.join("ssh-access-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let helper = dir.join("p2000-ssh");
    std::fs::write(
        &helper,
        r#"#!/bin/sh
d=$(dirname "$0"); echo "$*" >> "$d/calls"
[ $# = 1 ] || exit 2
en=$(cat "$d/en" 2>/dev/null || echo off); pw=$(cat "$d/pw" 2>/dev/null || echo none)
case $1 in
status) ;;
on) [ "$pw" = none ] && { echo "p2000-ssh: on: refused, no login yet" >&2; exit 3; }; echo on > "$d/en" ;;
off) echo off > "$d/en" ;;
newpass) echo set > "$d/pw"; n=$(cat "$d/n" 2>/dev/null || echo 2); echo $((n + 1)) > "$d/n"; echo "abcd-efgh-ijkm-23$n$n"; exit 0 ;;
*) exit 2 ;;
esac
en=$(cat "$d/en" 2>/dev/null || echo off); pw=$(cat "$d/pw" 2>/dev/null || echo none)
r=no; [ "$en" = on ] && r=yes
[ "$1" = status ] && printf 'enabled=%s\nrunning=%s\nreason=settings\nchoice=%s\nsaved=yes\npassword=%s\nkeys=0\npassword_login=yes\nhostkey=state\nfingerprint=SHA256:fakeFingerprint0123456789abcdefABCDEF01234\naddress=root@192.168.43.1\navailable=yes\n' "$en" "$r" "$en" "$pw"
exit 0
"#,
    )?;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755))?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe { std::env::set_var("OPENP2000_SSH_HELPER", &helper) };
    Ok(())
}

/// Settings > System > SSH access, as on the unit: the status is read when
/// the page opens ("Checking…", then the switch, host key and address, not
/// "Not known yet"); switched on without a password, one is made and shown;
/// Generate makes another; leaving the page forgets it.
fn ssh_access_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let helper = std::env::var_os("OPENP2000_SSH_HELPER").map(PathBuf::from).ok_or("no SSH test files")?;
    let dir = helper.parent().map(Path::to_path_buf).ok_or("no SSH test dir")?;
    let calls = || std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let settle = |c: &Rc<RefCell<Controller>>| {
        assert!(ssh_access::wait_idle(Duration::from_secs(10)));
        c.borrow_mut().redraw_settings(ui);
    };
    // root -> System -> SSH access
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("SSH access").ok_or("no SSH access row (the helper is there)")?)?;
    assert_eq!(title(), "SSH access");
    // the first draw: read in the background
    let first = value_of("SSH access").unwrap_or_default();
    assert!(first == "Checking…" || c.borrow().rows.len() > 1, "{first}");
    settle(c);
    assert_eq!(calls().lines().next(), Some("status"), "the status is read when the page opens");
    let rows = c.borrow().rows.clone();
    assert!(rows.iter().all(|r| r.value != "Not known yet" && r.value != "Checking…"));
    assert_eq!(rows[0].kind, ModelRowKind::Switch);
    assert!(!rows[0].checked && rows[0].enabled, "off by default, can be switched");
    assert_eq!(value_of("Status").as_deref(), Some("Off"));
    assert_eq!(value_of("Host key").as_deref(), Some("SHA256:fakeFingerprint0123456789abcdefABCDEF01234"));
    assert_eq!(value_of("Log in as").as_deref(), Some("root@192.168.43.1"));
    assert_eq!(value_of("Password").as_deref(), Some("None yet"));
    capture("ssh-access")?;
    // on, without a password: one is made first and shown once
    down_enter(ui, 1)?;
    settle(c);
    assert_eq!(calls(), "status\nstatus\nnewpass\non\nstatus\n");
    assert!(c.borrow().rows[0].checked);
    assert_eq!(value_of("Status").as_deref(), Some("On"));
    assert_eq!(value_of("Password").as_deref(), Some("abcd-efgh-ijkm-2322"));
    assert_eq!(ui.global::<Focus>().get_main_index(), 1, "the focus stays on the switch");
    capture("ssh-access-newpass")?;
    // Hide (a button row): pushed with the knob, in place
    let hide = index_of("Password on screen").ok_or("no Hide row")?;
    for _ in 0..hide {
        tap(ui, "Down")?;
    }
    tap(ui, "Enter")?;
    assert_eq!(value_of("Password").as_deref(), Some("••••-••••-••••-••••"));
    assert_eq!(title(), "SSH access", "the page stays");
    // Generate (touch): another password replaces it, shown
    let generate = index_of("New password").ok_or("no Generate row")?;
    ui.global::<SettingsState>().invoke_press(generate as i32);
    settle(c);
    assert_eq!(value_of("Password").as_deref(), Some("abcd-efgh-ijkm-2333"));
    assert_eq!(calls().matches("newpass").count(), 2);
    capture("ssh-access-generate")?;
    // leaving the page forgets the password; coming back only says it is set
    tap(ui, "Escape")?;
    assert_eq!(title(), "System");
    assert_eq!(ssh_access::shown_password(), None, "forgotten when the page is left");
    let again = index_of("SSH access").ok_or("SSH access")?;
    down_enter(ui, 1 + again)?;
    assert_eq!(value_of("Password").as_deref(), Some("Set (shown only right after it is made)"));
    tap(ui, "Escape")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    for _ in 0..12 {
        tap(ui, "Up")?;
    }
    Ok(())
}

/// The first-start setup's files in the output directory: a short in-car
/// table, the saved country, the setup's record, `/run/p2000-ap.info` and a
/// fake `p2000-wifi-country` that logs its calls and answers what
/// `apply.answer` says.
fn setup_test_files(output: &Path) -> std::io::Result<()> {
    let dir = output.join("setup-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("state"))?;
    std::fs::write(
        dir.join("wifi-country.tab"),
        "# CC|name|band|channel|cap_dbm|note|source\n\
         00|Not set (worldwide)|2.4|6|-|No country chosen: 2.4 GHz channel 6, allowed in a car everywhere checked.|test\n\
         AU|Australia|5|36|-|5 GHz channel 36 is allowed in a car.|test\n\
         AT|Austria|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|test\n\
         CA|Canada|2.4|6|-|Aftermarket 5 GHz is not allowed in a car.|test\n\
         DE|Germany|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|test\n\
         JP|Japan|2.4|6|-|5 GHz channel 36 is indoor only.|test\n\
         NZ|New Zealand|5|36|-|5 GHz channel 36 is allowed in a car.|test\n\
         GB|United Kingdom|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|test\n\
         US|United States|5|36|-|5 GHz channel 36 is allowed in a car.|test\n",
    )?;
    std::fs::write(dir.join("ap.info"), "country=00\nband=2.4\nchannel=6\n")?;
    std::fs::write(dir.join("apply.answer"), "applied\n")?;
    let tool = dir.join("p2000-wifi-country");
    std::fs::write(&tool, "#!/bin/sh\necho \"$@\" >> \"$0.calls\"\ncat \"${0%/*}/apply.answer\"\n")?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755))?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_WIFI_COUNTRY_TAB", dir.join("wifi-country.tab"));
        std::env::set_var("OPENP2000_WIFI_COUNTRY_FILE", dir.join("state/wifi-country.conf"));
        std::env::set_var("OPENP2000_SETUP_FILE", dir.join("state/setup.conf"));
        std::env::set_var("OPENP2000_AP_INFO", dir.join("ap.info"));
        std::env::set_var("OPENP2000_WIFI_APPLY", &tool);
    }
    Ok(())
}

/// The first-start setup, from the home page: shown at a start until it is
/// finished, with the knob and with touch; the country step left out when a
/// country is already set; under the reverse view; behind CarPlay when a
/// phone's session takes the screen, and no Wi-Fi switch then; run again
/// from Settings > System > Setup.
fn setup_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    use livi_core_proto::state::Front;
    let tool = std::env::var_os("OPENP2000_WIFI_APPLY").map(PathBuf::from).ok_or("no setup test files")?;
    let dir = tool.parent().map(Path::to_path_buf).ok_or("no setup test dir")?;
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let calls = || read("p2000-wifi-country.calls");
    let marker = dir.join("state/setup.conf");
    let country = dir.join("state/wifi-country.conf");
    let s = || ui.global::<SetupState>();
    let step = || c.borrow().setup.as_ref().map(setup::Flow::step);
    let focused = || {
        let c = c.borrow();
        let f = c.setup.as_ref().expect("the setup is open");
        f.entries[f.focus].name.clone()
    };
    let wifi = || c.borrow().setup.as_ref().map(|f| f.wifi.clone()).unwrap_or_default();
    // The Wi-Fi switch's thread has answered: draw it.
    let settle = || {
        for _ in 0..200 {
            if c.borrow().wifi_apply.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        c.borrow_mut().redraw_settings(ui);
    };
    assert_eq!(ui.get_page(), Page::Home);

    // 1. The first start: shown, the knob through every step.
    assert!(first_setup::available(), "the table is there");
    c.borrow_mut().setup_at_start(ui);
    assert!(s().get_shown());
    assert_eq!(step(), Some(setup::Step::Welcome));
    assert_eq!(c.borrow().setup.as_ref().map(|f| f.steps().len()), Some(4));
    let welcome = capture("setup-welcome")?;
    assert_eq!(welcome["setup"]["step"], "Welcome");
    assert_ne!(welcome["frame_fingerprint"], home["frame_fingerprint"], "the setup covers the page");
    tap(ui, "Right")?;
    assert_eq!(s().get_focus(), 1, "turned to Later");
    assert_ne!(capture("setup-welcome-later")?["frame_fingerprint"], welcome["frame_fingerprint"]);
    tap(ui, "Left")?;
    tap(ui, "Home")?;
    assert_eq!((step(), s().get_focus()), (Some(setup::Step::Welcome), 0), "Home stays on the setup");
    tap(ui, "Escape")?;
    assert_eq!(step(), Some(setup::Step::Welcome), "nothing before the welcome");
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Country));
    assert_eq!(s().get_rows().row_count(), 9, "eight countries and Other");
    assert_eq!(focused(), "Australia", "the list opens on its first row");
    assert_eq!(s().get_letters().iter().map(|l| l.to_string()).collect::<Vec<_>>(), ["A", "C", "G", "J", "N", "U"]);
    capture("setup-country")?;
    tap(ui, "Down")?;
    assert_eq!(focused(), "Canada", "a tilt jumps a letter");
    tap(ui, "Up")?;
    tap(ui, "Up")?;
    assert_eq!(focused(), setup::OTHER, "and wraps round to Other");
    tap(ui, "Up")?;
    tap(ui, "Right")?;
    assert_eq!(focused(), "United States");
    let us = capture("setup-country-us")?;
    assert!(us["setup"]["focus"] == 7);
    tap(ui, "Escape")?;
    assert_eq!(step(), Some(setup::Step::Welcome), "Back: one step back");
    tap(ui, "Enter")?;
    for _ in 0..8 {
        tap(ui, "Left")?;
    }
    assert_eq!(focused(), "Australia");
    tap(ui, "Enter")?;
    assert_eq!(std::fs::read_to_string(&country)?, "country=AU\n", "saved when chosen");
    assert_eq!(step(), Some(setup::Step::Time));
    assert!(!marker.exists(), "not done yet");
    capture("setup-time")?;
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Done));
    assert!(first_setup::done(), "recorded as done on reaching the end");
    settle();
    assert_eq!(calls(), "apply\n", "no session: the Wi-Fi switches now");
    assert_eq!(wifi(), "Wi-Fi now runs on 5 GHz. A phone may need a moment to find it again.");
    let done = capture("setup-done")?;
    assert_eq!(done["setup"]["country"], "AU");
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none() && !s().get_shown());
    assert_eq!(ui.get_page(), Page::Home);
    assert_eq!(capture("setup-closed")?["frame_fingerprint"], home["frame_fingerprint"], "the page as it was");

    // 2. Shown once.
    c.borrow_mut().setup_at_start(ui);
    assert!(c.borrow().setup.is_none(), "finished: not at the next start");

    // 3. A unit updated with a country from the web page: no country step;
    //    Later (touch) leaves it for the next start.
    std::fs::remove_file(&marker)?;
    std::fs::write(&country, "country=DE\n")?;
    c.borrow_mut().setup_at_start(ui);
    assert_eq!(
        c.borrow().setup.as_ref().map(|f| f.steps().to_vec()),
        Some(vec![setup::Step::Welcome, setup::Step::Time, setup::Step::Done])
    );
    s().invoke_button(1);
    assert!(c.borrow().setup.is_none(), "Later");
    assert!(!marker.exists(), "Later records nothing");
    assert_eq!(std::fs::read_to_string(&country)?, "country=DE\n");

    // 4. Touch through every step, and a Wi-Fi switch that has to wait.
    std::fs::remove_file(&country)?;
    std::fs::write(dir.join("apply.answer"), "later a phone is on the Wi-Fi\n")?;
    c.borrow_mut().setup_at_start(ui);
    assert_eq!(c.borrow().setup.as_ref().map(|f| f.steps().len()), Some(4), "no country: asked");
    s().invoke_button(0);
    assert_eq!(step(), Some(setup::Step::Country));
    s().invoke_letter(4);
    assert_eq!(focused(), "New Zealand", "the letter N");
    s().invoke_choose(5);
    assert_eq!(std::fs::read_to_string(&country)?, "country=NZ\n");
    s().invoke_back();
    assert_eq!((step(), focused()), (Some(setup::Step::Country), "New Zealand".to_string()), "back on the choice");
    s().invoke_choose(8);
    assert_eq!(std::fs::read_to_string(&country)?, "country=00\n", "Other / not listed");
    s().invoke_button(0);
    assert_eq!(step(), Some(setup::Step::Done));
    settle();
    assert_eq!(calls(), "apply\napply\n");
    assert_eq!(wifi(), "Wi-Fi changes to 2.4 GHz at the next start: a phone is on the Wi-Fi.");
    capture("setup-done-later")?;
    s().invoke_button(0);
    assert!(c.borrow().setup.is_none());

    // 5. Reverse during the setup: the reverse view covers it and takes no
    //    key or touch for it; reverse off, the setup is back as it was.
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":true})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    let reverse_home = capture("setup-reverse-over-home")?;
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":false})).ok_or("signal")?);
    apply_reverse(ui, &mut rev);
    std::fs::remove_file(&marker)?;
    c.borrow_mut().setup_at_start(ui);
    let before = capture("setup-before-reverse")?;
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":true})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    let over = capture("setup-reverse")?;
    assert_eq!(over["frame_fingerprint"], reverse_home["frame_fingerprint"], "the reverse view, nothing of the setup");
    tap(ui, "Enter")?;
    s().invoke_button(0);
    assert_eq!(step(), Some(setup::Step::Welcome), "no key or touch reaches the setup");
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":false})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    assert_eq!(capture("setup-after-reverse")?["frame_fingerprint"], before["frame_fingerprint"]);

    // 6. A phone connects during the setup: CarPlay takes the screen, the
    //    setup waits where it was; no Wi-Fi switch while the session exists.
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Country));
    tap(ui, "Right")?;
    let mut seen = core_link::Seen::default();
    let mut phone = core_link::Phone::default();
    let session = |front| core_link::Seen { front: Some(front), streaming: true };
    follow_core(ui, c, &mut seen, &mut phone, core_link::Seen { front: Some(Front::Livi), streaming: false });
    follow_core(ui, c, &mut seen, &mut phone, session(Front::Livi));
    assert_eq!(ui.get_page(), Page::Home);
    assert!(phone.pending(), "the session asks for the screen");
    follow_core(ui, c, &mut seen, &mut phone, session(Front::Projection));
    assert_eq!(ui.get_page(), Page::Projection, "CarPlay wins");
    assert!(!s().get_shown() && c.borrow().setup.as_ref().is_some_and(|f| f.hidden));
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Country), "keys are not the setup's");
    follow_core(ui, c, &mut seen, &mut phone, session(Front::Livi));
    assert_eq!(ui.get_page(), Page::Home);
    assert!(s().get_shown(), "back with the UI");
    assert_eq!((step(), focused()), (Some(setup::Step::Country), "Austria".to_string()), "where it was");
    tap(ui, "Enter")?;
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Done));
    assert_eq!(calls(), "apply\napply\n", "a session: no switch");
    assert_eq!(wifi(), "Wi-Fi changes to 2.4 GHz at the next start: CarPlay is running.");
    capture("setup-done-session")?;
    tap(ui, "Enter")?;
    follow_core(ui, c, &mut seen, &mut phone, core_link::Seen::default());
    assert_eq!(ui.get_phone(), PhoneState::None);

    // 7. Settings > System > Setup: the country, and Run again (the
    //    country step always, on the saved country); Later goes back there.
    assert!(first_setup::done());
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    down_enter(ui, 1 + index_of("System").ok_or("System")?)?;
    down_enter(ui, 1 + index_of("Setup").ok_or("no Setup row (the table is there)")?)?;
    assert_eq!(ui.global::<SettingsState>().get_title(), "Setup");
    let value_of = |label: &str| c.borrow().rows.iter().find(|r| r.label == label).map(|r| r.value.clone());
    assert_eq!(value_of("Wi-Fi country").as_deref(), Some("Austria: Wi-Fi 2.4 GHz"));
    assert_eq!(value_of("Wi-Fi now").as_deref(), Some("2.4 GHz channel 6"));
    capture("setup-settings")?;
    down_enter(ui, 1 + index_of("First-start setup").ok_or("no Run again")?)?;
    assert!(s().get_shown());
    assert!(c.borrow().setup.as_ref().is_some_and(|f| f.kind() == setup::Kind::Again && f.steps().len() == 4));
    tap(ui, "Enter")?;
    assert_eq!(focused(), "Austria", "the saved country has the focus");
    tap(ui, "Escape")?;
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none());
    assert_eq!((ui.get_page(), ui.global::<SettingsState>().get_title().to_string()), (Page::Settings, "Setup".into()));
    tap(ui, "Home")?;

    // 8. A modified MCU speaks on this finished unit: only the vehicle's steps,
    //    and nothing is asked of it before the driver has accepted.
    use telemetry_setting::Mcu;
    telemetry_setting::choose(telemetry_setting::ENGINE, "none");
    telemetry_setting::choose(telemetry_setting::BLOWER, "off");
    telemetry_setting::choose(telemetry_setting::BOOST, "6");
    let speak_as = |mcu, build: &str| {
        c.borrow_mut().mcu_heard(ui, mcu, build);
        c.borrow_mut().setup_vehicle(ui);
    };
    let speak = |mcu| speak_as(mcu, if mcu == Mcu::Silent { "" } else { "bmw-cic 2.1.5" });
    c.borrow_mut().setup_later = false;
    speak(Mcu::Silent);
    assert!(c.borrow().setup.is_none(), "the maker's own: nothing to ask");
    speak(Mcu::Ready);
    assert_eq!(step(), Some(setup::Step::Notice));
    assert!(s().get_shown() && !s().get_can_back());
    assert!(!telemetry_setting::mcu_ready(), "not used yet");
    capture("setup-mcu")?;
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none() && !first_setup::mcu_accepted("bmw-cic 2.1.5"), "Not now");
    speak(Mcu::Ready);
    assert!(c.borrow().setup.is_none(), "not again in this start");
    assert!(!telemetry_setting::mcu_ready());
    c.borrow_mut().setup_later = false;
    speak(Mcu::Ready);
    tap(ui, "Enter")?;
    assert!(first_setup::mcu_accepted("bmw-cic 2.1.5") && first_setup::done(), "recorded, and the rest kept");
    assert!(telemetry_setting::mcu_ready(), "used from now on");
    if livi_core_proto::car::current().gauges() {
        assert_eq!((step(), s().get_rows().row_count()), (Some(setup::Step::Engines), 5));
        capture("setup-engines")?;
        tap(ui, "Right")?;
        tap(ui, "Right")?;
        tap(ui, "Enter")?;
        assert_eq!((step(), s().get_rows().row_count()), (Some(setup::Step::Engine), 6));
        for _ in 0..3 {
            tap(ui, "Right")?;
        }
        capture("setup-engine")?;
        tap(ui, "Enter")?;
        assert_eq!(telemetry_setting::engine().map(|e| e.key), Some("s65"), "saved when chosen");
        assert_eq!(step(), Some(setup::Step::Supercharger));
        tap(ui, "Right")?;
        capture("setup-supercharger")?;
        tap(ui, "Enter")?;
        assert_eq!(step(), Some(setup::Step::Boost));
        capture("setup-boost")?;
        assert!(!first_setup::record().engine, "not through yet");
        tap(ui, "Enter")?;
        assert_eq!(telemetry_setting::blower_keys(), ("flat", "6"));
        assert!(first_setup::record().engine);
    }
    assert_eq!(step(), Some(setup::Step::Done));
    capture("setup-vehicle-done")?;
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none());
    speak(Mcu::Ready);
    assert!(c.borrow().setup.is_none(), "asked once");
    // Another build of the MCU: the notice again and only that; the engine stays.
    let engine = telemetry_setting::engine().map(|e| e.key);
    speak_as(Mcu::Ready, "bmw-cic 2.1.6");
    assert_eq!(step(), Some(setup::Step::Notice));
    assert!(!telemetry_setting::mcu_ready(), "not used before it is accepted");
    tap(ui, "Enter")?;
    assert_eq!(step(), Some(setup::Step::Done));
    tap(ui, "Enter")?;
    assert!(c.borrow().setup.is_none() && first_setup::mcu_accepted("bmw-cic 2.1.6"));
    assert!(telemetry_setting::mcu_ready());
    assert_eq!(telemetry_setting::engine().map(|e| e.key), engine);
    // The maker's in between changes nothing.
    speak(Mcu::Silent);
    speak_as(Mcu::Ready, "bmw-cic 2.1.6");
    assert!(c.borrow().setup.is_none(), "accepted for this one");

    // 9. A first start on which it speaks while the setup is open, and the
    //    engine set in Settings before: the notice is one of the steps.
    std::fs::remove_file(&marker)?;
    speak(Mcu::Silent);
    c.borrow_mut().setup_at_start(ui);
    let count = || c.borrow().setup.as_ref().map(|f| f.steps().len());
    let before = count();
    speak(Mcu::TooOld);
    assert_eq!(count(), before.map(|n| n + 1), "the notice, and no engine: this MCU cannot be read");
    s().invoke_button(1);
    assert!(c.borrow().setup.is_none() && first_setup::record() == first_setup::Record::default());
    speak(Mcu::Silent);
    Ok(())
}

fn check(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    c: &Rc<RefCell<Controller>>,
    out: &Path,
    width: u32,
    height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut checks = Vec::new();
    let mut capture = |name: &str| -> Result<Value, Box<dyn std::error::Error>> {
        let result = snapshot(ui, window, &c.borrow(), out, width, height, Some(name))?;
        checks.push(json!({"scenario":name,"state":result}));
        Ok(result)
    };
    let zone = || ui.global::<Focus>().get_zone();
    let index = || ui.global::<Focus>().get_main_index();
    c.borrow_mut().from_back = true;
    c.borrow_mut().home(ui);
    let first = capture("home")?;
    assert_eq!(ui.get_page(), Page::Home);
    let compact = ui.global::<Ui>().get_compact();
    let tiles: Vec<HomeTile> = ui.get_home_tiles().iter().collect();
    assert_eq!(tiles, [HomeTile::Phone, HomeTile::Media, HomeTile::Settings], "one bar");
    let last_tile = tiles.len() as i32 - 1;
    assert_eq!(index(), 0, "the first tile has the focus");
    assert_eq!(zone(), FocusZone::Main);
    dispatch(ui, "Right", true)?;
    assert_eq!(index(), 1, "Slint KeyPressed must move native focus");
    dispatch(ui, "Right", false)?;
    assert_eq!(index(), 1, "release must not activate navigation");
    let media_focus = capture("home-media")?;
    assert_ne!(media_focus["frame_fingerprint"], first["frame_fingerprint"]);
    tap(ui, "Right")?;
    assert_eq!(index(), 2);
    for _ in 2..=last_tile {
        tap(ui, "Right")?;
    }
    assert_eq!(index(), last_tile, "no second page: the focus stops at Settings");
    capture("home-settings")?;
    assert_eq!(ui.get_page(), Page::Home);
    for _ in 0..=last_tile + 1 {
        tap(ui, "Left")?;
    }
    assert_eq!(index(), 0);
    tap(ui, "Down")?;
    assert_eq!(index(), 1);
    tap(ui, "Up")?;
    assert_eq!(index(), 0);
    // Back on Home does nothing (no side menu).
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), zone(), index()), (Page::Home, FocusZone::Main, 0));
    assert_eq!(capture("home-back")?["frame_fingerprint"], first["frame_fingerprint"]);
    turn_to(ui, HomeTile::Settings)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Settings);
    capture("settings")?;
    profile_checks(ui, c, &mut capture)?;
    toggle_checks(ui, c, &mut capture)?;
    car_setting_checks(ui, c, &mut capture)?;
    // (with one that says what the car does Home has a Vehicle entry: `drives_checks`)
    telemetry_setting::set_mcu(telemetry_setting::Mcu::Silent);
    c.borrow_mut().telemetry_fitted(ui);
    dsp_eq_checks(ui, c, &mut capture)?;
    if Profile::detect().p2000 {
        about_checks(ui, c, &mut capture)?;
    }
    web_setting_checks(ui, c, &mut capture)?;
    ssh_access_checks(ui, c, &mut capture)?;
    tap(ui, "Down")?; // Back is focus stop 0; the first row
    tap(ui, "Enter")?;
    assert!(
        !c.borrow().route.is_empty(),
        "native settings model opens selected route"
    );
    capture("settings-nested")?;
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    settings_back_checks(ui, c, &mut capture, &first)?;
    tap(ui, "Home")?;
    assert_eq!((ui.get_page(), index()), (Page::Home, 0));
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Projection, "the first tile");
    assert_eq!(ui.get_phone(), PhoneState::None);
    capture("projection-disconnected")?;
    // No phone: the back chevron is the one knob stop, and a push on it goes Home.
    assert_eq!((index(), c.borrow().target_count(ui)), (0, 1), "CarPlay's page: Back only");
    tap(ui, "Right")?;
    assert_eq!(index(), 0);
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), index()), (Page::Home, 0), "the chevron leads Home");
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Projection);
    ui.invoke_projection_back();
    assert_eq!(ui.get_page(), Page::Home, "touching the chevron as well");
    tap(ui, "Enter")?;
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), index()), (Page::Home, 0));
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Media, "the Media tile");
    capture("media-disconnected")?;
    media_checks(ui, c, &mut capture)?;
    tap(ui, "Home")?;
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Media);
    tap(ui, "Home")?;
    dispatch(ui, "Enter", true)?;
    let activations = c.borrow().activations;
    dispatch(ui, "Enter", true)?;
    assert_eq!(
        c.borrow().activations,
        activations,
        "held select cannot repeatedly launch a destination"
    );
    dispatch(ui, "Enter", false)?;
    for _ in 0..10 {
        tap(ui, "Home")?;
        turn_to(ui, HomeTile::Media)?;
        tap(ui, "Enter")?;
        tap(ui, "Escape")?;
    }
    tap(ui, "Home")?;
    let last = capture("home-final")?;
    assert_eq!(
        first["frame_fingerprint"], last["frame_fingerprint"],
        "repeated enter/back leaves no stale image"
    );
    assert_eq!(
        c.borrow().held.len(),
        0,
        "all key press/release pairs balanced"
    );
    // Touch: a tile opens its page by what it is, and the emblem's way
    // back (page-chosen Home) leaves the focus on the first tile.
    ui.invoke_home_open(HomeTile::Settings);
    assert_eq!(ui.get_page(), Page::Settings);
    ui.invoke_page_chosen(Page::Home);
    assert_eq!((ui.get_page(), index()), (Page::Home, 0));
    assert_eq!(capture("home-touch-back")?["frame_fingerprint"], first["frame_fingerprint"]);
    if !car::current().touch() {
        no_touch_checks(ui, c);
    }
    phone_name_checks(ui, c, &mut capture)?;
    drives_checks(ui, c, &mut capture)?;
    if compact {
        compact_checks(ui, c, &mut capture)?;
    }
    if car::current().touch() {
        calibration_checks(ui, c, &mut capture)?;
        phone_touch_checks(ui, c)?;
    }
    artwork_checks(ui, c, &mut capture)?;
    pairing_checks(ui, c, &mut capture)?;
    phones_checks(ui, c, &mut capture)?;
    media_checks::run(ui, c, &mut capture)?;
    tap(ui, "Home")?;
    no_sensor_checks(ui, &mut capture, &last)?;
    let with_sensors = reverse::Config { sensors: true, ..reverse::Config::default() };
    setup_reverse(ui, &with_sensors);
    reverse_checks(ui, with_sensors, &mut capture, &last)?;
    if !compact {
        camera_view_checks(ui, with_sensors, &mut capture)?;
    }
    setup_reverse(ui, &reverse::Config::default());
    reverse_auto_checks(ui, c, &mut capture, &last)?;
    tap(ui, "Home")?;
    setup_checks(ui, c, &mut capture, &last)?;
    let report = json!({"result":"pass","width":width,"height":height,"input":"real Slint WindowEvent KeyPressed/KeyReleased through FocusScope and native keys::decide","checks":checks,"pressed_events":c.borrow().pressed,"released_events":c.borrow().released,"hardware_decode_qualified":false});
    atomic(
        &out.join("dpad-checks.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!(
        "{}",
        json!({"ok":true,"check":"pass","report":out.join("dpad-checks.json")})
    );
    Ok(())
}

/// A phone asks to pair (core's `interaction`, `pairing`): the prompt covers
/// the page with the phone's name and code, the knob moves between Decline
/// and Pair and chooses, Back declines, and the page it covered comes back.
/// An answered request is not shown again while core still has it; a request
/// core closes by itself (the agent's wait ran out) closes the prompt.
fn pairing_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let feed = |state: Value| {
        c.borrow_mut().follow(ui, Some(&state));
        settle(ui);
    };
    let asking = |id: u32| {
        json!({"devices": [], "interaction": {"kind": "pairing", "id": id, "name": "iPhone", "mac": "AA:BB:CC:DD:EE:FF", "passkey": 123456}})
    };
    let closed = || json!({"devices": [], "interaction": null});
    let index = || ui.global::<Focus>().get_main_index();
    tap(ui, "Home")?;
    feed(asking(1));
    assert_eq!(ui.get_page(), Page::Interaction, "the request covers the page");
    let s = ui.global::<InteractionState>();
    assert!(s.get_message().contains("iPhone"), "{}", s.get_message());
    assert_eq!(s.get_code().chars().filter(char::is_ascii_digit).collect::<String>(), "123456");
    assert_eq!(s.get_choices().row_count(), 2);
    assert_eq!(index(), 0, "Decline has the focus first");
    capture("pairing-request")?;
    tap(ui, "Right")?;
    assert_eq!(index(), 1, "turning moves to Pair");
    capture("pairing-request-pair")?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home, "back to the page it covered");
    assert_eq!(c.borrow().pairing_answered, Some(1));
    assert!(c.borrow().pairing.is_none());
    feed(asking(1));
    assert_eq!(ui.get_page(), Page::Home, "an answered request is not shown again");
    feed(closed());
    // Back declines.
    feed(asking(2));
    assert_eq!(ui.get_page(), Page::Interaction);
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), c.borrow().pairing_answered), (Page::Home, Some(2)));
    feed(closed());
    // Core closes the request by itself: the prompt goes, the page comes back.
    feed(asking(3));
    assert_eq!(ui.get_page(), Page::Interaction);
    feed(closed());
    assert_eq!(ui.get_page(), Page::Home);
    assert!(c.borrow().pairing.is_none());
    // From Settings: back to the same settings page.
    ui.invoke_home_open(HomeTile::Settings);
    let title = ui.global::<SettingsState>().get_title().to_string();
    feed(asking(4));
    assert_eq!(ui.get_page(), Page::Interaction);
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), ui.global::<SettingsState>().get_title().to_string()), (Page::Settings, title));
    feed(json!({"devices": []}));
    tap(ui, "Home")?;
    assert_eq!(c.borrow().held.len(), 0, "all key press/release pairs balanced");
    Ok(())
}

/// Two invented phones as core lists them: the first in a CarPlay session.
fn two_phones() -> Value {
    json!({"devices": [
        {"id": "aa:00:00:00:00:01", "name": "Test Phone One", "protocol": "carplay", "lastTransport": "wifi",
         "status": "active", "session": 1, "batteryLevel": 64.0},
        {"id": "aa:00:00:00:00:02", "name": "Test Phone Two", "protocol": "carplay", "status": "offline"}
    ]})
}

/// Settings > Phones (`openp2000/phones.rs`): the list with "Forget" on
/// each phone, "Forget …?" straight from a phone's row (Cancel first; Back
/// and Cancel forget nothing), Forget one and Forget all (the actions core
/// gets), the empty page; by knob and by touch; a pairing request over an
/// open "Forget …?" (`phones-*.png`).
fn phones_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let feed = |state: Value| {
        let changed = c.borrow_mut().follow(ui, Some(&state));
        c.borrow_mut().redraw_for_state(ui, changed);
        settle(ui);
    };
    let index = || ui.global::<Focus>().get_main_index();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let labels = || c.borrow().rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
    let sent = || c.borrow().phone_actions.clone();
    let one = |n: u8| Action::ForgetDevice { id: format!("aa:00:00:00:00:0{n}") };
    tap(ui, "Home")?;
    ui.invoke_home_open(HomeTile::Settings);
    let list_title = if Profile::detect().p2000 { "Connections" } else { "Devices" };
    let at = c.borrow().rows.iter().position(|r| r.label == list_title).ok_or("no Phones row")?;
    down_enter(ui, 1 + at)?;
    assert_eq!(title(), list_title);
    feed(two_phones());
    assert_eq!(labels(), ["Test Phone One · Connected", "Test Phone Two", "CarPlay on Test Phone One", phones::FORGET_ALL]);
    assert!(c.borrow().rows[0].label.ends_with(phones::CONNECTED), "the connected phone is marked");
    assert!(c.borrow().rows[..2].iter().all(|r| r.button == phones::FORGET), "Forget on each phone");
    let drawn = ui.global::<SettingsState>().get_rows();
    assert!((0..4).all(|i| drawn.row_data(i).unwrap().kind == RowKind::Button), "drawn as buttons");
    capture("phones-list")?;
    if ui.global::<Ui>().get_compact() {
        // The small panel: the bin on the second phone, and the last row, a
        // button from edge to edge; touched where they are drawn.
        let bin = ui.global::<Ui>().get_width() - 38.0;
        for (x, y, message) in [(bin, 98.0, "Forget Test Phone Two?"), (30.0, 178.0, "Forget all 2 phones?")] {
            touch_at(ui, x, y);
            assert_eq!(ui.get_page(), Page::Interaction, "{message}");
            assert_eq!(ui.global::<InteractionState>().get_message().as_str(), message);
            tap(ui, "Escape")?;
            assert_eq!(ui.get_page(), Page::Settings);
        }
        ui.global::<Focus>().set_main_index(4);
        settle(ui);
        capture("compact-phones-forget-all")?;
        ui.global::<Focus>().set_main_index(2);
        settle(ui);
        capture("compact-phones-focus")?;
        ui.global::<Focus>().set_main_index(0);
    }
    // The knob: a phone's row asks at once, Cancel has the focus; Cancel and Back forget nothing.
    down_enter(ui, 2)?;
    assert_eq!(ui.get_page(), Page::Interaction);
    let s = ui.global::<InteractionState>();
    assert_eq!(s.get_message().as_str(), "Forget Test Phone Two?");
    assert_eq!((index(), s.get_choices().row_data(0).map(|c| c.label.to_string())), (0, Some("Cancel".into())));
    capture("phones-forget")?;
    tap(ui, "Enter")?;
    assert_eq!((ui.get_page(), title().as_str(), index()), (Page::Settings, list_title, 2), "Cancel: where it was");
    tap(ui, "Enter")?;
    tap(ui, "Right")?;
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), index()), (Page::Settings, 2), "Back cancels");
    assert!(sent().is_empty(), "nothing forgotten yet");
    tap(ui, "Enter")?;
    tap(ui, "Right")?;
    capture("phones-forget-focus")?;
    tap(ui, "Enter")?;
    assert_eq!(sent(), [one(2)]);
    assert_eq!((ui.get_page(), title().as_str(), index()), (Page::Settings, list_title, 0), "back on the list");
    // Core's next state: the phone is gone.
    feed(json!({"devices": [two_phones()["devices"][0].clone()]}));
    assert_eq!(labels(), ["Test Phone One · Connected", "CarPlay on Test Phone One", phones::FORGET_ALL]);
    // The phone in a session: the "Forget …?" says CarPlay ends.
    down_enter(ui, 1)?;
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget Test Phone One?");
    assert_eq!(ui.global::<InteractionState>().get_hint().as_str(), "CarPlay ends now.");
    capture("phones-forget-connected")?;
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), index()), (Page::Settings, 1));
    // Forget all, the last row.
    down_enter(ui, 2)?;
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget the one phone?");
    tap(ui, "Right")?;
    tap(ui, "Enter")?;
    assert_eq!(sent(), [one(2), Action::ForgetAllDevices]);
    feed(json!({"devices": []}));
    assert_eq!(labels(), [phones::EMPTY]);
    capture("phones-empty")?;
    // Touch: a phone's row asks, Cancel; again, Forget; Forget all; CarPlay shows it.
    feed(two_phones());
    let s = ui.global::<SettingsState>();
    s.invoke_press(1);
    assert_eq!(ui.get_page(), Page::Interaction);
    assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget Test Phone Two?");
    ui.global::<InteractionState>().invoke_choose(0);
    assert_eq!((ui.get_page(), title().as_str()), (Page::Settings, list_title));
    s.invoke_press(1);
    ui.global::<InteractionState>().invoke_choose(1);
    assert_eq!(sent().last(), Some(&one(2)));
    s.invoke_press(3);
    ui.global::<InteractionState>().invoke_choose(1);
    assert_eq!(sent().last(), Some(&Action::ForgetAllDevices));
    // A pairing request over an open "Forget …?": the request is shown, nothing
    // is forgotten, and once it is answered the Phones page is back.
    let before = sent().len();
    s.invoke_press(3);
    assert_eq!(ui.get_page(), Page::Interaction);
    feed(json!({"devices": two_phones()["devices"], "interaction": {"kind": "pairing", "id": 40, "name": "Test Phone Three", "mac": "AA:00:00:00:00:03", "passkey": 123456}}));
    assert!(c.borrow().forget.is_none() && c.borrow().pairing.is_some());
    tap(ui, "Escape")?;
    assert_eq!((ui.get_page(), title().as_str()), (Page::Settings, list_title));
    assert_eq!(sent().len(), before);
    feed(json!({"devices": []}));
    // Touching the Phones row on the Settings page opens it too.
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    let node = c.borrow().rows[at].node;
    s.invoke_open(node as i32);
    assert_eq!(title(), list_title);
    tap(ui, "Home")?;
    assert_eq!(c.borrow().held.len(), 0, "all key press/release pairs balanced");
    Ok(())
}

/// Album artwork: core's `nowPlaying.artwork` reaches the home Media tile and
/// the Media page, goes with its album and is gone when core stops sending it.
fn artwork_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let now = |art: Option<&str>, album: &str| {
        json!({"nowPlaying": {"title": "Song", "artist": "Band", "album": album, "playing": true, "artwork": art}, "devices": []})
    };
    let cover = artwork::sample_png(600, 600);
    let other = artwork::sample_png(500, 480);
    let feed = |state: Value| c.borrow_mut().follow(ui, Some(&state));
    let fingerprint = |v: Value| v["frame_fingerprint"].clone();
    let show = |page_media: bool| {
        if page_media {
            ui.invoke_home_open(HomeTile::Media);
        } else {
            ui.invoke_page_chosen(Page::Home);
            ui.global::<Focus>().set_main_index(1);
        }
        settle(ui);
    };
    // What a cover costs on this machine: decode and scale of a 600 px JPEG.
    let jpeg = artwork::sample(600, 600, image::ImageFormat::Jpeg);
    let started = std::time::Instant::now();
    let decoded = artwork::decode_scaled(&jpeg).ok_or("the sample JPEG decodes")?;
    eprintln!("[ui] artwork: 600x600 JPEG ({} bytes of text) decoded and scaled to {:?} in {} ms", jpeg.len(), decoded.size(), started.elapsed().as_millis());
    tap(ui, "Home")?;
    tap(ui, "Right")?;
    // The track without artwork: the placeholder on both.
    feed(now(None, "Album"));
    assert!(!ui.get_has_artwork());
    assert_eq!(ui.get_album().as_str(), "Album");
    let home_plain = fingerprint(capture("artwork-home-none")?);
    show(true);
    assert_eq!(ui.get_page(), Page::Media);
    let media_plain = fingerprint(capture("artwork-media-none")?);
    show(false);
    // The cover arrives.
    feed(now(Some(&cover), "Album"));
    assert!(ui.get_has_artwork());
    let (w, h) = {
        let size = ui.get_artwork().size();
        (size.width, size.height)
    };
    assert_eq!((w, h), (artwork::MAX_PX, artwork::MAX_PX), "the 600 px cover is scaled down");
    let home_art = fingerprint(capture("artwork-home")?);
    // Only a wide screen's Home has room for what plays.
    let on_home = ui.global::<Ui>().get_wide();
    assert_eq!(home_art != home_plain, on_home, "Home shows the cover");
    show(true);
    let media_art = fingerprint(capture("artwork-media")?);
    assert_ne!(media_art, media_plain, "the Media page shows the cover");
    show(false);
    // The same cover again, a patch later: nothing is decoded or changed.
    feed(now(Some(&cover), "Album"));
    assert!(ui.get_has_artwork());
    // Another album, old cover still published: back to the placeholder.
    feed(now(Some(&cover), "Next album"));
    assert!(!ui.get_has_artwork(), "a new album does not keep the old cover");
    assert_eq!(fingerprint(capture("artwork-home-stale")?), home_plain);
    // Its own cover arrives: shown, and a different picture.
    feed(now(Some(&other), "Next album"));
    assert!(ui.get_has_artwork());
    assert_eq!(fingerprint(capture("artwork-home-other")?) != home_art, on_home);
    // Not an image: the placeholder.
    feed(now(Some("AAAA"), "Next album"));
    assert!(!ui.get_has_artwork());
    show(true);
    let media_next = fingerprint(capture("artwork-media-undecodable")?);
    show(false);
    // The cover is withdrawn: the placeholder again, as before the first one.
    feed(now(Some(&cover), "Next album"));
    assert!(ui.get_has_artwork());
    feed(now(None, "Next album"));
    assert!(!ui.get_has_artwork());
    assert_eq!(fingerprint(capture("artwork-home-gone")?), home_plain);
    show(true);
    assert_eq!(fingerprint(capture("artwork-media-gone")?), media_next, "the placeholder as without any cover");
    show(false);
    tap(ui, "Home")?;
    // No core: the stand-alone track again.
    c.borrow_mut().follow(ui, None);
    assert!(!ui.get_has_artwork());
    Ok(())
}

fn accent(value: &str) -> Option<slint::Color> {
    let hex = match value {
        "amber" => "ff922f",
        "ice" => "69d7ff",
        "red" => "ff5145",
        "white" => "eeeeee",
        other => other.strip_prefix('#').unwrap_or(other),
    };
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    Some(slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

#[test]
fn accent_presets_and_invalid_inputs() {
    assert_eq!(accent("ice"), accent("#69D7ff"));
    assert_eq!(accent("amber"), Some(slint::Color::from_rgb_u8(255, 146, 47)));
    for bad in ["", "fff", "notrgb", "00000000", "+aa123"] {
        assert_eq!(accent(bad), None);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut width = 1280;
    let mut height = 480;
    let mut output = PathBuf::from("/tmp/openp2000-ui");
    let mut interactive = false;
    let mut checking = false;
    let mut partial = false;
    let mut framebuffer = None;
    let mut bake = None;
    let mut with_core = false;
    let mut raw_framebuffer = None;
    let mut core_wait = core_link::CORE_WAIT;
    let mut keep_black = false;
    let mut full_repaint = false;
    let mut headlight_night = true;
    let mut reverse_cfg = reverse::Config::default();
    let mut reverse_camera: Option<PathBuf> = None;
    let mut touch_matrix = None;
    let mut exit_with_input = false;
    trace::init(
        std::env::var_os("OPENP2000_STARTUP_TRACE").is_some()
            || std::env::args().any(|a| a == "--startup-trace"),
    );
    frame_log::init(std::env::var_os("OPENP2000_FRAME_LOG").is_some());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--width" => width = args.next().ok_or("--width needs value")?.parse()?,
            "--height" => height = args.next().ok_or("--height needs value")?.parse()?,
            "--output" => output = args.next().ok_or("--output needs directory")?.into(),
            "--framebuffer" => {
                framebuffer = Some(PathBuf::from(
                    args.next().ok_or("--framebuffer needs device path")?,
                ))
            }
            "--interactive" => interactive = true,
            // The real display's interactive repaint path (persistent buffer,
            // changed regions only, no frame dumps) without a device, so that
            // render cost can be measured off the unit.
            "--partial-repaint" => partial = true,
            "--check" => checking = true,
            // Be a client of the running livi-core (its socket comes from
            // LIVI_CORE_SOCKET or XDG_RUNTIME_DIR): follow which side has the
            // screen, ask for the projection or the UI, and pass the phone
            // its keys. stdin carries the MCU listener's key lines.
            "--core" => with_core = true,
            // `--core` start-up: how long the display is left untouched while
            // core has not yet said which side is in front (0: do not wait).
            "--core-wait" => {
                let ms = args.next().ok_or("--core-wait needs milliseconds")?;
                core_wait = Duration::from_millis(ms.parse()?)
            }
            // `--core`: the listener's headlight signal is passed to core as
            // nightMode (lights on = night) unless this is given.
            "--no-headlight-night" => headlight_night = false,
            // Reverse view (`openp2000/reverse.rs`); the defaults are the
            // unproven assumptions, each flipped by one of these.
            // The MCU steering side that means left (default 0).
            "--steering-left-side" => {
                reverse_cfg.left_side = match args.next().as_deref() {
                    Some("0") => 0,
                    Some("1") => 1,
                    _ => return Err("--steering-left-side needs 0 or 1".into()),
                }
            }
            // Draw the car's parking sensors also where the car's profile has none
            // (PCM 3.0: its MCU reads none and its radar lines are ignored).
            "--parking-sensors" => reverse_cfg.sensors = true,
            // The car's profile (`livi_core_proto::car`) in place of the unit's.
            "--car" => {
                let name = args.next().ok_or("--car needs a name")?;
                car::choose(Car::parse(&name).ok_or("--car needs cic or pcm30")?);
            }
            // The first four radar bytes are the front zones (the default,
            // seen on the unit); --radar-rear-first for the other way.
            "--radar-front-first" => reverse_cfg.radar.front_first = true,
            "--radar-rear-first" => reverse_cfg.radar.front_first = false,
            // The zone position of each byte of a group (0 outer-left,
            // 1 inner-left, 2 inner-right, 3 outer-right; default 0,1,3,2).
            "--radar-order" => {
                let text = args.next().ok_or("--radar-order needs four positions")?;
                reverse_cfg.radar.order = reverse::parse_order(&text)
                    .ok_or("--radar-order needs four distinct positions 0..3, e.g. 0,1,3,2")?;
            }
            // A larger radar value is closer (default smaller).
            "--radar-larger-closer" => reverse_cfg.radar.smaller_is_closer = false,
            // The far end of the radar scale (default 6: 2 red, 6+ green).
            "--radar-max" => {
                let max: u8 = args.next().ok_or("--radar-max needs a value")?.parse()?;
                reverse_cfg.radar.max = max.max(1);
            }
            // Centimetres per radar step for the obstacles drawn on the
            // ground (default 25).
            "--radar-step-cm" => {
                let cm: u8 = args.next().ok_or("--radar-step-cm needs a value")?.parse()?;
                reverse_cfg.radar.step_cm = cm.max(1);
            }
            // Touch: raw fractions to screen fractions (`openp2000/touch.rs`;
            // default: as they are) as long as no calibration is saved.
            "--touch-matrix" => {
                let text = args.next().ok_or("--touch-matrix needs a,b,c,d,e,f")?;
                touch_matrix = Some(
                    touch_panel::parse_matrix(&text)
                        .ok_or("--touch-matrix needs six numbers, e.g. 1,0,0,0,1,0")?,
                );
            }
            // Leave the camera area transparent (a camera on the video layer
            // under the UI); default opaque black.
            "--reverse-see-through" => reverse_cfg.see_through = true,
            // `--core`: the camera driver's "showing" file; while reversing
            // the camera area is see-through only while it reads 1.
            "--reverse-camera" => {
                reverse_camera = Some(PathBuf::from(
                    args.next().ok_or("--reverse-camera needs a file")?,
                ))
            }
            // `--core`: write near-black pixels as they are; by default they
            // are kept off the UI layer's black colour key (`KEY_FLOOR`).
            "--keep-black" => keep_black = true,
            // `--core`: end when stdin closes, for a program that starts this
            // one (the desktop window). The unit's UI runs on without keys.
            "--exit-with-input" => exit_with_input = true,
            // Tests: draw every frame as a whole, as the reference for what
            // the partial repaint of the same input must leave on the display.
            "--full-repaint" => full_repaint = true,
            // Tests: a plain file standing for a 32-bit BGRA framebuffer of
            // the window's size, written exactly as the device would be.
            "--raw-framebuffer" => {
                raw_framebuffer = Some(PathBuf::from(
                    args.next().ok_or("--raw-framebuffer needs a file")?,
                ))
            }
            // Build-time tool: write the home artwork as ready pixels and exit.
            "--bake-art" => {
                bake = Some(PathBuf::from(args.next().ok_or("--bake-art needs a directory")?))
            }
            // Print monotonic start-up phase timestamps to stderr
            // (also enabled by the environment variable OPENP2000_STARTUP_TRACE).
            "--startup-trace" => {}
            "--help" => {
                println!(
                    "openp2000_simulator --width 1280 --height 480 --output DIR [--check] [--interactive [--partial-repaint]] [--core [--core-wait MS] [--keep-black] [--no-headlight-night] [--exit-with-input]] [--steering-left-side 0|1] [--radar-front-first|--radar-rear-first] [--radar-order A,B,C,D] [--radar-larger-closer] [--radar-max N] [--radar-step-cm N] [--car cic|pcm30] [--parking-sensors] [--reverse-see-through] [--reverse-camera FILE] [--touch-matrix A,B,C,D,E,F] [--framebuffer /dev/fb0 | --raw-framebuffer FILE] [--startup-trace] | --bake-art DIR\nstdin JSON: {{\"key\":\"Right\",\"pressed\":true}}, {{\"snapshot\":\"home\"}}, {{\"advance_ms\":160}}, {{\"action\":\"home\"}}, {{\"action\":\"quit\"}}, {{\"signal\":\"reverse\",\"on\":true}}, {{\"signal\":\"steering\",\"side\":0,\"step\":10}}, {{\"signal\":\"radar\",\"d\":[0,0,0,0,6,6,0,0]}}, {{\"signal\":\"touch\",\"pressed\":true,\"x\":32512,\"y\":32512}}, {{\"signal\":\"touch\",\"pressed\":false}}"
                );
                return Ok(());
            }
            _ => return Err(format!("unknown argument {arg}").into()),
        }
    }
    if width < 320 || height < 200 || width > 1920 || height > 1200 {
        return Err("dimensions outside supported320x200 through1920x1200".into());
    }
    reverse_cfg.sensors |= car::current().parking_sensors();
    trace::mark("args parsed");
    prefetch_baked_art();
    std::fs::create_dir_all(&output)?;
    // Connect to core before the UI is built, so that its state is usually
    // there when the first frame is; until then nothing is written (`Hold`).
    let link = if with_core {
        let (tx, rx) = std::sync::mpsc::channel();
        core_link::connect(livi_core_client::socket_path(), tx.clone())?;
        if let Ok(mut wake) = WAKE.lock() {
            *wake = Some(tx.clone());
        }
        Some((tx, rx))
    } else {
        None
    };
    let hold = core_link::Hold::new(
        std::time::Instant::now(),
        if with_core { core_wait } else { Duration::ZERO },
    );
    HOLD.with(|h| h.set(hold.held()));
    let fast = (interactive || with_core)
        && (framebuffer.is_some() || raw_framebuffer.is_some() || partial)
        && !full_repaint;
    OVER_VIDEO.with(|o| o.set(with_core && !keep_black));
    DUMP_FRAMES.with(|dump| dump.set(!fast && !full_repaint));
    FAST.with(|f| f.set(fast));
    if let Some(path) = framebuffer {
        FRAMEBUFFER.with(|fb| -> Result<(), Box<dyn std::error::Error>> {
            *fb.borrow_mut() = Some(LinuxFramebuffer::open(&path, width, height)?);
            Ok(())
        })?;
        trace::mark("framebuffer opened");
        // (the driver starts with the device tree's colours)
        show_picture(picture::current());
    } else if let Some(path) = raw_framebuffer {
        FRAMEBUFFER.with(|fb| -> std::io::Result<()> {
            *fb.borrow_mut() = Some(LinuxFramebuffer::raw(&path, width, height)?);
            Ok(())
        })?;
    }
    // On the real display, repaint only what changed since the last frame; the
    // diagnostic modes keep whole-frame repaints and whole-frame fingerprints.
    let window = MinimalSoftwareWindow::new(if fast {
        RepaintBufferType::ReusedBuffer
    } else {
        RepaintBufferType::NewBuffer
    });
    slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone())))?;
    trace::mark("platform and window created");
    let ui = AppWindow::new()?;
    trace::mark("AppWindow::new");
    let theme = ui.global::<Theme>();
    // Deterministic captures compare final states, independent of input timing.
    theme.set_motion(!checking && std::env::var("OPENP2000_MOTION").as_deref() != Ok("0"));
    if let Ok(value) = std::env::var("OPENP2000_ACCENT") {
        if let Some(color) = accent(&value) {
            theme.set_primary_override(color);
            theme.set_highlight_override(color);
        } else {
            eprintln!("OPENP2000_ACCENT expects amber, ice, red, white or RRGGBB");
        }
    }
    window.set_size(PhysicalSize::new(width, height));
    // Known before the window's own handlers run: the small panel has layouts,
    // tiles and colours of its own.
    let size = ui.global::<Ui>();
    size.set_width(width as f32);
    size.set_height(height as f32);
    // A car's touch panel is read by the MCU and wants a calibration.
    touch_panel::set_available(car::current().touch());
    // Where the gauges have no place beside the phone they are a page of Vehicle.
    drives_setting::set_gauges_page(!size.get_gauges_beside());
    // The look is the car's, whatever the size.
    if car::current().flat() {
        theme.set_flat(true);
        set_font(&ui);
        theme.set_background_override(slint::Color::from_rgb_u8(0x0e, 0x0e, 0x12));
        if theme.get_primary_override().alpha() == 0 {
            let red = slint::Color::from_rgb_u8(0xf0, 0x38, 0x32);
            theme.set_primary_override(red);
            theme.set_highlight_override(red);
        }
    }
    {
        set_logos(&ui);
        // Those of these icons that Home shows; the others: `set_late_icons`.
        let icons = ui.global::<Icons>();
        icons.set_settings(icon("SettingsOutlined"));
        icons.set_phone(icon("SmartphoneOutlined"));
        icons.set_car(icon("DirectionsCarOutlined"));
        icons.set_link_phone(icon(if icon_bytes("link-phone").is_some() { "link-phone" } else { "SmartphoneOutlined" }));
        icons.set_bluetooth(icon("BluetoothOutlined"));
        icons.set_usb(icon("Usb"));
        icons.set_link_usb(icon(if icon_bytes("link-usb").is_some() { "link-usb" } else { "Usb" }));
        if icon_bytes("bar-music").is_some() {
            icons.set_music(icon("bar-music"));
        }
        if ["bar-carplay", "bar-android-auto"].iter().all(|name| icon_bytes(name).is_some()) {
            let art = ui.global::<Art>();
            art.set_carplay_bar(icon("bar-carplay"));
            art.set_android_auto_bar(icon("bar-android-auto"));
            art.set_bar_lines(true);
        }
    }
    ui.set_product_name("OpenP2000".into());
    ui.set_app("OpenP2000".into());
    // `--core`: the phone's time once it has set it (`clock`), blank before.
    // The other modes keep a fixed time, for repeatable pictures.
    ui.set_clock(if with_core { "" } else { "11:05" }.into());
    ui.set_phone(PhoneState::None);
    ui.set_track_title("No media playing".into());
    ui.set_artist("".into());
    ui.set_playing(false);
    ui.set_can_seek(false);
    // Every page but Home has the back chevron as its first knob stop.
    ui.set_media_can_back(true);
    ui.set_media_art_stop(false);
    ui.set_projection_can_back(true);
    ui.set_stream_width(width as i32);
    ui.set_stream_height(height as i32);
    setup_reverse(&ui, &reverse_cfg);
    let mut reversing = reverse::Reverse::new(reverse_cfg);
    let mut touch = touch::Touch::new(touch_matrix, (width, height));
    trace::mark("window size and plain properties");
    if checking {
        car_setting_test_files(&output)?;
        kept_test_files(&output)?;
        dsp_eq_test_files(&output)?;
        web_setting_test_files(&output)?;
        ssh_access_test_files(&output)?;
        info_test_files(&output)?;
        setup_test_files(&output)?;
        calibration_test_files(&output)?;
    }
    if touch_panel::available() {
        touch.set_matrix(touch_panel::load().matrix());
    }
    let controller = Rc::new(RefCell::new(Controller::new()));
    trace::mark("Controller::new (settings schema)");
    if !checking && Controller::demo_state().is_some() {
        controller.borrow_mut().follow_core_state(&ui);
    }
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.on_platform_key(move |text, down| {
        weak.upgrade()
            .is_some_and(|ui| c.borrow_mut().key(&ui, text.as_str(), down))
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    // Touching a tile: the same route as the knob's push on it.
    ui.on_home_open(move |tile| {
        if let Some(ui) = weak.upgrade()
            && let Some(at) = ui.get_home_tiles().iter().position(|t| t == tile)
        {
            ui.global::<Focus>().set_main_index(at as i32);
            c.borrow_mut().activate(&ui);
        }
    });
    // Touching the header's back chevron: the same way as the Back key
    // (one page up; from the main settings page to Home).
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_back(move || {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().back(&ui);
        }
    });
    // Touching a checkbox (SettingsRow's Switch) toggles it like a push.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_toggle(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().toggle(&ui, i.max(0) as usize);
        }
    });
    // Touching a row that opens a page opens it (Settings > Phones, ...).
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_open(move |node| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().open_touch(&ui, node.max(0) as usize);
        }
    });
    // The drive recorder's pages: the way back, a row, a place along a drive.
    let d = ui.global::<DrivesState>();
    let (weak, c) = (ui.as_weak(), controller.clone());
    d.on_back(move || {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().back(&ui);
        }
    });
    let (weak, c) = (ui.as_weak(), controller.clone());
    d.on_open(move |row| {
        if let Some(ui) = weak.upgrade() {
            let stop = c.borrow().drive_pages.touched(row.max(0) as usize);
            c.borrow_mut().drives_push(&ui, stop);
        }
    });
    let (weak, c) = (ui.as_weak(), controller.clone());
    d.on_move_to(move |x| {
        if let Some(ui) = weak.upgrade() {
            let stop = c.borrow().drive_pages.along(x);
            ui.global::<Focus>().set_main_index(stop as i32);
            c.borrow_mut().drives_moved(&ui);
        }
    });
    let live = |what| {
        let (weak, c) = (ui.as_weak(), controller.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                c.borrow_mut().live_touch(&ui, what);
            }
        }
    };
    let l = ui.global::<LiveState>();
    l.on_lap(live(Some(drives_ui::Offer::Lap)));
    l.on_stop(live(Some(drives_ui::Offer::Stop)));
    l.on_turn_over(live(None));
    // A tap on the gauges: the next page of them, and after the last the first.
    let (weak, c) = (ui.as_weak(), controller.clone());
    ui.global::<GaugesState>().on_next(move || {
        if let Some(ui) = weak.upgrade() {
            let mut c = c.borrow_mut();
            if c.drive_pages.turn_gauges(true).is_none() {
                c.drive_pages.gauges_from(true);
            }
            c.enter_main(&ui);
        }
    });
    // Touching an option of a choice (Tyres, Gear, ...) or a number's minus and plus.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_pick(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().pick_touch(&ui, i.max(0) as usize);
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_number_set(move |value| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().number_touch(&ui, value);
        }
    });
    // Touching a button row with its own change (SSH access) presses it.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_press(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().press(&ui, i.max(0) as usize);
        }
    });
    // Touch on a slider's page (Overall volume).
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_level_moved(move |level| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().slider_touch(&ui, level);
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_level_done(move |level| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().slider_touch(&ui, level);
        }
    });
    // Touch on the Equalizer graph: a band selected, dragged to a value;
    // Preset and Reset to flat open their pages.
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_eq_band(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().equalizer_touch(&ui, i.max(0) as usize, None);
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_eq_drag(move |i, y| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().equalizer_touch(&ui, i.max(0) as usize, Some(y));
        }
    });
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<SettingsState>().on_eq_open(move |child| {
        if let Some(ui) = weak.upgrade()
            && ui.global::<SettingsState>().get_kind() == ScreenKind::Equalizer
        {
            c.borrow_mut().open_child(&ui, child.max(0) as usize);
        }
    });
    // Media and CarPlay's page: a touch on the back chevron goes Home, as the Back key.
    let back = |c: Rc<RefCell<Controller>>, weak: slint::Weak<AppWindow>| {
        move || {
            if let Some(ui) = weak.upgrade() {
                c.borrow_mut().back(&ui);
            }
        }
    };
    ui.on_media_back(back(controller.clone(), ui.as_weak()));
    ui.on_projection_back(back(controller.clone(), ui.as_weak()));
    let c = controller.clone();
    ui.on_touch(move |phase, x, y| c.borrow_mut().touch_phone(phase, x, y));
    // Media buttons touched: the same commands as the knob's push on them.
    let media = |c: Rc<RefCell<Controller>>, control: MediaControl| move || c.borrow_mut().media(control);
    ui.on_prev(media(controller.clone(), MediaControl::Prev));
    ui.on_play_pause(media(controller.clone(), MediaControl::PlayPause));
    ui.on_next(media(controller.clone(), MediaControl::Next));
    let weak = ui.as_weak();
    let c = controller.clone();
    ui.global::<CarState>().on_open(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Focus>().set_main_index(ui.get_home_tiles().row_count() as i32);
            c.borrow_mut().activate(&ui);
        }
    });
    let (c, weak) = (controller.clone(), ui.as_weak());
    ui.on_page_chosen(move |page| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().open_page(&ui, page);
        }
    });
    // The first-start setup touched: the buttons and rows, the letters, the
    // back chevron (`Controller::setup_touch`).
    let setup_touch = |c: Rc<RefCell<Controller>>, weak: slint::Weak<AppWindow>, f: fn(i32) -> SetupTouch| {
        move |i: i32| {
            if let Some(ui) = weak.upgrade() {
                c.borrow_mut().setup_touch(&ui, f(i));
            }
        }
    };
    let s = ui.global::<SetupState>();
    s.on_button(setup_touch(controller.clone(), ui.as_weak(), |i| SetupTouch::Stop(i.max(0) as usize)));
    s.on_choose(setup_touch(controller.clone(), ui.as_weak(), |i| SetupTouch::Stop(i.max(0) as usize)));
    s.on_letter(setup_touch(controller.clone(), ui.as_weak(), |i| SetupTouch::Letter(i.max(0) as usize)));
    let back = setup_touch(controller.clone(), ui.as_weak(), |_| SetupTouch::Back);
    s.on_back(move || back(0));
    media_ui::wire(&ui, &controller);
    // A phone's pairing request: its buttons (`Controller::pairing_touch`).
    let (c, weak) = (controller.clone(), ui.as_weak());
    ui.global::<InteractionState>().on_choose(move |i| {
        if let Some(ui) = weak.upgrade() {
            c.borrow_mut().pairing_touch(&ui, i.max(0) as usize);
        }
    });
    trace::mark("callbacks");
    controller.borrow_mut().home(&ui);
    if !checking {
        controller.borrow_mut().setup_at_start(&ui);
    }
    // Over the setup: that one wants to be touched too.
    if with_core && touch_panel::due_at_start() {
        controller.borrow_mut().start_calibration(&ui, std::time::Instant::now());
    }
    trace::mark("controller.home");
    ui.show()?;
    trace::mark("show");
    prerender_art(&ui);
    trace::mark("prerender_art total");
    if let Some(dir) = bake {
        return bake_art(&ui, &dir);
    }
    if checking {
        set_late_icons(&ui);
        check(&ui, &window, &controller, &output, width, height)?;
    }
    frame_log::reason("first");
    let status = snapshot(
        &ui,
        &window,
        &controller.borrow(),
        &output,
        width,
        height,
        None,
    )?;
    trace::mark("first snapshot() done");
    println!("{}", json!({"ok":true,"ready":true,"state":status}));
    std::io::stdout().flush()?;
    trace::mark("ready printed");
    if !checking {
        set_late_icons(&ui);
    }
    trace::memory("after first frame");
    if trace::enabled() {
        // Attribution only: a second full render with every cache warm. The
        // difference to the first render is the one-time work inside it
        // (font loading, glyph rasterisation, lazily decoded images).
        window.request_redraw();
        let mut shadow = vec![PremultipliedRgbaColor::default(); width as usize * height as usize];
        let mut painted = 0;
        window.draw_if_needed(|r| {
            r.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
            painted = r.render(&mut shadow, width as usize).iter().map(|(_, s)| s.width * s.height).sum::<u32>();
        });
        trace::mark(&format!("warm full re-render ({painted} px, trace only)"));
    }
    if let Some(link) = link {
        let size = (width, height);
        let night = night::Night::new(headlight_night);
        let with = CoreRun {
            link,
            hold,
            night,
            reverse: reversing,
            camera: reverse::Camera::new(reverse_camera),
            touch,
            exit_with_input,
        };
        return run_with_core(&ui, &window, &controller, &output, size, with);
    }
    if interactive {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let result = (|| -> Result<Value, Box<dyn std::error::Error>> {
                let command: Value = serde_json::from_str(&line)?;
                if command["action"] == "quit" {
                    return Ok(json!({"quit":true}));
                }
                if command["action"] == "home" {
                    controller.borrow_mut().home(&ui);
                }
                if let Some(ms) = command["advance_ms"].as_u64() {
                    advance(ms.min(10_000));
                }
                if let Some(path) = command["replay_frame"].as_str() {
                    let protocol = match command["protocol"].as_str().unwrap_or("CarPlay") {
                        "CarPlay" => "CarPlay",
                        "Android Auto" | "AA" => "Android Auto",
                        _ => return Err("protocol must be CarPlay or Android Auto".into()),
                    };
                    let image = image::open(path)?.into_rgba8();
                    if image.width() == 0
                        || image.height() == 0
                        || image.width() > 1920
                        || image.height() > 1200
                    {
                        return Err("replay image dimensions outside supported limit".into());
                    }
                    let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        image.as_raw(),
                        image.width(),
                        image.height(),
                    );
                    ui.set_simulator_replay_image(slint::Image::from_rgba8(pixels));
                    ui.set_simulator_replay_label(format!("{protocol} · simulator replay").into());
                    ui.set_page(Page::Projection);
                    ui.set_simulator_replay_active(true);
                }
                // The connecting overlay, for screenshots:
                // {"connecting":"iPhone","frame":2}; null hides it; "alpha"
                // (0..1) draws a step of its fade.
                if let Some(obj) = command.get("connecting") {
                    let frame = command["frame"].as_i64().unwrap_or(0) as i32;
                    let alpha = if obj.is_null() {
                        0.0
                    } else {
                        command["alpha"].as_f64().unwrap_or(1.0) as f32
                    };
                    show_connecting(&ui, alpha, obj.as_str().unwrap_or(""), frame);
                }
                if let Some(key) = command["key"].as_str() {
                    dispatch(&ui, key, command["pressed"].as_bool().unwrap_or(true))?;
                }
                if let Some(signal) = touch::signal(&command) {
                    hear_touch(&ui, &controller, &mut touch, signal, reversing.on(), std::time::Instant::now());
                }
                follow_calibration(&ui, &controller, &mut touch, reversing.on(), std::time::Instant::now());
                // The listener's reversing lines, as `--core` takes them;
                // the automatic switch as the settings pages now have it.
                if let Some(signal) = reverse::signal(&command) {
                    reversing.heard(signal);
                }
                reversing.set_auto(reverse_auto(&controller.borrow()));
                apply_reverse(&ui, &mut reversing);
                frame_log::reason("command");
                snapshot(
                    &ui,
                    &window,
                    &controller.borrow(),
                    &output,
                    width,
                    height,
                    command["snapshot"].as_str(),
                )
            })();
            match result {
                Ok(value) => {
                    let quit = value["quit"] == true;
                    println!("{}", json!({"ok":true,"state":value}));
                    std::io::stdout().flush()?;
                    if quit {
                        break;
                    }
                }
                Err(e) => {
                    println!("{}", json!({"ok":false,"error":e.to_string()}));
                    std::io::stdout().flush()?;
                }
            }
        }
    }
    Ok(())
}

/// What core says about the main screen, applied the way LIVI's desktop UI
/// applies it (`livi-ui/src/main.rs`, `Update::Front`): the projection page
/// follows `front.main`. A phone session that starts asks core for its
/// picture (`core_link::Phone`); the page changes when core puts it in front.
fn follow_core(
    ui: &AppWindow,
    controller: &RefCell<Controller>,
    seen: &mut core_link::Seen,
    shown: &mut core_link::Phone,
    now: core_link::Seen,
) {
    use livi_core_proto::state::Front;
    // OpenP2000: what is in front as shown, the host's picture mark included
    let before = shown.front(*seen);
    shown.follow(*seen, now);
    let after = shown.front(now);
    // A CarPlay session starts: a film leaves the video layer to it.
    if shown.pending() && !seen.streaming {
        controller.borrow_mut().media_give_way(ui);
    }
    let phone = match shown.look(now) {
        core_link::Look::None => PhoneState::None,
        core_link::Look::Connected => PhoneState::Connected,
        core_link::Look::Streaming => PhoneState::Streaming,
    };
    if ui.get_phone() != phone {
        ui.set_phone(phone);
    }
    if after != before {
        match (after, ui.get_page()) {
            (Some(Front::Projection), Page::Projection) => {}
            (Some(Front::Projection), _) => {
                controller.borrow_mut().open_page(ui, Page::Projection)
            }
            (_, Page::Projection) => controller.borrow_mut().home(ui),
            _ => {}
        }
    }
    *seen = now;
}

/// OpenP2000: the host's first picture is on the layer: the phone's page
/// shows now, not when core passes the news on (seconds later on the car).
/// Core is still asked for the projection meanwhile. Looked for before a
/// pass's own work and between its steps, so that a slow step cannot hold
/// the picture back. Returns whether the page was flipped.
fn picture_mark_flip(
    ui: &AppWindow,
    controller: &RefCell<Controller>,
    mark: Option<&Path>,
    mark_wait: &mut picture_mark::Wait,
    phone: &mut core_link::Phone,
    seen: core_link::Seen,
    connecting: &mut connecting::Connecting,
) -> bool {
    let waiting = mark.is_some() && phone.pending() && phone.look(seen) == core_link::Look::Connected;
    if mark_wait.due(waiting, picture_mark::uptime_ms, || mark.and_then(picture_mark::read))
        && phone.picture_on_layer()
    {
        eprintln!(
            "openp2000-ui: the host's first picture is on the layer; \
             the phone shows before core says so"
        );
        frame_log::reason("picture-mark");
        ui.set_phone(PhoneState::Streaming);
        if ui.get_page() != Page::Projection {
            controller.borrow_mut().open_page(ui, Page::Projection);
        }
        connecting.follow(phone.look(seen), std::time::Instant::now());
        return true;
    }
    false
}

/// The lights' state for core, if there is one to tell and a core to tell it to.
fn tell_night(core: &Option<livi_core_client::Client>, night: Option<bool>) {
    if let (Some(core), Some(on)) = (core, night) {
        core.act(night_wire::night_action(on));
        eprintln!("openp2000-ui: headlights {}: nightMode {on}", if on { "on" } else { "off" });
    }
}

/// What `main` hands the `--core` loop.
struct CoreRun {
    link: core_link::Channel,
    hold: core_link::Hold,
    night: night::Night,
    reverse: reverse::Reverse,
    /// `--reverse-camera`: the camera driver's flag.
    camera: reverse::Camera,
    touch: touch::Touch,
    exit_with_input: bool,
}

/// The `--core` loop: key lines from stdin and core's state changes, one at
/// a time; after each, core is told which side this UI now shows and the
/// changed part of the screen is drawn.
fn run_with_core(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    controller: &RefCell<Controller>,
    output: &Path,
    (width, height): (u32, u32),
    with: CoreRun,
) -> Result<(), Box<dyn std::error::Error>> {
    let CoreRun {
        link: (tx, rx),
        mut hold,
        mut night,
        reverse: mut reversing,
        mut camera,
        mut touch,
        exit_with_input,
    } = with;
    use core_link::{Msg, Route};
    use livi_core_proto::state::Front;
    use std::sync::mpsc::RecvTimeoutError;

    LEAN.with(|l| l.set(true));
    std::thread::Builder::new().name("keys".into()).spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(Msg::Line(line, std::time::Instant::now())).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::InputClosed);
    })?;

    let mut client: Option<livi_core_client::Client> = None;
    let mut keys = core_link::Keys::default();
    let mut seen = core_link::Seen::default();
    let mut phone = core_link::Phone::default();
    let mut connecting = connecting::Connecting::default();
    // OpenP2000: the host's first-picture mark, looked for while a session waits
    let mark = picture_mark::path();
    let mut mark_wait = picture_mark::Wait::default();
    // The cover is decoded on a thread of its own, and only where it shows.
    controller.borrow_mut().artwork.start_worker(cover_ready());
    // True once this connection's state has been applied: only then may the
    // UI say which side it shows, or it would take the screen from a
    // projection that was in front before the UI started.
    let mut welcomed = false;
    let mut shown: Option<Front> = None;
    let mut reverse_told = None;
    let mut last_loss = String::new();
    // A frame is owed for what was applied; it is drawn once no message waits
    // (`core_link::waiting`), so that queued knob steps cost one frame.
    let mut owed = false;
    let mut taken = 0;
    let mut gauges = telemetry::Panel::default();
    let mut car_feed = telemetry::Feed::default();
    // What the car's messages mean, once the MCU has said which car it is.
    let mut car: Option<Box<dyn cardata::Decoder>> = None;
    let mut asker = cardata::Asker::default();
    let mut porsche_asker = cardata::Asker::default();
    let mut fault_asker = faults::Asker::default();
    // the MCU can keep a button from the car's own head unit
    let mut holds = Holds::None;
    let mut wheel = wheel::Wheel::default();
    let mut camera_bar = camera_bar::Bar::default();
    let mut warnings = notice::Notice::default();
    // The MCU says what it can do when the unit starts, and the listener again to
    // each UI; one that has not by then has no car data.
    const MCU_SPEAKS: Duration = Duration::from_secs(8);
    let begun = std::time::Instant::now();
    if telemetry_setting::wished() {
        gauges.clear();
        std::thread::spawn(|| {
            std::thread::sleep(MCU_SPEAKS);
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
    }
    loop {
        let waited_from = std::time::Instant::now();
        // How long the connecting overlay's wait was meant to be (frame log).
        let mut due: Option<Duration> = None;
        // Start-up: wait for core's first word at most until the hold ends.
        let msg = match hold.left(std::time::Instant::now()) {
            // A frame is owed: first what already waits, then the frame.
            _ if owed => match core_link::waiting(&rx, &mut taken) {
                Some(msg) => msg,
                None => {
                    owed = false;
                    // (before the frame, which is drawn around the banner)
                    if reversing.on() {
                        put_away(&mut warnings);
                    }
                    if flip_blank(ui, &controller.borrow(), reversing.on()) {
                        show_warnings(&mut warnings, &controller.borrow());
                        continue;
                    }
                    snapshot(
                        ui,
                        window,
                        &controller.borrow(),
                        output,
                        width,
                        height,
                        None,
                    )?;
                    if !reversing.on() && !HOLD.with(Cell::get) {
                        show_warnings(&mut warnings, &controller.borrow());
                    }
                    continue;
                }
            },
            Some(left) => match rx.recv_timeout(left) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    eprintln!("openp2000-ui: no state from core yet; showing the UI");
                    hold.release();
                    HOLD.with(|h| h.set(false));
                    frame_log::reason("hold-timeout");
                    let c = controller.borrow();
                    snapshot(ui, window, &c, output, width, height, None)?;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
            // While the connecting overlay shows (or fades) the loop steps it,
            // at its next step's time: messages do not push that back.
            None if connecting.active() => {
                let wait = connecting.wait(std::time::Instant::now());
                due = Some(wait);
                match rx.recv_timeout(wait) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => core_link::Msg::Tick,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // Animate only the menu. Input preempts each wait, and the
            // connecting overlay above keeps its independent 100 ms cadence.
            None if !reversing.on()
                && matches!(ui.get_page(), Page::Home | Page::Settings | Page::Media)
                && (ui.window().has_active_animations() || picture_due(ui)) =>
            {
                match rx.recv_timeout(Duration::from_millis(24)) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => {
                        // snapshot() already advances the virtual clock by 16 ms.
                        advance(8);
                        frame_log::reason("animation");
                        snapshot(ui, window, &controller.borrow(), output, width, height, None)?;
                        show_warnings(&mut warnings, &controller.borrow());
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // Reversing with a camera driver: its flag every POLL_MS; a
            // frame only when it changed (or for the clock's next minute, or
            // what the touch calibration waits for).
            None if reversing.on() && camera.enabled() => {
                let tick = calibration_wait(&controller.borrow(), &touch, waited_from)
                    .into_iter()
                    .fold(clock::until_next_minute(clock::now_ms()), Duration::min);
                let poll = Duration::from_millis(reverse::Camera::POLL_MS);
                match rx.recv_timeout(tick.min(poll)) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => {
                        if tick > poll && !camera.update(true) && !camera_bar.is_due(camera.live(), std::time::Instant::now()) {
                            continue;
                        }
                        frame_log::reason("camera");
                        core_link::Msg::Tick
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            // Otherwise until the clock's next minute at the latest, until the
            // controls over a film go, or what the touch calibration waits for.
            None => match rx.recv_timeout({
                let controller = controller.borrow();
                calibration_wait(&controller, &touch, waited_from)
                    .into_iter()
                    .chain(controller.media_wait())
                    .chain(warnings.wait(waited_from))
                    .chain(controller.drives_wait(ui))
                    .chain(controller.porsche_wait(ui))
                    .fold(clock::until_next_minute(clock::now_ms()), Duration::min)
            }) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => core_link::Msg::Tick,
                Err(RecvTimeoutError::Disconnected) => break,
            },
        };
        if hold.ends_with(&msg) {
            hold.release();
            HOLD.with(|h| h.set(false));
        }
        if frame_log::enabled() {
            frame_log::reason(match &msg {
                Msg::Absent => "no-core",
                Msg::State => "core-state",
                Msg::Media | Msg::Picture(_) => "core-media",
                Msg::Redraw => "redraw",
                Msg::Cover => "cover",
                Msg::Tick if connecting.active() => "spinner",
                Msg::Tick => "tick",
                Msg::InputClosed => "input-closed",
                Msg::Connected(_) => "core-connected",
                Msg::Gone(_) => "core-gone",
                Msg::Seen(_) => "core-seen",
                Msg::Line(..) => "input",
            });
        }
        // Frame log: this pass's own timing (`frame_log::pass_line`).
        let woke = std::time::Instant::now();
        let woke_usage = frame_log::enabled().then(frame_log::thread_usage);
        let mut core_time = Duration::ZERO;
        let pass_kind = frame_log::enabled().then(frame_log::reason_now);
        controller.borrow_mut().detail = frame_log::Detail::default();
        let emit_pass = |core: Duration| {
            if let (Some(kind), Some(before)) = (pass_kind, woke_usage) {
                let detail = controller.borrow().detail;
                frame_log::pass(
                    kind,
                    woke.duration_since(waited_from),
                    due,
                    woke.elapsed(),
                    core,
                    (before, frame_log::thread_usage()),
                    &detail,
                );
            }
        };
        let mut to_phone = false;
        // OpenP2000: the host's picture first, before this message's own
        // work (a state change can take seconds on the car).
        picture_mark_flip(ui, controller, mark.as_deref(), &mut mark_wait, &mut phone, seen, &mut connecting);
        match msg {
            // No core to wait for: the hold has ended, draw.
            Msg::Absent => {}
            Msg::State => {
                let changed = controller.borrow_mut().follow_core_state(ui);
                // Between the two halves: the host's picture, if it came.
                picture_mark_flip(ui, controller, mark.as_deref(), &mut mark_wait, &mut phone, seen, &mut connecting);
                controller.borrow_mut().redraw_for_state(ui, changed);
            }
            Msg::Media => {
                if !controller.borrow_mut().media_changed(ui) {
                    emit_pass(core_time);
                    continue;
                }
            }
            Msg::Picture(false) => continue,
            Msg::Picture(true) => controller.borrow_mut().airplay_picture(ui),
            Msg::Redraw => controller.borrow_mut().redraw_settings(ui),
            Msg::Cover => {}
            // The connecting overlay is stepped below, on every pass.
            Msg::Tick => {
                let now = std::time::Instant::now();
                let mut c = controller.borrow_mut();
                c.drives_live(ui, now);
                c.gauges_live(ui, now);
                c.porsche_shows(ui, now);
            }
            Msg::InputClosed if exit_with_input => break,
            Msg::InputClosed => {
                eprintln!("openp2000-ui: key input closed; running without keys");
                continue;
            }
            Msg::Connected(c) => {
                eprintln!("openp2000-ui: connected to core");
                last_loss.clear();
                // This UI may be up before what the unit keeps is in place; core is not.
                reverse_volume::read_again();
                show_picture(picture::current());
                controller.borrow_mut().core = Some(c.clone());
                controller.borrow_mut().media_new_core();
                client = Some(c);
                shown = None;
            }
            Msg::Gone(reason) => {
                if reason != last_loss {
                    eprintln!("openp2000-ui: core is gone: {reason}");
                    last_loss = reason;
                }
                client = None;
                welcomed = false;
                reverse_told = None;
                car_feed.forget();
                let mut c = controller.borrow_mut();
                c.core = None;
                c.core_state_changed(ui);
                drop(c);
                follow_core(ui, controller, &mut seen, &mut phone, core_link::Seen::default());
                connecting.follow(core_link::Look::None, std::time::Instant::now());
            }
            Msg::Seen(now) => {
                if !welcomed {
                    tell_night(&client, night.core_is_back());
                    // What the unit keeps is in place now: what was accepted, and the engine.
                    let mut c = controller.borrow_mut();
                    c.use_mcu(ui);
                    c.setup_vehicle(ui);
                }
                welcomed = true;
                follow_core(ui, controller, &mut seen, &mut phone, now);
                connecting.follow(phone.look(now), std::time::Instant::now());
            }
            Msg::Line(line, came) => {
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(on) = night::headlight(&event) {
                    tell_night(&client, night.heard(on));
                    continue;
                }
                // (to all else it stays another car's MCU: no gauges, no setup)
                if porsche::speaks(&event) && ui.global::<Ui>().get_compact() {
                    owed |= controller.borrow_mut().porsche_fitted(ui);
                    porsche_asker.follow(cardata::Wish { list: porsche::list(), ..cardata::Wish::default() });
                }
                if let Some((mcu, decoder)) = cardata::mcu(&event) {
                    // (one that says it again: what is known stays)
                    if car.is_none() || decoder.is_none() {
                        car = decoder;
                    }
                    holds = cardata::holds(&event);
                    if telemetry_setting::set_holds(holds) && mcu == telemetry_setting::Mcu::Ready {
                        controller.borrow_mut().telemetry_fitted(ui);
                    }
                    {
                        let mut c = controller.borrow_mut();
                        if c.mcu != mcu {
                            println!("[ui] the MCU is a modified one: {mcu:?} ({event})");
                        }
                        c.mcu_asks = faults::fitted(&event);
                        let new = c.mcu_heard(ui, mcu, &cardata::build(&event));
                        if welcomed {
                            if new {
                                c.arrange_telemetry(false);
                            }
                            c.setup_vehicle(ui);
                        }
                    }
                    ask_car(&mut asker, &car, &wheel, &gauges, holds, &controller.borrow());
                    continue;
                }
                if let Some(line) = faults::Line::read(&event) {
                    if let Some(line) = line {
                        fault_asker.hear(line);
                    }
                    continue;
                }
                let now = std::time::Instant::now();
                let message = cardata::Message::read(&event, came);
                if let Some(message) = &message && controller.borrow().porsche.is_some() {
                    let news = message.is_some_and(|m| controller.borrow_mut().porsche_hears(ui, &m, now));
                    // (under the camera's picture nothing of it is seen)
                    if !news || reversing.on() {
                        continue;
                    }
                } else if let Some(message) = message {
                    let (Some(decoder), Some(message)) = (&mut car, message) else {
                        continue;
                    };
                    let chosen = telemetry_setting::wheel_buttons();
                    let of_controller = decoder.controller(&message).filter(|_| holds == Holds::Controller);
                    let heard = if let Some(knock) = of_controller {
                        Some(wheel.knocked(knock, message.sent, &chosen, now))
                    } else {
                        (message.bus == 0 && decoder.wheel().contains(&message.id)).then(|| wheel.hear(&message, &chosen, decoder.button_bits(Holds::Wheel), now))
                    };
                    if let Some(heard) = heard {
                        match heard {
                            wheel::Heard::Nothing => {}
                            wheel::Heard::Learned(button) => {
                                println!("[ui] wheel buttons: {button:x?} is chosen");
                                controller.borrow_mut().button_learned(ui, button);
                            }
                            // (the camera's picture is up: what the driver cannot see stays,
                            // but a call is heard)
                            wheel::Heard::Press(act) if reversing.on() && act != Act::Call => {}
                            wheel::Heard::Press(act) => wheel_press(ui, controller, &gauges, act),
                        }
                        ask_car(&mut asker, &car, &wheel, &gauges, holds, &controller.borrow());
                        continue;
                    }
                    let news = decoder.hear(&message, now);
                    // (not before core has spoken: what the unit keeps is not in place then)
                    let on = welcomed && controller.borrow().drives.listens();
                    let told = decoder.drive(&message).filter(|_| on);
                    if let Some(told) = told {
                        let warning = decoder.warnings(now).and_then(|codes| codes.first().copied());
                        controller.borrow_mut().drives.hear(told, &message, &decoder.readings(), warning, now);
                    }
                    // A step of the live view with each word on the motion, ten a second.
                    let live = matches!(told, Some(cardata::Told::Motion(_))) && controller.borrow_mut().drives_live(ui, now);
                    // (what it needs next may follow from what it heard)
                    ask_car(&mut asker, &car, &wheel, &gauges, holds, &controller.borrow());
                    let Some(car) = &car else {
                        continue;
                    };
                    if news == cardata::News::Nothing && told.is_none() {
                        continue;
                    }
                    // (which they draw themselves, if they are up)
                    // The gauges draw it on their own layer: no frame here.
                    let board = if on { controller.borrow_mut().drives.board(now) } else { timers::Board::default() };
                    gauges.hear(car.readings(), board);
                    let live = live | controller.borrow_mut().gauges_live(ui, now);
                    if news != cardata::News::All && !live {
                        continue;
                    }
                    if welcomed && let Some(core) = &client {
                        let clock = Some(clock::now_ms()).filter(|ms| *ms >= clock::PLAUSIBLE * 1000);
                        let news = [car_feed.changed(&car.readings(), car.tank(), now), car_feed.offer(car.phone(now, clock))];
                        for values in news.into_iter().flatten() {
                            core.act(livi_core_proto::message::Action::CarSignals { values });
                        }
                    }
                    let new = car.warnings(now).is_some_and(|codes| warnings.hear(&codes, now));
                    if !telemetry_setting::warnings() {
                        warnings.quiet();
                    }
                    if !(new && telemetry_setting::warnings()) && !live {
                        continue;
                    }
                    // (a new warning: on to the frame)
                } else
                // The window's `--demo`: what only a phone brings up.
                if client.is_none() && Controller::demo_state().is_some()
                    && let Some(what) = event["demo"].as_str()
                {
                    let now = std::time::Instant::now();
                    match what {
                        "pairing" => {
                            DEMO_PAIRING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            controller.borrow_mut().follow_core_state(ui);
                        }
                        "connecting" => {
                            let shown = connecting.active();
                            connecting.follow(core_link::Look::None, now);
                            if !shown {
                                connecting.follow(core_link::Look::Connected, now);
                            }
                        }
                        _ => continue,
                    }
                } else
                if let Some(signal) = touch::signal(&event) {
                    if !hear_touch(ui, controller, &mut touch, signal, reversing.on(), std::time::Instant::now()) {
                        continue;
                    }
                    to_phone = controller.borrow_mut().phone_touch.take().is_some();
                } else if let Some(signal) = reverse::signal(&event) {
                    // Reversing: a frame only when the view changes (never
                    // while reverse is off).
                    reversing.set_auto(reverse_auto(&controller.borrow()));
                    reversing.heard(signal);
                    tell_reverse_volume(client.as_ref().filter(|_| welcomed), reversing.gear(), &mut reverse_told);
                    if !apply_reverse(ui, &mut reversing) {
                        continue;
                    }
                } else {
                    // Other lines (other car signals) are not keys.
                    let Some(name) = event["key"].as_str() else {
                        continue;
                    };
                    let pressed = event["pressed"].as_bool().unwrap_or(true);
                    // Next and previous on the steering wheel are for what
                    // plays in the unit itself, if anything does.
                    if let (Some(forward), Some(c)) = (core_link::wheel(name), &client) {
                        let local = media::wheel(&c.mirror().json, forward);
                        if let Some(action) = local {
                            if pressed {
                                c.act(action);
                            }
                            emit_pass(core_time);
                            continue;
                        }
                    }
                    // Reversing, the knob is the camera picture's: never the page's or the
                    // phone's below, which the driver does not see.
                    let ui_key = core_link::ui_key(&name.to_ascii_lowercase());
                    let taken = match camera_bar.key(name, ui_key, pressed, reversing.on(), camera.live(), std::time::Instant::now()) {
                        camera_bar::Heard::Pass => false,
                        camera_bar::Heard::Nothing => continue,
                        heard => {
                            if let camera_bar::Heard::Picture(picture) = heard {
                                show_picture(picture);
                            }
                            show_camera_bar(ui, &camera_bar);
                            true
                        }
                    };
                    // Back dismisses the connecting overlay (and still acts).
                    if pressed && name == "Back" && !taken {
                        connecting.dismiss();
                    }
                    let projection = ui.get_page() == Page::Projection
                        && ui.get_phone() == PhoneState::Streaming
                        && controller.borrow().calibration.is_none();
                    let route = match &client {
                        _ if taken => Route::Drop,
                        Some(c) => {
                            let mirror = c.mirror();
                            keys.route(name, pressed, projection, &mirror.json["config"], std::time::Instant::now())
                        }
                        None => keys.route(name, pressed, projection, &Value::Null, std::time::Instant::now()),
                    };
                    match route {
                        // The reverse view covers the UI: no presses to the
                        // page under it (releases still pass, to stay paired).
                        Route::Ui(_) if pressed && reversing.on() => continue,
                        Route::Ui(key) => {
                            if let Err(e) = dispatch(ui, key, pressed) {
                                eprintln!("openp2000-ui: {e}");
                            }
                        }
                        Route::Leave => controller.borrow_mut().home(ui),
                        Route::Core { code, down } => {
                            if let Some(c) = &client {
                                let t = std::time::Instant::now();
                                c.input(Input::Key { code, down });
                                core_time += t.elapsed();
                            }
                            emit_pass(core_time);
                            continue;
                        }
                        Route::CoreTap(code) => {
                            if let Some(c) = &client {
                                let t = std::time::Instant::now();
                                c.input(Input::Key {
                                    code: code.clone(),
                                    down: true,
                                });
                                c.input(Input::Key { code, down: false });
                                core_time += t.elapsed();
                            }
                            emit_pass(core_time);
                            continue;
                        }
                        Route::Drop if taken => {}
                        Route::Drop => continue,
                    }
                }
            }
        }
        picture_mark_flip(ui, controller, mark.as_deref(), &mut mark_wait, &mut phone, seen, &mut connecting);
        // "Automatic on reverse gear" may have changed (core's state, or the
        // settings page): the view goes down or up with it.
        let tail = std::time::Instant::now();
        {
            let mut c = controller.borrow_mut();
            c.art_hold = phone.pending();
            c.art_step(ui);
        }
        reversing.set_auto(reverse_auto(&controller.borrow()));
        apply_reverse(ui, &mut reversing);
        tell_reverse_volume(client.as_ref().filter(|_| welcomed), reversing.gear(), &mut reverse_told);
        if reversing.on() {
            controller.borrow_mut().media_covered(ui);
        }
        controller.borrow_mut().media_tick(ui);
        follow_calibration(ui, controller, &mut touch, reversing.on(), std::time::Instant::now());
        // The phone's time, once it has set the clock (a new minute, or an
        // offset from core's state).
        controller.borrow_mut().tick_clock(ui);
        connecting.tick(std::time::Instant::now());
        show_connecting(
            ui,
            connecting.alpha(),
            &controller.borrow().status.phone,
            connecting.frame(),
        );
        // What core is asked for: the page shown, or the projection a new
        // session waits for while the home page stays up.
        let on_projection = ui.get_page() == Page::Projection;
        let front = if on_projection || phone.pending() || controller.borrow().media_wants_projection(ui) {
            Front::Projection
        } else {
            Front::Livi
        };
        if welcomed
            && shown != Some(front)
            && let Some(c) = &client
        {
            let t = std::time::Instant::now();
            c.show(CoreScreen::Main, front);
            core_time += t.elapsed();
            shown = Some(front);
        }
        controller.borrow_mut().detail.tail_us = tail.elapsed().as_micros() as u64;
        // The camera area is see-through with --reverse-see-through, or
        // while the camera driver shows a live picture (read again here: the
        // reverse view may just have come up or gone down).
        camera.update(reversing.on());
        if camera_bar.is_due(camera.live(), std::time::Instant::now()) {
            camera_bar.close();
            show_camera_bar(ui, &camera_bar);
            controller.borrow_mut().redraw_settings(ui);
        }
        let see_through = reversing.cfg.see_through || camera.live();
        let rs = ui.global::<ReverseState>();
        if rs.get_see_through() != see_through {
            rs.set_see_through(see_through);
            place_picture(ui, camera.picture());
        }
        // Holes only on the page that shows the phone (never for a request)
        // or a film (`media::Menu::through`), or, while reversing, only where a see-through camera area is.
        show_video_through(if reversing.on() {
            see_through
        } else {
            on_projection || controller.borrow().media_through(ui)
        });
        // The gauges lie above this UI: down before it draws anything.
        if welcomed {
            controller.borrow_mut().arrange_telemetry(begun.elapsed() >= MCU_SPEAKS);
        }
        controller.borrow_mut().drives_follow(ui);
        make_room(ui, gauges.usable());
        gauges.follow(telemetry_wanted(ui, &controller.borrow(), reversing.on()));
        controller.borrow_mut().follow_learning(ui, std::time::Instant::now());
        wheel.open = controller.borrow().on_buttons(ui) && !reversing.on();
        ask_car(&mut asker, &car, &wheel, &gauges, holds, &controller.borrow());
        {
            // "Press the button now..." only once the MCU keeps it from the radio; not for
            // ever, if it cannot be told.
            let mut c = controller.borrow_mut();
            let all = car.as_ref().map_or(&[][..], |car| car.button_bits(holds));
            let young = c.learn_since.is_some_and(|since| since.elapsed() < SETTLE_FOR);
            if telemetry_setting::settling(young && !asker.holds(all)) {
                c.redraw_settings(ui);
            }
        }
        let ask = controller.borrow_mut().faults_ask.take();
        if let Some(ask) = ask {
            fault_asker.start(ask, redraw_later());
        }
        emit_pass(core_time);
        // A touch that went to the phone changed nothing here, unless it
        // rested long enough to open the calibration.
        owed |= !to_phone || controller.borrow().calibration.is_some();
    }
    Ok(())
}

/// Channel values below this are raised to it on the layer over the video.
///
/// The ARK1668 UI layer (OSD1) has a colour key besides its per-pixel alpha:
/// limited-range YCbCr black (16, 128, 128), enabled by the driver whenever
/// the mode is set. An opaque UI pixel that converts to that value is a hole
/// like a transparent one, and the phone's video shows through it while a
/// session runs behind the UI. Which RGB values convert to it depends on the
/// controller's rounding: with the usual integer BT.601 matrix, (1, 1, 1)
/// does when it truncates and (0, 0, 1) when it rounds. Every value with all
/// channels below 4 is therefore written as (4, 4, 4), which that matrix
/// turns into Y = 19 either way.
const KEY_FLOOR: u8 = 4;

/// The colour of one rendered pixel as the display shall show it, or `None`
/// for a hole through which the video layer shows.
///
/// `holes`: a pixel nothing was drawn on (alpha 0) is a hole; otherwise it is
/// what the frame buffer was cleared to, opaque black. `over_video`: opaque
/// pixels are kept off the layer's colour key (`KEY_FLOOR`).
fn visible(p: &PremultipliedRgbaColor, holes: bool, over_video: bool) -> Option<(u8, u8, u8)> {
    if holes && p.alpha == 0 {
        None
    } else if over_video && (p.red | p.green | p.blue) < KEY_FLOOR {
        Some((KEY_FLOOR, KEY_FLOOR, KEY_FLOOR))
    } else {
        Some((p.red, p.green, p.blue))
    }
}

/// Runs of consecutive set flags that are at most `thin` long, as
/// (start, length).
fn thin_runs(flags: &[bool], thin: usize) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut start = None;
    for (i, on) in flags.iter().copied().chain([false]).enumerate() {
        match (on, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s <= thin {
                    runs.push((s, i - s));
                }
                start = None;
            }
            _ => {}
        }
    }
    runs
}

/// Whether a pixel at the edge of a repainted rectangle, up to two deep, was not
/// drawn on. A seam ([`seams`]) comes from rounding the rectangle outwards, so
/// it is there or nowhere; looking for one everywhere would read all that was
/// drawn from memory once more, which on the unit is a good part of a frame.
fn unpainted_edge(pixels: &[PremultipliedRgbaColor], width: usize, (x, y, w, h): (usize, usize, usize, usize)) -> bool {
    let hole = |line: &[PremultipliedRgbaColor]| line.iter().any(|p| p.alpha == 0);
    (0..h).any(|row| {
        let line = &pixels[(y + row) * width + x..][..w];
        if row < 2 || row + 2 >= h || w <= 4 { hole(line) } else { hole(&line[..2]) || hole(&line[w - 2..]) }
    })
}

/// Pixel rows and columns that a partial repaint cleared and did not draw.
///
/// Slint's partial renderer clears the changed region rounded outwards to
/// whole pixels, but redraws only the items that reach into the unrounded
/// region. With a fractional scale an item can end between two pixels (the
/// top bar is 49.6 px high on the P2000): when the page below it changes, the
/// shared pixel row 49 is cleared and the bar is not drawn again. The row
/// stayed transparent, a line of video across the whole screen while a
/// session ran behind the UI (seen on the unit), black otherwise.
///
/// Returns the strips to draw again, each a seam at most two pixels thick
/// with one pixel on either side, as (x, y, width, height). Areas a page
/// really leaves empty are thicker and are left alone.
fn seams(
    pixels: &[PremultipliedRgbaColor],
    width: usize,
    height: usize,
    rects: &[(usize, usize, usize, usize)],
) -> Vec<(usize, usize, usize, usize)> {
    let mut rows = vec![false; height];
    let mut columns = vec![false; width];
    for &(x, y, w, h) in rects {
        for row in y..y + h {
            let line = &pixels[row * width + x..row * width + x + w];
            for (i, p) in line.iter().enumerate() {
                if p.alpha == 0 {
                    rows[row] = true;
                    columns[x + i] = true;
                }
            }
        }
    }
    let around = |start: usize, len: usize, limit: usize| {
        let from = start.saturating_sub(1);
        (from, (start + len + 1).min(limit) - from)
    };
    let mut strips = Vec::new();
    for (start, len) in thin_runs(&rows, 2) {
        let (y, h) = around(start, len, height);
        strips.push((0, y, width, h));
    }
    for (start, len) in thin_runs(&columns, 2) {
        let (x, w) = around(start, len, width);
        strips.push((x, 0, w, height));
    }
    // The renderer keeps three rectangles; more would be merged into their
    // bounding box, which is not worth a second pass.
    if strips.len() > 3 {
        strips.clear();
    }
    strips
}

/// Whether the page up draws nothing at all: the phone's picture is in front
/// and nothing lies over it, so that every pixel is a hole for the video
/// (alpha 0, which `write_rect` writes as zeros). Conservative: anything that
/// could draw a pixel says no, and then the page is rendered as always.
fn page_is_blank(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
    ui.get_page() == Page::Projection
        && ui.get_phone() == PhoneState::Streaming
        && nothing_over_page(ui, c, reversing)
        // A fade still running is a frame still owed.
        && !ui.window().has_active_animations()
}

/// The settings menu's large picture still has to follow the knob: its timer
/// runs on the loop's clock.
fn picture_due(ui: &AppWindow) -> bool {
    ui.get_page() == Page::Settings && ui.global::<SettingsState>().get_picture_due()
}

/// Home is up and nothing lies over it. (Its own animations are at the left.)
fn home_is_clear(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
    ui.get_page() == Page::Home && ui.global::<Ui>().get_gauges_beside() && nothing_over_page(ui, c, reversing)
}

/// None of what can lie over a page is up.
fn nothing_over_page(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
    let o = ui.global::<OverlayState>();
    !ui.get_simulator_replay_active()
        && !ui.get_main_mask().shown
        && !ui.get_held()
        && !ui.get_video_shown()
        && !ui.get_mirrored()
        && !reversing
        && !ui.global::<ReverseState>().get_shown()
        && !ui.global::<SetupState>().get_shown()
        && !ui.global::<TouchCalibrationState>().get_active()
        && !o.get_level_shown()
        && !o.get_phone_shown()
        && o.get_connect_alpha() == 0.0
        && c.pairing.is_none()
}

/// A button of the steering wheel or the controller, as the driver chose it.
fn wheel_press(ui: &AppWindow, controller: &RefCell<Controller>, gauges: &telemetry::Panel, act: Act) {
    println!("[ui] wheel buttons: {act:?}");
    match act {
        Act::Nothing => {}
        Act::NextPage | Act::PreviousPage if drives_setting::gauges_page() => controller.borrow_mut().turn_gauges(ui, act == Act::NextPage),
        Act::NextPage | Act::PreviousPage => gauges.turn(act == Act::NextPage),
        Act::PlayPause => controller.borrow_mut().media(MediaControl::PlayPause),
        Act::NextTrack => controller.borrow_mut().media(MediaControl::Next),
        Act::PreviousTrack => controller.borrow_mut().media(MediaControl::Prev),
        // (core knows whether one rings or goes on)
        Act::Call => {
            if let Some(core) = &controller.borrow().core {
                core.act(Action::AnswerOrEndCall);
            }
        }
        Act::Lap => controller.borrow_mut().drives.lap(std::time::Instant::now()),
        // (as the knob's own Home: what is open there decides)
        Act::Home => {
            if let Err(e) = tap(ui, "Home") {
                println!("[ui] wheel buttons: {e}");
            }
        }
    }
}

/// Asks for the messages the car's decoder needs now, if there is one.
fn ask_car(asker: &mut cardata::Asker, car: &Option<Box<dyn cardata::Decoder>>, wheel: &wheel::Wheel, gauges: &telemetry::Panel, holds: Holds, c: &Controller) {
    // (a made-up panel may stand on an MCU that knows nothing of this)
    if telemetry_setting::demo() {
        return;
    }
    if !telemetry_setting::mcu_ready() {
        return asker.stop();
    }
    if let Some(car) = car {
        // (the page of them is settings', and stays open under what lies over it)
        let up = gauges.wanted() || c.drive_pages.gauge_stop().is_some();
        let (chosen, drives) = (telemetry_setting::wheel_buttons(), c.drives.listens());
        let now = std::time::Instant::now();
        asker.follow(cardata::Wish {
            list: car.list(cardata::For { gauges: up, buttons: wheel::wanted(&chosen, wheel.open, holds), drives }, now),
            buttons: if holds == Holds::None { Vec::new() } else { wheel.held(&chosen, car.button_bits(holds), now) },
            quiet: false,
        });
    }
}

/// Where the gauges are to be: beside CarPlay or Android Auto on the driver's side, on Home at
/// the right, once it has made room for them ([`make_room`]).
fn telemetry_wanted(ui: &AppWindow, c: &Controller, reversing: bool) -> Option<telemetry_setting::Side> {
    if !telemetry_setting::on() || HOLD.with(Cell::get) {
        return None;
    }
    if home_is_clear(ui, c, reversing) {
        return (ui.get_home_gauges() > 0.0).then_some(telemetry_setting::Side::Right);
    }
    // Android Auto is told of the panel's room too (`content_insets`, livi-aa-stack).
    let phone = matches!(c.state["sessions"]["active"].as_str(), Some("carplay" | "androidauto"));
    let beside = phone && page_is_blank(ui, c, reversing);
    beside.then(|| telemetry_setting::room(&c.state["config"])).flatten()
}

/// Home keeps the gauges' room free for as long as they are switched on, also
/// while something lies over it. Only on the wide screen.
fn make_room(ui: &AppWindow, usable: bool) {
    let window = ui.window();
    let on = usable && telemetry_setting::on() && ui.global::<Ui>().get_gauges_beside();
    let room = if on { telemetry_setting::WIDTH as f32 / window.scale_factor() } else { 0.0 };
    if ui.get_home_gauges() != room {
        ui.set_home_gauges(room);
    }
}

/// `--core`: the flip to the phone's picture without a full-screen software
/// frame. When the page up is blank (`page_is_blank`) the display gets the
/// all-hole frame as one run of zeros and the renderer is not asked for
/// anything: it would draw the page's nothing over the whole screen, 0.3-0.4 s
/// of wall time on the unit while the first pictures are decoded. The renderer
/// keeps what changed meanwhile; the frame after the page stops being blank is
/// drawn and written whole again (`UNWRITTEN`). Returns whether the frame was
/// taken care of here.
fn flip_blank(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
    let blank = !HOLD.with(Cell::get)
        && HOLES.with(Cell::get)
        && FRAMEBUFFER.with(|fb| fb.borrow().is_some())
        && page_is_blank(ui, c, reversing);
    let was = BLANK.with(|b| b.replace(blank));
    if !blank {
        if was {
            UNWRITTEN.with(|u| u.set(true));
        }
        return false;
    }
    if !was {
        let started = std::time::Instant::now();
        // (a banner that was up stays up)
        let written = FRAMEBUFFER.with(|fb| fb.borrow().as_ref().map(|fb| fb.write_holes().and_then(|()| write_banner(fb))));
        if !matches!(written, Some(Ok(()))) {
            // Not written: the ordinary frame does it.
            BLANK.with(|b| b.set(false));
            return false;
        }
        UNWRITTEN.with(|u| u.set(true));
        if frame_log::enabled() {
            frame_log::reason("blank-flip");
            let now = frame_log::thread_usage();
            let (w, h) = FRAMEBUFFER.with(|fb| {
                fb.borrow().as_ref().map_or((0, 0), |f| (f.var.xres as usize, f.var.yres as usize))
            });
            frame_log::line(0, (now, now), started.elapsed().as_micros() as u32, w * h, 1, false);
        }
    }
    true
}

/// The car's warnings over whatever page is up, beside the gauges' room if they
/// have one. The renderer knows nothing of them: a frame of its own is written
/// around the banner ([`write_around`]).
fn show_warnings(warnings: &mut notice::Notice, c: &Controller) {
    use telemetry_setting::{Side, WIDTH, on, room};
    let now = std::time::Instant::now();
    let area = FRAMEBUFFER.with(|fb| {
        let full = fb.borrow().as_ref()?.var.xres as usize;
        let panel = WIDTH as usize;
        let side = room(&c.state["config"]).filter(|_| on() && full > 2 * panel);
        Some(match side {
            Some(Side::Left) => (panel, full - panel),
            Some(Side::Right) => (0, full - panel),
            None => (0, full),
        })
    });
    let Some(area) = area else { return };
    // (at most: the old one goes, and the next one)
    for _ in 0..2 {
        match warnings.step(area, now) {
            None => return,
            Some(notice::Draw::Banner(place, pixels)) => put_up(place, pixels),
            Some(notice::Draw::Gone) => take_down(),
        }
        if !warnings.owes() {
            return;
        }
    }
}

/// The camera's picture is up, which nothing covers: what is waiting waits.
fn put_away(warnings: &mut notice::Notice) {
    warnings.covered(std::time::Instant::now());
    take_down();
}

fn put_up(place: notice::Place, pixels: Vec<PremultipliedRgbaColor>) {
    BANNER.with(|b| *b.borrow_mut() = Some((place, pixels)));
    said(FRAMEBUFFER.with(|fb| fb.borrow().as_ref().map_or(Ok(()), write_banner)));
}

/// What the page has there again, or holes on the blank one.
fn take_down() {
    let Some(((x, y, w, h), _)) = BANNER.with(|b| b.borrow_mut().take()) else { return };
    said(FRAMEBUFFER.with(|fb| {
        let fb = fb.borrow();
        let Some(fb) = fb.as_ref() else { return Ok(()) };
        if BLANK.with(Cell::get) {
            return fb.write_block(&vec![PremultipliedRgbaColor::default(); w * h], x, y, w, h);
        }
        SHADOW.with(|s| match s.borrow().len() == (fb.var.xres * fb.var.yres) as usize {
            true => fb.write_rect(&s.borrow(), x, y, w, h),
            false => Ok(()),
        })
    }));
}

fn said(written: std::io::Result<()>) {
    if let Err(e) = written {
        eprintln!("openp2000-ui: a car warning: {e}");
    }
}

/// The banner on the blank page or a drawn one: its round corners show the page.
fn write_banner(fb: &LinuxFramebuffer) -> std::io::Result<()> {
    let Some(place) = BANNER.with(|b| b.borrow().as_ref().map(|b| b.0)) else { return Ok(()) };
    if BLANK.with(Cell::get) || SHADOW.with(|s| s.borrow().len() != (fb.var.xres * fb.var.yres) as usize) {
        let (x, y, w, h) = place;
        return BANNER.with(|b| b.borrow().as_ref().map_or(Ok(()), |b| fb.write_block(&b.1, x, y, w, h)));
    }
    SHADOW.with(|s| write_around(fb, &s.borrow(), place))
}

/// One rectangle of the frame, with the banner over it where they meet: it is
/// never written without, or it would flicker.
fn write_around(fb: &LinuxFramebuffer, pixels: &[PremultipliedRgbaColor], (x, y, w, h): notice::Place) -> std::io::Result<()> {
    BANNER.with(|b| {
        let b = b.borrow();
        let Some(((bx, by, bw, bh), banner)) = b.as_ref().filter(|((bx, by, bw, bh), _)| {
            *bx < x + w && x < bx + bw && *by < y + h && y < by + bh
        }) else {
            return fb.write_rect(pixels, x, y, w, h);
        };
        let width = fb.var.xres as usize;
        let (top, end) = (y.max(*by), (y + h).min(by + bh));
        let (left, right) = (x.max(*bx), (x + w).min(bx + bw));
        let mut both = Vec::with_capacity(w * (end - top));
        for row in top..end {
            let start = both.len();
            both.extend_from_slice(&pixels[row * width + x..][..w]);
            for at in left..right {
                let over = banner[(row - by) * bw + at - bx];
                if over.alpha > 0 {
                    both[start + at - x] = over;
                }
            }
        }
        if top > y {
            fb.write_rect(pixels, x, y, w, top - y)?;
        }
        fb.write_block(&both, x, top, w, end - top)?;
        if y + h > end {
            fb.write_rect(pixels, x, end, w, y + h - end)?;
        }
        Ok(())
    })
}

/// `--core`: whether transparent pixels are holes for the video from now on.
/// Only the page that shows the phone is one. Any other page is opaque as a
/// whole, also where it draws nothing, or the video of a session running
/// behind the UI would show there. A change rewrites the whole frame, since
/// pixels that are transparent before and after are not redrawn.
fn show_video_through(on: bool) {
    if HOLES.with(|h| h.replace(on)) != on {
        UNWRITTEN.with(|u| u.set(true));
    }
}

// Linux UAPI layouts from include/uapi/linux/fb.h. c_ulong deliberately follows
// the target ABI, so FBIOGET_FSCREENINFO works on both ARM32 and ARM64 guests.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct FbBitfield {
    offset: u32,
    length: u32,
    msb_right: u32,
}
#[derive(Default)]
#[repr(C)]
struct FbVar {
    xres: u32,
    yres: u32,
    xres_virtual: u32,
    yres_virtual: u32,
    xoffset: u32,
    yoffset: u32,
    bits_per_pixel: u32,
    grayscale: u32,
    red: FbBitfield,
    green: FbBitfield,
    blue: FbBitfield,
    transp: FbBitfield,
    nonstd: u32,
    activate: u32,
    height: u32,
    width: u32,
    accel_flags: u32,
    pixclock: u32,
    left_margin: u32,
    right_margin: u32,
    upper_margin: u32,
    lower_margin: u32,
    hsync_len: u32,
    vsync_len: u32,
    sync: u32,
    vmode: u32,
    rotate: u32,
    colorspace: u32,
    reserved: [u32; 4],
}
#[derive(Default)]
#[repr(C)]
struct FbFix {
    id: [u8; 16],
    smem_start: libc::c_ulong,
    smem_len: u32,
    kind: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    line_length: u32,
    mmio_start: libc::c_ulong,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}

/// The display's memory, or a file's in its place, as this process sees it.
struct FbMemory {
    at: *mut u8,
    len: usize,
}
impl FbMemory {
    /// `None` if it cannot be mapped: then rows are written with a system call each.
    fn map(file: &std::fs::File, len: usize) -> Option<Self> {
        use std::os::fd::AsRawFd;
        // SAFETY: a new shared mapping of an open file; the kernel refuses what it does not have.
        let at = unsafe {
            let access = libc::PROT_READ | libc::PROT_WRITE;
            libc::mmap(std::ptr::null_mut(), len, access, libc::MAP_SHARED, file.as_raw_fd(), 0)
        };
        (at != libc::MAP_FAILED).then_some(Self { at: at.cast(), len })
    }
    fn write(&self, bytes: &[u8], offset: usize) {
        assert!(offset <= self.len && bytes.len() <= self.len - offset);
        // SAFETY: within the mapping (checked above), which is no Rust object.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.at.add(offset), bytes.len()) };
    }
}
impl Drop for FbMemory {
    fn drop(&mut self) {
        // SAFETY: the mapping made in `map`.
        unsafe { libc::munmap(self.at.cast(), self.len) };
    }
}

/// One pixel for the display in its usual layout (blue, green, red, alpha), as
/// `visible` says it. Without a branch, so that the compiler does several at once.
#[inline(always)]
fn bgra(p: &PremultipliedRgbaColor, holes: bool, over_video: bool) -> [u8; 4] {
    let v = u32::from_le_bytes([p.red, p.green, p.blue, p.alpha]);
    let turned = 0xff00_0000 | (v & 0xff) << 16 | v & 0xff00 | v >> 16 & 0xff;
    let floor = u32::from_le_bytes([KEY_FLOOR, KEY_FLOOR, KEY_FLOOR, 0xff]);
    let above = !u32::from_le_bytes([KEY_FLOOR - 1, KEY_FLOOR - 1, KEY_FLOOR - 1, 0xff]);
    let shown = if over_video & (v & above == 0) { floor } else { turned };
    (if holes & (v >> 24 == 0) { 0 } else { shown }).to_le_bytes()
}

struct LinuxFramebuffer {
    file: std::fs::File,
    var: FbVar,
    fix: FbFix,
    memory: Option<FbMemory>,
}
impl LinuxFramebuffer {
    #[cfg(target_os = "linux")]
    fn open(path: &Path, width: u32, height: u32) -> Result<Self, Box<dyn std::error::Error>> {
        use std::os::fd::AsRawFd;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        let mut var = FbVar::default();
        let mut fix = FbFix::default();
        // Read-only ioctls: never change global display mode, pan or blank it.
        if unsafe { libc::ioctl(file.as_raw_fd(), 0x4600, &mut var) } < 0
            || unsafe { libc::ioctl(file.as_raw_fd(), 0x4602, &mut fix) } < 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        if var.xres != width || var.yres != height {
            return Err(format!(
                "framebuffer {}x{} differs from requested {width}x{height}",
                var.xres, var.yres
            )
            .into());
        }
        if fix.kind != 0
            || fix.visual != 2
            || var.grayscale != 0
            || var.nonstd != 0
            || !matches!(var.bits_per_pixel, 16 | 24 | 32)
        {
            return Err(
                "unsupported framebuffer format: expected packed truecolor16/24/32bpp".into(),
            );
        }
        let mut used = 0u32;
        for (channel, required) in [
            (var.red, true),
            (var.green, true),
            (var.blue, true),
            (var.transp, false),
        ] {
            if channel.msb_right != 0
                || channel.length > 8
                || (required && channel.length == 0)
                || channel.offset + channel.length > var.bits_per_pixel
            {
                return Err("unsupported framebuffer color bitfield".into());
            }
            let mask = if channel.length == 0 {
                0
            } else {
                ((1u32 << channel.length) - 1) << channel.offset
            };
            if used & mask != 0 {
                return Err("overlapping framebuffer bitfields".into());
            }
            used |= mask;
        }
        let pixel_bytes = u64::from(var.bits_per_pixel / 8);
        let row_end = u64::from(var.xoffset + width) * pixel_bytes;
        let end = u64::from(var.yoffset + height - 1) * u64::from(fix.line_length) + row_end;
        if row_end > u64::from(fix.line_length) || end > u64::from(fix.smem_len) {
            return Err("framebuffer stride/offset exceeds mapped storage".into());
        }
        let memory = FbMemory::map(&file, end as usize);
        if memory.is_none() {
            println!("openp2000-ui: the framebuffer cannot be mapped: {}", std::io::Error::last_os_error());
        }
        Ok(Self { file, var, fix, memory })
    }
    #[cfg(not(target_os = "linux"))]
    fn open(_path: &Path, _width: u32, _height: u32) -> Result<Self, Box<dyn std::error::Error>> {
        Err("--framebuffer requires Linux".into())
    }
    /// Writes registers of the LCD controller (physical address, value) through the ARK driver.
    /// A plain file (`raw`) has none.
    fn set_registers(&self, values: &[(u32, u32)]) -> std::io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            /// ARKFB_SET_REG_VALUE, _IOW('O', 47, struct ark_disp_reg { u32 addr, value })
            const SET_REG_VALUE: u32 = 0x4008_4f2f;
            for &(addr, value) in values {
                let mut reg = [addr, value];
                if self.file.metadata()?.is_file() {
                    continue;
                }
                if unsafe { libc::ioctl(self.file.as_raw_fd(), SET_REG_VALUE as _, reg.as_mut_ptr()) } < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = values;
        Ok(())
    }
    /// A plain file as a 32-bit framebuffer (blue, green, red, alpha), one
    /// row after the other with no padding. Existing contents are kept.
    fn raw(path: &Path, width: u32, height: u32) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let len = u64::from(width) * u64::from(height) * 4;
        if file.metadata()?.len() < len {
            file.set_len(len)?;
        }
        let field = |offset| FbBitfield {
            offset,
            length: 8,
            msb_right: 0,
        };
        Ok(Self {
            memory: FbMemory::map(&file, len as usize),
            file,
            var: FbVar {
                xres: width,
                yres: height,
                bits_per_pixel: 32,
                red: field(16),
                green: field(8),
                blue: field(0),
                transp: field(24),
                ..Default::default()
            },
            fix: FbFix {
                line_length: width * 4,
                ..Default::default()
            },
        })
    }
    fn put(&self, bytes: &[u8], offset: u64) -> std::io::Result<()> {
        use std::os::unix::fs::FileExt;
        match &self.memory {
            Some(memory) => {
                memory.write(bytes, offset as usize);
                Ok(())
            }
            None => self.file.write_all_at(bytes, offset),
        }
    }
    #[cfg(test)]
    fn write(&self, pixels: &[PremultipliedRgbaColor]) -> std::io::Result<()> {
        let width = self.var.xres as usize;
        self.write_rect(pixels, 0, 0, width, pixels.len() / width)
    }
    /// The whole display as holes: zeros, in one pass over the file's rows
    /// (the bytes of `write_rect` for a frame of alpha 0 under `HOLES`).
    fn write_holes(&self) -> std::io::Result<()> {
        let bytes = (self.var.bits_per_pixel / 8) as usize;
        let row = vec![0u8; self.var.xres as usize * bytes];
        for y in 0..self.var.yres as u64 {
            let offset = (u64::from(self.var.yoffset) + y) * u64::from(self.fix.line_length)
                + u64::from(self.var.xoffset) * bytes as u64;
            self.put(&row, offset)?;
        }
        Ok(())
    }
    /// Convert and write one rectangle of a full-frame pixel slice.
    fn write_rect(
        &self,
        pixels: &[PremultipliedRgbaColor],
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> std::io::Result<()> {
        let width = self.var.xres as usize;
        self.write_lines(|line| &pixels[(y + line) * width + x..][..w], x, y, w, h)
    }
    /// The same for pixels that are the rectangle's own.
    fn write_block(&self, pixels: &[PremultipliedRgbaColor], x: usize, y: usize, w: usize, h: usize) -> std::io::Result<()> {
        if x + w > self.var.xres as usize || y + h > self.var.yres as usize {
            return Err(std::io::Error::other("outside the screen"));
        }
        self.write_lines(|line| &pixels[line * w..][..w], x, y, w, h)
    }
    fn write_lines<'a>(
        &self,
        of: impl Fn(usize) -> &'a [PremultipliedRgbaColor],
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> std::io::Result<()> {
        let bytes = (self.var.bits_per_pixel / 8) as usize;
        let component = |v: u8, b: FbBitfield| -> u32 {
            if b.length == 0 {
                0
            } else {
                ((u32::from(v) * ((1u32 << b.length) - 1) + 127) / 255) << b.offset
            }
        };
        // Bits no declared channel covers are written as ones. The ARK1668
        // LCD driver reports 32bpp without a transparency field while its OSD
        // layer blends per-pixel alpha from that byte, so zeros there made
        // the whole UI invisible on the P2000 panel (2026-11-22).
        let field = |b: FbBitfield| -> u32 {
            if b.length == 0 { 0 } else { (((1u64 << b.length) - 1) as u32) << b.offset }
        };
        let all = ((1u64 << self.var.bits_per_pixel) - 1) as u32;
        let padding = all
            & !(field(self.var.red) | field(self.var.green) | field(self.var.blue) | field(self.var.transp));
        // The common 32-bit layout (blue, green, red, then alpha or padding)
        // needs no per-channel scaling.
        let bgrx = bytes == 4
            && (self.var.red.offset, self.var.red.length) == (16, 8)
            && (self.var.green.offset, self.var.green.length) == (8, 8)
            && (self.var.blue.offset, self.var.blue.length) == (0, 8)
            && (self.var.transp.length == 0
                || (self.var.transp.offset, self.var.transp.length) == (24, 8));
        // `--core`: a pixel nothing was drawn on (alpha 0, as on the page that
        // shows the phone) is written as zeros. On the ARK OSD layer that is
        // transparent both by its alpha byte and by the black colour key, so
        // the video layer under it shows.
        let holes = HOLES.with(Cell::get);
        let over_video = OVER_VIDEO.with(Cell::get);
        let mut row = vec![0u8; w * bytes];
        for line_y in y..y + h {
            let line = of(line_y - y);
            if bgrx {
                for (out, p) in row.as_chunks_mut::<4>().0.iter_mut().zip(line) {
                    *out = bgra(p, holes, over_video);
                }
            } else {
                for (out, p) in row.chunks_exact_mut(bytes).zip(line) {
                    let value = match visible(p, holes, over_video) {
                        None => 0,
                        Some((red, green, blue)) => {
                            component(red, self.var.red)
                                | component(green, self.var.green)
                                | component(blue, self.var.blue)
                                | component(255, self.var.transp)
                                | padding
                        }
                    };
                    out.copy_from_slice(&value.to_le_bytes()[..bytes]);
                }
            }
            let offset = (u64::from(self.var.yoffset) + line_y as u64)
                * u64::from(self.fix.line_length)
                + (u64::from(self.var.xoffset) + x as u64) * bytes as u64;
            self.put(&row, offset)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod framebuffer_tests {
    use super::*;

    #[test]
    fn the_frame_log_is_off_by_default_and_says_one_line_per_frame() {
        // Nothing turns it on but OPENP2000_FRAME_LOG (`main`).
        assert!(!frame_log::enabled());
        let usage = ((5_000, 7), (6_100, 9));
        let line = frame_log::format(12.3456, "core-state", 1234, usage, 210, 60_180, 3, false);
        assert_eq!(
            line,
            "frame up=12.346 reason=core-state render_us=1234 cpu_us=1100 majflt=2 write_us=210 px=60180 rects=3"
        );
        let held = frame_log::format(5.0, "first", 10, ((0, 0), (0, 0)), 0, 614_400, 1, true);
        assert!(held.ends_with("px=614400 rects=1 held"), "{held}");
        // The thread's own counters only move forward.
        let (a, b) = (frame_log::thread_usage(), frame_log::thread_usage());
        assert!(b.0 >= a.0 && b.1 >= a.1);
    }

    #[test]
    fn the_frame_log_names_a_late_or_slow_pass_and_a_long_quiet() {
        let none = frame_log::Detail::default();
        // A quiet loop prints nothing.
        assert_eq!(frame_log::pass_line(1.0, "spinner", 100, Some(100), 3, 0, 900, 0, &none), None);
        assert_eq!(frame_log::pass_line(1.0, "input", 4000, None, 3, 0, 900, 0, &none), None, "waiting is not slow");
        // Woken 2.6 s after it meant to, with the thread's CPU nearly idle:
        // it was not scheduled.
        assert_eq!(
            frame_log::pass_line(22.6, "spinner", 2700, Some(100), 2, 0, 400, 0, &none).as_deref(),
            Some("pass up=22.600 msg=spinner waited_ms=2700 due_ms=100 late_ms=2600 work_ms=2 core_ms=0 cpu_us=400 majflt=0 state_ms=0 cover_ms=0 cover_worker_ms=- settings_ms=0 tail_ms=0")
        );
        // Slow work, of which the calls to core took the time.
        let blocked = frame_log::pass_line(5.0, "input", 1, None, 900, 880, 100, 2, &none).unwrap();
        assert!(blocked.contains("late_ms=- work_ms=900 core_ms=880"), "{blocked}");
        assert!(frame_log::pass_line(5.0, "core-seen", 1, None, 1, 25, 0, 0, &none).is_some());
        // Where a slow pass spent its time (the detail names it).
        let slow = frame_log::Detail {
            state_us: 12_400,
            cover_us: 800,
            cover_worker_ms: Some(3_300),
            settings_us: 55_000,
            tail_us: 2_000,
        };
        let line = frame_log::pass_line(23.8, "core-state", 5, None, 80, 0, 90_000, 0, &slow).unwrap();
        assert!(
            line.ends_with(" state_ms=12 cover_ms=0 cover_worker_ms=3300 settings_ms=55 tail_ms=2"),
            "{line}"
        );
        // The gap before a frame.
        assert_eq!(frame_log::gap_line(1.0, Duration::from_millis(399)), None);
        assert_eq!(
            frame_log::gap_line(22.778, Duration::from_millis(2774)).as_deref(),
            Some("frame-gap up=22.778 ms=2774")
        );
    }

    #[test]
    fn the_wifi_switchs_answer_is_said_in_one_line() {
        assert_eq!(wifi_text("applied", "5 GHz"), "Wi-Fi now runs on 5 GHz. A phone may need a moment to find it again.");
        assert_eq!(wifi_text("unchanged", "2.4 GHz"), "Wi-Fi already runs on 2.4 GHz.");
        assert_eq!(
            wifi_text("later a phone is on the Wi-Fi", "5 GHz"),
            "Wi-Fi changes to 5 GHz at the next start: a phone is on the Wi-Fi."
        );
        assert_eq!(
            wifi_text("failed the access point stayed on 2.4 GHz", "5 GHz"),
            "Wi-Fi could not switch to 5 GHz now. The next start tries again."
        );
        assert_eq!(wifi_text("", "5 GHz"), "Wi-Fi changes to 5 GHz at the next start.", "no tool, no answer");
    }

    /// Drawn several at once, a pixel is what `visible` says it is.
    #[test]
    fn a_pixel_for_the_display_is_the_visible_one() {
        let some = [0u8, 1, 3, 4, 5, 127, 252, 255];
        for i in 0..some.len().pow(3) * 4 {
            let (red, green, blue) = (some[i % 8], some[i / 8 % 8], some[i / 64 % 8]);
            let alpha = [0, 1, 254, 255][i / 512];
            let p = PremultipliedRgbaColor { red, green, blue, alpha };
            for (holes, over_video) in [(false, false), (false, true), (true, false), (true, true)] {
                let said = visible(&p, holes, over_video).map_or([0; 4], |(r, g, b)| [b, g, r, 0xff]);
                assert_eq!(bgra(&p, holes, over_video), said, "{p:?} {holes} {over_video}");
            }
        }
    }

    /// The display's memory gets the bytes that system calls would write, and no others.
    #[test]
    fn a_mapped_framebuffer_is_written_like_a_file() {
        let dir = std::env::temp_dir().join(format!("openp2000-fb-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (width, height) = (40usize, 9usize);
        let pixels: Vec<_> = (0..width * height)
            .map(|i| PremultipliedRgbaColor { red: i as u8, green: (i / 3) as u8, blue: (i * 7) as u8, alpha: 255 })
            .collect();
        let files = [true, false].map(|mapped| {
            let path = dir.join(format!("{mapped}"));
            std::fs::write(&path, vec![0x5a; width * height * 4]).unwrap();
            let mut fb = LinuxFramebuffer::raw(&path, width as u32, height as u32).unwrap();
            assert!(fb.memory.is_some());
            if !mapped {
                fb.memory = None;
            }
            for (x, y, w, h) in [(3, 2, 11, 4), (39, 8, 1, 1), (0, 0, 40, 1)] {
                fb.write_rect(&pixels, x, y, w, h).unwrap();
            }
            let some = std::fs::read(&path).unwrap();
            fb.write_holes().unwrap();
            assert!(std::fs::read(&path).unwrap().iter().all(|b| *b == 0));
            some
        });
        assert_eq!(files[0], files[1]);
        assert_eq!(files[0][(5 * width + 20) * 4..][..4], [0x5a; 4]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unpainted_edge_is_found_at_every_side() {
        let (width, height) = (30usize, 20usize);
        let paint = PremultipliedRgbaColor { alpha: 255, ..Default::default() };
        let rect = (5, 4, 12, 9);
        for y in 0..height {
            for x in 0..width {
                let mut pixels = vec![paint; width * height];
                pixels[y * width + x].alpha = 0;
                let inside = (5..17).contains(&x) && (4..13).contains(&y);
                let deep = (7..15).contains(&x) && (6..11).contains(&y);
                assert_eq!(unpainted_edge(&pixels, width, rect), inside && !deep, "{x} {y}");
            }
        }
        assert!(!unpainted_edge(&vec![paint; width * height], width, (0, 0, width, height)));
        let mut narrow = vec![paint; width * height];
        narrow[8 * width + 7].alpha = 0;
        assert!(unpainted_edge(&narrow, width, (6, 4, 3, 9)));
    }

    #[test]
    fn linux_framebuffer_uapi_layouts_follow_target_word_size() {
        assert_eq!(std::mem::size_of::<FbBitfield>(), 12);
        assert_eq!(std::mem::size_of::<FbVar>(), 160);
        assert_eq!(
            std::mem::size_of::<FbFix>(),
            if std::mem::size_of::<libc::c_ulong>() == 8 {
                80
            } else {
                68
            }
        );
    }

    #[test]
    fn framebuffer_writes_honor_visible_offset_stride_and_rgb565_fields() {
        let path = std::env::temp_dir().join(format!("openp2000-fb-{}.bin", std::process::id()));
        std::fs::write(&path, [0xcc; 64]).unwrap();
        let fb = LinuxFramebuffer {
            memory: None,
            file: std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap(),
            var: FbVar {
                xres: 2,
                yres: 2,
                xoffset: 1,
                yoffset: 1,
                bits_per_pixel: 16,
                red: FbBitfield {
                    offset: 11,
                    length: 5,
                    msb_right: 0,
                },
                green: FbBitfield {
                    offset: 5,
                    length: 6,
                    msb_right: 0,
                },
                blue: FbBitfield {
                    offset: 0,
                    length: 5,
                    msb_right: 0,
                },
                ..Default::default()
            },
            fix: FbFix {
                line_length: 12,
                ..Default::default()
            },
        };
        fb.write(&[
            PremultipliedRgbaColor {
                red: 255,
                green: 0,
                blue: 0,
                alpha: 255,
            },
            PremultipliedRgbaColor {
                red: 0,
                green: 255,
                blue: 0,
                alpha: 255,
            },
            PremultipliedRgbaColor {
                red: 0,
                green: 0,
                blue: 255,
                alpha: 255,
            },
            PremultipliedRgbaColor {
                red: 255,
                green: 255,
                blue: 255,
                alpha: 255,
            },
        ])
        .unwrap();
        let actual = std::fs::read(&path).unwrap();
        let mut expected = [0xcc; 64];
        expected[14..18].copy_from_slice(&[0x00, 0xf8, 0xe0, 0x07]);
        expected[26..30].copy_from_slice(&[0x1f, 0x00, 0xff, 0xff]);
        assert_eq!(actual, expected);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn with_core_untouched_pixels_are_holes_for_the_video_layer() {
        let path = std::env::temp_dir().join(format!("openp2000-fb-holes-{}.bin", std::process::id()));
        std::fs::write(&path, [0xcc; 8]).unwrap();
        let field = |offset| FbBitfield {
            offset,
            length: 8,
            msb_right: 0,
        };
        let fb = LinuxFramebuffer {
            memory: None,
            file: std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap(),
            var: FbVar {
                xres: 2,
                yres: 1,
                bits_per_pixel: 32,
                red: field(16),
                green: field(8),
                blue: field(0),
                ..Default::default()
            },
            fix: FbFix {
                line_length: 8,
                ..Default::default()
            },
        };
        let frame = [
            PremultipliedRgbaColor::default(),
            PremultipliedRgbaColor {
                red: 1,
                green: 2,
                blue: 3,
                alpha: 255,
            },
        ];
        // Without --core every pixel is opaque, as the stand-alone UI needs.
        fb.write(&frame).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [0, 0, 0, 0xff, 3, 2, 1, 0xff]);
        HOLES.with(|h| h.set(true));
        fb.write(&frame).unwrap();
        HOLES.with(|h| h.set(false));
        assert_eq!(std::fs::read(&path).unwrap(), [0, 0, 0, 0, 3, 2, 1, 0xff]);
        // Over the video, opaque pixels on the colour key are raised off it;
        // a hole stays a hole only while the phone's page is up.
        OVER_VIDEO.with(|o| o.set(true));
        fb.write(&frame).unwrap();
        let written = std::fs::read(&path).unwrap();
        assert_eq!(written, [4, 4, 4, 0xff, 4, 4, 4, 0xff]);
        HOLES.with(|h| h.set(true));
        fb.write(&frame).unwrap();
        HOLES.with(|h| h.set(false));
        OVER_VIDEO.with(|o| o.set(false));
        assert_eq!(std::fs::read(&path).unwrap(), [0, 0, 0, 0, 4, 4, 4, 0xff]);
        std::fs::remove_file(path).unwrap();
    }

    /// The integer BT.601 conversion a display controller typically uses,
    /// with and without rounding.
    fn ycbcr(r: u8, g: u8, b: u8, round: i32) -> (i32, i32, i32) {
        let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
        (
            ((66 * r + 129 * g + 25 * b + round) >> 8) + 16,
            ((-38 * r - 74 * g + 112 * b + round) >> 8) + 128,
            ((112 * r - 94 * g - 18 * b + round) >> 8) + 128,
        )
    }

    #[test]
    fn opaque_pixels_over_the_video_stay_off_the_black_colour_key() {
        let key = (16, 128, 128);
        let px = |red, green, blue, alpha| PremultipliedRgbaColor {
            red,
            green,
            blue,
            alpha,
        };
        // Pure black and its neighbours do sit on the key as rendered.
        assert_eq!(ycbcr(0, 0, 0, 128), key);
        assert_eq!(ycbcr(1, 1, 1, 0), key);
        assert_eq!(ycbcr(0, 0, 1, 128), key);
        // No opaque pixel does once written, whatever was rendered.
        for red in 0..=8 {
            for green in 0..=8 {
                for blue in 0..=8 {
                    let (r, g, b) = visible(&px(red, green, blue, 255), true, true).unwrap();
                    for round in [0, 128] {
                        assert_ne!(ycbcr(r, g, b, round), key, "{red} {green} {blue}");
                    }
                    // Colours at or above the floor are written unchanged.
                    if red >= KEY_FLOOR || green >= KEY_FLOOR || blue >= KEY_FLOOR {
                        assert_eq!((r, g, b), (red, green, blue));
                    }
                }
            }
        }
        // A transparent pixel is a hole only on the phone's page; elsewhere
        // it is opaque, and off the key as well.
        assert_eq!(visible(&px(0, 0, 0, 0), true, true), None);
        assert_eq!(visible(&px(0, 0, 0, 0), false, true), Some((4, 4, 4)));
        // Stand-alone (no video below): pixels are written as rendered.
        assert_eq!(visible(&px(0, 0, 0, 255), false, false), Some((0, 0, 0)));
        assert_eq!(visible(&px(0, 0, 0, 0), false, false), Some((0, 0, 0)));
    }

    #[test]
    fn a_cleared_pixel_row_or_column_is_found_and_an_empty_area_is_not() {
        let flags = [true, false, true, true, false, true, true, true];
        assert_eq!(thin_runs(&flags, 2), [(0, 1), (2, 2)]);
        assert_eq!(thin_runs(&[false, false, true], 2), [(2, 1)]);
        assert_eq!(thin_runs(&[], 2), []);

        let (width, height) = (8, 6);
        let opaque = PremultipliedRgbaColor {
            red: 9,
            green: 9,
            blue: 9,
            alpha: 255,
        };
        let all = [(0, 0, width, height)];
        let mut frame = vec![opaque; width * height];
        assert_eq!(seams(&frame, width, height, &all), []);
        // The seam under the top bar: one whole row, redrawn with its neighbours.
        frame[3 * width..4 * width].fill(PremultipliedRgbaColor::default());
        assert_eq!(seams(&frame, width, height, &all), [(0, 2, width, 3)]);
        // Only what this frame repainted is looked at.
        assert_eq!(seams(&frame, width, height, &[(0, 0, width, 3)]), []);
        // At the edge of the frame the strip is clipped.
        frame.fill(opaque);
        frame[5 * width..].fill(PremultipliedRgbaColor::default());
        assert_eq!(seams(&frame, width, height, &all), [(0, 4, width, 2)]);
        // A column.
        frame.fill(opaque);
        for row in 0..height {
            frame[row * width] = PremultipliedRgbaColor::default();
        }
        assert_eq!(seams(&frame, width, height, &all), [(0, 0, 2, height)]);
        // An area a page leaves empty is no seam.
        frame.fill(opaque);
        frame[2 * width..5 * width].fill(PremultipliedRgbaColor::default());
        assert_eq!(seams(&frame, width, height, &all), []);
    }

    #[test]
    fn switching_holes_on_or_off_rewrites_the_whole_frame() {
        UNWRITTEN.with(|u| u.set(false));
        show_video_through(false);
        assert!(!UNWRITTEN.with(Cell::get), "no change, nothing to rewrite");
        show_video_through(true);
        assert!(UNWRITTEN.with(|u| u.replace(false)));
        show_video_through(true);
        assert!(!UNWRITTEN.with(Cell::get));
        show_video_through(false);
        assert!(UNWRITTEN.with(|u| u.replace(false)));
    }

    #[test]
    fn a_raw_framebuffer_file_is_bgra_rows_and_keeps_what_was_there() {
        let name = format!("openp2000-fb-raw-{}.bin", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, [0xaa; 6]).unwrap();
        let fb = LinuxFramebuffer::raw(&path, 2, 2).unwrap();
        let mut expected = vec![0u8; 16];
        expected[..6].fill(0xaa);
        // Grown to the frame's size, not cleared.
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        let mut frame = [PremultipliedRgbaColor::default(); 4];
        frame[3] = PremultipliedRgbaColor {
            red: 1,
            green: 2,
            blue: 3,
            alpha: 255,
        };
        // Only the rectangle asked for is written: the last pixel.
        fb.write_rect(&frame, 1, 1, 1, 1).unwrap();
        expected[12..].copy_from_slice(&[3, 2, 1, 0xff]);
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod list_render_tests {
    use super::*;

    const W: usize = 1280;
    const H: usize = 480;

    /// One frame as the `--core` loop draws it on the unit (a reused buffer,
    /// only what changed): the pixels drawn, 0 when nothing was.
    fn frame(window: &MinimalSoftwareWindow, pixels: &mut [PremultipliedRgbaColor]) -> u32 {
        advance(16);
        let mut drawn = 0;
        window.draw_if_needed(|r| {
            drawn = r
                .render(pixels, W)
                .iter()
                .map(|(_, s)| s.width * s.height)
                .sum();
        });
        drawn
    }

    /// The same screen drawn whole into a new buffer (the next partial
    /// frame is then a whole one again).
    fn whole(window: &MinimalSoftwareWindow) -> Vec<PremultipliedRgbaColor> {
        let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
        window.request_redraw();
        window.draw_if_needed(|r| {
            r.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
            r.render(&mut pixels, W);
            r.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
        });
        pixels
    }

    /// The settings menu's large picture follows when the knob rests; the mark at once.
    #[test]
    fn the_menus_picture_waits_for_the_knob_and_a_page_does_not_wait_for_its_picture() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
        let ui = AppWindow::new().unwrap();
        window.set_size(PhysicalSize::new(W as u32, H as u32));
        ui.show().unwrap();
        let mut c = Controller::new();
        let key = |c: &mut Controller, name: &str| {
            let text = key_text(name).unwrap();
            c.key(&ui, text.as_str(), true);
            c.key(&ui, text.as_str(), false);
        };
        c.open_page(&ui, Page::Settings);
        let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
        while frame(&window, &mut pixels) > 0 {}
        assert!(!picture_due(&ui));
        // To System, faster than the picture follows: only the list is drawn
        // (it scrolls for the last row), nothing at the picture's place.
        let right = |p: &[PremultipliedRgbaColor]| {
            p.chunks(W).flat_map(|l| l[W * 6 / 10..].iter().map(|c| (c.red, c.green, c.blue))).collect::<Vec<_>>()
        };
        let before = right(&pixels);
        let at = c.rows.iter().position(|r| r.label == "System").unwrap();
        for step in 0..=at {
            key(&mut c, "Down");
            let drawn = frame(&window, &mut pixels);
            assert!(drawn > 0 && drawn < (W * H / 2) as u32, "step {step}: {drawn} px");
            assert!(right(&pixels) == before, "step {step}");
            assert!(picture_due(&ui), "step {step}");
        }
        // The knob rests: one frame with the picture, then none.
        advance(200);
        assert!(!picture_due(&ui));
        assert!(frame(&window, &mut pixels) > 0);
        assert!(right(&pixels) != before);
        assert_eq!(frame(&window, &mut pixels), 0);
        // What is up then is the whole picture.
        let rgb = |p: &[PremultipliedRgbaColor]| p.iter().map(|c| (c.red, c.green, c.blue)).collect::<Vec<_>>();
        assert!(rgb(&pixels) == rgb(&whole(&window)));
        frame(&window, &mut pixels);
        // A push while a picture is owed: the page has its own at once.
        key(&mut c, "Up");
        key(&mut c, "Down");
        key(&mut c, "Up");
        frame(&window, &mut pixels);
        assert!(picture_due(&ui));
        key(&mut c, "Enter");
        frame(&window, &mut pixels);
        assert!(!picture_due(&ui));
        // Away from Settings with one owed: the loop does not go on ticking.
        c.open_page(&ui, Page::Settings);
        frame(&window, &mut pixels);
        key(&mut c, "Down");
        key(&mut c, "Down");
        frame(&window, &mut pixels);
        ui.set_page(Page::Home);
        assert!(!picture_due(&ui));
        ui.set_page(Page::Settings);
        frame(&window, &mut pixels);
        advance(200);
        frame(&window, &mut pixels);
        assert!(!picture_due(&ui), "back on the page, the picture comes");
        assert!(rgb(&pixels) == rgb(&whole(&window)));
    }

    #[test]
    fn a_knob_step_on_a_long_list_repaints_two_rows_once_and_shows_where_the_knob_is() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
        let ui = AppWindow::new().unwrap();
        window.set_size(PhysicalSize::new(W as u32, H as u32));
        ui.show().unwrap();
        ui.set_page(Page::Settings);
        // A page as long as About: an info row per stop, Back first.
        let s = ui.global::<SettingsState>();
        s.set_kind(ScreenKind::List);
        s.set_title("About".into());
        s.set_can_back(true);
        let n = 22;
        s.set_focus_rows(ModelRc::from(Rc::new(VecModel::from(
            (0..n).collect::<Vec<_>>(),
        ))));
        s.set_rows(ModelRc::from(Rc::new(VecModel::from(
            (0..n)
                .map(|i| RowData {
                    kind: RowKind::Info,
                    label: format!("Line {i}").into(),
                    value: "a value".into(),
                    focus_at: i,
                    tool_offset: -1,
                    enabled: true,
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ))));
        let focus = ui.global::<Focus>();
        focus.set_zone(FocusZone::Main);
        focus.set_main_index(1);
        let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
        assert!(frame(&window, &mut pixels) > 0);
        assert_eq!(frame(&window, &mut pixels), 0, "nothing to draw at rest");

        // A row is about 58 px high here. A step between two rows on the
        // screen repaints those two (and Back's icon), not the whole list
        // (about 425,000 px), and leaves nothing for a second frame.
        let two_rows = 2 * W as u32 * 60;
        for at in 2..5 {
            focus.set_main_index(at);
            let drawn = frame(&window, &mut pixels);
            assert!(drawn > 0 && drawn <= two_rows, "step to {at}: {drawn} px");
            assert_eq!(
                frame(&window, &mut pixels),
                0,
                "no second frame after the step to {at}"
            );
        }

        // Steps that came together (a fast turn), then one frame: the list
        // scrolled to the last of them, nothing left over.
        for at in 5..n {
            focus.set_main_index(at);
            advance(16);
        }
        assert!(frame(&window, &mut pixels) > 0);
        assert_eq!(
            frame(&window, &mut pixels),
            0,
            "no frame after the one for the steps"
        );
        // What the partial frames left on the screen is the whole picture.
        let rgba = |p: &[PremultipliedRgbaColor]| -> Vec<[u8; 4]> {
            p.iter()
                .map(|c| [c.red, c.green, c.blue, c.alpha])
                .collect()
        };
        assert!(
            rgba(&pixels) == rgba(&whole(&window)),
            "the screen shows the last step"
        );

        // The connecting spinner (the same window: one platform a process).
        ui.set_page(Page::Home);
        show_connecting(&ui, 1.0, "iPhone", 0);
        let o = ui.global::<OverlayState>();
        assert_eq!(o.get_connect_rings().row_count(), spinner::PICTURES, "a picture for each step and one at rest");
        let side = o.get_connect_ring_side() as u32;
        assert!(side > 40, "ring side {side}");
        assert!(frame(&window, &mut pixels) > 0, "the card appears");
        assert_eq!(frame(&window, &mut pixels), 0, "and rests");
        // (one pixel more each way: the image can lie between two pixels)
        let ring_px = (side + 1) * (side + 1);
        for step in 1..=2 * connecting::STEPS as i32 {
            show_connecting(&ui, 1.0, "iPhone", step % connecting::STEPS as i32);
            let drawn = frame(&window, &mut pixels);
            // One step repaints the ring's square and nothing else: not the
            // card, the text or the page below.
            assert!(drawn > 0 && drawn <= ring_px, "step {step}: {drawn} px of {ring_px}");
            assert_eq!(frame(&window, &mut pixels), 0, "no second frame after step {step}");
        }
        // Showing it again does not make the pictures again.
        let first = o.get_connect_rings().row_data(0).unwrap();
        show_connecting(&ui, 1.0, "iPhone", 0);
        assert!(o.get_connect_rings().row_data(0).unwrap() == first);
        // The ring is on the screen: the pixels where the head is are the accent.
        frame(&window, &mut pixels);
        let (w, h) = (W as f32, H as f32);
        let diameter = o.get_ring_diameter();
        let (cx, cy) = (w / 2.0, h / 2.0 - (0.5 - 0.345) * (h * 0.72).min(388.0 * ui.global::<Ui>().get_nbt_scale()));
        let head = pixels[((cy - diameter / 2.0) as usize) * W + cx as usize];
        let behind = pixels[((cy - diameter / 2.0 - 12.0) as usize) * W + cx as usize];
        assert!(head.alpha == 255 && head.red > 150 && head.red > behind.red, "head {head:?} behind {behind:?}");

        // The flip to the phone's picture: no render, one run of zeros.
        show_connecting(&ui, 0.0, "", 0);
        frame(&window, &mut pixels);
        ui.global::<SettingsState>().set_kind(ScreenKind::List);
        let c = Controller::new();
        let path = std::env::temp_dir().join(format!("openp2000-blank-{}.bin", std::process::id()));
        std::fs::write(&path, vec![0xcc; W * H * 4]).unwrap();
        FRAMEBUFFER.with(|fb| *fb.borrow_mut() = Some(LinuxFramebuffer::raw(&path, W as u32, H as u32).unwrap()));
        let written = || std::fs::read(&path).unwrap();
        show_video_through(true);
        UNWRITTEN.with(|u| u.set(false));
        ui.set_page(Page::Projection);
        ui.set_phone(PhoneState::Streaming);
        assert!(page_is_blank(&ui, &c, false));
        // The page is what the predicate says: nothing drawn on any pixel.
        let page = whole(&window);
        assert!(page.iter().all(|p| p.alpha == 0), "the phone's page has no pixel");
        // Taken care of without a render: the display is all zeros, and the
        // renderer still has the change owed.
        assert!(flip_blank(&ui, &c, false));
        assert!(written().iter().all(|b| *b == 0), "all holes");
        assert!(BLANK.with(Cell::get) && UNWRITTEN.with(Cell::get));
        // While it stays blank nothing is written and nothing rendered.
        std::fs::write(&path, vec![0xcc; W * H * 4]).unwrap();
        ui.global::<OverlayState>().set_connect_text("x".into());
        assert!(flip_blank(&ui, &c, false));
        assert!(written().iter().all(|b| *b == 0xcc), "not written again");
        // Anything that could draw a pixel, or a start-up hold, says no.
        for disturb in 0..6 {
            match disturb {
                0 => ui.set_held(true),
                1 => ui.set_video_shown(true),
                2 => ui.set_mirrored(true),
                3 => ui.global::<SetupState>().set_shown(true),
                4 => ui.global::<OverlayState>().set_level_shown(true),
                _ => ui.global::<OverlayState>().set_connect_alpha(0.5),
            }
            assert!(!page_is_blank(&ui, &c, false), "disturbance {disturb}");
            match disturb {
                0 => ui.set_held(false),
                1 => ui.set_video_shown(false),
                2 => ui.set_mirrored(false),
                3 => ui.global::<SetupState>().set_shown(false),
                4 => ui.global::<OverlayState>().set_level_shown(false),
                _ => ui.global::<OverlayState>().set_connect_alpha(0.0),
            }
        }
        assert!(!page_is_blank(&ui, &c, true), "the reverse view covers it");
        ui.set_phone(PhoneState::Connected);
        assert!(!page_is_blank(&ui, &c, false), "a phone without a picture draws its page");
        ui.set_phone(PhoneState::Streaming);
        // Home has the gauges at the right, but not under anything.
        ui.set_page(Page::Home);
        assert!(home_is_clear(&ui, &c, false) && !home_is_clear(&ui, &c, true) && !page_is_blank(&ui, &c, false));
        ui.global::<OverlayState>().set_level_shown(true);
        assert!(!home_is_clear(&ui, &c, false), "the volume");
        ui.global::<OverlayState>().set_level_shown(false);
        ui.set_page(Page::Settings);
        assert!(!home_is_clear(&ui, &c, false) && telemetry_wanted(&ui, &c, false).is_none());
        ui.set_page(Page::Home);
        frame(&window, &mut pixels);
        let used = |pixels: &[PremultipliedRgbaColor]| (0..H).any(|y| pixels[y * W + W - 384..][..384].iter().any(|p| p.red.max(p.green).max(p.blue) > 40));
        assert!(used(&whole(&window)), "the picture and the clock");
        ui.set_home_gauges(384.0 / ui.window().scale_factor());
        for index in 0..3 {
            ui.global::<Focus>().set_main_index(index);
            assert!(!used(&whole(&window)), "nothing is drawn where the gauges are: tile {index}");
        }
        ui.set_home_gauges(0.0);
        ui.set_page(Page::Projection);
        // A warning of the car is up on every page, and none of it stays behind.
        {
            let blue = PremultipliedRgbaColor { red: 10, green: 20, blue: 250, alpha: 255 };
            let (bx, by, bw, bh) = (100, 12, 60, 40);
            let mut banner = vec![blue; bw * bh];
            banner[0] = PremultipliedRgbaColor::default();
            let at = |x: usize, y: usize| <[u8; 4]>::try_from(&written()[(y * W + x) * 4..][..4]).unwrap();
            let shown = || {
                let all = written();
                (by..by + bh).map(|y| all[(y * W + bx) * 4..][..bw * 4].chunks(4).filter(|p| **p == [250, 20, 10, 255]).count()).sum::<usize>()
            };
            // (the knob's mark on Home still moves)
            let at_rest = || {
                advance(2000);
                whole(&window);
            };
            at_rest();
            BLANK.with(|b| b.set(false));
            put_up((bx, by, bw, bh), banner);
            assert!(flip_blank(&ui, &c, false));
            assert_eq!((shown(), at(bx, by), at(bx - 1, by)), (bw * bh - 1, [0; 4], [0; 4]), "over the phone, holes around");
            // Home comes: written around the banner, whole or in part.
            ui.set_page(Page::Home);
            assert!(!flip_blank(&ui, &c, false));
            let page = whole(&window);
            SHADOW.with(|s| *s.borrow_mut() = page.clone());
            let expect = |x: usize, y: usize| visible(&page[y * W + x], HOLES.with(Cell::get), OVER_VIDEO.with(Cell::get)).map_or([0; 4], |(r, g, b)| [b, g, r, 255]);
            for rect in [(0, 0, W, H), (90, 20, 30, 5), (120, 0, 200, 30), (0, 200, 50, 50), (110, 20, 4, 4)] {
                FRAMEBUFFER.with(|fb| write_around(fb.borrow().as_ref().unwrap(), &page, rect)).unwrap();
                assert_eq!((shown(), at(bx, by), at(bx - 1, by)), (bw * bh - 1, expect(bx, by), expect(bx - 1, by)), "{rect:?}");
            }
            take_down();
            let all = written();
            assert!((0..W * H).all(|i| all[i * 4..][..4] == expect(i % W, i / W)), "the page, whole");
            take_down();
            ui.set_page(Page::Projection);
            at_rest();
            assert!(flip_blank(&ui, &c, false) && written().iter().all(|b| *b == 0));
        }
        // Leaving the blank page: the ordinary frame, written whole.
        ui.set_page(Page::Home);
        UNWRITTEN.with(|u| u.set(false));
        assert!(!flip_blank(&ui, &c, false));
        assert!(!BLANK.with(Cell::get) && UNWRITTEN.with(Cell::get), "the next frame is the whole screen");
        FRAMEBUFFER.with(|fb| *fb.borrow_mut() = None);
        show_video_through(false);
        UNWRITTEN.with(|u| u.set(false));
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod loop_order_tests {
    use super::*;

    fn ui() -> AppWindow {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
        let ui = AppWindow::new().unwrap();
        window.set_size(PhysicalSize::new(1280, 480));
        ui.show().unwrap();
        ui
    }

    /// A phone's session that waits for its picture, as the loop sees it.
    fn waiting_phone() -> (core_link::Phone, core_link::Seen) {
        let before = core_link::Seen { front: Some(livi_core_proto::state::Front::Livi), streaming: false };
        let now = core_link::Seen { streaming: true, ..before };
        let mut phone = core_link::Phone::default();
        phone.follow(before, now);
        assert!(phone.pending());
        (phone, now)
    }

    #[test]
    fn the_hosts_picture_flips_the_page_without_any_other_work_of_the_pass() {
        if picture_mark::uptime_ms().is_none() {
            return; // no boot clock on this machine
        }
        let ui = ui();
        let controller = RefCell::new(Controller::new());
        let dir = std::env::temp_dir().join(format!("ui-flip-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mark = dir.join(picture_mark::FILE);
        let (mut phone, seen) = waiting_phone();
        let mut wait = picture_mark::Wait::default();
        let mut connecting = connecting::Connecting::default();
        ui.set_page(Page::Home);
        // No mark yet: nothing flips (this call also starts the wait).
        assert!(!picture_mark_flip(&ui, &controller, Some(&mark), &mut wait, &mut phone, seen, &mut connecting));
        assert_eq!(ui.get_page(), Page::Home);
        // The host writes its mark: the very next call flips, whatever else a pass has to do.
        std::fs::write(&mark, "999999999999\n").unwrap();
        assert!(picture_mark_flip(&ui, &controller, Some(&mark), &mut wait, &mut phone, seen, &mut connecting));
        assert_eq!(ui.get_page(), Page::Projection);
        assert_eq!(ui.get_phone(), PhoneState::Streaming);
        // Once flipped it does not flip again.
        assert!(!picture_mark_flip(&ui, &controller, Some(&mark), &mut wait, &mut phone, seen, &mut connecting));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_state_change_asks_for_the_cover_and_the_loop_thread_never_decodes_it() {
        let ui = ui();
        let mut c = Controller::new();
        c.artwork.start_worker(|| {});
        let cover = artwork::sample(900, 900, image::ImageFormat::Jpeg);
        let state = json!({"nowPlaying": {"title": "Song", "artist": "Band", "album": "Album", "playing": true, "artwork": cover}, "devices": []});
        // The phone's page is in front: the state is followed, the cover is kept back.
        ui.set_page(Page::Projection);
        c.detail = frame_log::Detail::default();
        c.follow(&ui, Some(&state));
        assert!(!ui.get_has_artwork());
        assert_eq!(ui.get_track_title().as_str(), "Song", "the text is followed at once");
        assert!(c.artwork.busy());
        for _ in 0..20 {
            c.art_step(&ui);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!ui.get_has_artwork(), "not decoded while the cover cannot be seen");
        // A session that waits for its picture holds it back on the home page too.
        ui.set_page(Page::Home);
        c.art_hold = true;
        for _ in 0..20 {
            c.art_step(&ui);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!ui.get_has_artwork());
        // The page that shows it: decoded on the thread, shown by a later step.
        c.art_hold = false;
        for _ in 0..600 {
            c.art_step(&ui);
            if ui.get_has_artwork() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ui.get_has_artwork());
        assert_eq!(ui.get_artwork().size().width, artwork::MAX_PX);
        assert!(c.detail.cover_worker_ms.is_some(), "the pass detail names the decode");
    }
}

#[cfg(test)]
mod phones_tests {
    //! Settings > Phones driven as the unit drives it: keys through
    //! `Controller::key`, touch through `press` and the interaction buttons.
    use super::*;

    fn ui() -> AppWindow {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
        let ui = AppWindow::new().unwrap();
        window.set_size(PhysicalSize::new(1280, 480));
        ui.show().unwrap();
        ui
    }

    fn key(ui: &AppWindow, c: &mut Controller, name: &str) {
        let text = key_text(name).unwrap();
        c.key(ui, text.as_str(), true);
        c.key(ui, text.as_str(), false);
    }

    fn keys(ui: &AppWindow, c: &mut Controller, names: &[&str]) {
        for name in names {
            key(ui, c, name);
        }
    }

    /// Settings opened and the knob turned to Phones and pushed; core's
    /// state `state` (as the `--core` loop feeds it).
    fn on_phones(ui: &AppWindow, c: &mut Controller, state: &Value) {
        c.open_page(ui, Page::Settings);
        let at = c.rows.iter().position(|r| r.label == "Connections" || r.label == "Devices").unwrap();
        for _ in 0..=at {
            key(ui, c, "Down");
        }
        key(ui, c, "Enter");
        assert!(c.on_phones());
        feed(ui, c, state);
    }

    fn feed(ui: &AppWindow, c: &mut Controller, state: &Value) {
        let changed = c.follow(ui, Some(state));
        c.redraw_for_state(ui, changed);
    }

    fn labels(c: &Controller) -> Vec<String> {
        c.rows.iter().map(|r| r.label.clone()).collect()
    }

    fn focus(ui: &AppWindow) -> i32 {
        ui.global::<Focus>().get_main_index()
    }

    fn forget(n: u8) -> Action {
        Action::ForgetDevice { id: format!("aa:00:00:00:00:0{n}") }
    }

    #[test]
    fn restart_system_asks_first_and_returns_to_its_row() {
        let ui = ui();
        let mut c = Controller::new();
        c.open_page(&ui, Page::Settings);
        let row = |c: &Controller, label: &str| c.rows.iter().position(|r| r.label == label).unwrap();
        let system = c.rows[row(&c, "System")].node;
        c.open_touch(&ui, system);
        let at = row(&c, "Restart System");
        let node = c.rows[at].node;
        for _ in 0..=at {
            key(&ui, &mut c, "Down");
        }
        let (route, on) = (c.route.clone(), focus(&ui));
        // By knob: Cancel has the focus, so a second push changes nothing.
        key(&ui, &mut c, "Enter");
        assert_eq!(ui.get_page(), Page::Interaction);
        assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Restart OpenP2000?");
        key(&ui, &mut c, "Enter");
        assert_eq!((ui.get_page(), focus(&ui)), (Page::Settings, on));
        assert!(c.route == route && c.phone_actions.is_empty(), "nothing sent");
        // By touch, then Restart.
        c.open_touch(&ui, node);
        assert_eq!(ui.get_page(), Page::Interaction);
        c.forget_touch(&ui, 1);
        assert_eq!(c.phone_actions, [Action::Restart]);
        assert_eq!(ui.get_page(), Page::Settings);
        assert_eq!(c.route, route, "no empty page");
    }

    #[test]
    fn restart_system_restarts_the_unit_when_it_has_the_tool() {
        let ui = ui();
        let mut c = Controller::new();
        c.restart_tool = Some("/usr/bin/true".into());
        c.open_page(&ui, Page::Settings);
        c.ask(&ui, phones::Confirm::restart());
        c.forget_touch(&ui, 1);
        assert!(c.phone_actions.is_empty(), "not core's restart");
        assert_eq!(ui.get_page(), Page::Interaction, "the screen says so until it goes dark");
        assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Restarting…");
        c.forget_touch(&ui, 1);
        key(&ui, &mut c, "Enter");
        assert_eq!(ui.get_page(), Page::Interaction);
        key(&ui, &mut c, "Escape");
        assert_eq!(ui.get_page(), Page::Settings, "Back still leaves");
    }

    #[test]
    fn the_knob_reaches_each_phones_forget_and_back_leaves_without_change() {
        let ui = ui();
        let mut c = Controller::new();
        on_phones(&ui, &mut c, &two_phones());
        assert_eq!(labels(&c), ["Test Phone One · Connected", "Test Phone Two", "CarPlay on Test Phone One", phones::FORGET_ALL]);
        assert!(c.rows[0].label.ends_with(phones::CONNECTED));
        let data = ui.global::<SettingsState>().get_rows();
        for i in 0..4 {
            assert_eq!(data.row_data(i).unwrap().kind, RowKind::Button, "row {i} is drawn as a button");
        }
        assert_eq!(data.row_data(0).unwrap().button.as_str(), phones::FORGET);
        assert!(data.row_data(0).unwrap().has_icon, "the phone keeps its icon");
        assert_eq!(c.target_count(&ui), 5, "Back, two phones, CarPlay, Forget all");
        keys(&ui, &mut c, &["Escape"]);
        assert!(c.route.is_empty(), "Back leaves Phones");
        assert!(c.phone_actions.is_empty(), "nothing sent");
    }

    #[test]
    fn a_phone_row_asks_first_with_cancel_focused_and_then_sends_forget_device() {
        let ui = ui();
        let mut c = Controller::new();
        on_phones(&ui, &mut c, &two_phones());
        keys(&ui, &mut c, &["Down", "Down", "Enter"]);
        assert_eq!(ui.get_page(), Page::Interaction);
        assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget Test Phone Two?");
        assert_eq!(focus(&ui), 0, "Cancel first");
        keys(&ui, &mut c, &["Enter"]);
        assert_eq!((ui.get_page(), focus(&ui)), (Page::Settings, 2), "Cancel: back where it was");
        keys(&ui, &mut c, &["Enter", "Right", "Escape"]);
        assert_eq!(ui.get_page(), Page::Settings, "Back cancels");
        assert!(c.phone_actions.is_empty());
        keys(&ui, &mut c, &["Enter", "Right", "Enter"]);
        assert_eq!(c.phone_actions, [forget(2)]);
        assert_eq!((ui.get_page(), focus(&ui)), (Page::Settings, 0));
        // Core's next state drops the phone; the list follows.
        feed(&ui, &mut c, &json!({"devices": [two_phones()["devices"][0].clone()]}));
        assert_eq!(labels(&c), ["Test Phone One · Connected", "CarPlay on Test Phone One", phones::FORGET_ALL]);
    }

    #[test]
    fn forgetting_the_connected_phone_says_carplay_ends_and_its_carplay_row_shows_it() {
        let ui = ui();
        let mut c = Controller::new();
        on_phones(&ui, &mut c, &two_phones());
        keys(&ui, &mut c, &["Down", "Enter"]);
        let s = ui.global::<InteractionState>();
        assert_eq!(s.get_message().as_str(), "Forget Test Phone One?");
        assert_eq!(s.get_hint().as_str(), "CarPlay ends now.");
        keys(&ui, &mut c, &["Right", "Enter"]);
        assert_eq!(c.phone_actions, [forget(1)]);
        on_phones(&ui, &mut c, &two_phones());
        keys(&ui, &mut c, &["Down", "Down", "Down", "Enter"]);
        assert_eq!(ui.get_page(), Page::Projection);
        assert_eq!(c.phone_actions.last(), Some(&Action::SelectDevice { id: "aa:00:00:00:00:01".into() }));
    }

    #[test]
    fn forget_all_asks_and_sends_forget_all_and_the_empty_page_says_how_to_pair() {
        let ui = ui();
        let mut c = Controller::new();
        on_phones(&ui, &mut c, &two_phones());
        keys(&ui, &mut c, &["Down", "Down", "Down", "Down", "Enter"]);
        assert_eq!(ui.global::<InteractionState>().get_message().as_str(), "Forget all 2 phones?");
        keys(&ui, &mut c, &["Right", "Enter"]);
        assert_eq!(c.phone_actions, [Action::ForgetAllDevices]);
        feed(&ui, &mut c, &json!({"devices": []}));
        assert_eq!(labels(&c), [phones::EMPTY]);
        keys(&ui, &mut c, &["Down", "Enter"]);
        assert_eq!(ui.get_page(), Page::Settings, "the empty page does nothing on a push");
        assert_eq!(c.phone_actions.len(), 1);
    }

    #[test]
    fn touch_on_a_phone_row_asks_cancels_and_forgets() {
        let ui = ui();
        let mut c = Controller::new();
        on_phones(&ui, &mut c, &two_phones());
        c.press(&ui, 1);
        assert_eq!(ui.get_page(), Page::Interaction);
        c.pairing_touch(&ui, 0);
        assert_eq!(ui.get_page(), Page::Settings);
        assert!(c.phone_actions.is_empty());
        c.press(&ui, 1);
        c.pairing_touch(&ui, 1);
        assert_eq!(c.phone_actions, [forget(2)]);
        c.press(&ui, 3);
        c.pairing_touch(&ui, 1);
        assert_eq!(c.phone_actions, [forget(2), Action::ForgetAllDevices]);
    }

    #[test]
    fn home_or_a_pairing_request_drops_an_open_question_without_forgetting() {
        let ui = ui();
        let mut c = Controller::new();
        on_phones(&ui, &mut c, &two_phones());
        keys(&ui, &mut c, &["Down", "Down", "Down", "Down", "Enter"]);
        keys(&ui, &mut c, &["Home"]);
        assert_eq!((ui.get_page(), c.forget.is_none()), (Page::Home, true));
        on_phones(&ui, &mut c, &two_phones());
        keys(&ui, &mut c, &["Down", "Down", "Down", "Down", "Enter"]);
        let mut asking = two_phones();
        asking["interaction"] = json!({"kind": "pairing", "id": 9, "name": "Test Phone Three", "mac": "AA:00:00:00:00:03", "passkey": 123456});
        feed(&ui, &mut c, &asking);
        assert!(c.forget.is_none() && c.pairing.is_some());
        assert_eq!(ui.get_page(), Page::Interaction);
        keys(&ui, &mut c, &["Escape"]);
        assert_eq!(ui.get_page(), Page::Settings, "the Phones page is back");
        assert!(c.on_phones());
        assert!(c.phone_actions.is_empty());
    }
}
