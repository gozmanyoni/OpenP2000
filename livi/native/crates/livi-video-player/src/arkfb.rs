// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! P2000 (feature `arkfb-sink`): `LIVI_GST_SINK=arkfb` ends the video
//! pipeline in an `appsink name=sink` whose pictures go straight to the ARK
//! LCD controller's video layer as dmabufs (`ARKFB_SET_FB_DMABUF`), with no
//! copy. Layer device: `LIVI_ARKFB_DEVICE`, default `/dev/fb4`.
//!
//! Caps: `video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=NV12` first,
//! plain `video/x-raw,format=NV12` second (v4l2codecs' allocator hands out
//! dmabuf memory either way). The sink answers the allocation query with
//! `GstVideoMeta` (mandatory for DMA_DRM in v4l2codecs, and it stops the
//! decoder from copying into system memory on the plain path) and asks for
//! extra buffers for the ones the layer holds. Like every LIVI video sink it
//! runs with `sync=false` (`force_sinks_realtime`): pictures go to the layer
//! when they arrive. A file's sink ([`file_sink`]) is the exception: its
//! pictures wait for their time, so that sound and picture stay together.
//!
//! The layer has one owner at a time (`openp2000_arkfb::turns`): the newest of
//! the phone's screen, AirPlay's and a file. The one before it keeps its newest
//! picture and shows it again when the layer comes back.

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use openp2000_arkfb::device::FbLayer;
use openp2000_arkfb::format::{
    CapsFields, Geometry, PlaneInput, Planes, padded_layout, parse_caps, plane_layout,
};
use openp2000_arkfb::presenter::{Presenter, Source};
use openp2000_arkfb::turns::{Holder, Turns};
use openp2000_arkfb::vstats;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

pub const SELECTOR: &str = "arkfb";
const DEVICE_ENV: &str = "LIVI_ARKFB_DEVICE";
const DEFAULT_DEVICE: &str = "/dev/fb4";
const EXTRA_ENV: &str = "LIVI_ARKFB_EXTRA_BUFFERS";
/// Pending + on screen + retired (kernel) + one in the appsink callback.
const DEFAULT_EXTRA_BUFFERS: u32 = 4;
const SINK_DESC: &str =
    "appsink max-buffers=1 drop=true enable-last-sample=false emit-signals=false";
pub const CAPS: &str =
    "video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=NV12; video/x-raw,format=NV12";
const REAP_PERIOD: Duration = Duration::from_millis(100);
/// OpenP2000: an input stamp older than this is not believed (a stamp from before a pause).
const MAX_INPUT_AGE_US: u64 = 10_000_000;

/// A file's picture later than this is not shown (the decoder skips to catch up).
const FILE_MAX_LATENESS: Duration = Duration::from_millis(40);

/// Who has the layer. Locked before any player's `Glue`, never after.
static LAYER: Mutex<Turns<Shared>> = Mutex::new(Turns::new());

pub fn selected(sink: Option<&str>) -> bool {
    sink.map(str::trim) == Some(SELECTOR)
}

/// `LIVI_GST_SINK=arkfb` becomes the appsink description; anything else is
/// passed on unchanged.
pub fn sink_override(sink: Option<String>) -> Option<String> {
    if selected(sink.as_deref()) {
        Some(SINK_DESC.to_owned())
    } else {
        sink
    }
}

fn log(line: &str) {
    eprintln!("{}", crate::stamped(line));
}

struct Glue {
    presenter: Presenter<FbLayer, gst::Sample>,
    /// Fitted to the screen (files, AirPlay); the phone's own screen is shown as it is.
    fitted: bool,
    caps: Option<gst::Caps>,
    geometry: Option<Geometry>,
    info: Option<gst_video::VideoInfo>,
    /// Refusal already logged for the current caps.
    refused: bool,
    /// Another player has the layer: the newest picture is kept for its return.
    waits: bool,
    kept: Option<gst::Sample>,
}

impl Glue {
    fn new(fitted: bool) -> Self {
        let mut presenter = Presenter::new(None, None, Box::new(log));
        presenter.defer_reports();
        Self {
            presenter,
            fitted,
            caps: None,
            geometry: None,
            info: None,
            refused: false,
            waits: false,
            kept: None,
        }
    }

