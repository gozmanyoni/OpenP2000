// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Album artwork for the framebuffer UI (`--core`).
//!
//! Core publishes the cover as base64 image bytes in `nowPlaying.artwork`
//! (`livi-core/src/projection/cp.rs`), as the desktop UI reads it
//! (`livi-ui/src/media.rs`, `decode`). The desktop keeps the full-size
//! picture; this UI is drawn by a software renderer on a Cortex-A5, so:
//!
//! - a patch is never compared by its text: `ArtKey` is the length and a hash
//!   of a few hundred sampled bytes, taken from the state value in place;
//! - the picture is decoded when the key changes, once, and scaled down to
//!   `MAX_PX` (the largest box any page draws it in, measured at 1280x480: the
//!   home Media preview's 200 px, the Media page's 336 px) before it
//!   becomes a Slint image, so a 1400 px cover costs neither memory nor
//!   per-frame scaling;
//! - covers are opaque in practice and are kept as RGB (the renderer copies
//!   opaque RGB texels directly); a cover with an alpha channel stays RGBA.
//!
//! Dark cover pixels need nothing here: every opaque pixel of the UI layer,
//! this image's included, is lifted off the display's black colour key when
//! the frame is written (`visible`, `KEY_FLOOR` in `openp2000_simulator.rs`).
//!
//! Core keeps the previous cover until the next album-art event arrives, so
//! a new album with the old cover still showing would be wrong. See
//! `Tracker` for the rule.

use base64::Engine as _;
use image::GenericImageView as _;
use serde_json::Value;
use slint::{Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};

/// Longest side of the decoded picture, in pixels.
pub const MAX_PX: u32 = 336;

/// Identity of a published cover: its length in text and a hash of sampled
/// bytes. `len == 0` is "no cover". Cheap enough to take on every patch;
/// two different covers of equal length that agree on every sampled byte
/// would be taken for one (about 2^-64 for real image data).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArtKey {
    len: usize,
    hash: u64,
}

impl ArtKey {
    pub fn of_text(text: &str) -> Self {
        let b = text.as_bytes();
        if b.is_empty() {
            return Self::default();
        }
        // FNV-1a over the length, the first and last 128 bytes and 256 bytes
        // spread over the rest.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |byte: u8| {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for byte in (b.len() as u64).to_le_bytes() {
            eat(byte);
        }
        b.iter().take(128).for_each(|x| eat(*x));
        b.iter().rev().take(128).for_each(|x| eat(*x));
        let step = (b.len() / 256).max(1);
        b.iter().step_by(step).take(256).for_each(|x| eat(*x));
        Self { len: b.len(), hash: h }
    }

    /// The key of the cover in core's state, without copying it.
    pub fn of(state: &Value) -> Self {
        state["nowPlaying"]["artwork"]
            .as_str()
            .map(Self::of_text)
            .unwrap_or_default()
    }

    pub fn is_none(&self) -> bool {
        self.len == 0
    }
}

/// A decoded, scaled cover.
pub enum Cover {
    Rgb(SharedPixelBuffer<Rgb8Pixel>),
    Rgba(SharedPixelBuffer<Rgba8Pixel>),
}

impl Cover {
    /// Pixel size of the picture (the checks and tests read it).
    #[allow(dead_code)]
    pub fn size(&self) -> (u32, u32) {
        match self {
            Cover::Rgb(b) => (b.width(), b.height()),
            Cover::Rgba(b) => (b.width(), b.height()),
        }
    }

    pub fn image(self) -> Image {
        match self {
            Cover::Rgb(b) => Image::from_rgb8(b),
            Cover::Rgba(b) => Image::from_rgba8(b),
        }
    }
}

