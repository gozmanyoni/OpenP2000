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
    /// `state`: core's state; `key`: its `ArtKey::of`; `album_changed`: see above.
    pub fn update(&mut self, state: &Value, key: ArtKey, album_changed: bool) -> Update {
        if key != self.seen {
            self.seen = key;
            self.hidden = false;
            return match state["nowPlaying"]["artwork"]
                .as_str()
                .filter(|_| !key.is_none())
                .and_then(decode_scaled)
            {
                Some(cover) => Update::Show(cover),
                None => Update::Clear,
            };
        }
        if album_changed && !key.is_none() && !self.hidden {
            self.hidden = true;
            return Update::Clear;
        }
        Update::Keep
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
}