    fn stop(&mut self) {
        self.kept = None;
        self.presenter.stop();
    }
}

/// A player's glue, as the layer's turns know it.
struct Shared(Arc<Mutex<Glue>>);

impl Holder<FbLayer> for Shared {
    fn take(&self) -> Option<FbLayer> {
        let mut glue = lock(&self.0);
        let (device, newest) = glue.presenter.yield_device();
        glue.kept = newest;
        device
    }

    fn give(&self, device: FbLayer) {
        let mut glue = lock(&self.0);
        let screen = device.screen_size();
        glue.presenter.give_device(device, screen);
        glue.waits = false;
        if let Some(kept) = glue.kept.take() {
            log("[arkfb] the layer is back, its last picture first");
            handle(&mut glue, kept);
        }
    }

    fn waits(&self) {
        log("[arkfb] another player has the video layer; this one waits");
        lock(&self.0).waits = true;
    }

    fn close(&self) {
        let mut glue = lock(&self.0);
        glue.kept = None;
        glue.presenter.close();
    }
}

pub struct ArkFb {
    glue: Arc<Mutex<Glue>>,
    claim: u64,
    quit: Arc<AtomicBool>,
}

impl ArkFb {
    /// Pipeline stop: hide the layer and give every held picture back.
    pub fn stop(&self) {
        lock(&self.glue).stop();
    }
}

impl Drop for ArkFb {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        turns().release(self.claim, open_layer);
    }
}

fn lock(glue: &Mutex<Glue>) -> std::sync::MutexGuard<'_, Glue> {
    glue.lock().unwrap_or_else(|e| e.into_inner())
}

fn turns() -> std::sync::MutexGuard<'static, Turns<Shared>> {
    LAYER.lock().unwrap_or_else(|e| e.into_inner())
}

fn open_layer() -> Option<FbLayer> {
    let path = std::env::var(DEVICE_ENV).unwrap_or_else(|_| DEFAULT_DEVICE.to_owned());
    match FbLayer::open(std::path::Path::new(&path)) {
        Ok(layer) => {
            log(&format!(
                "[arkfb] {path} is layer {}, screen {}",
                layer.layer(),
                layer
                    .screen_size()
                    .map_or("unknown".to_owned(), |(w, h)| format!("{w}x{h}"))
            ));
            Some(layer)
        }
        Err(e) => {
            log(&format!("[arkfb] cannot open {path}: {e}; dropping frames"));
            None
        }
    }
}

/// Whether `LIVI_GST_SINK` names this sink.
pub fn chosen() -> bool {
    selected(std::env::var("LIVI_GST_SINK").ok().as_deref())
}

/// Hooks the layer to the pipeline's `sink` when `LIVI_GST_SINK=arkfb`.
pub fn attach(pipeline: &gst::Pipeline, plane: u32) -> Option<ArkFb> {
    if !chosen() {
        return None;
    }
    let Some(sink) = pipeline
        .by_name("sink")
        .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
    else {
        log("[arkfb] no appsink named sink in the pipeline; not attached");
        return None;
    };
    Some(hook(&sink, plane, false))
}

/// The sink of a file's player, hooked to the layer: pictures at their time on the pipeline's
/// clock, the first one (also after a seek while paused) at once.
pub fn file_sink(plane: u32) -> Option<(gst::Element, ArkFb)> {
    let sink = gst_app::AppSink::builder()
        .name("sink")
        .max_buffers(1)
        .drop(false)
        .sync(true)
        .qos(true)
        .enable_last_sample(false)
        .build();
    sink.set_max_lateness(FILE_MAX_LATENESS.as_nanos() as i64);
    let layer = hook(&sink, plane, true);
    Some((sink.upcast(), layer))
}

/// Cluster streams never take the layer from the main screen's players.
fn rank(plane: u32) -> u8 {
    u8::from(!livi_output_proto::is_cluster_plane(plane))
}