/// Base64 image bytes (PNG or JPEG) to a cover of at most `MAX_PX` on its
/// longer side (aspect kept; never enlarged). `None` if it is no image.
pub fn decode_scaled(base64: &str) -> Option<Cover> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64)
        .ok()?;
    let mut img = image::load_from_memory(&bytes).ok()?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    if w.max(h) > MAX_PX {
        // The box filter: the cheapest that does not alias a big cover.
        img = img.thumbnail(MAX_PX, MAX_PX);
    }
    Some(if img.color().has_alpha() {
        let b = img.into_rgba8();
        Cover::Rgba(SharedPixelBuffer::clone_from_slice(
            b.as_raw(),
            b.width(),
            b.height(),
        ))
    } else {
        let b = img.into_rgb8();
        Cover::Rgb(SharedPixelBuffer::clone_from_slice(
            b.as_raw(),
            b.width(),
            b.height(),
        ))
    })
}

/// What the Controller shall do with the Slint properties.
pub enum Update {
    Keep,
    /// `has-artwork` false: the placeholder note.
    Clear,
    Show(Cover),
}

/// What a change of core's state asks of the cover, before any decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Keep,
    Clear,
    /// A cover with this key is to be decoded and shown.
    Decode(ArtKey),
}

/// Follows core's cover.
///
/// - A new key is decoded and shown; a key that is gone, or a cover that
///   does not decode, shows the placeholder.
/// - The cover is hidden when the album changes (or, with no album in the
///   metadata, the artist) and core has not published a new cover with it:
///   the key is still the one of the previous album. Tracks of one album
///   keep their cover, though core usually re-sends it.
/// - Never hidden by time or by a title alone, so nothing flickers when the
///   new cover arrives right after the metadata (the usual order: the
///   placeholder shows for those milliseconds). A cover that arrives *before*
///   the metadata of its track is hidden by that metadata, and a different
///   album that happens to have byte-identical art is not shown; both are
///   rare and recover with the next album-art event.
#[derive(Default)]
pub struct Tracker {
    seen: ArtKey,
    hidden: bool,
}

impl Tracker {
    /// The rule alone, without decoding. `key`: the state's `ArtKey::of`;
    /// `album_changed`: see above.
    pub fn plan(&mut self, key: ArtKey, album_changed: bool) -> Plan {
        if key != self.seen {
            self.seen = key;
            self.hidden = false;
            return if key.is_none() { Plan::Clear } else { Plan::Decode(key) };
        }
        if album_changed && !key.is_none() && !self.hidden {
            self.hidden = true;
            return Plan::Clear;
        }
        Plan::Keep
    }

    /// `state`: core's state; `key`: its `ArtKey::of`; `album_changed`: see above.
    /// Decodes on the calling thread (the checks; the `--core` loop uses `Loader`).
    #[allow(dead_code)]
    pub fn update(&mut self, state: &Value, key: ArtKey, album_changed: bool) -> Update {
        match self.plan(key, album_changed) {
            Plan::Keep => Update::Keep,
            Plan::Clear => Update::Clear,
            Plan::Decode(_) => match state["nowPlaying"]["artwork"].as_str().and_then(decode_scaled) {
                Some(cover) => Update::Show(cover),
                None => Update::Clear,
            },
        }
    }
}

/// A decoded cover from the worker: which cover it is, the picture (`None`:
/// no image) and what decoding it cost.
pub struct Done {
    pub key: ArtKey,
    pub cover: Option<Cover>,
    pub ms: u64,
}

/// The decoding thread. Jobs are replaced, not queued: it decodes the latest
/// asked for. Its result waits in a slot (the newest only) and `wake` is
/// called when one is put there.
struct Worker {
    jobs: std::sync::mpsc::Sender<(ArtKey, String)>,
    slot: std::sync::Arc<std::sync::Mutex<Option<Done>>>,
}

impl Worker {
    fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (jobs, rx) = std::sync::mpsc::channel::<(ArtKey, String)>();
        let slot: std::sync::Arc<std::sync::Mutex<Option<Done>>> = Default::default();
        let out = slot.clone();
        let spawned = std::thread::Builder::new().name("cover".into()).spawn(move || {
            while let Ok(mut job) = rx.recv() {
                // Only the latest job is of use.
                while let Ok(newer) = rx.try_recv() {
                    job = newer;
                }
                let t = std::time::Instant::now();
                let cover = decode_scaled(&job.1);
                let done = Done { key: job.0, cover, ms: t.elapsed().as_millis() as u64 };
                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(done);
                wake();
            }
        });
        if let Err(e) = spawned {
            eprintln!("openp2000-ui: no cover thread: {e}");
        }
        Self { jobs, slot }
    }
}

