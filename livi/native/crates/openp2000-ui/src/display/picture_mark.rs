// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the media host's mark of its first picture, read by the UI.
//!
//! The host writes `picture-main` in its runtime dir, beside core's socket,
//! when the main screen's first picture is out of the decoder: one line, the
//! boot clock in ms (`livi-output/src/picture_mark.rs`). While a new session
//! waits for its picture this UI looks for a mark newer than the wait, at
//! each step of the connecting spinner, and shows the phone's page at once:
//! on the car core passed the same news on 3.4-6.4 s late. Core still says
//! what is in front from then on. `LIVI_PICTURE_MARK=0`: not read.

use std::path::{Path, PathBuf};

/// The file's name beside core's socket.
pub const FILE: &str = "picture-main";

/// Where the host writes it: beside core's socket (`LIVI_CORE_SOCKET`);
/// `None` without that or with `LIVI_PICTURE_MARK=0`.
pub fn path() -> Option<PathBuf> {
    if std::env::var("LIVI_PICTURE_MARK").is_ok_and(|v| v.trim() == "0") {
        return None;
    }
    let sock = std::env::var_os(livi_core_proto::runtime::SOCKET_ENV).filter(|v| !v.is_empty())?;
    Some(Path::new(&sock).parent()?.join(FILE))
}

/// The mark's time (boot clock, ms), if there is a mark.
pub fn read(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The boot clock in ms, as `/proc/uptime` gives it; `None` without it.
pub fn uptime_ms() -> Option<u64> {
    parse_uptime(&std::fs::read_to_string("/proc/uptime").ok()?)
}

fn parse_uptime(text: &str) -> Option<u64> {
    let seconds: f64 = text.split_whitespace().next()?.parse().ok()?;
    Some((seconds * 1000.0) as u64)
}

/// When the current wait for a picture began.
#[derive(Debug, Default)]
pub struct Wait {
    since: Option<u64>,
}

impl Wait {
    /// One pass of the UI loop: `waiting`, a new session waits for its
    /// picture (its start is taken from `now` the first time); true when the
    /// `mark` is there and not older than that start (an old session's mark
    /// is never taken).
    pub fn due(
        &mut self,
        waiting: bool,
        now: impl FnOnce() -> Option<u64>,
        mark: impl FnOnce() -> Option<u64>,
    ) -> bool {
        if !waiting {
            self.since = None;
            return false;
        }
        let since = match self.since {
            Some(since) => since,
            None => {
                let Some(now) = now() else {
                    return false;
                };
                self.since = Some(now);
                now
            }
        };
        mark().is_some_and(|at| at >= since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mark_newer_than_the_wait_is_taken() {
        let mut wait = Wait::default();
        assert!(!wait.due(false, || Some(1), || Some(5)), "nothing waits");
        // The wait starts at 20.0 s; an old session's mark (12.3 s) is not it.
        assert!(!wait.due(true, || Some(20_000), || Some(12_300)));
        assert!(!wait.due(true, || panic!("start kept"), || None));
        assert!(wait.due(true, || panic!("start kept"), || Some(21_560)));
        // The next wait starts anew.
        assert!(!wait.due(false, || None, || None));
        assert!(!wait.due(true, || Some(30_000), || Some(21_560)));
        // Without a clock nothing is taken.
        let mut blind = Wait::default();
        assert!(!blind.due(true, || None, || Some(21_560)));
    }

    #[test]
    fn the_mark_and_the_clock_are_read_as_ms() {
        assert_eq!(parse_uptime("21.56 40.10\n"), Some(21_560));
        assert_eq!(parse_uptime(""), None);
        let dir = std::env::temp_dir().join(format!("ui-picture-mark-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        assert_eq!(read(&file), None);
        std::fs::write(&file, "21627\n").unwrap();
        assert_eq!(read(&file), Some(21_627));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
