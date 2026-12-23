// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The real device: an ARK video-layer framebuffer (`/dev/fb4` by default).
//! Keep it open while video plays; its last close hides the layer.

use crate::abi::*;
use crate::format::{Placement, Planes, Window};
use crate::presenter::Device;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub struct FbLayer {
    file: File,
    layer: i32,
}

fn ioctl<T>(fd: RawFd, request: u32, arg: *mut T) -> io::Result<()> {
    // SAFETY: every request number here is paired with the argument type
    // the driver copies (see abi.rs); `arg` points to a live value or is null
    // for the argument-less vendor requests.
    let r = unsafe { libc::ioctl(fd, request as libc::Ioctl, arg) };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl FbLayer {
    /// Opens the framebuffer and refuses anything that is not a video layer.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(path)?;
        let mut layer: i32 = -1;
        ioctl(file.as_raw_fd(), ARKFB_GET_LAYER_ID, &mut layer)?;
        if layer < FIRST_VIDEO_LAYER {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} is layer {layer}, not an ARK video layer",
                    path.display()
                ),
            ));
        }
        Ok(Self { file, layer })
    }

    pub fn layer(&self) -> i32 {
        self.layer
    }

    /// The screen size, from the generic fbdev query (the video layers'
    /// `fb_info` are copies of fb0's).
    pub fn screen_size(&self) -> Option<(u32, u32)> {
        let mut var = [0u32; FB_VAR_SCREENINFO_WORDS];
        ioctl(self.fd(), FBIOGET_VSCREENINFO, var.as_mut_ptr()).ok()?;
        (var[0] != 0 && var[1] != 0).then_some((var[0], var[1]))
    }

    fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    fn dmabuf(&self, mut req: ArkFbDmabuf) -> io::Result<ArkFbDmabuf> {
        ioctl(self.fd(), ARKFB_SET_FB_DMABUF, &mut req)?;
        Ok(req)
    }
}

impl Device for FbLayer {
    fn init(&mut self, w: &Window) -> io::Result<()> {
        let mut init = ArkFbInitDisplay {
            x: w.x,
            y: w.y,
            screen_width: w.width,
            screen_height: w.height,
            format: FORMAT_Y_UV420,
            win_width: w.width,
            win_height: w.height,
            ..Default::default()
        };
        ioctl(self.fd(), ARKFB_INIT_VIDEO_DISPLAY, &mut init)
    }

    /// The driver's init is 1:1, so it gets the source as it lies in memory; the scaler, the
    /// part that is read and the size on the screen are set after it, while the layer is still
    /// hidden. The next init puts all of them back.
    fn init_placed(&mut self, p: &Placement) -> io::Result<()> {
        self.init(&Window {
            x: p.out.x,
            y: p.out.y,
            width: p.stride,
            height: p.height,
        })?;
        let (win_size, layer_size) = size_registers(self.layer);
        let write = |addr: u32, value: u32| {
            ioctl(
                self.fd(),
                ARKFB_SET_REG_VALUE,
                &mut ArkDispReg { addr, value },
            )
        };
        if p.scaled() {
            let mut format = FORMAT_Y_UV420;
            ioctl(self.fd(), ARKFB_SET_WINDOW_FORMAT, &mut format)?;
            let mut scaler = ArkDispScaler {
                src_w: p.width as i32,
                src_h: p.height as i32,
                win_w: p.width as i32,
                win_h: p.height as i32,
                out_x: p.out.x as i32,
                out_y: p.out.y as i32,
                out_w: p.out.width as i32,
                out_h: p.out.height as i32,
                ..Default::default()
            };
            ioctl(self.fd(), ARKFB_SET_WINDOW_SCALER, &mut scaler)?;
        }
        if p.cropped() {
            write(win_size, size_value(p.width, p.height))?;
        }
        write(layer_size, size_value(p.out.width, p.out.height))
    }

    fn set(&mut self, fd: RawFd, p: Planes) -> io::Result<(u32, u32)> {
        let r = self.dmabuf(ArkFbDmabuf {
            fd,
            y_offset: p.y_offset,
            cb_offset: p.cb_offset,
            ..Default::default()
        })?;
        Ok((r.seq, r.done_seq))
    }

    fn hide_drop(&mut self) -> io::Result<u32> {
        Ok(self
            .dmabuf(ArkFbDmabuf {
                fd: -1,
                ..Default::default()
            })?
            .done_seq)
    }

    fn done_seq(&mut self) -> io::Result<u32> {
        let mut q = ArkFbDmabuf::default();
        ioctl(self.fd(), ARKFB_GET_FB_DMABUF, &mut q)?;
        Ok(q.done_seq)
    }

    fn show(&mut self) -> io::Result<()> {
        ioctl(
            self.fd(),
            ARKFB_SHOW_WINDOW_REAL,
            core::ptr::null_mut::<u8>(),
        )
    }

    fn wait_vsync(&mut self) -> io::Result<()> {
        ioctl(self.fd(), ARKFB_WAITFORVSYNC, core::ptr::null_mut::<u8>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_framebuffer_is_refused_without_panicking() {
        // /dev/null rejects the ARK ioctl (ENOTTY).
        assert!(FbLayer::open(Path::new("/dev/null")).is_err());
        assert!(FbLayer::open(Path::new("/nonexistent/fb4")).is_err());
    }
}