/// What the `--core` loop does with the cover: `Tracker`'s rule, with the
/// decoding done on a thread of its own and only while the cover can be seen.
///
/// Without `start_worker` it decodes on the calling thread as `Tracker`
/// does (the checks). With it, `update` never decodes: a cover to show is
/// kept (its text) until `step` is told the cover is visible, then handed to
/// the worker, and its result is taken by a later `step` (the worker wakes
/// the loop). A result for a cover that is not the wanted one any more is
/// dropped; the newest wanted cover wins.
#[derive(Default)]
pub struct Loader {
    tracker: Tracker,
    worker: Option<Worker>,
    /// The cover to show once it is decoded, and its text while it waits to be sent.
    want: Option<ArtKey>,
    held: Option<String>,
    sent: Option<ArtKey>,
}

impl Loader {
    pub fn start_worker(&mut self, wake: impl Fn() + Send + 'static) {
        self.worker = Some(Worker::start(wake));
    }

    pub fn is_async(&self) -> bool {
        self.worker.is_some()
    }

    /// The Controller's call on every change of what is playing.
    pub fn update(&mut self, state: &Value, key: ArtKey, album_changed: bool) -> Update {
        if self.worker.is_none() {
            return self.tracker.update(state, key, album_changed);
        }
        match self.tracker.plan(key, album_changed) {
            Plan::Keep => Update::Keep,
            Plan::Clear => {
                self.want = None;
                self.held = None;
                Update::Clear
            }
            Plan::Decode(key) => {
                match state["nowPlaying"]["artwork"].as_str() {
                    Some(text) => {
                        self.want = Some(key);
                        self.held = Some(text.to_string());
                    }
                    None => {
                        self.want = None;
                        self.held = None;
                    }
                }
                // The previous cover is of another track; the placeholder
                // shows until this one is there.
                Update::Clear
            }
        }
    }

    /// A cover waits to be decoded or shown.
    pub fn busy(&self) -> bool {
        self.want.is_some()
    }

    /// One look at the worker. `visible`: the cover is on a page that shows
    /// now. Returns what to show if a result is in. The second value is what
    /// that decode cost on the worker (ms).
    pub fn step(&mut self, visible: bool) -> Option<(Update, u64)> {
        let worker = self.worker.as_ref()?;
        if visible
            && let Some(text) = self.held.take()
            && let Some(key) = self.want
        {
            self.sent = Some(key);
            let _ = worker.jobs.send((key, text));
        }
        let done = worker.slot.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        if self.want != Some(done.key) {
            // Stale: another cover has been asked for since.
            return None;
        }
        self.want = None;
        self.sent = None;
        let update = match done.cover {
            Some(cover) => Update::Show(cover),
            None => Update::Clear,
        };
        Some((update, done.ms))
    }
}

/// A gradient cover as base64 PNG or JPEG, for the `--check` and the tests.
pub fn sample(w: u32, h: u32, format: image::ImageFormat) -> String {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 251) as u8])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::from(img)
        .write_to(&mut out, format)
        .expect("encoding to memory");
    base64::engine::general_purpose::STANDARD.encode(out.get_ref())
}

