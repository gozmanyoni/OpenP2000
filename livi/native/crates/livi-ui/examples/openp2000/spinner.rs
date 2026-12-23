// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The connecting spinner's pictures. Nothing here talks to Slint.
//!
//! The spinner is one line round a circle that fades out behind its head
//! (OpenP2000; it was a ring of dots). Drawn by the page, every step would
//! repaint the card's gradient and the page below it. Here each step is one
//! picture, made once when the overlay is first shown: a single image whose
//! only change from step to step is its source. The picture is white with an
//! alpha channel; the page tints it (`colorize`), so the accent can change
//! without making them again.

use super::connecting::STEPS;

/// How much of the circle the tail takes until nothing is left of it.
const TAIL: f32 = 0.85;
/// Pictures: one for each step, and one for the ring without motion.
pub const PICTURES: usize = STEPS as usize + 1;
/// The picture of the ring at rest (`Theme.motion` off).
pub const STILL: usize = PICTURES - 1;

/// The ring's size: its picture is a square of `side` pixels, `radius` from
/// the middle to the centre of the line, the line `line` pixels wide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub side: u32,
    pub radius: f32,
    pub line: f32,
}

impl Ring {
    /// The ring whose line's centre lies on a circle of `diameter` px.
    pub fn of(diameter: f32, line: f32) -> Self {
        let side = (diameter + line).ceil() as u32 + 2;
        Self {
            side: side.max(8),
            radius: diameter / 2.0,
            line,
        }
    }
}

/// Opacity of the line `behind` the head, as a part of the turn (0 to 1).
pub fn opacity(behind: f32) -> f32 {
    (1.0 - behind / TAIL).max(0.0)
}

/// One picture as premultiplied RGBA bytes, white: `frame` is a step (the head
/// starts at the top and goes clockwise), or `STILL` for the ring at rest (all
/// of it opaque).
pub fn picture(ring: Ring, frame: usize) -> Vec<u8> {
    let turn = std::f32::consts::TAU;
    let middle = ring.side as f32 / 2.0;
    let half = ring.line / 2.0;
    let head = frame as f32 / STEPS as f32 * turn;
    let (head_x, head_y) = (ring.radius * head.sin(), -ring.radius * head.cos());
    // Coverage of a pixel by something `half` wide each way: its edge fades
    // over one pixel (a distance, not an exact area: as good at these sizes).
    let cover = |away: f32| (half + 0.5 - away).clamp(0.0, 1.0);
    let mut out = Vec::with_capacity((ring.side * ring.side * 4) as usize);
    for y in 0..ring.side {
        for x in 0..ring.side {
            let (dx, dy) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
            let on_line = cover((dx.hypot(dy) - ring.radius).abs());
            let alpha = if on_line == 0.0 {
                0.0
            } else if frame >= STILL {
                on_line
            } else {
                let behind = (head - dx.atan2(-dy)).rem_euclid(turn) / turn;
                // The head is round.
                (on_line * opacity(behind)).max(cover((dx - head_x).hypot(dy - head_y)))
            };
            out.extend([(alpha * 255.0 + 0.5) as u8; 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The alpha on the line, `at` of a turn from the top, clockwise.
    fn on_line(p: &[u8], ring: Ring, at: f32) -> u8 {
        let (sin, cos) = (at * std::f32::consts::TAU).sin_cos();
        let m = ring.side as f32 / 2.0;
        let (x, y) = ((m + ring.radius * sin) as u32, (m - ring.radius * cos) as u32);
        p[((y * ring.side + x) * 4 + 3) as usize]
    }

    #[test]
    fn the_line_has_no_gaps_and_fades_behind_the_head() {
        let ring = Ring::of(90.0, 4.0);
        let p = picture(ring, 0);
        assert_eq!(p.len(), (ring.side * ring.side * 4) as usize);
        assert_eq!(on_line(&p, ring, 0.0), 255, "the head, at the top");
        // Backwards from the head: always less, in small steps, then nothing.
        let mut last = 255u8;
        for i in 1..=80 {
            let now = on_line(&p, ring, 1.0 - i as f32 / 100.0);
            assert!(now <= last.saturating_add(3) && last.saturating_sub(now) < 16, "{i} %: {last} to {now}");
            last = now;
        }
        assert_eq!(on_line(&p, ring, 0.08), 0, "nothing ahead of the head");
        // Inside the ring, and in the corners, nothing.
        let at = |x: u32, y: u32| p[((y * ring.side + x) * 4 + 3) as usize];
        assert_eq!((at(ring.side / 2, ring.side / 2), at(0, 0)), (0, 0));
        // Premultiplied white: the colour channels equal the alpha.
        assert!(p.chunks_exact(4).all(|c| c[0] == c[3] && c[1] == c[3] && c[2] == c[3]));
    }

    #[test]
    fn the_head_goes_clockwise_and_the_still_ring_is_whole() {
        let ring = Ring::of(120.0, 7.0);
        for step in [0, STEPS / 4, STEPS / 2, STEPS * 3 / 4] {
            let p = picture(ring, step as usize);
            let head = step as f32 / STEPS as f32;
            assert_eq!(on_line(&p, ring, head), 255, "step {step}");
            assert_eq!(on_line(&p, ring, head + 0.08), 0, "step {step}");
        }
        let still = picture(ring, STILL);
        assert!((0..100).all(|i| on_line(&still, ring, i as f32 / 100.0) == 255));
    }

    #[test]
    fn the_size_follows_the_ring_with_room_for_the_edge() {
        let ring = Ring::of(179.4, 10.0);
        assert!(ring.side as f32 >= 179.4 + 10.0 + 1.0);
        assert!((ring.radius - 89.7).abs() < 1e-4);
        assert!(Ring::of(1.0, 1.0).side >= 8, "never degenerate");
    }
}
