// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the video layer can show: linear NV12, Y stride equal to the width
//! (the driver has no stride register), chroma plane after the luma plane in
//! the same contiguous dmabuf, at most 4095x4095 (12-bit source size).

use crate::abi::MAX_SOURCE_DIMENSION;
use core::fmt;

/// The caps fields that matter, taken from the negotiated caps' first
/// structure. Kept free of GStreamer types so the rules are testable alone.
#[derive(Clone, Copy, Debug, Default)]
pub struct CapsFields<'a> {
    /// `memory:DMABuf` caps feature present.
    pub dmabuf_feature: bool,
    pub format: Option<&'a str>,
    pub drm_format: Option<&'a str>,
    pub width: i32,
    pub height: i32,
}

/// An accepted stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub width: u32,
    pub height: u32,
    /// Negotiated as `video/x-raw(memory:DMABuf),format=DMA_DRM`.
    pub dma_drm: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatError {
    /// Not NV12 (format or drm-format named).
    NotNv12(String),
    /// NV12 with a non-linear DRM modifier (tiled/compressed).
    Modifier(String),
    /// DMA_DRM caps without a drm-format field.
    MissingDrmFormat,
    /// Zero, odd or over the 12-bit source size.
    Size { width: i32, height: i32 },
    /// The stream does not fit on the screen (the layer does not scale).
    TooLarge {
        width: u32,
        height: u32,
        screen_width: u32,
        screen_height: u32,
    },
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotNv12(what) => {
                write!(f, "{what} is not NV12; the layer is set up for NV12 only")
            }
            Self::Modifier(m) => write!(
                f,
                "NV12 with DRM modifier {m}; the layer reads linear NV12 only"
            ),
            Self::MissingDrmFormat => write!(f, "DMA_DRM caps without drm-format"),
            Self::Size { width, height } => write!(
                f,
                "{width}x{height} is not a usable size (even, 2..={MAX_SOURCE_DIMENSION})"
            ),
            Self::TooLarge {
                width,
                height,
                screen_width,
                screen_height,
            } => write!(
                f,
                "{width}x{height} does not fit the {screen_width}x{screen_height} screen and the layer does not scale"
            ),
        }
    }
}

impl std::error::Error for FormatError {}

/// Accepts `format=NV12` (any memory feature) and `format=DMA_DRM` with
/// `drm-format=NV12` or `NV12:0x0000000000000000` (linear).
pub fn parse_caps(f: &CapsFields<'_>) -> Result<Geometry, FormatError> {
    let format = f.format.unwrap_or("");
    let dma_drm = format == "DMA_DRM";
    if dma_drm {
        let drm = f.drm_format.ok_or(FormatError::MissingDrmFormat)?;
        let (fourcc, modifier) = match drm.split_once(':') {
            Some((fourcc, modifier)) => (fourcc, Some(modifier)),
            None => (drm, None),
        };
        if fourcc != "NV12" {
            return Err(FormatError::NotNv12(format!("drm-format {drm}")));
        }
        if let Some(m) = modifier {
            let hex = m
                .strip_prefix("0x")
                .or_else(|| m.strip_prefix("0X"))
                .unwrap_or(m);
            if u64::from_str_radix(hex, 16) != Ok(0) {
                return Err(FormatError::Modifier(m.to_owned()));
            }
        }
    } else if format != "NV12" {
        return Err(FormatError::NotNv12(format!("format {format:?}")));
    }
    let (w, h) = (f.width, f.height);
    let usable = |v: i32| v >= 2 && v as u32 <= MAX_SOURCE_DIMENSION && v % 2 == 0;
    if !usable(w) || !usable(h) {
        return Err(FormatError::Size {
            width: w,
            height: h,
        });
    }
    Ok(Geometry {
        width: w as u32,
        height: h as u32,
        dma_drm,
    })
}

/// Where a buffer's planes are, relative to the dmabuf's first byte.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaneInput {
    /// `GstMemory` offset into the fd (data start).
    pub mem_offset: usize,
    /// `GstMemory` maxsize: bytes available from the fd's start of the region.
    pub mem_maxsize: usize,
    /// Plane offsets relative to the data start (`GstVideoMeta`/`GstVideoInfo`).
    pub offsets: [usize; 2],
    pub strides: [i32; 2],
}