pub fn sample_png(w: u32, h: u32) -> String {
    sample(w, h, image::ImageFormat::Png)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{ImageFormat, Rgba, RgbaImage};
    use serde_json::json;

    use super::*;

    fn png(w: u32, h: u32) -> String {
        sample_png(w, h)
    }

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    fn encode(img: image::DynamicImage, format: ImageFormat) -> String {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        b64(out.get_ref())
    }

    fn jpeg(w: u32, h: u32) -> String {
        sample(w, h, ImageFormat::Jpeg)
    }

    fn state(art: Option<&str>) -> Value {
        json!({"nowPlaying": {"title": "Song", "artwork": art}})
    }

    #[test]
    fn png_and_jpeg_decode_and_big_covers_are_scaled_down_with_their_aspect() {
        for (text, w, h) in [(png(600, 600), MAX_PX, MAX_PX), (jpeg(600, 600), MAX_PX, MAX_PX)] {
            assert_eq!(decode_scaled(&text).unwrap().size(), (w, h));
        }
        assert_eq!(decode_scaled(&png(900, 450)).unwrap().size(), (MAX_PX, MAX_PX / 2));
        assert_eq!(decode_scaled(&png(450, 900)).unwrap().size(), (MAX_PX / 2, MAX_PX));
        // A small cover is not enlarged.
        assert_eq!(decode_scaled(&png(64, 48)).unwrap().size(), (64, 48));
        assert_eq!(decode_scaled(&jpeg(200, 200)).unwrap().size(), (200, 200));
        // Opaque stays RGB, transparent stays RGBA.
        assert!(matches!(decode_scaled(&png(40, 40)).unwrap(), Cover::Rgb(_)));
        let rgba = RgbaImage::from_fn(8, 8, |_, _| Rgba([1, 2, 3, 100]));
        let t = encode(rgba.into(), ImageFormat::Png);
        assert!(matches!(decode_scaled(&t).unwrap(), Cover::Rgba(_)));
    }

    #[test]
    fn what_is_no_image_is_none() {
        assert!(decode_scaled("").is_none());
        assert!(decode_scaled("not base64 !!").is_none());
        assert!(decode_scaled(&b64(b"plainly not an image")).is_none());
    }

    #[test]
    fn the_key_tells_covers_apart_without_comparing_them() {
        let a = png(32, 32);
        let b = png(33, 32);
        assert!(ArtKey::of(&json!({})).is_none());
        assert!(ArtKey::of(&state(None)).is_none());
        assert!(ArtKey::of(&state(Some(""))).is_none());
        assert_eq!(ArtKey::of(&state(Some(&a))), ArtKey::of_text(&a));
        assert_ne!(ArtKey::of_text(&a), ArtKey::of_text(&b));
        // Same length, one byte different.
        let first = ArtKey::of_text(std::str::from_utf8(&vec![b'A'; 1000]).unwrap());
        let mut d = vec![b'A'; 1000];
        d[3] = b'B';
        assert_ne!(first, ArtKey::of_text(std::str::from_utf8(&d).unwrap()));
    }

    #[test]
    fn the_cover_shows_changes_and_goes_with_the_album() {
        let mut t = Tracker::default();
        let a = png(40, 40);
        let b = jpeg(60, 60);
        let show = |u: &Update| matches!(u, Update::Show(_));
        let key = |s: &Value| ArtKey::of(s);
        // Nothing yet: nothing to do.
        assert!(matches!(t.update(&state(None), key(&state(None)), false), Update::Keep));
        let s = state(Some(&a));
        assert!(show(&t.update(&s, key(&s), false)));
        // The same cover again: left alone, even when patches repeat it.
        assert!(matches!(t.update(&s, key(&s), false), Update::Keep));
        // Next track of the album: the cover stays.
        assert!(matches!(t.update(&s, key(&s), false), Update::Keep));
        // New album, old cover still published: hidden once.
        assert!(matches!(t.update(&s, key(&s), true), Update::Clear));
        assert!(matches!(t.update(&s, key(&s), false), Update::Keep));
        assert!(matches!(t.update(&s, key(&s), true), Update::Keep));
        // Its cover arrives: shown.
        let s2 = state(Some(&b));
        assert!(show(&t.update(&s2, key(&s2), false)));
        // New album and its cover in the same patch: shown, not hidden.
        let s3 = state(Some(&a));
        assert!(show(&t.update(&s3, key(&s3), true)));
        assert!(matches!(t.update(&s3, key(&s3), false), Update::Keep));
        // The cover goes away, or is no image: the placeholder.
        let none = state(None);
        assert!(matches!(t.update(&none, key(&none), false), Update::Clear));
        let bad = state(Some("AAAA"));
        assert!(matches!(t.update(&bad, key(&bad), false), Update::Clear));
    }

    /// Polls `step` (visible) until a result is taken or time is out.
    fn result(l: &mut Loader, visible: bool) -> Option<(Update, u64)> {
        for _ in 0..400 {
            if let Some(r) = l.step(visible) {
                return Some(r);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }

    fn loader() -> Loader {
        let mut l = Loader::default();
        l.start_worker(|| {});
        l
    }

    #[test]
    fn the_loader_without_a_worker_decodes_at_once_like_the_tracker() {
        let mut l = Loader::default();
        let s = state(Some(&png(40, 40)));
        assert!(!l.is_async());
        assert!(matches!(l.update(&s, ArtKey::of(&s), false), Update::Show(_)));
        assert!(l.step(true).is_none());
    }

    #[test]
    fn with_a_worker_a_new_cover_is_not_decoded_on_the_calling_thread_and_not_while_unseen() {
        let mut l = loader();
        let s = state(Some(&png(600, 600)));
        // The placeholder at once; nothing decoded in `update`.
        assert!(matches!(l.update(&s, ArtKey::of(&s), false), Update::Clear));
        assert!(l.busy());
        // Not visible (the projection is in front): nothing is sent, nothing comes.
        for _ in 0..20 {
            assert!(l.step(false).is_none());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(l.busy());
        // The page that shows it is visible now: decoded and handed back.
        let (update, _ms) = result(&mut l, true).expect("a result");
        match update {
            Update::Show(c) => assert_eq!(c.size(), (MAX_PX, MAX_PX)),
            _ => panic!("the cover is shown"),
        }
        assert!(!l.busy());
        // Nothing again until the key changes.
        assert!(matches!(l.update(&s, ArtKey::of(&s), false), Update::Keep));
        assert!(l.step(true).is_none());
    }

    #[test]
    fn the_newest_cover_wins_and_a_stale_result_is_dropped() {
        let mut l = loader();
        let a = state(Some(&png(500, 500)));
        let b = state(Some(&png(100, 80)));
        l.update(&a, ArtKey::of(&a), false);
        // A is sent, then B is asked for before A's result is taken.
        assert!(l.step(true).is_none() || l.busy());
        l.update(&b, ArtKey::of(&b), false);
        let (update, _) = result(&mut l, true).expect("a result");
        match update {
            Update::Show(c) => assert_eq!(c.size(), (100, 80), "B, not A"),
            _ => panic!("shown"),
        }
        assert!(!l.busy());
    }

    #[test]
    fn a_cover_that_goes_away_before_it_is_decoded_is_never_shown() {
        let mut l = loader();
        let a = state(Some(&png(300, 300)));
        l.update(&a, ArtKey::of(&a), false);
        l.step(true);
        let none = state(None);
        assert!(matches!(l.update(&none, ArtKey::of(&none), false), Update::Clear));
        assert!(!l.busy());
        // Whatever the worker finishes is stale.
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(l.step(true).is_none());
    }

    #[test]
    fn an_undecodable_cover_gives_the_placeholder_from_the_worker() {
        let mut l = loader();
        let bad = state(Some("AAAA"));
        l.update(&bad, ArtKey::of(&bad), false);
        let (update, _) = result(&mut l, true).expect("a result");
        assert!(matches!(update, Update::Clear));
    }

    #[test]
    fn the_worker_wakes_the_loop_when_a_result_is_in() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut l = Loader::default();
        l.start_worker(move || {
            let _ = tx.send(());
        });
        let s = state(Some(&png(64, 64)));
        l.update(&s, ArtKey::of(&s), false);
        // (a quick worker may have it ready within the first look)
        let first = l.step(true);
        rx.recv_timeout(std::time::Duration::from_secs(5)).expect("woken");
        assert!(matches!(first.or_else(|| l.step(true)), Some((Update::Show(_), _))));
    }
}
