// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The unit's framebuffer, and what of a frame is written to it.

use crate::*;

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
pub(crate) const KEY_FLOOR: u8 = 4;

/// The colour of one rendered pixel as the display shall show it, or `None`
/// for a hole through which the video layer shows.
///
/// `holes`: a pixel nothing was drawn on (alpha 0) is a hole; otherwise it is
/// what the frame buffer was cleared to, opaque black. `over_video`: opaque
/// pixels are kept off the layer's colour key (`KEY_FLOOR`).
pub(crate) fn visible(p: &PremultipliedRgbaColor, holes: bool, over_video: bool) -> Option<(u8, u8, u8)> {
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
pub(crate) fn thin_runs(flags: &[bool], thin: usize) -> Vec<(usize, usize)> {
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
pub(crate) fn unpainted_edge(pixels: &[PremultipliedRgbaColor], width: usize, (x, y, w, h): (usize, usize, usize, usize)) -> bool {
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
pub(crate) fn seams(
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
pub(crate) fn page_is_blank(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
    ui.get_page() == Page::Projection
        && ui.get_phone() == PhoneState::Streaming
        && nothing_over_page(ui, c, reversing)
        // A fade still running is a frame still owed.
        && !ui.window().has_active_animations()
}

/// The settings menu's large picture still has to follow the knob: its timer
/// runs on the loop's clock.
pub(crate) fn picture_due(ui: &AppWindow) -> bool {
    ui.get_page() == Page::Settings && ui.global::<SettingsState>().get_picture_due()
}

/// Home is up and nothing lies over it. (Its own animations are at the left.)
pub(crate) fn home_is_clear(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
    ui.get_page() == Page::Home && ui.global::<Ui>().get_gauges_beside() && nothing_over_page(ui, c, reversing)
}

/// None of what can lie over a page is up.
pub(crate) fn nothing_over_page(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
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

/// `--core`: the flip to the phone's picture without a full-screen software
/// frame. When the page up is blank (`page_is_blank`) the display gets the
/// all-hole frame as one run of zeros and the renderer is not asked for
/// anything: it would draw the page's nothing over the whole screen, 0.3-0.4 s
/// of wall time on the unit while the first pictures are decoded. The renderer
/// keeps what changed meanwhile; the frame after the page stops being blank is
/// drawn and written whole again (`UNWRITTEN`). Returns whether the frame was
/// taken care of here.
pub(crate) fn flip_blank(ui: &AppWindow, c: &Controller, reversing: bool) -> bool {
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

/// `--core`: whether transparent pixels are holes for the video from now on.
/// Only the page that shows the phone is one. Any other page is opaque as a
/// whole, also where it draws nothing, or the video of a session running
/// behind the UI would show there. A change rewrites the whole frame, since
/// pixels that are transparent before and after are not redrawn.
pub(crate) fn show_video_through(on: bool) {
    if HOLES.with(|h| h.replace(on)) != on {
        UNWRITTEN.with(|u| u.set(true));
    }
}

// Linux UAPI layouts from include/uapi/linux/fb.h. c_ulong deliberately follows
// the target ABI, so FBIOGET_FSCREENINFO works on both ARM32 and ARM64 guests.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct FbBitfield {
    pub(crate) offset: u32,
    pub(crate) length: u32,
    pub(crate) msb_right: u32,
}

#[derive(Default)]
#[repr(C)]
pub(crate) struct FbVar {
    pub(crate) xres: u32,
    pub(crate) yres: u32,
    pub(crate) xres_virtual: u32,
    pub(crate) yres_virtual: u32,
    pub(crate) xoffset: u32,
    pub(crate) yoffset: u32,
    pub(crate) bits_per_pixel: u32,
    pub(crate) grayscale: u32,
    pub(crate) red: FbBitfield,
    pub(crate) green: FbBitfield,
    pub(crate) blue: FbBitfield,
    pub(crate) transp: FbBitfield,
    pub(crate) nonstd: u32,
    pub(crate) activate: u32,
    pub(crate) height: u32,
    pub(crate) width: u32,
    pub(crate) accel_flags: u32,
    pub(crate) pixclock: u32,
    pub(crate) left_margin: u32,
    pub(crate) right_margin: u32,
    pub(crate) upper_margin: u32,
    pub(crate) lower_margin: u32,
    pub(crate) hsync_len: u32,
    pub(crate) vsync_len: u32,
    pub(crate) sync: u32,
    pub(crate) vmode: u32,
    pub(crate) rotate: u32,
    pub(crate) colorspace: u32,
    pub(crate) reserved: [u32; 4],
}

#[derive(Default)]
#[repr(C)]
pub(crate) struct FbFix {
    pub(crate) id: [u8; 16],
    pub(crate) smem_start: libc::c_ulong,
    pub(crate) smem_len: u32,
    pub(crate) kind: u32,
    pub(crate) type_aux: u32,
    pub(crate) visual: u32,
    pub(crate) xpanstep: u16,
    pub(crate) ypanstep: u16,
    pub(crate) ywrapstep: u16,
    pub(crate) line_length: u32,
    pub(crate) mmio_start: libc::c_ulong,
    pub(crate) mmio_len: u32,
    pub(crate) accel: u32,
    pub(crate) capabilities: u16,
    pub(crate) reserved: [u16; 2],
}

/// The display's memory, or a file's in its place, as this process sees it.
pub(crate) struct FbMemory {
    pub(crate) at: *mut u8,
    pub(crate) len: usize,
}

impl FbMemory {
    /// `None` if it cannot be mapped: then rows are written with a system call each.
    pub(crate) fn map(file: &std::fs::File, len: usize) -> Option<Self> {
        use std::os::fd::AsRawFd;
        // SAFETY: a new shared mapping of an open file; the kernel refuses what it does not have.
        let at = unsafe {
            let access = libc::PROT_READ | libc::PROT_WRITE;
            libc::mmap(std::ptr::null_mut(), len, access, libc::MAP_SHARED, file.as_raw_fd(), 0)
        };
        (at != libc::MAP_FAILED).then_some(Self { at: at.cast(), len })
    }
    pub(crate) fn write(&self, bytes: &[u8], offset: usize) {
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
pub(crate) fn bgra(p: &PremultipliedRgbaColor, holes: bool, over_video: bool) -> [u8; 4] {
    let v = u32::from_le_bytes([p.red, p.green, p.blue, p.alpha]);
    let turned = 0xff00_0000 | (v & 0xff) << 16 | v & 0xff00 | v >> 16 & 0xff;
    let floor = u32::from_le_bytes([KEY_FLOOR, KEY_FLOOR, KEY_FLOOR, 0xff]);
    let above = !u32::from_le_bytes([KEY_FLOOR - 1, KEY_FLOOR - 1, KEY_FLOOR - 1, 0xff]);
    let shown = if over_video & (v & above == 0) { floor } else { turned };
    (if holes & (v >> 24 == 0) { 0 } else { shown }).to_le_bytes()
}

pub(crate) struct LinuxFramebuffer {
    pub(crate) file: std::fs::File,
    pub(crate) var: FbVar,
    pub(crate) fix: FbFix,
    pub(crate) memory: Option<FbMemory>,
}

impl LinuxFramebuffer {
    #[cfg(target_os = "linux")]
    pub(crate) fn open(path: &Path, width: u32, height: u32) -> Result<Self, Box<dyn std::error::Error>> {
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
    pub(crate) fn open(_path: &Path, _width: u32, _height: u32) -> Result<Self, Box<dyn std::error::Error>> {
        Err("--framebuffer requires Linux".into())
    }
    /// Writes registers of the LCD controller (physical address, value) through the ARK driver.
    /// A plain file (`raw`) has none.
    pub(crate) fn set_registers(&self, values: &[(u32, u32)]) -> std::io::Result<()> {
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
    pub(crate) fn raw(path: &Path, width: u32, height: u32) -> std::io::Result<Self> {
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
    pub(crate) fn put(&self, bytes: &[u8], offset: u64) -> std::io::Result<()> {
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
    pub(crate) fn write(&self, pixels: &[PremultipliedRgbaColor]) -> std::io::Result<()> {
        let width = self.var.xres as usize;
        self.write_rect(pixels, 0, 0, width, pixels.len() / width)
    }
    /// The whole display as holes: zeros, in one pass over the file's rows
    /// (the bytes of `write_rect` for a frame of alpha 0 under `HOLES`).
    pub(crate) fn write_holes(&self) -> std::io::Result<()> {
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
    pub(crate) fn write_rect(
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
    pub(crate) fn write_block(&self, pixels: &[PremultipliedRgbaColor], x: usize, y: usize, w: usize, h: usize) -> std::io::Result<()> {
        if x + w > self.var.xres as usize || y + h > self.var.yres as usize {
            return Err(std::io::Error::other("outside the screen"));
        }
        self.write_lines(|line| &pixels[line * w..][..w], x, y, w, h)
    }
    pub(crate) fn write_lines<'a>(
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
