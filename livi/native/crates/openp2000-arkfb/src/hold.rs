// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Pictures handed to the layer, kept alive until the kernel's `done_seq`
//! passes their `seq`. Dropping an item gives the buffer back to the decoder.

use std::collections::VecDeque;

pub struct HoldQueue<T> {
    items: VecDeque<(u32, T)>,
}

impl<T> Default for HoldQueue<T> {
    fn default() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }
}

impl<T> HoldQueue<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, seq: u32, item: T) {
        self.items.push_back((seq, item));
    }

    /// Drops every item with `seq <= done_seq`; returns how many.
    pub fn release(&mut self, done_seq: u32) -> usize {
        let before = self.items.len();
        self.items.retain(|(seq, _)| *seq > done_seq);
        before - self.items.len()
    }

    /// Takes the newest item out; the caller keeps it alive from here on.
    pub fn take_newest(&mut self) -> Option<T> {
        self.items.pop_back().map(|(_, item)| item)
    }

    /// Drops everything; returns how many.
    pub fn drain(&mut self) -> usize {
        let n = self.items.len();
        self.items.clear();
        n
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn oldest_seq(&self) -> Option<u32> {
        self.items.iter().map(|(s, _)| *s).min()
    }

    pub fn newest_seq(&self) -> Option<u32> {
        self.items.iter().map(|(s, _)| *s).max()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Tracked(Arc<AtomicUsize>);
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn items_live_until_done_seq_reaches_them() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut q = HoldQueue::new();
        for seq in 1..=3 {
            q.push(seq, Tracked(dropped.clone()));
        }
        assert_eq!(q.release(0), 0);
        assert_eq!(dropped.load(Ordering::SeqCst), 0);
        assert_eq!(q.release(2), 2);
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
        assert_eq!((q.oldest_seq(), q.newest_seq()), (Some(3), Some(3)));
        assert_eq!(q.release(2), 0, "releasing twice is harmless");
        assert_eq!(q.drain(), 1);
        assert_eq!(dropped.load(Ordering::SeqCst), 3);
        assert!(q.is_empty());
    }

    #[test]
    fn the_newest_item_can_be_taken_out_alive() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut q = HoldQueue::new();
        q.push(1, Tracked(dropped.clone()));
        q.push(2, Tracked(dropped.clone()));
        let newest = q.take_newest();
        assert_eq!(q.newest_seq(), Some(1));
        q.drain();
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        drop(newest);
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
        assert!(q.take_newest().is_none());
    }

    #[test]
    fn the_newest_item_is_never_released_by_the_done_seq_reported_with_it() {
        // SET returns seq = n and done_seq <= n - 1 for the buffer just queued.
        let mut q = HoldQueue::new();
        q.push(7, ());
        assert_eq!(q.release(6), 0);
        assert_eq!(q.len(), 1);
    }
}