fn hook(sink: &gst_app::AppSink, plane: u32, file: bool) -> ArkFb {
    if let Ok(caps) = CAPS.parse::<gst::Caps>() {
        sink.set_caps(Some(&caps));
    }
    let fitted = file || plane == livi_output_proto::PLANE_AIRPLAY;
    let glue = Arc::new(Mutex::new(Glue::new(fitted)));

    let extra = std::env::var(EXTRA_ENV)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_EXTRA_BUFFERS);
    let on_sample = glue.clone();
    let on_preroll = glue.clone();
    let on_eos = glue.clone();
    let mut callbacks = gst_app::AppSinkCallbacks::builder()
        .new_sample(move |sink| {
            let sample = sink.pull_sample().map_err(|_| gst::FlowError::Flushing)?;
            // Arrival, before the lock: waiting for the reaper counts.
            let arrived = vstats::mono_now();
            let input = if file {
                None
            } else {
                input_stamp(sink.upcast_ref(), &sample, arrived)
            };
            show(&on_sample, sample, arrived, input);
            Ok(gst::FlowSuccess::Ok)
        })
        .propose_allocation(move |_, query| {
            propose(query, extra);
            true
        });
    if file {
        // The end of a file leaves its last picture up until the player goes.
        callbacks = callbacks.new_preroll(move |sink| {
            let sample = sink.pull_preroll().map_err(|_| gst::FlowError::Flushing)?;
            show(&on_preroll, sample, vstats::mono_now(), None);
            Ok(gst::FlowSuccess::Ok)
        });
    } else {
        callbacks = callbacks.eos(move |_| lock(&on_eos).stop());
    }
    sink.set_callbacks(callbacks.build());

    let quit = Arc::new(AtomicBool::new(false));
    spawn_reaper(Arc::downgrade(&glue), quit.clone());
    let claim = turns().claim(rank(plane), Shared(glue.clone()), open_layer);
    ArkFb { glue, claim, quit }
}

fn show(glue: &Mutex<Glue>, sample: gst::Sample, arrived: u64, input: Option<u64>) {
    let reports = {
        let mut glue = lock(glue);
        glue.presenter.frame_arrived(arrived);
        if let Some(i) = input {
            glue.presenter.frame_input(i);
        }
        handle(&mut glue, sample);
        glue.presenter.take_reports()
    };
    // Written with the lock released.
    for report in reports.into_iter().flatten() {
        log(&report.line());
    }
}

/// OpenP2000: when the picture's data went into appsrc, on the clock of `arrived_us`
/// (`vstats::mono_now`). appsrc stamps each buffer with the running time it was pushed at
/// (`do-timestamp`), the decoder keeps that stamp as the picture's PTS; its age on the
/// pipeline clock is subtracted from the arrival. None without a stamp, a clock or a sane age.
fn input_stamp(sink: &gst::Element, sample: &gst::Sample, arrived_us: u64) -> Option<u64> {
    let buffer = sample.buffer()?;
    let pts = buffer.pts().or(buffer.dts())?;
    let running = sample
        .segment()?
        .downcast_ref::<gst::ClockTime>()?
        .to_running_time(pts)?;
    let now = sink.clock()?.time().checked_sub(sink.base_time()?)?;
    input_from_age(arrived_us, now.checked_sub(running)?.useconds())
}

fn input_from_age(arrived_us: u64, age_us: u64) -> Option<u64> {
    (age_us <= MAX_INPUT_AGE_US).then(|| arrived_us.saturating_sub(age_us))
}

/// Releases pictures the layer finished with while no new frame arrives.
fn spawn_reaper(glue: Weak<Mutex<Glue>>, quit: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new()
        .name("arkfb-reap".into())
        .spawn(move || {
            while !quit.load(Ordering::Relaxed) {
                std::thread::sleep(REAP_PERIOD);
                let Some(glue) = glue.upgrade() else { return };
                lock(&glue).presenter.reap();
            }
        });
}

fn propose(query: &mut gst::query::Allocation, extra: u32) {
    query.add_allocation_meta::<gst_video::VideoMeta>(None);
    let size = query
        .get()
        .0
        .and_then(video_info)
        .map_or(0, |info| info.size() as u32);
    query.add_allocation_pool(None::<&gst::BufferPool>, size, extra, 0);
}