/// Byte offsets into the dmabuf for `ARKFB_SET_FB_DMABUF`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Planes {
    pub y_offset: u32,
    pub cb_offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// Plane stride differs from the width; the layer has no stride setting.
    Stride {
        plane: usize,
        stride: i32,
        width: u32,
    },
    /// The chroma plane starts inside the luma plane.
    Overlap { y_offset: usize, cb_offset: usize },
    /// The planes run past the end of the memory.
    TooSmall { need: usize, have: usize },
    /// An offset does not fit the ioctl's 32-bit field.
    Offset(usize),
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stride {
                plane,
                stride,
                width,
            } => write!(
                f,
                "plane {plane} stride is {stride} bytes for width {width}; the ARK video layer has no stride setting, refusing"
            ),
            Self::Overlap {
                y_offset,
                cb_offset,
            } => {
                write!(f, "chroma at {cb_offset} overlaps luma at {y_offset}")
            }
            Self::TooSmall { need, have } => {
                write!(f, "planes need {need} bytes, memory has {have}")
            }
            Self::Offset(o) => write!(f, "offset {o} does not fit 32 bits"),
        }
    }
}

impl std::error::Error for LayoutError {}

pub fn plane_layout(g: &Geometry, p: &PlaneInput) -> Result<Planes, LayoutError> {
    let (w, h) = (g.width as usize, g.height as usize);
    for (plane, &stride) in p.strides.iter().enumerate() {
        if stride < 0 || stride as usize != w {
            return Err(LayoutError::Stride {
                plane,
                stride,
                width: g.width,
            });
        }
    }
    let too_big = |v: usize| LayoutError::Offset(v);
    let y = p
        .mem_offset
        .checked_add(p.offsets[0])
        .ok_or(too_big(usize::MAX))?;
    let cb = p
        .mem_offset
        .checked_add(p.offsets[1])
        .ok_or(too_big(usize::MAX))?;
    if cb < y + w * h {
        return Err(LayoutError::Overlap {
            y_offset: y,
            cb_offset: cb,
        });
    }
    let need = cb + w * h / 2;
    if need > p.mem_maxsize {
        return Err(LayoutError::TooSmall {
            need,
            have: p.mem_maxsize,
        });
    }
    Ok(Planes {
        y_offset: u32::try_from(y).map_err(|_| too_big(y))?,
        cb_offset: u32::try_from(cb).map_err(|_| too_big(cb))?,
    })
}

/// Most bytes of padding a row may have: the decoder rounds up to a macroblock, some
/// allocators to 64 bytes.
const MAX_PADDING: i32 = 64;

/// The row length in memory of a stream the layer may crop (files, AirPlay): the layer takes
/// it as its source width and reads the picture's width out of it. Refused like
/// [`plane_layout`] when the planes differ or the padding is no padding.
pub fn padded_layout(g: &Geometry, p: &PlaneInput) -> Result<(Planes, u32), LayoutError> {
    let stride = p.strides[0];
    let width = i32::try_from(g.width).unwrap_or(i32::MAX);
    if stride < width
        || stride - width >= MAX_PADDING
        || stride % 2 != 0
        || stride > MAX_SOURCE_DIMENSION as i32
    {
        return Err(LayoutError::Stride {
            plane: 0,
            stride,
            width: g.width,
        });
    }
    let row = Geometry {
        width: stride as u32,
        ..*g
    };
    plane_layout(&row, p).map(|planes| (planes, stride as u32))
}

/// A picture the layer crops and scales: what is read and where it lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// Row length in memory.
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    /// On the screen.
    pub out: Window,
}

impl Placement {
    pub fn scaled(&self) -> bool {
        (self.out.width, self.out.height) != (self.width, self.height)
    }

    pub fn cropped(&self) -> bool {
        self.stride != self.width
    }
}

/// The middle of a phone's picture that has the screen's shape. Android Auto has a few fixed
/// picture sizes: where none has the screen's shape the phone draws in the middle and leaves
/// even bands at the edges (livi-aa-stack's `aspect_margins`, the same sum). They are cut off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Crop {
    pub fn to_shape(g: &Geometry, screen: (u32, u32)) -> Self {
        let (w, h) = (u64::from(g.width), u64::from(g.height));
        let (sw, sh) = (u64::from(screen.0.max(1)), u64::from(screen.1.max(1)));
        let even = |n: u64, d: u64| (((n + d / 2) / d) as u32 & !1).max(2);
        let (width, height) = if sw * h > w * sh {
            (g.width, even(w * sh, sw).min(g.height))
        } else {
            (even(h * sw, sh).min(g.width), g.height)
        };
        // Even: a chroma sample covers two pixels each way.
        Self {
            x: ((g.width - width) / 2) & !1,
            y: ((g.height - height) / 2) & !1,
            width,
            height,
        }
    }

    /// Where the cut picture starts in a buffer with rows of `stride`.
    pub fn planes(&self, p: Planes, stride: u32) -> Planes {
        Planes {
            y_offset: p.y_offset + self.y * stride + self.x,
            cb_offset: p.cb_offset + self.y / 2 * stride + self.x,
        }
    }
}

