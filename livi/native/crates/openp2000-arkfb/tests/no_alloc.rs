// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The per-frame statistics path allocates nothing, window ends included.

use openp2000_arkfb::vstats::{Report, VideoStats};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::SeqCst);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn frames_and_window_ends_do_not_allocate() {
    let mut s = VideoStats::new(Arc::new(AtomicU32::new(600)));
    let boot = || 1_000_000u64;
    let mut reports = 0;
    let before = ALLOCS.load(Ordering::SeqCst);
    let mut t = 0u64;
    // 3 minutes of 30 fps pictures, a few refused, with window ends along the way.
    for i in 0..5_400u32 {
        s.arrived(t);
        if i % 100 == 99 {
            s.dropped();
        } else {
            s.shown(t, t + 1_500 + (i % 7) as u64 * 300, 2);
        }
        t += 33_333;
        if let Some(Report::Summary(_)) = s.tick(t, 2, &boot) {
            reports += 1;
        }
    }
    let allocs = ALLOCS.load(Ordering::SeqCst) - before;
    assert!(reports >= 10, "{reports} windows closed");
    assert_eq!(allocs, 0, "{allocs} allocations over 5400 frames");
}