/// Caps fields as the pure parser wants them.
pub(crate) fn caps_geometry(caps: &gst::CapsRef) -> Result<Geometry, String> {
    let s = caps.structure(0).ok_or("empty caps")?;
    let format = s.get::<&str>("format").ok();
    let drm_format = s.get::<&str>("drm-format").ok();
    parse_caps(&CapsFields {
        dmabuf_feature: caps
            .features(0)
            .is_some_and(|f| f.contains("memory:DMABuf")),
        format,
        drm_format,
        width: s.get::<i32>("width").unwrap_or(0),
        height: s.get::<i32>("height").unwrap_or(0),
    })
    .map_err(|e| e.to_string())
}

/// Default layout for buffers without a `GstVideoMeta`.
pub(crate) fn video_info(caps: &gst::CapsRef) -> Option<gst_video::VideoInfo> {
    if gst_video::is_dma_drm_caps(caps) {
        gst_video::VideoInfoDmaDrm::from_caps(caps)
            .ok()?
            .to_video_info()
            .ok()
    } else {
        gst_video::VideoInfo::from_caps(caps).ok()
    }
}

fn pixel_aspect(caps: &gst::CapsRef) -> (u32, u32) {
    caps.structure(0)
        .and_then(|s| s.get::<gst::Fraction>("pixel-aspect-ratio").ok())
        .and_then(|f| Some((f.numer().try_into().ok()?, f.denom().try_into().ok()?)))
        .unwrap_or((1, 1))
}

fn handle(glue: &mut Glue, sample: gst::Sample) {
    if glue.waits {
        glue.kept = Some(sample);
        return;
    }
    let Some(caps) = sample.caps() else {
        glue.presenter.drop_frame(sample);
        return;
    };
    if glue.caps.as_ref().is_none_or(|c| c.as_ref() != caps) {
        glue.caps = Some(caps.to_owned());
        glue.refused = false;
        glue.info = video_info(caps);
        match caps_geometry(caps) {
            Ok(g) => {
                glue.geometry = Some(g);
                glue.presenter.set_geometry(g);
            }
            Err(e) => {
                log(&format!("[arkfb] refusing {caps}: {e}"));
                glue.refused = true;
                glue.geometry = None;
                glue.presenter.stop();
            }
        }
    }
    let Some(g) = glue.geometry else {
        glue.presenter.drop_frame(sample);
        return;
    };
    let planes = match sample.buffer() {
        Some(buffer) if glue.fitted => {
            fitted_planes(buffer, &g, glue.info.as_ref()).map(|(fd, planes, stride)| {
                let par = pixel_aspect(caps);
                glue.presenter.set_source(Source { stride, par });
                (fd, planes)
            })
        }
        Some(buffer) => frame_planes(buffer, &g, glue.info.as_ref()),
        None => Err("sample without a buffer".to_owned()),
    };
    match planes {
        Ok((fd, planes)) => {
            glue.presenter.present(fd, planes, sample);
        }
        Err(e) => {
            if !std::mem::replace(&mut glue.refused, true) {
                log(&format!("[arkfb] {e}; dropping frames"));
            }
            glue.presenter.drop_frame(sample);
        }
    }
}

#[link(name = "gstallocators-1.0")]
unsafe extern "C" {
    fn gst_is_dmabuf_memory(mem: *mut gst::ffi::GstMemory) -> core::ffi::c_int;
    fn gst_dmabuf_memory_get_fd(mem: *mut gst::ffi::GstMemory) -> core::ffi::c_int;
}

/// The dmabuf fd behind a memory (owned by GStreamer; never close it).
pub(crate) fn dmabuf_fd(mem: &gst::MemoryRef) -> Option<RawFd> {
    let ptr = mem.as_ptr() as *mut gst::ffi::GstMemory;
    // SAFETY: `mem` is a live GstMemory for the duration of both calls.
    unsafe {
        if gst_is_dmabuf_memory(ptr) == 0 {
            return None;
        }
        let fd = gst_dmabuf_memory_get_fd(ptr);
        (fd >= 0).then_some(fd)
    }
}

pub(crate) fn frame_planes(
    buffer: &gst::BufferRef,
    g: &Geometry,
    info: Option<&gst_video::VideoInfo>,
) -> Result<(RawFd, Planes), String> {
    let (fd, input) = plane_input(buffer, info)?;
    let planes = plane_layout(g, &input).map_err(|e| e.to_string())?;
    Ok((fd, planes))
}

