// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The ARK LCD driver's userspace ABI as the P2000 6.12 kernel has it
//! (vendor ioctls plus patch 0010's dmabuf import). Mirrors
//! `kernel-boot/k612/tools/h264sl-test.c`, the C tool that drove this exact
//! sequence on the unit.

use core::mem::size_of;

const IOC_NONE: u32 = 0;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

/// Linux `_IOC(dir, type, nr, size)` for the ARM/generic encoding.
pub const fn ioc(dir: u32, ty: u8, nr: u8, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | nr as u32
}

const O: u8 = b'O';

/// `struct ark_fb_dmabuf` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArkFbDmabuf {
    /// dmabuf fd; -1 hides the layer and drops the buffers it holds.
    pub fd: i32,
    pub y_offset: u32,
    /// 0 = ADDR2 not written.
    pub cb_offset: u32,
    /// 0 = ADDR3 not written.
    pub cr_offset: u32,
    /// out: the sequence number given to this buffer (0 for fd -1).
    pub seq: u32,
    /// out: the layer no longer reads any buffer whose seq <= this.
    pub done_seq: u32,
}

/// `struct ark_fb_init_display` (vendor, 15 words).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArkFbInitDisplay {
    /// Layer position on the screen (`set_video_layer_pos`).
    pub x: u32,
    pub y: u32,
    pub right_margin: u32,
    pub bottom_margin: u32,
    pub screen_width: u32,
    pub screen_height: u32,
    pub format: u32,
    pub reserved0: u32,
    pub reserved1: u32,
    pub param4: u32,
    pub param5: u32,
    /// Source = window = layer size (1:1, scaler bypassed in this driver).
    pub win_width: u32,
    pub win_height: u32,
    pub hal_field_1b0: u32,
    pub hal_field_1a0: u32,
}

const _: () = assert!(size_of::<ArkFbDmabuf>() == 24);
const _: () = assert!(size_of::<ArkFbInitDisplay>() == 60);

pub const ARKFB_WAITFORVSYNC: u32 = ioc(IOC_NONE, O, 38, 0);
pub const ARKFB_SHOW_WINDOW_REAL: u32 = ioc(IOC_NONE, O, 43, 0);
pub const ARKFB_HIDE_WINDOW_REAL: u32 = ioc(IOC_NONE, O, 44, 0);
pub const ARKFB_INIT_VIDEO_DISPLAY: u32 = ioc(IOC_WRITE, O, 55, size_of::<ArkFbInitDisplay>());
pub const ARKFB_GET_LAYER_ID: u32 = ioc(IOC_READ, O, 57, size_of::<i32>());
pub const ARKFB_SET_FB_DMABUF: u32 = ioc(IOC_READ | IOC_WRITE, O, 64, size_of::<ArkFbDmabuf>());
pub const ARKFB_GET_FB_DMABUF: u32 = ioc(IOC_READ, O, 65, size_of::<ArkFbDmabuf>());

/// Generic fbdev: `struct fb_var_screeninfo` starts with xres, yres.
pub const FBIOGET_VSCREENINFO: u32 = 0x4600;
/// `sizeof(struct fb_var_screeninfo)`.
pub const FB_VAR_SCREENINFO_WORDS: usize = 40;

/// `ARK_LCDC_FORMAT_Y_UV420`: semi-planar 4:2:0, i.e. NV12.
pub const FORMAT_Y_UV420: u32 = 0x11;
/// Layers 0-2 are OSD layers; 3 and 4 are video layers 1 and 2.
pub const FIRST_VIDEO_LAYER: i32 = 3;
/// `VIDEOx_SOURCE_SIZE` holds 12 bits per dimension.
pub const MAX_SOURCE_DIMENSION: u32 = 0xfff;

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::offset_of;

    #[test]
    fn dmabuf_ioctl_numbers_match_the_c_header() {
        assert_eq!(ARKFB_SET_FB_DMABUF, 0xc018_4f40);
        assert_eq!(ARKFB_GET_FB_DMABUF, 0x8018_4f41);
    }

    #[test]
    fn vendor_ioctl_numbers_match_the_c_tool() {
        assert_eq!(ARKFB_WAITFORVSYNC, 0x4f26);
        assert_eq!(ARKFB_SHOW_WINDOW_REAL, 0x4f2b);
        // The driver comment calls this "real vendor ioctl 0x4f2c".
        assert_eq!(ARKFB_HIDE_WINDOW_REAL, 0x4f2c);
        assert_eq!(ARKFB_INIT_VIDEO_DISPLAY, 0x403c_4f37);
        assert_eq!(ARKFB_GET_LAYER_ID, 0x8004_4f39);
    }

    #[test]
    fn dmabuf_struct_layout_matches_the_c_header() {
        assert_eq!(size_of::<ArkFbDmabuf>(), 24);
        assert_eq!(offset_of!(ArkFbDmabuf, fd), 0);
        assert_eq!(offset_of!(ArkFbDmabuf, y_offset), 4);
        assert_eq!(offset_of!(ArkFbDmabuf, cb_offset), 8);
        assert_eq!(offset_of!(ArkFbDmabuf, cr_offset), 12);
        assert_eq!(offset_of!(ArkFbDmabuf, seq), 16);
        assert_eq!(offset_of!(ArkFbDmabuf, done_seq), 20);
    }

    #[test]
    fn init_display_layout_matches_the_vendor_struct() {
        assert_eq!(size_of::<ArkFbInitDisplay>(), 60);
        assert_eq!(offset_of!(ArkFbInitDisplay, x), 0);
        assert_eq!(offset_of!(ArkFbInitDisplay, y), 4);
        assert_eq!(offset_of!(ArkFbInitDisplay, screen_width), 16);
        assert_eq!(offset_of!(ArkFbInitDisplay, screen_height), 20);
        assert_eq!(offset_of!(ArkFbInitDisplay, format), 24);
        assert_eq!(offset_of!(ArkFbInitDisplay, win_width), 44);
        assert_eq!(offset_of!(ArkFbInitDisplay, win_height), 48);
    }
}
