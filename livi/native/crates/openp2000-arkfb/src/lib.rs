// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Zero-copy display of decoded NV12 pictures on the P2000's ARK LCD
//! controller video layer (`/dev/fb3`, `/dev/fb4`), through the dmabuf import
//! ioctl of the P2000 6.12 kernel (`ARKFB_SET_FB_DMABUF`, patch 0010).
//!
//! Independent of GStreamer: the GStreamer glue (`LIVI_GST_SINK=arkfb`) lives
//! in `livi-video-player` behind its `arkfb-sink` feature and feeds this
//! crate a dmabuf fd, plane offsets and an opaque "keep alive" item per
//! picture. The item (a `GstSample` there) is held until the kernel reports
//! that the layer no longer reads the buffer (`done_seq >= seq`), so the
//! decoder cannot rewrite a picture that is still being scanned out.

pub mod abi;
pub mod format;
pub mod hold;
pub mod presenter;
pub mod turns;
pub mod vstats;

#[cfg(target_os = "linux")]
pub mod device;

pub use format::{CapsFields, FormatError, Geometry, LayoutError, PlaneInput, Planes, Window};
pub use hold::HoldQueue;
pub use presenter::{Device, Presenter, Stats};
pub use vstats::{Report, Summary, VideoStats};