/// Like [`frame_planes`] for a stream whose rows may be padded; the row length comes last.
fn fitted_planes(
    buffer: &gst::BufferRef,
    g: &Geometry,
    info: Option<&gst_video::VideoInfo>,
) -> Result<(RawFd, Planes, u32), String> {
    let (fd, input) = plane_input(buffer, info)?;
    let (planes, stride) = padded_layout(g, &input).map_err(|e| e.to_string())?;
    Ok((fd, planes, stride))
}

fn plane_input(
    buffer: &gst::BufferRef,
    info: Option<&gst_video::VideoInfo>,
) -> Result<(RawFd, PlaneInput), String> {
    if buffer.n_memory() != 1 {
        return Err(format!(
            "buffer has {} memories; the layer needs both planes in one dmabuf",
            buffer.n_memory()
        ));
    }
    let mem = buffer.peek_memory(0);
    let fd =
        dmabuf_fd(mem).ok_or("buffer memory is not a dmabuf (decoder copied to system memory?)")?;
    let (offsets, strides) = match buffer.meta::<gst_video::VideoMeta>() {
        Some(m) if m.n_planes() >= 2 => (
            [m.offset()[0], m.offset()[1]],
            [m.stride()[0], m.stride()[1]],
        ),
        Some(m) => return Err(format!("video meta with {} planes", m.n_planes())),
        None => {
            let info = info.ok_or("no video meta and no layout from caps")?;
            (
                [info.offset()[0], info.offset()[1]],
                [info.stride()[0], info.stride()[1]],
            )
        }
    };
    Ok((
        fd,
        PlaneInput {
            mem_offset: mem.offset(),
            mem_maxsize: mem.maxsize(),
            offsets,
            strides,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::IntoRawFd;

    fn init() -> bool {
        gst::init().expect("GStreamer must initialise for these tests");
        true
    }

    #[test]
    fn the_selector_rewrites_only_arkfb() {
        assert!(
            sink_override(Some("arkfb".into()))
                .unwrap()
                .starts_with("appsink ")
        );
        assert!(
            sink_override(Some(" arkfb ".into()))
                .unwrap()
                .starts_with("appsink ")
        );
        assert_eq!(
            sink_override(Some("fakesink".into())).as_deref(),
            Some("fakesink")
        );
        assert_eq!(sink_override(None), None);
        let chain = livi_video::codec::sink_chain(sink_override(Some("arkfb".into())).as_deref());
        assert!(
            chain.contains("name=sink") && chain.contains("sync=false"),
            "{chain}"
        );
    }

    #[test]
    fn an_input_stamp_is_the_arrival_less_its_age_and_old_ones_are_refused() {
        assert_eq!(input_from_age(5_000_000, 120_000), Some(4_880_000));
        assert_eq!(input_from_age(5_000_000, 0), Some(5_000_000));
        assert_eq!(input_from_age(5_000_000, MAX_INPUT_AGE_US + 1), None);
    }

    #[test]
    fn the_sink_reads_the_input_stamp_the_source_put_on_the_buffer() {
        if !init() {
            return;
        }
        // A live source stamping at its push (appsrc does it the same way, through
        // GstBaseSrc's do-timestamp), the identity standing in for parser and decoder.
        let Ok(pipeline) = gst::parse::launch(
            "fakesrc name=src is-live=true do-timestamp=true format=time num-buffers=1 \
             sizetype=fixed sizemax=16 ! identity sleep-time=30000 ! fakesink name=sink sync=false",
        ) else {
            eprintln!("no coreelements plugin; skipped");
            return;
        };
        let pipeline = pipeline.downcast::<gst::Pipeline>().unwrap();
        let sink = pipeline.by_name("sink").unwrap();
        let got = Arc::new(Mutex::new(None));
        let put = got.clone();
        sink.static_pad("sink")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                if let Some(gst::PadProbeData::Buffer(b)) = &info.data {
                    let arrived = vstats::mono_now();
                    let segment = pad
                        .sticky_event::<gst::event::Segment>(0)
                        .map(|e| e.segment().clone())
                        .unwrap();
                    let sample = gst::Sample::builder().buffer(b).segment(&segment).build();
                    let element = pad.parent_element().unwrap();
                    *put.lock().unwrap() = Some((input_stamp(&element, &sample, arrived), arrived));
                }
                gst::PadProbeReturn::Ok
            });
        let started = vstats::mono_now();
        pipeline.set_state(gst::State::Playing).unwrap();
        let bus = pipeline.bus().unwrap();
        let _ = bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(5),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        pipeline.set_state(gst::State::Null).unwrap();
        let (input, arrived) = got
            .lock()
            .unwrap()
            .take()
            .expect("a buffer reached the sink");
        let input = input.expect("a stamp");
        // The identity held the buffer 30 ms: the stamp is the push, not the arrival.
        assert!(input >= started, "{input} {started}");
        assert!(arrived >= input + 30_000, "{arrived} {input}");
    }

    #[test]
    fn the_sink_caps_parse_and_prefer_dma_drm() {
        if !init() {
            return;
        }
        let caps: gst::Caps = CAPS.parse().unwrap();
        assert_eq!(caps.size(), 2);
        assert!(caps.features(0).unwrap().contains("memory:DMABuf"));
        assert_eq!(
            caps.structure(0)
                .unwrap()
                .get::<&str>("drm-format")
                .unwrap(),
            "NV12"
        );
    }

    #[test]
    fn negotiated_caps_become_a_geometry() {
        if !init() {
            return;
        }
        let drm: gst::Caps =
            "video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=NV12,width=1280,height=480,framerate=30/1"
                .parse()
                .unwrap();
        let g = caps_geometry(&drm).unwrap();
        assert_eq!((g.width, g.height, g.dma_drm), (1280, 480, true));
        let info = video_info(&drm).unwrap();
        assert_eq!(info.stride()[0], 1280);
        assert_eq!(info.offset()[1], 1280 * 480);

        let plain: gst::Caps = "video/x-raw,format=NV12,width=800,height=480"
            .parse()
            .unwrap();
        assert!(!caps_geometry(&plain).unwrap().dma_drm);
        let tiled: gst::Caps =
            "video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=NV12:0x0100000000000002,width=1280,height=480"
                .parse()
                .unwrap();
        assert!(caps_geometry(&tiled).unwrap_err().contains("linear"));
        let i420: gst::Caps = "video/x-raw,format=I420,width=1280,height=480"
            .parse()
            .unwrap();
        assert!(caps_geometry(&i420).is_err());
    }

    unsafe extern "C" {
        fn gst_dmabuf_allocator_new() -> *mut gst::ffi::GstAllocator;
        fn gst_dmabuf_allocator_alloc(
            a: *mut gst::ffi::GstAllocator,
            fd: core::ffi::c_int,
            size: usize,
        ) -> *mut gst::ffi::GstMemory;
    }

    fn dmabuf_buffer(size: usize) -> (gst::Buffer, RawFd) {
        use gst::glib::translate::from_glib_full;
        let path = std::env::temp_dir().join(format!("arkfb-test-{}-{size}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(size as u64).unwrap();
        let _ = std::fs::remove_file(&path);
        let fd = file.into_raw_fd();
        // SAFETY: the allocator takes ownership of fd; the memory is owned.
        let mem: gst::Memory = unsafe {
            let a = gst_dmabuf_allocator_new();
            let m = gst_dmabuf_allocator_alloc(a, fd, size);
            gst::ffi::gst_object_unref(a as *mut _);
            from_glib_full(m)
        };
        let mut buffer = gst::Buffer::new();
        buffer.get_mut().unwrap().append_memory(mem);
        (buffer, fd)
    }

    const G: Geometry = Geometry {
        width: 1280,
        height: 480,
        dma_drm: true,
    };

    #[test]
    fn a_dmabuf_buffer_with_video_meta_gives_fd_and_offsets() {
        if !init() {
            return;
        }
        let (mut buffer, fd) = dmabuf_buffer(921_600 + 153_632);
        gst_video::VideoMeta::add_full(
            buffer.get_mut().unwrap(),
            gst_video::VideoFrameFlags::empty(),
            gst_video::VideoFormat::Nv12,
            1280,
            480,
            &[0, 614_400],
            &[1280, 1280],
        )
        .unwrap();
        let (got, planes) = frame_planes(&buffer, &G, None).unwrap();
        assert_eq!(got, fd);
        assert_eq!(
            planes,
            Planes {
                y_offset: 0,
                cb_offset: 614_400
            }
        );
    }

    #[test]
    fn without_meta_the_caps_layout_is_used() {
        if !init() {
            return;
        }
        let (buffer, _) = dmabuf_buffer(921_600);
        let caps: gst::Caps = "video/x-raw,format=NV12,width=1280,height=480"
            .parse()
            .unwrap();
        let info = video_info(&caps).unwrap();
        let (_, planes) = frame_planes(&buffer, &G, Some(&info)).unwrap();
        assert_eq!(planes.cb_offset, 614_400);
    }

    #[test]
    fn a_fitted_stream_takes_a_padded_row_and_its_pixel_shape() {
        if !init() {
            return;
        }
        let g = Geometry {
            width: 854,
            height: 480,
            dma_drm: true,
        };
        let (mut buffer, fd) = dmabuf_buffer(864 * 480 * 3 / 2);
        gst_video::VideoMeta::add_full(
            buffer.get_mut().unwrap(),
            gst_video::VideoFrameFlags::empty(),
            gst_video::VideoFormat::Nv12,
            854,
            480,
            &[0, 864 * 480],
            &[864, 864],
        )
        .unwrap();
        let (got, planes, stride) = fitted_planes(&buffer, &g, None).unwrap();
        assert_eq!((got, planes.cb_offset, stride), (fd, 864 * 480, 864));
        assert!(
            frame_planes(&buffer, &g, None).is_err(),
            "the phone's is not"
        );
        let caps: gst::Caps = "video/x-raw,pixel-aspect-ratio=64/45".parse().unwrap();
        assert_eq!(pixel_aspect(&caps), (64, 45));
        let plain: gst::Caps = "video/x-raw".parse().unwrap();
        assert_eq!(pixel_aspect(&plain), (1, 1));
    }

    #[test]
    fn a_waiting_player_keeps_only_its_newest_picture() {
        if !init() {
            return;
        }
        let mut glue = Glue::new(false);
        glue.waits = true;
        let sample = |pts: u64| {
            let mut buffer = gst::Buffer::new();
            buffer
                .get_mut()
                .unwrap()
                .set_pts(gst::ClockTime::from_seconds(pts));
            gst::Sample::builder().buffer(&buffer).build()
        };
        handle(&mut glue, sample(1));
        handle(&mut glue, sample(2));
        let kept = glue.kept.as_ref().and_then(|s| s.buffer()).unwrap().pts();
        assert_eq!(kept, Some(gst::ClockTime::from_seconds(2)));
        glue.stop();
        assert!(glue.kept.is_none());
    }

    #[test]
    fn a_files_sink_keeps_time_and_a_clusters_never_takes_the_layer() {
        if !init() {
            return;
        }
        let (sink, _layer) = file_sink(livi_output_proto::PLANE_VIDEO).unwrap();
        assert!(sink.property::<bool>("sync") && sink.property::<bool>("qos"));
        assert_eq!(sink.property::<i64>("max-lateness"), 40_000_000);
        assert!(rank(livi_output_proto::CLUSTER_PLANE_MIN) < rank(livi_output_proto::PLANE_MAIN));
        assert_eq!(
            rank(livi_output_proto::PLANE_VIDEO),
            rank(livi_output_proto::PLANE_MAIN)
        );
    }

    #[test]
    fn a_padded_stride_or_system_memory_is_refused() {
        if !init() {
            return;
        }
        let (mut buffer, _) = dmabuf_buffer(1536 * 480 * 3 / 2);
        gst_video::VideoMeta::add_full(
            buffer.get_mut().unwrap(),
            gst_video::VideoFrameFlags::empty(),
            gst_video::VideoFormat::Nv12,
            1280,
            480,
            &[0, 1536 * 480],
            &[1536, 1536],
        )
        .unwrap();
        assert!(
            frame_planes(&buffer, &G, None)
                .unwrap_err()
                .contains("no stride setting")
        );
        let sys = gst::Buffer::with_size(921_600).unwrap();
        assert!(
            frame_planes(&sys, &G, None)
                .unwrap_err()
                .contains("not a dmabuf")
        );
    }
}