/// The largest picture of the stream's shape the screen takes, centred. `par` is the pixel
/// aspect ratio of the stream. Position and width are kept even.
pub fn fit(g: &Geometry, stride: u32, par: (u32, u32), screen: Option<(u32, u32)>) -> Placement {
    let (pn, pd) = if par.0 == 0 || par.1 == 0 {
        (1, 1)
    } else {
        par
    };
    let (sw, sh) = screen.unwrap_or((g.width, g.height));
    let shape_w = u64::from(g.width) * u64::from(pn);
    let shape_h = u64::from(g.height) * u64::from(pd);
    let wide = shape_w * u64::from(sh) >= shape_h * u64::from(sw);
    let round = |n: u64, d: u64| ((n + d / 2) / d.max(1)) as u32;
    let (w, h) = if wide {
        (sw, round(u64::from(sw) * shape_h, shape_w))
    } else {
        (round(u64::from(sh) * shape_w, shape_h), sh)
    };
    let (w, h) = ((w & !1).clamp(2, sw.max(2)), (h & !1).clamp(2, sh.max(2)));
    Placement {
        stride,
        width: g.width,
        height: g.height,
        out: Window {
            x: (sw.saturating_sub(w) / 2) & !1,
            y: sh.saturating_sub(h) / 2,
            width: w,
            height: h,
        },
    }
}

/// Layer placement on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Centres a stream that is smaller than the screen (the driver programs
/// source = window = layer size, so there is no scaling). `x` is kept even.
/// Without a known screen size the layer goes to (0, 0).
pub fn centre(g: &Geometry, screen: Option<(u32, u32)>) -> Result<Window, FormatError> {
    let (x, y) = match screen {
        None => (0, 0),
        Some((sw, sh)) => {
            if g.width > sw || g.height > sh {
                return Err(FormatError::TooLarge {
                    width: g.width,
                    height: g.height,
                    screen_width: sw,
                    screen_height: sh,
                });
            }
            (((sw - g.width) / 2) & !1, (sh - g.height) / 2)
        }
    };
    Ok(Window {
        x,
        y,
        width: g.width,
        height: g.height,
    })
}

/// The UI's file about the telemetry panel (livi-ui-model, settings/telemetry.rs).
const PANEL_FILE: &str = "/var/lib/openp2000/telemetry.conf";

/// Whether the telemetry panel is at the left edge. Read for each stream: the UI writes the
/// file before it has core reconnect the phone.
pub fn panel_at_left() -> bool {
    let path = std::env::var_os("OPENP2000_TELEMETRY_FILE").unwrap_or_else(|| PANEL_FILE.into());
    std::fs::read_to_string(path).is_ok_and(|text| at_left(&text))
}

/// The last valid line counts.
fn at_left(text: &str) -> bool {
    text.len() <= 1024
        && text
            .lines()
            .filter_map(|line| match line {
                "beside=left" => Some(true),
                "beside=right" | "beside=none" => Some(false),
                _ => None,
            })
            .next_back()
            .unwrap_or(false)
}

