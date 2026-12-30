// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Who has the video layer. Every player that wants it claims it; the newest claim of the
//! highest rank gets it, the one before it hands it over and gets it back when the newer
//! claim ends. One player alone takes the layer and keeps it, nothing else happens.

/// A player as the layer sees it.
pub trait Holder<D> {
    /// Gives the layer up (hidden, no picture held by it).
    fn take(&self) -> Option<D>;
    /// Gets the layer.
    fn give(&self, device: D);
    /// Has to wait for another player.
    fn waits(&self);
    /// Ends: hides the layer if it had it and closes the device.
    fn close(&self);
}

struct Claim<H> {
    id: u64,
    rank: u8,
    holder: H,
}

pub struct Turns<H> {
    claims: Vec<Claim<H>>,
    has: Option<u64>,
    next: u64,
}

impl<H> Default for Turns<H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H> Turns<H> {
    pub const fn new() -> Self {
        Self {
            claims: Vec::new(),
            has: None,
            next: 1,
        }
    }

    /// Adds a player. `open` opens the device when nobody has it (it says why it cannot).
    pub fn claim<D>(&mut self, rank: u8, holder: H, open: impl FnOnce() -> Option<D>) -> u64
    where
        H: Holder<D>,
    {
        let id = self.next;
        self.next += 1;
        self.claims.push(Claim { id, rank, holder });
        self.settle(open);
        id
    }

    /// The player `id` ends; the layer goes to the one that waits, if any.
    pub fn release<D>(&mut self, id: u64, open: impl FnOnce() -> Option<D>)
    where
        H: Holder<D>,
    {
        let Some(at) = self.claims.iter().position(|c| c.id == id) else {
            return;
        };
        let gone = self.claims.remove(at);
        gone.holder.close();
        if self.has == Some(id) {
            self.has = None;
            self.settle(open);
        }
    }

    pub fn has(&self, id: u64) -> bool {
        self.has == Some(id)
    }

    fn settle<D>(&mut self, open: impl FnOnce() -> Option<D>)
    where
        H: Holder<D>,
    {
        // The last of equal ranks: the newest.
        let Some(front) = self.claims.iter().max_by_key(|c| c.rank) else {
            return;
        };
        if self.has == Some(front.id) {
            if let Some(newest) = self.claims.last() {
                newest.holder.waits();
            }
            return;
        }
        let before = self
            .has
            .and_then(|id| self.claims.iter().find(|c| c.id == id));
        let device = before.and_then(|b| {
            let device = b.holder.take();
            b.holder.waits();
            device
        });
        // Not opened: the player drops its pictures, the next claim tries again.
        self.has = device.or_else(open).map(|d| {
            front.holder.give(d);
            front.id
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Seen = Rc<RefCell<Vec<String>>>;

    struct P(&'static str, Seen, RefCell<Option<u8>>);

    impl P {
        fn new(name: &'static str, seen: &Seen) -> Self {
            Self(name, seen.clone(), RefCell::new(None))
        }
        fn note(&self, what: &str) {
            self.1.borrow_mut().push(format!("{} {what}", self.0));
        }
    }

    impl Holder<u8> for P {
        fn take(&self) -> Option<u8> {
            self.note("take");
            self.2.borrow_mut().take()
        }
        fn give(&self, d: u8) {
            self.note(&format!("give {d}"));
            *self.2.borrow_mut() = Some(d);
        }
        fn waits(&self) {
            self.note("waits");
        }
        fn close(&self) {
            self.note("close");
        }
    }

    fn drained(seen: &Seen) -> Vec<String> {
        std::mem::take(&mut *seen.borrow_mut())
    }

    #[test]
    fn a_player_alone_takes_the_layer_and_nothing_else_happens() {
        let seen = Seen::default();
        let mut t = Turns::new();
        let id = t.claim(1, P::new("phone", &seen), || Some(4));
        assert_eq!(drained(&seen), ["phone give 4"]);
        assert!(t.has(id));
        t.release(id, || -> Option<u8> { panic!("nobody waits") });
        assert_eq!(drained(&seen), ["phone close"]);
    }

    #[test]
    fn a_newer_player_gets_the_layer_and_it_returns_when_that_one_ends() {
        let seen = Seen::default();
        let mut t = Turns::new();
        let phone = t.claim(1, P::new("phone", &seen), || Some(4));
        let file = t.claim(1, P::new("file", &seen), || panic!("the open one moves"));
        assert_eq!(
            drained(&seen),
            ["phone give 4", "phone take", "phone waits", "file give 4"]
        );
        assert!(t.has(file) && !t.has(phone));
        t.release(file, || Some(5));
        assert_eq!(drained(&seen), ["file close", "phone give 5"]);
        assert!(t.has(phone));
    }

    #[test]
    fn a_waiting_player_ends_without_touching_the_layer_of_the_other() {
        let seen = Seen::default();
        let mut t = Turns::new();
        let phone = t.claim(1, P::new("phone", &seen), || Some(4));
        let file = t.claim(1, P::new("file", &seen), || None);
        drained(&seen);
        t.release(phone, || panic!("the layer stays"));
        assert_eq!(drained(&seen), ["phone close"]);
        assert!(t.has(file));
    }

    #[test]
    fn a_lower_rank_never_takes_the_layer() {
        let seen = Seen::default();
        let mut t = Turns::new();
        let phone = t.claim(1, P::new("phone", &seen), || Some(4));
        t.claim(0, P::new("cluster", &seen), || panic!("not opened"));
        assert_eq!(drained(&seen), ["phone give 4", "cluster waits"]);
        assert!(t.has(phone));
    }

    #[test]
    fn a_device_that_does_not_open_is_tried_again_by_the_next_player() {
        let seen = Seen::default();
        let mut t = Turns::new();
        let first = t.claim(1, P::new("first", &seen), || None);
        assert!(!t.has(first));
        let second = t.claim(1, P::new("second", &seen), || Some(4));
        assert!(t.has(second));
        assert_eq!(drained(&seen), ["second give 4"]);
    }
}
