// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Icons, logos, the picture on Home, fonts, and the artwork baked at build time.

use crate::*;
use livi_ui_model::settings::look::Look;

pub(crate) mod embedded_icons {
    include!(concat!(env!("OUT_DIR"), "/icons.rs"));
}

pub(crate) fn icon_bytes(name: &str) -> Option<&'static [u8]> {
    embedded_icons::ICONS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, bytes)| *bytes)
}

pub(crate) fn icon(name: &str) -> slint::Image {
    icon_bytes(name)
        .and_then(|bytes| slint::Image::load_from_svg_data(bytes).ok())
        .unwrap_or_default()
}

/// Rasterise an SVG once, at the size it is drawn, with Slint's own path
/// (`ImageInner::render_to_buffer`, resvg underneath).
pub(crate) fn rasterise_svg(bytes: &[u8], width: u32, height: u32) -> Option<i_slint_core::graphics::SharedImageBuffer> {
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
pub(crate) fn prerendered_svg(bytes: &[u8], width: u32, height: u32) -> Option<slint::Image> {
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
/// and `art/prescale.py` for the raster artwork), so that the unit does no
/// SVG rasterisation and no PNG inflate before its first frame.
///
/// File layout (`*.omart`, little endian): b"OMA1", width u32, height u32,
/// format u32 (0 = RGB8 opaque, 1 = RGBA8 premultiplied), box width u32, box
/// height u32 (the size asked for, which differs from the pixel size when the
/// SVG's aspect ratio is kept inside a larger box), zero padding up to 64
/// bytes (so the pixels start on a cache line when the file does), then
/// width*height pixels, rows top to bottom. Opaque artwork is stored as RGB because the renderer
/// copies opaque RGB texels instead of blending them.
pub(crate) const OMART_HEADER: usize = 64;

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
pub(crate) fn baked_image(bytes: &'static [u8], box_width: u32, box_height: u32) -> Option<slint::Image> {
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
pub(crate) fn omart_bytes(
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
pub(crate) struct ArtJob {
    /// Name of the baked file, `art/svg-<name>.omart`.
    pub(crate) name: &'static str,
    pub(crate) svg: &'static [u8],
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Baked SVG renderings, matching `art_jobs` by name. Regenerate them with
/// `sh platform/p2000/build.sh art` after changing the SVGs or the geometry.
/// A build for one car has only those of themes its screen can show (`build.rs`).
pub(crate) static BAKED_SVG: &[(&str, &[u8])] = &[
    ("emblem", omart!("../../art/svg-emblem.omart")),
    ("preview-emblem", omart!("../../art/svg-preview-emblem.omart")),
    #[cfg(theme_art = "arc")]
    ("arc-main", omart!("../../art/svg-arc-main.omart")),
    #[cfg(theme_art = "arc")]
    ("arc-main-blue", omart!("../../art/svg-arc-main-blue.omart")),
    #[cfg(theme_art = "arc")]
    ("arc-main-silver", omart!("../../art/svg-arc-main-silver.omart")),
    #[cfg(theme_art = "arc")]
    ("arc-rail", omart!("../../art/svg-arc-rail.omart")),
    #[cfg(theme_art = "arc")]
    ("arc-rail-blue", omart!("../../art/svg-arc-rail-blue.omart")),
    #[cfg(theme_art = "arc")]
    ("arc-rail-silver", omart!("../../art/svg-arc-rail-silver.omart")),
    #[cfg(theme_art = "arc")]
    ("arc-dial", omart!("../../art/svg-arc-dial.omart")),
    #[cfg(theme_art = "arc-modern")]
    ("arc-modern-main-media", omart!("../../art/svg-arc-modern-main-media.omart")),
    #[cfg(theme_art = "arc-modern")]
    ("arc-modern-main-phone", omart!("../../art/svg-arc-modern-main-phone.omart")),
    #[cfg(theme_art = "arc-modern")]
    ("arc-modern-main-car", omart!("../../art/svg-arc-modern-main-car.omart")),
    #[cfg(theme_art = "arc-modern")]
    ("arc-modern-rail", omart!("../../art/svg-arc-modern-rail.omart")),
    #[cfg(theme_art = "arc-modern")]
    ("arc-modern-dial", omart!("../../art/svg-arc-modern-dial.omart")),
    #[cfg(theme_art = "arc-modern")]
    ("arc-modern-glow", omart!("../../art/svg-arc-modern-glow.omart")),
];

/// Baked art that Home shows: what the start-up reads ahead.
fn on_home(look: Look) -> &'static [&'static str] {
    match look {
        Look::Amber | Look::Flat => &["emblem"],
        Look::Arc => &["arc-main", "arc-main-blue"],
        Look::ArcModern => &["arc-modern-main-phone", "arc-modern-main-media", "arc-modern-glow"],
    }
}

/// The large emblem is the Settings preview of pages without an illustration,
/// which the renderer's SVG cache does not keep (too many pixels), so as an
/// SVG it would be rasterised again on every frame that shows it.
pub(crate) fn art_jobs(ui: &AppWindow) -> Vec<ArtJob> {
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
            svg: include_bytes!("../../../livi-ui/ui/assets/emblem.svg"),
            width: emblem,
            height: emblem,
        },
        ArtJob {
            name: "preview-emblem",
            svg: include_bytes!("../../../livi-ui/ui/assets/emblem.svg"),
            width: preview,
            height: preview,
        },
        // The theme Arc's, drawn for 1280x480 whatever the window (art/arc.py).
        ArtJob { name: "arc-main", svg: include_bytes!("../../../livi-ui/ui/assets/arc/main.svg"), width: 490, height: 480 },
        ArtJob { name: "arc-main-blue", svg: include_bytes!("../../../livi-ui/ui/assets/arc/main-blue.svg"), width: 490, height: 480 },
        ArtJob { name: "arc-main-silver", svg: include_bytes!("../../../livi-ui/ui/assets/arc/main-silver.svg"), width: 490, height: 480 },
        ArtJob { name: "arc-rail", svg: include_bytes!("../../../livi-ui/ui/assets/arc/rail.svg"), width: 164, height: 480 },
        ArtJob { name: "arc-rail-blue", svg: include_bytes!("../../../livi-ui/ui/assets/arc/rail-blue.svg"), width: 164, height: 480 },
        ArtJob { name: "arc-rail-silver", svg: include_bytes!("../../../livi-ui/ui/assets/arc/rail-silver.svg"), width: 164, height: 480 },
        ArtJob { name: "arc-dial", svg: include_bytes!("../../../livi-ui/ui/assets/arc/dial.svg"), width: 400, height: 360 },
        // Arc Modern's (art/arc_modern.py).
        ArtJob { name: "arc-modern-main-media", svg: include_bytes!("../../../livi-ui/ui/assets/arc-modern/main-media.svg"), width: 560, height: 480 },
        ArtJob { name: "arc-modern-main-phone", svg: include_bytes!("../../../livi-ui/ui/assets/arc-modern/main-phone.svg"), width: 560, height: 480 },
        ArtJob { name: "arc-modern-main-car", svg: include_bytes!("../../../livi-ui/ui/assets/arc-modern/main-car.svg"), width: 560, height: 480 },
        ArtJob { name: "arc-modern-rail", svg: include_bytes!("../../../livi-ui/ui/assets/arc-modern/rail.svg"), width: 164, height: 480 },
        ArtJob { name: "arc-modern-dial", svg: include_bytes!("../../../livi-ui/ui/assets/arc-modern/dial.svg"), width: 400, height: 360 },
        ArtJob { name: "arc-modern-glow", svg: include_bytes!("../../../livi-ui/ui/assets/arc-modern/glow.svg"), width: 240, height: 46 },
    ]
}

/// The image for one job: the baked pixels if they were made for this size,
/// otherwise rasterised now (any other window size than 1280x480).
pub(crate) fn art_image(job: &ArtJob) -> Option<slint::Image> {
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
pub(crate) fn prerender_art(ui: &AppWindow) {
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

/// The pictures only this theme has. Arc Modern's go where Arc's do, as the parts are the same.
pub(crate) fn set_theme_art(ui: &AppWindow, look: Look) {
    if !look.has_arc() {
        return;
    }
    let art = ui.global::<ArcArt>();
    let jobs = art_jobs(ui);
    let image = |name: &str| jobs.iter().find(|j| j.name == name).and_then(art_image).unwrap_or_default();
    if look == Look::ArcModern {
        art.set_main(image("arc-modern-main-media"));
        art.set_main_blue(image("arc-modern-main-phone"));
        art.set_main_silver(image("arc-modern-main-car"));
        let rail = image("arc-modern-rail");
        art.set_rail(rail.clone());
        art.set_rail_blue(rail.clone());
        art.set_rail_silver(rail);
        art.set_dial(image("arc-modern-dial"));
        // Its ends and lines stay as they are, whatever the row's size.
        let mut glow = image("arc-modern-glow");
        glow.set_nine_slice_edges(3, 92, 3, 72);
        art.set_glow(glow);
    } else {
        art.set_main(image("arc-main"));
        art.set_main_blue(image("arc-main-blue"));
        art.set_main_silver(image("arc-main-silver"));
        art.set_rail(image("arc-rail"));
        art.set_rail_blue(image("arc-rail-blue"));
        art.set_rail_silver(image("arc-rail-silver"));
        art.set_dial(image("arc-dial"));
    }
    art.set_menu(slint::Image::load_from_svg_data(include_bytes!("../../../livi-ui/ui/assets/arc/menu.svg")).unwrap_or_default());
    art.set_audio(icon("VolumeUpOutlined"));
}

/// The phone logos, Home's picture and the font this machine had at build time (`build.rs`).
pub(crate) mod logos {
    include!(concat!(env!("OUT_DIR"), "/logos.rs"));
}

/// The phones with their logos, and Home's picture, where the build has them;
/// otherwise the plain icons of the `Art` global and the emblem stay.
/// One of the local pictures, decoded.
pub(crate) fn load(bytes: Option<&[u8]>) -> Option<image::RgbaImage> {
    image::load_from_memory(bytes?)
        .inspect_err(|e| eprintln!("openp2000-ui: a local picture does not decode: {e}"))
        .ok()
        .map(|image| image.into_rgba8())
}

/// Home's picture: the car chosen in Settings > Car, the sports car on the tyres chosen there.
/// The owner's own of the sports car go before the built-in ones (`home_picture`).
/// Made once at the size it is drawn, as the renderer scales without smoothing.
pub(crate) fn set_home_picture(ui: &AppWindow) {
    let sports = car_picture::current() == Picture::Sports;
    home_picture::seen();
    let there = |built_in: Option<&[u8]>, tyres| built_in.is_some() || home_picture::there(tyres);
    tyres::set_available(sports && there(logos::HOME_SUMMER, tyres::Tyres::Summer) && there(logos::HOME_WINTER, tyres::Tyres::Winter));
    let own = sports.then(|| home_picture::own(tyres::current())).flatten();
    let bytes = match (car_picture::current(), tyres::current()) {
        (Picture::Sedan, _) => logos::HOME_SEDAN,
        (Picture::Sports, tyres::Tyres::Summer) => logos::HOME_SUMMER,
        (Picture::Sports, tyres::Tyres::Winter) => logos::HOME_WINTER,
        (Picture::None, _) => None,
    };
    let art = ui.global::<Art>();
    let image = own.or_else(|| load(bytes)).filter(|i| i.width() > 0);
    let opaque = image.as_ref().is_some_and(|i| i.pixels().all(|p| p.0[3] == 255));
    art.set_home_opaque(opaque);
    let width = (art.get_home_width() * ui.window().scale_factor()).round() as u32;
    let image = image.map(|image| {
        let height = (image.height() * width + image.width() / 2) / image.width();
        let as_drawn = image.dimensions() == (width, height);
        // (a studio's dark ground ends at the screen's edges only on the screen it is made for)
        let image = if opaque && !(as_drawn && width >= ui.window().size().width) { faded(image) } else { image };
        picture(&image, (!as_drawn).then_some((width, height)))
    });
    art.set_home(image.unwrap_or_default());
}

/// A picture whose edges go over into what is behind it.
pub(crate) fn faded(mut image: image::RgbaImage) -> image::RgbaImage {
    let (width, height) = image.dimensions();
    let share = |at: u32, size: u32| (at.min(size - 1 - at) as f32 / (size as f32 * 0.12)).min(1.0);
    for (x, y, p) in image.enumerate_pixels_mut() {
        let part = share(x, width) * share(y, height);
        p.0[3] = (255.0 * part * part * (3.0 - 2.0 * part)) as u8;
    }
    image
}

pub(crate) fn set_logos(ui: &AppWindow) {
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
pub(crate) fn picture(image: &image::RgbaImage, size: Option<(u32, u32)>) -> slint::Image {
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
pub(crate) fn set_font(ui: &AppWindow) {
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
pub(crate) fn bake_art(ui: &AppWindow, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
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
pub(crate) fn prefetch_baked_art(look: Look) {
    #[cfg(not(target_os = "linux"))]
    let _ = look;
    #[cfg(target_os = "linux")]
    for bytes in BAKED_SVG.iter().filter(|(name, _)| on_home(look).contains(name)).map(|(_, b)| *b) {
        // The pixels are page aligned (see `omart!`); round the length up.
        let len = bytes.len().div_ceil(4096) * 4096;
        // SAFETY: a hint on memory this process owns; MADV_WILLNEED changes no contents.
        unsafe {
            libc::madvise(bytes.as_ptr() as *mut libc::c_void, len, libc::MADV_WILLNEED);
        }
    }
    trace::mark("madvise(WILLNEED) on baked art");
}

/// The projection page's icon. It is SVG, parsed when loaded, and is not
/// drawn on the home page, so the first frame does not wait for it: it is set
/// after that frame is on screen (or before the checks run).
pub(crate) fn set_late_icons(ui: &AppWindow) {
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

pub(crate) fn accent(value: &str) -> Option<slint::Color> {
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
