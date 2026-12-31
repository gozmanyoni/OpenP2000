// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The car's warning over every page.

use crate::*;

/// The car's warnings over whatever page is up, beside the gauges' room if they
/// have one. The renderer knows nothing of them: a frame of its own is written
/// around the banner ([`write_around`]).
pub(crate) fn show_warnings(warnings: &mut notice::Notice, c: &Controller) {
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
pub(crate) fn put_away(warnings: &mut notice::Notice) {
    warnings.covered(std::time::Instant::now());
    take_down();
}

pub(crate) fn put_up(place: notice::Place, pixels: Vec<PremultipliedRgbaColor>) {
    BANNER.with(|b| *b.borrow_mut() = Some((place, pixels)));
    said(FRAMEBUFFER.with(|fb| fb.borrow().as_ref().map_or(Ok(()), write_banner)));
}

/// What the page has there again, or holes on the blank one.
pub(crate) fn take_down() {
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

pub(crate) fn said(written: std::io::Result<()>) {
    if let Err(e) = written {
        eprintln!("openp2000-ui: a car warning: {e}");
    }
}

/// The banner on the blank page or a drawn one: its round corners show the page.
pub(crate) fn write_banner(fb: &LinuxFramebuffer) -> std::io::Result<()> {
    let Some(place) = BANNER.with(|b| b.borrow().as_ref().map(|b| b.0)) else { return Ok(()) };
    if BLANK.with(Cell::get) || SHADOW.with(|s| s.borrow().len() != (fb.var.xres * fb.var.yres) as usize) {
        let (x, y, w, h) = place;
        return BANNER.with(|b| b.borrow().as_ref().map_or(Ok(()), |b| fb.write_block(&b.1, x, y, w, h)));
    }
    SHADOW.with(|s| write_around(fb, &s.borrow(), place))
}

/// One rectangle of the frame, with the banner over it where they meet: it is
/// never written without, or it would flicker.
pub(crate) fn write_around(fb: &LinuxFramebuffer, pixels: &[PremultipliedRgbaColor], (x, y, w, h): notice::Place) -> std::io::Result<()> {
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
