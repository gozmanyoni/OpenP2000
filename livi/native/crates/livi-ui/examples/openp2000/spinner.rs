// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The connecting spinner's pictures. Nothing here talks to Slint.
//!
//! The spinner is a ring of `DOTS` dots whose opacity falls off behind a head
//! that moves `PER_STEP` dots a step. Drawn as 32 rounded rectangles, each
//! with its own opacity, every step repainted all 32 (nine rectangles, 26,872
//! px) over the card's gradient and the page below, which cost 12 ms of CPU on
//! the unit. Here each step is one picture, made once when the overlay is
//! first shown: a single image whose only change from step to step is its
//! source. The picture is white with an alpha channel; the page tints it
//! (`colorize`), so the accent can change without making them again.

/// Dots in the ring.
pub const DOTS: u32 = 32;
/// Dots the head moves in one step (`connecting::STEPS` steps go round).
pub const PER_STEP: u32 = 4;
/// Opacity lost by each dot behind the head.
const FALL: f32 = 0.029;
/// Pictures: one for each step, and one for the ring without motion.
pub const PICTURES: usize = (DOTS / PER_STEP) as usize + 1;
/// The picture of the ring at rest (`Theme.motion` off).
pub const STILL: usize = PICTURES - 1;

/// The ring's size: its picture is a square of `side` pixels, `radius` from
/// the middle to the centre of a dot, dots `dot` pixels across.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub side: u32,
    pub radius: f32,
    pub dot: f32,
}

impl Ring {
    /// The ring whose dots' centres lie on a circle of `diameter` px.
    pub fn of(diameter: f32, dot: f32) -> Self {
        let side = (diameter + dot).ceil() as u32 + 2;
        Self {
            side: side.max(8),
            radius: diameter / 2.0,
            dot,
        }
    }
}

/// Opacity of dot `i` when the head is at step `frame` (the page's formula).
pub fn opacity(frame: u32, i: u32) -> f32 {
    let behind = (frame * PER_STEP + DOTS - i % DOTS) % DOTS;
    1.0 - FALL * behind as f32
}

/// One picture as premultiplied RGBA bytes, white: `frame` is a step, or
/// `STILL` for the ring at rest (every dot opaque).
pub fn picture(ring: Ring, frame: usize) -> Vec<u8> {
    let side = ring.side as usize;
    let mut alpha = vec![0f32; side * side];
    let middle = ring.side as f32 / 2.0;
    let r = ring.dot / 2.0;
    for i in 0..DOTS {
        let angle = (i as f32 * 360.0 / DOTS as f32).to_radians();
        let cx = middle + ring.radius * angle.sin();
        let cy = middle - ring.radius * angle.cos();
        let strength = if frame >= STILL {
            1.0
        } else {
            opacity(frame as u32, i)
        };
        let from_x = ((cx - r - 1.0).floor().max(0.0)) as usize;
        let to_x = (((cx + r + 1.0).ceil()) as usize).min(side);
        let from_y = ((cy - r - 1.0).floor().max(0.0)) as usize;
        let to_y = (((cy + r + 1.0).ceil()) as usize).min(side);
        for y in from_y..to_y {
            for x in from_x..to_x {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                // Coverage of the pixel by the disc: its edge fades over one
                // pixel (a distance, not an exact area: as good at these sizes).
                let cover = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                let a = &mut alpha[y * side + x];
                *a = a.max(cover * strength);
            }
        }
    }
    alpha
        .iter()
        .flat_map(|a| {
            let v = (a * 255.0 + 0.5) as u8;
            [v, v, v, v]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_at(p: &[u8], side: u32, x: u32, y: u32) -> u8 {
        p[((y * side + x) * 4 + 3) as usize]
    }

    #[test]
    fn the_head_is_opaque_and_the_tail_fades_as_the_page_did() {
        // The head is the dot the formula gives 1.0; each dot behind loses 2.9 %.
        assert_eq!(opacity(0, 0), 1.0);
        assert!((opacity(0, 31) - (1.0 - FALL)).abs() < 1e-6);
        assert!((opacity(0, 1) - (1.0 - FALL * 31.0)).abs() < 1e-6, "the dot ahead is the tail's end");
        // A step moves the head `PER_STEP` dots on; a turn is `STEPS` steps.
        assert_eq!(opacity(1, PER_STEP), 1.0);
        assert_eq!(super::super::connecting::STEPS * PER_STEP, DOTS);
    }

    #[test]
    fn a_picture_has_the_dots_where_the_ring_has_them_and_nothing_between() {
        let ring = Ring::of(180.0, 10.0);
        let p = picture(ring, 0);
        assert_eq!(p.len(), (ring.side * ring.side * 4) as usize);
        let m = ring.side as f32 / 2.0;
        // Dot 0 is at the top, dot 8 at the right, dot 16 at the bottom.
        let top = alpha_at(&p, ring.side, m as u32, (m - ring.radius) as u32);
        assert_eq!(top, 255, "the head is opaque");
        let right = alpha_at(&p, ring.side, (m + ring.radius) as u32, m as u32);
        let left = alpha_at(&p, ring.side, (m - ring.radius) as u32 - 1, m as u32);
        assert!(right > 0 && left > 0);
        // Dot 8 (right) is 24 dots behind the head: 1 - 24 x 0.029 = 30 %.
        assert!((70..=85).contains(&right), "right {right}");
        // Inside the ring, and in the corners, nothing.
        assert_eq!(alpha_at(&p, ring.side, m as u32, m as u32), 0);
        assert_eq!(alpha_at(&p, ring.side, 0, 0), 0);
        // Premultiplied white: the colour channels equal the alpha.
        assert!(p.chunks_exact(4).all(|c| c[0] == c[3] && c[1] == c[3] && c[2] == c[3]));
    }

    #[test]
    fn the_pictures_differ_by_step_and_the_still_one_has_every_dot_opaque() {
        let ring = Ring::of(120.0, 7.0);
        let a = picture(ring, 0);
        let b = picture(ring, 1);
        assert_ne!(a, b);
        // One turn later it is the same picture (`STEPS` steps make a turn).
        assert_eq!(picture(ring, 0), a);
        let still = picture(ring, STILL);
        let m = ring.side as f32 / 2.0;
        // Dots at 0 and 16 (top and bottom) are equally opaque at rest.
        let top = alpha_at(&still, ring.side, m as u32, (m - ring.radius) as u32);
        let bottom = alpha_at(&still, ring.side, m as u32, (m + ring.radius) as u32 - 1);
        assert_eq!((top, bottom), (255, 255));
        assert_eq!(PICTURES, 9);
    }

    #[test]
    fn the_size_follows_the_ring_with_room_for_the_edge() {
        let ring = Ring::of(179.4, 10.0);
        assert!(ring.side as f32 >= 179.4 + 10.0 + 1.0);
        assert!((ring.radius - 89.7).abs() < 1e-4);
        assert!(Ring::of(1.0, 1.0).side >= 8, "never degenerate");
    }
}