/// A phone's picture that is not scaled: centred, but at the edge away from the telemetry panel
/// where it is the one asked for beside it (livi-core's `beside_panel`; test build).
pub fn phone_window(g: &Geometry, screen: Option<(u32, u32)>, panel_at_left: bool) -> Result<Window, FormatError> {
    let mut window = centre(g, screen)?;
    if screen == Some((1280, 480)) && (g.width, g.height) == (896, 480) {
        window.x = if panel_at_left { 1280 - 896 } else { 0 };
    }
    Ok(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields<'a>(format: &'a str, drm: Option<&'a str>, w: i32, h: i32) -> CapsFields<'a> {
        CapsFields {
            dmabuf_feature: format == "DMA_DRM",
            format: Some(format),
            drm_format: drm,
            width: w,
            height: h,
        }
    }

    #[test]
    fn plain_nv12_is_accepted() {
        let g = parse_caps(&fields("NV12", None, 1280, 480)).unwrap();
        assert_eq!(
            g,
            Geometry {
                width: 1280,
                height: 480,
                dma_drm: false
            }
        );
    }

    #[test]
    fn dma_drm_nv12_linear_is_accepted_with_or_without_the_modifier() {
        for drm in ["NV12", "NV12:0x0000000000000000", "NV12:0x0"] {
            let g = parse_caps(&fields("DMA_DRM", Some(drm), 1280, 480)).unwrap();
            assert!(g.dma_drm, "{drm}");
            assert_eq!((g.width, g.height), (1280, 480));
        }
    }

    #[test]
    fn tiled_or_other_formats_are_refused() {
        assert!(matches!(
            parse_caps(&fields(
                "DMA_DRM",
                Some("NV12:0x0100000000000002"),
                1280,
                480
            )),
            Err(FormatError::Modifier(_))
        ));
        assert!(matches!(
            parse_caps(&fields("DMA_DRM", Some("YU12"), 1280, 480)),
            Err(FormatError::NotNv12(_))
        ));
        assert!(matches!(
            parse_caps(&fields("NV12_4L4", None, 1280, 480)),
            Err(FormatError::NotNv12(_))
        ));
        assert!(matches!(
            parse_caps(&fields("I420", None, 1280, 480)),
            Err(FormatError::NotNv12(_))
        ));
        assert_eq!(
            parse_caps(&fields("DMA_DRM", None, 1280, 480)),
            Err(FormatError::MissingDrmFormat)
        );
        assert!(parse_caps(&CapsFields::default()).is_err());
    }

    #[test]
    fn sizes_must_be_even_and_fit_twelve_bits() {
        for (w, h) in [
            (0, 480),
            (1280, 0),
            (1281, 480),
            (1280, 481),
            (4096, 480),
            (-2, 2),
        ] {
            assert!(
                matches!(
                    parse_caps(&fields("NV12", None, w, h)),
                    Err(FormatError::Size { .. })
                ),
                "{w}x{h}"
            );
        }
        assert!(parse_caps(&fields("NV12", None, 4094, 2)).is_ok());
    }

    fn g(w: u32, h: u32) -> Geometry {
        Geometry {
            width: w,
            height: h,
            dma_drm: true,
        }
    }

    #[test]
    fn hantro_layout_gives_chroma_right_after_luma() {
        // 1280x480 NV12 plus the 153,632-byte motion-vector trailer.
        let p = PlaneInput {
            mem_offset: 0,
            mem_maxsize: 921_600 + 153_632,
            offsets: [0, 1280 * 480],
            strides: [1280, 1280],
        };
        assert_eq!(
            plane_layout(&g(1280, 480), &p).unwrap(),
            Planes {
                y_offset: 0,
                cb_offset: 614_400
            }
        );
    }

    #[test]
    fn the_memory_offset_is_added_to_both_planes() {
        let p = PlaneInput {
            mem_offset: 4096,
            mem_maxsize: 4096 + 921_600,
            offsets: [0, 614_400],
            strides: [1280, 1280],
        };
        assert_eq!(
            plane_layout(&g(1280, 480), &p).unwrap(),
            Planes {
                y_offset: 4096,
                cb_offset: 4096 + 614_400
            }
        );
    }

    #[test]
    fn a_padded_stride_is_refused() {
        let p = PlaneInput {
            mem_offset: 0,
            mem_maxsize: 1 << 22,
            offsets: [0, 1536 * 480],
            strides: [1536, 1536],
        };
        let e = plane_layout(&g(1280, 480), &p).unwrap_err();
        assert_eq!(
            e,
            LayoutError::Stride {
                plane: 0,
                stride: 1536,
                width: 1280
            }
        );
        assert!(e.to_string().contains("no stride setting"));
        let p = PlaneInput {
            strides: [1280, 640],
            offsets: [0, 614_400],
            ..p
        };
        assert!(matches!(
            plane_layout(&g(1280, 480), &p),
            Err(LayoutError::Stride { plane: 1, .. })
        ));
    }

    #[test]
    fn short_or_overlapping_buffers_are_refused() {
        let base = PlaneInput {
            mem_offset: 0,
            mem_maxsize: 921_599,
            offsets: [0, 614_400],
            strides: [1280, 1280],
        };
        assert!(matches!(
            plane_layout(&g(1280, 480), &base),
            Err(LayoutError::TooSmall { .. })
        ));
        let overlap = PlaneInput {
            mem_maxsize: 1 << 22,
            offsets: [0, 614_399],
            ..base
        };
        assert!(matches!(
            plane_layout(&g(1280, 480), &overlap),
            Err(LayoutError::Overlap { .. })
        ));
    }

    #[test]
    fn a_full_screen_stream_sits_at_the_origin() {
        assert_eq!(
            centre(&g(1280, 480), Some((1280, 480))).unwrap(),
            Window {
                x: 0,
                y: 0,
                width: 1280,
                height: 480
            }
        );
        assert_eq!(centre(&g(1280, 480), None).unwrap().x, 0);
    }

    #[test]
    fn a_smaller_stream_is_centred() {
        assert_eq!(
            centre(&g(800, 480), Some((1280, 480))).unwrap(),
            Window {
                x: 240,
                y: 0,
                width: 800,
                height: 480
            }
        );
        assert_eq!(
            centre(&g(642, 360), Some((1280, 480))).unwrap(),
            Window {
                x: 318,
                y: 60,
                width: 642,
                height: 360
            }
        );
    }

    #[test]
    fn beside_the_telemetry_panel_a_phone_is_at_the_other_edge() {
        let x = |w, h, screen| phone_window(&g(w, h), Some(screen), false).unwrap().x;
        let y = |w, h, screen| phone_window(&g(w, h), Some(screen), true).unwrap().x;
        assert_eq!((y(896, 480, (1280, 480)), y(1280, 480, (1280, 480)), y(800, 480, (1280, 480))), (384, 0, 240));
        assert!(at_left("# x\nbeside=left\ntelemetry=on\n"));
        assert!(!at_left("beside=left\nbeside=none\n") && !at_left("beside=right\n") && !at_left("telemetry=on\n"));
        assert_eq!(x(896, 480, (1280, 480)), 0);
        assert_eq!(centre(&g(896, 480), Some((1280, 480))).unwrap().x, 192, "a film stays centred");
        assert_eq!(x(800, 480, (1280, 480)), 240);
        assert_eq!(x(1280, 480, (1280, 480)), 0);
        assert_eq!(x(896, 480, (1920, 720)), 512);
    }

    #[test]
    fn a_larger_stream_is_refused() {
        assert!(matches!(
            centre(&g(1920, 720), Some((1280, 480))),
            Err(FormatError::TooLarge { .. })
        ));
    }

    #[test]
    fn a_picture_fits_the_screen_in_its_own_shape() {
        let on = |w, h, par| fit(&g(w, h), w, par, Some((1280, 480))).out;
        let at = |x, y, width, height| Window {
            x,
            y,
            width,
            height,
        };
        assert_eq!(on(1920, 1080, (1, 1)), at(214, 0, 852, 480));
        assert_eq!(on(1280, 720, (1, 1)), at(214, 0, 852, 480));
        assert_eq!(on(640, 480, (1, 1)), at(320, 0, 640, 480));
        assert_eq!(on(1280, 480, (1, 1)), at(0, 0, 1280, 480));
        // Wider than the screen: bars above and below.
        assert_eq!(on(1920, 640, (1, 1)), at(0, 27, 1280, 426));
        // A PAL DVD's 16:9 in 720x576.
        assert_eq!(on(720, 576, (64, 45)), at(214, 0, 852, 480));
        // Upright, and a ratio nobody set.
        assert_eq!(on(400, 800, (0, 1)), at(520, 0, 240, 480));
    }

    #[test]
    fn only_a_changed_size_is_scaled_and_only_padding_is_cropped() {
        let same = fit(&g(640, 480), 640, (1, 1), Some((1280, 480)));
        assert!(!same.scaled() && !same.cropped());
        let padded = fit(&g(854, 480), 864, (1, 1), Some((1280, 480)));
        assert!(padded.cropped());
        assert_eq!((padded.stride, padded.width), (864, 854));
        assert!(fit(&g(1280, 720), 1280, (1, 1), Some((1280, 480))).scaled());
    }

    #[test]
    fn a_padded_row_is_taken_as_the_source_width() {
        let input = |s: i32| PlaneInput {
            mem_offset: 0,
            mem_maxsize: s as usize * 480 * 3 / 2,
            offsets: [0, s as usize * 480],
            strides: [s, s],
        };
        assert_eq!(
            padded_layout(&g(854, 480), &input(864)).unwrap(),
            (
                Planes {
                    y_offset: 0,
                    cb_offset: 864 * 480
                },
                864
            )
        );
        assert!(padded_layout(&g(854, 480), &input(1280)).is_err());
        assert!(padded_layout(&g(854, 480), &input(848)).is_err());
        let mut uneven = input(864);
        uneven.strides[1] = 854;
        assert!(padded_layout(&g(854, 480), &uneven).is_err());
    }
}
